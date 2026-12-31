use crate::colors::extract_card_colors_from_url;
use crate::downloader::{
    build_audio_size_estimates, probe_hls_manifest_size, probe_hls_via_ffprobe_with_referer,
};
use crate::hls::unwrap_hls_proxy_url;
use crate::models::{
    CoflixEpisode, CoflixEpisodeServersEvent, CoflixMediaData, CoflixResolveSpec, CoflixSeason,
    CoflixServer, MediaMeta, ProbePartialEvent, ProbedMedia,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderMap, HeaderValue, ACCEPT, REFERER, USER_AGENT};
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex;

const COFLIX_API_UA: &str = "api-client/1.0";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const COFLIX_PACE_MS: u64 = 180;

/// Generation counter to cancel stale background season-server probes when a user switches
/// season tabs or pastes a different URL.
static COFLIX_SEASON_PROBE_GEN: AtomicU64 = AtomicU64::new(0);

// ---------------------------------------------------------------------------
// DNS-over-HTTPS (DoH) fallback resolver for ISP-blocked Coflix / embed hosts
// ---------------------------------------------------------------------------

pub struct CoflixDnsResolver {
    cache: RwLock<HashMap<String, (Vec<IpAddr>, Instant)>>,
    doh_client: reqwest::Client,
}

impl CoflixDnsResolver {
    fn new() -> Self {
        let doh_client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(7))
            .build()
            .expect("failed to build DoH bootstrap client");
        Self {
            cache: RwLock::new(HashMap::new()),
            doh_client,
        }
    }

    fn is_public_ip(ip: &IpAddr) -> bool {
        !ip.is_loopback() && !ip.is_unspecified()
    }

    async fn lookup_doh(&self, host: &str) -> Vec<IpAddr> {
        let endpoints = [
            format!(
                "https://cloudflare-dns.com/dns-query?name={}&type=A",
                url_encode_query(host)
            ),
            format!(
                "https://dns.google/resolve?name={}&type=A",
                url_encode_query(host)
            ),
        ];

        for ep in endpoints {
            let Ok(resp) = self
                .doh_client
                .get(&ep)
                .header(ACCEPT, "application/dns-json")
                .send()
                .await
            else {
                continue;
            };
            if !resp.status().is_success() {
                continue;
            }
            let Ok(json) = resp.json::<Value>().await else {
                continue;
            };
            let mut ips = Vec::new();
            if let Some(answers) = json.get("Answer").and_then(|v| v.as_array()) {
                for ans in answers {
                    if ans.get("type").and_then(|v| v.as_u64()) == Some(1) {
                        if let Some(data) = ans.get("data").and_then(|v| v.as_str()) {
                            if let Ok(ip) = data.trim().parse::<IpAddr>() {
                                if Self::is_public_ip(&ip) && !ips.contains(&ip) {
                                    ips.push(ip);
                                }
                            }
                        }
                    }
                }
            }
            if !ips.is_empty() {
                return ips;
            }
        }
        Vec::new()
    }

    async fn resolve_ips(&self, host: &str) -> Result<Vec<IpAddr>, String> {
        let key = host.to_ascii_lowercase();
        if let Ok(guard) = self.cache.read() {
            if let Some((ips, ts)) = guard.get(&key) {
                if ts.elapsed() < Duration::from_secs(10 * 60) && !ips.is_empty() {
                    return Ok(ips.clone());
                }
            }
        }

        // 1. Try system DNS first
        let mut ips: Vec<IpAddr> = Vec::new();
        if let Ok(addrs) = tokio::net::lookup_host((host, 0)).await {
            for addr in addrs {
                let ip = addr.ip();
                if Self::is_public_ip(&ip) && !ips.contains(&ip) {
                    ips.push(ip);
                }
            }
        }

        // 2. If system DNS failed or returned ISP sinkhole (127.0.0.1 / ::1), resolve via DoH
        if ips.is_empty() {
            ips = self.lookup_doh(host).await;
        }

        if ips.is_empty() {
            return Err(format!("Impossible de résoudre le nom de domaine {host}"));
        }

        // Prefer IPv4 first for broad Windows compatibility
        ips.sort_by_key(|ip| if ip.is_ipv4() { 0u8 } else { 1u8 });

        if let Ok(mut guard) = self.cache.write() {
            guard.insert(key, (ips.clone(), Instant::now()));
        }
        Ok(ips)
    }
}

impl Resolve for CoflixDnsResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let host = name.as_str().to_string();
        let resolver = doh_dns_resolver();
        Box::pin(async move {
            let ips = resolver
                .resolve_ips(&host)
                .await
                .map_err(|e| -> Box<dyn std::error::Error + Send + Sync> { e.into() })?;
            let addrs: Vec<SocketAddr> = ips.into_iter().map(|ip| SocketAddr::new(ip, 0)).collect();
            let iter: Addrs = Box::new(addrs.into_iter());
            Ok(iter)
        })
    }
}

static DOH_DNS_RESOLVER: OnceLock<Arc<CoflixDnsResolver>> = OnceLock::new();

pub fn doh_dns_resolver() -> Arc<CoflixDnsResolver> {
    Arc::clone(DOH_DNS_RESOLVER.get_or_init(|| Arc::new(CoflixDnsResolver::new())))
}

static COFLIX_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static EMBED_HTTP_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
static COFLIX_PACE_LOCK: OnceLock<Mutex<Instant>> = OnceLock::new();
static SEASON_IDS_CACHE: OnceLock<RwLock<HashMap<String, (HashMap<u32, (i64, String)>, Instant)>>> =
    OnceLock::new();

fn coflix_http_client() -> &'static reqwest::Client {
    COFLIX_HTTP_CLIENT.get_or_init(|| {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(COFLIX_API_UA));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/json, text/plain, */*"),
        );
        reqwest::Client::builder()
            .default_headers(headers)
            .dns_resolver(doh_dns_resolver())
            .pool_max_idle_per_host(8)
            .pool_idle_timeout(Duration::from_secs(60))
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(20))
            .build()
            .expect("failed to build Coflix HTTP client")
    })
}

fn embed_http_client() -> &'static reqwest::Client {
    EMBED_HTTP_CLIENT.get_or_init(|| {
        let mut headers = HeaderMap::new();
        headers.insert(USER_AGENT, HeaderValue::from_static(BROWSER_UA));
        headers.insert(
            ACCEPT,
            HeaderValue::from_static(
                "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            ),
        );
        reqwest::Client::builder()
            .default_headers(headers)
            .dns_resolver(doh_dns_resolver())
            .pool_max_idle_per_host(12)
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(18))
            .build()
            .expect("failed to build embed HTTP client")
    })
}

fn pace_lock() -> &'static Mutex<Instant> {
    COFLIX_PACE_LOCK.get_or_init(|| {
        Mutex::new(
            Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
        )
    })
}

fn season_ids_cache() -> &'static RwLock<HashMap<String, (HashMap<u32, (i64, String)>, Instant)>> {
    SEASON_IDS_CACHE.get_or_init(|| RwLock::new(HashMap::new()))
}

// ---------------------------------------------------------------------------
// URL detection & parsing for coflix.* mirrors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCoflixUrl {
    pub base_url: String,
    pub kind: String, // "movies" | "series" | "animes" | "doramas" | "episode"
    pub slug: String,
}

fn is_coflix_hostname(host: &str) -> bool {
    let clean = host
        .trim()
        .to_ascii_lowercase()
        .trim_start_matches("www.")
        .trim_start_matches("m.")
        .to_string();
    let Some((stem, tld)) = clean.split_once('.') else {
        return false;
    };
    if tld.is_empty() || tld.contains('/') {
        return false;
    }
    // Matches coflix.red, coflix.plus, coflix.bet, coflix.si, coflix.lol, v2.coflix.red, etc.
    // Excludes third-party subdomains like coflix.upn.one (whose stem is "coflix" and tld is "upn.one")
    let tld_parts: Vec<&str> = tld.split('.').collect();
    if stem == "coflix" && tld_parts.len() == 1 {
        return true;
    }
    // Subdomain of coflix.<tld> (e.g. play.coflix.red)
    let all_parts: Vec<&str> = clean.split('.').collect();
    all_parts.len() == 3 && all_parts[1] == "coflix" && !all_parts[2].is_empty()
}

pub fn parse_coflix_url(raw_url: &str) -> Option<ParsedCoflixUrl> {
    let trimmed = raw_url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = trimmed.strip_prefix("http://") {
        ("http", r)
    } else {
        return None;
    };

    let without_frag = rest.split(['?', '#']).next().unwrap_or(rest);
    let mut split = without_frag.splitn(2, '/');
    let host_port = split.next()?.trim();
    let path_part = split.next().unwrap_or("");

    let host_only = host_port.split(':').next().unwrap_or("");
    if !is_coflix_hostname(host_only) {
        return None;
    }

    let segments: Vec<&str> = path_part.split('/').filter(|s| !s.is_empty()).collect();
    if segments.len() < 2 {
        return None;
    }

    // Do not intercept direct HLS proxy API URLs (/wp-json/coflix/v1/hls?...)
    if segments[0].eq_ignore_ascii_case("wp-json") {
        return None;
    }

    let kind = match segments[0].to_ascii_lowercase().as_str() {
        "film" | "films" | "movie" | "movies" => "movies",
        "serie" | "series" => "series",
        "anime" | "animes" => "animes",
        "drame" | "drames" | "dorama" | "doramas" => "doramas",
        "episode" | "episodes" => "episode",
        _ => return None,
    };

    let slug = segments[1].trim_matches('/').to_string();
    if slug.is_empty() {
        return None;
    }

    Some(ParsedCoflixUrl {
        base_url: format!("{scheme}://{host_port}"),
        kind: kind.to_string(),
        slug,
    })
}

pub fn is_coflix_url(raw_url: &str) -> bool {
    parse_coflix_url(raw_url).is_some()
}

// ---------------------------------------------------------------------------
// Text / Image / Query helpers (ported 1:1 from api_client.go)
// ---------------------------------------------------------------------------

fn url_encode_query(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

pub fn clean_image_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(idx) = trimmed.rfind("https://") {
        if idx > 0 {
            return Some(trimmed[idx..].to_string());
        }
    }
    if let Some(idx) = trimmed.rfind("http://") {
        if idx > 0 {
            return Some(trimmed[idx..].to_string());
        }
    }
    Some(trimmed.to_string())
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn decode_html_entities(input: &str) -> String {
    let basic = input
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&nbsp;", " ")
        .replace("&rsquo;", "’")
        .replace("&lsquo;", "‘")
        .replace("&ldquo;", "“")
        .replace("&rdquo;", "”")
        .replace("&ndash;", "–")
        .replace("&mdash;", "—")
        .replace("&hellip;", "…")
        .replace('\u{feff}', "");

    // Decode numeric decimal/hex entities like &#8217; or &#x27;
    let mut out = String::with_capacity(basic.len());
    let mut rest = basic.as_str();
    while let Some(amp) = rest.find("&#") {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 2..];
        if let Some(semi) = after.find(';') {
            if semi > 0 && semi <= 8 {
                let num_str = &after[..semi];
                let code = if let Some(hex) = num_str
                    .strip_prefix('x')
                    .or_else(|| num_str.strip_prefix('X'))
                {
                    u32::from_str_radix(hex, 16).ok()
                } else {
                    num_str.parse::<u32>().ok()
                };
                if let Some(ch) = code.and_then(char::from_u32) {
                    out.push(ch);
                    rest = &after[semi + 1..];
                    continue;
                }
            }
        }
        out.push_str("&#");
        rest = after;
    }
    out.push_str(rest);
    out
}

fn clean_text(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let stripped = strip_html_tags(raw);
    let decoded = decode_html_entities(&stripped);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn extract_year(release_date: &str) -> Option<String> {
    let trimmed = release_date.trim();
    if trimmed.len() >= 4 && trimmed[..4].chars().all(|c| c.is_ascii_digit()) {
        Some(trimmed[..4].to_string())
    } else {
        None
    }
}

fn build_web_url(base_url: &str, content_type: &str, slug: &str) -> String {
    let clean_slug = slug.trim_matches('/');
    if clean_slug.is_empty() {
        return base_url.to_string();
    }
    let prefix = match content_type {
        "movies" => "film",
        "series" => "serie",
        "animes" => "anime",
        "doramas" => "drames",
        _ => "film",
    };
    format!("{}/{}/{}/", base_url.trim_end_matches('/'), prefix, clean_slug)
}

fn json_flex_string(val: Option<&Value>) -> String {
    match val {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn json_flex_i64(val: Option<&Value>) -> i64 {
    match val {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn json_flex_f64(val: Option<&Value>) -> Option<f64> {
    match val {
        Some(Value::Number(n)) => n.as_f64().filter(|v| v.is_finite() && *v > 0.0),
        Some(Value::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0),
        _ => None,
    }
}

fn json_original_title(titles: Option<&Value>) -> Option<String> {
    let orig = titles?.get("original")?;
    let raw = match orig {
        Value::String(s) => s.as_str(),
        Value::Object(map) => map.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        _ => "",
    };
    let clean = clean_text(raw);
    if clean.is_empty() {
        None
    } else {
        Some(clean)
    }
}

// ---------------------------------------------------------------------------
// Core HTTP GET with pacing, 429 Retry-After, and 5xx retry
// ---------------------------------------------------------------------------

async fn coflix_get_json(base_url: &str, url: &str) -> Result<Value, String> {
    let client = coflix_http_client();
    let referer = format!("{}/", base_url.trim_end_matches('/'));
    let max_retries = 3usize;
    let mut last_err = String::new();

    for attempt in 0..=max_retries {
        // Polite pacing across requests to Coflix
        {
            let mut last = pace_lock().lock().await;
            let elapsed = last.elapsed();
            let min_gap = Duration::from_millis(COFLIX_PACE_MS);
            if elapsed < min_gap {
                tokio::time::sleep(min_gap - elapsed).await;
            }
            *last = Instant::now();
        }

        let resp_res = client.get(url).header(REFERER, &referer).send().await;
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let retry_after_hdr = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .map(String::from);
                let body = resp
                    .bytes()
                    .await
                    .map_err(|e| format!("Lecture réponse Coflix impossible : {e}"))?;

                if status.is_success() {
                    return serde_json::from_slice::<Value>(&body)
                        .map_err(|e| format!("JSON Coflix invalide : {e}"));
                }

                let code = status.as_u16();
                if code == 401 || code == 403 {
                    return Err(format!("Coflix a refusé l'accès (HTTP {code})."));
                }
                if code == 404 {
                    return Err("Contenu introuvable sur Coflix (HTTP 404).".to_string());
                }
                if code == 429 && attempt < max_retries {
                    let wait_secs = retry_after_hdr
                        .as_deref()
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .filter(|&s| s > 0 && s <= 30)
                        .unwrap_or((attempt as u64 + 1) * 2);
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                if code >= 500 && attempt < max_retries {
                    last_err = format!("Erreur serveur Coflix (HTTP {code})");
                    tokio::time::sleep(Duration::from_millis((attempt as u64 + 1) * 1200)).await;
                    continue;
                }
                return Err(format!("Coflix a renvoyé une erreur HTTP {code}."));
            }
            Err(e) => {
                last_err = format!("Connexion Coflix impossible : {e}");
                if attempt < max_retries {
                    tokio::time::sleep(Duration::from_millis((attempt as u64 + 1) * 1200)).await;
                    continue;
                }
            }
        }
    }

    Err(last_err)
}

// ---------------------------------------------------------------------------
// Coflix REST API methods (ported from api_client.go)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ParsedContentWork {
    post_id: i64,
    tmdb_id: String,
    media_type: String,
    slug: String,
    title: String,
    original_title: Option<String>,
    poster: Option<String>,
    backdrop: Option<String>,
    year: Option<String>,
    rating: Option<f64>,
    genres: Vec<String>,
    cast: Vec<String>,
    description: Option<String>,
    seasons: Vec<CoflixSeason>,
}

async fn get_content_by_slug(
    base_url: &str,
    content_type: &str,
    slug: &str,
) -> Result<ParsedContentWork, String> {
    let clean_slug = slug.trim_matches('/');
    let endpoint = format!(
        "{}/wp-json/coflix/v1/content/{}/{}",
        base_url.trim_end_matches('/'),
        content_type,
        clean_slug
    );
    let body = coflix_get_json(base_url, &endpoint).await?;

    let item = if content_type == "movies" {
        &body
    } else {
        body.get("serie")
            .or_else(|| body.get("anime"))
            .or_else(|| body.get("dorama"))
            .unwrap_or(&body)
    };

    let title = clean_text(
        item.get("titles")
            .and_then(|t| t.get("name"))
            .and_then(|v| v.as_str())
            .unwrap_or(""),
    );
    let tmdb_id = json_flex_string(item.get("TMDbId"));
    let meta_id = item
        .get("_meta")
        .and_then(|m| json_flex_i64(m.get("id")).checked_sub(0))
        .unwrap_or(0);
    let post_id = if meta_id > 0 {
        meta_id
    } else {
        json_flex_i64(item.get("id"))
    };

    if title.is_empty() && tmdb_id.is_empty() && post_id == 0 {
        return Err(format!(
            "Aucune fiche trouvée sur Coflix pour {content_type}/{clean_slug}."
        ));
    }

    let returned_slug = item
        .get("_meta")
        .and_then(|m| m.get("slug"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            item.get("url")
                .and_then(|u| u.get("slug"))
                .and_then(|v| v.as_str())
                .and_then(|s| s.trim_matches('/').rsplit('/').next())
                .map(String::from)
        })
        .unwrap_or_else(|| clean_slug.to_string());

    let original_title = json_original_title(item.get("titles")).filter(|o| !o.eq_ignore_ascii_case(&title));
    let poster = item
        .get("images")
        .and_then(|i| i.get("poster"))
        .and_then(|v| v.as_str())
        .and_then(clean_image_url);
    let backdrop = item
        .get("images")
        .and_then(|i| i.get("backdrop"))
        .and_then(|v| v.as_str())
        .and_then(clean_image_url);
    let release_date = item
        .get("releaseDate")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let year = release_date.as_deref().and_then(extract_year);
    let rating = item
        .get("rate")
        .and_then(|r| json_flex_f64(r.get("average")))
        .map(|v| (v * 10.0).round() / 10.0);

    let genres = item
        .get("genres")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|g| g.get("name").and_then(|n| n.as_str()).map(clean_text))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let cast = item
        .get("cast")
        .and_then(|c| c.get("acting"))
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .take(8)
                .filter_map(|p| p.get("name").and_then(|n| n.as_str()).map(clean_text))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let description = item
        .get("overview")
        .and_then(|v| v.as_str())
        .map(clean_text)
        .filter(|s| !s.is_empty());

    let mut seasons = Vec::new();
    if let Some(raw_seasons) = item.get("seasons").and_then(|v| v.as_array()) {
        for rs in raw_seasons {
            let s_num = json_flex_i64(rs.get("number")).max(0) as u32;
            if s_num == 0 {
                continue;
            }
            let mut eps = Vec::new();
            if let Some(raw_eps) = rs.get("episodes").and_then(|v| v.as_array()) {
                for re in raw_eps {
                    let e_num = json_flex_i64(re.get("number")).max(0) as u32;
                    if e_num == 0 {
                        continue;
                    }
                    let ep_slug = re
                        .get("url")
                        .and_then(|u| u.get("slug"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim_matches('/').to_string())
                        .unwrap_or_default();
                    let ep_url = if !ep_slug.is_empty() {
                        format!(
                            "{}/episode/{}/",
                            base_url.trim_end_matches('/'),
                            ep_slug
                        )
                    } else {
                        build_web_url(base_url, content_type, &returned_slug)
                    };
                    let ep_title = clean_text(
                        re.get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or(""),
                    );
                    let ep_date = re
                        .get("releaseDate")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    let ep_img = re
                        .get("image")
                        .and_then(|v| v.as_str())
                        .and_then(clean_image_url);
                    eps.push(CoflixEpisode {
                        episode_id: 0,
                        season: s_num,
                        number: e_num,
                        title: ep_title,
                        slug: ep_slug,
                        url: ep_url,
                        release_date: ep_date,
                        image: ep_img,
                        servers: Vec::new(),
                        servers_loaded: false,
                        resolve_error: None,
                    });
                }
            }
            eps.sort_by_key(|e| e.number);
            let ep_count = eps.len() as u32;
            seasons.push(CoflixSeason {
                number: s_num,
                episode_count: ep_count,
                episodes: eps,
                ids_loaded: false,
            });
        }
        seasons.sort_by_key(|s| s.number);
    }

    Ok(ParsedContentWork {
        post_id,
        tmdb_id,
        media_type: content_type.to_string(),
        slug: returned_slug.clone(),
        title: if title.is_empty() {
            returned_slug
        } else {
            title
        },
        original_title,
        poster,
        backdrop,
        year,
        rating,
        genres,
        cast,
        description,
        seasons,
    })
}

async fn get_episode_by_slug(
    base_url: &str,
    episode_slug: &str,
) -> Result<(String, u32, u32), String> {
    let endpoint = format!(
        "{}/wp-json/coflix/v1/episodes/{}",
        base_url.trim_end_matches('/'),
        episode_slug.trim_matches('/')
    );
    let body = coflix_get_json(base_url, &endpoint).await?;
    let season = json_flex_i64(body.get("season")).max(1) as u32;
    let number = json_flex_i64(body.get("number")).max(1) as u32;
    let parent_slug = body
        .get("serie")
        .and_then(|s| {
            s.get("_meta")
                .and_then(|m| m.get("slug"))
                .and_then(|v| v.as_str())
                .or_else(|| {
                    s.get("url")
                        .and_then(|u| u.get("slug"))
                        .and_then(|v| v.as_str())
                })
        })
        .map(|s| s.trim_matches('/').rsplit('/').next().unwrap_or(s).to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Impossible de retrouver la série parente de cet épisode Coflix.".to_string())?;
    Ok((parent_slug, season, number))
}

/// Fetches WordPress episode IDs (`tid`) for a season via `/wp-json/apiflix/v1/series/<post_id>/<season>`,
/// unlocking `src=2` servers (Voe, Uqload, Vidmoly, Vidoza, Filemoon, etc.). Cached for 15 minutes.
pub async fn get_season_episode_ids(
    base_url: &str,
    post_id: i64,
    season: u32,
) -> HashMap<u32, (i64, String)> {
    if post_id <= 0 || season == 0 {
        return HashMap::new();
    }
    let cache_key = format!("{}|{post_id}|{season}", base_url.trim_end_matches('/'));
    if let Ok(guard) = season_ids_cache().read() {
        if let Some((map, ts)) = guard.get(&cache_key) {
            if ts.elapsed() < Duration::from_secs(15 * 60) {
                return map.clone();
            }
        }
    }

    let endpoint = format!(
        "{}/wp-json/apiflix/v1/series/{post_id}/{season}",
        base_url.trim_end_matches('/')
    );
    let mut out = HashMap::new();
    if let Ok(body) = coflix_get_json(base_url, &endpoint).await {
        if let Some(eps) = body.get("episodes").and_then(|v| v.as_array()) {
            for ep in eps {
                let ep_num = json_flex_i64(ep.get("number")).max(0) as u32;
                let ep_id = json_flex_i64(ep.get("id"));
                let links = ep
                    .get("links")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
                if ep_num > 0 && ep_id > 0 {
                    out.insert(ep_num, (ep_id, links));
                }
            }
        }
    }

    if !out.is_empty() {
        if let Ok(mut guard) = season_ids_cache().write() {
            guard.insert(cache_key, (out.clone(), Instant::now()));
        }
    }
    out
}

#[derive(Debug, Clone, Deserialize)]
struct RawResolveServer {
    #[serde(rename = "i", default)]
    index: i32,
    #[serde(default)]
    src: i32,
    #[serde(default)]
    host: String,
    #[serde(default)]
    lang: String,
    #[serde(default)]
    direct: bool,
    #[serde(default)]
    active: bool,
    #[serde(default)]
    top: bool,
}

#[derive(Debug, Clone)]
struct ResolvePayload {
    key: String,
    mode: String,
    runtime_secs: Option<u64>,
    stream_type: String,
    play_url: String,
    raw_url: String,
    no_ref: bool,
    servers: Vec<CoflixServer>,
}

async fn resolve_coflix_media(
    base_url: &str,
    tmdb_id: &str,
    media_type: &str, // "movie" | "tv"
    year: Option<&str>,
    post_id: i64,
    season: u32,
    episode: u32,
    tid: i64,
) -> Result<ResolvePayload, String> {
    let mut query = Vec::new();
    if !tmdb_id.trim().is_empty() {
        query.push(format!("tmdb={}", url_encode_query(tmdb_id.trim())));
    }
    query.push(format!("type={}", url_encode_query(media_type)));
    if media_type == "movie" {
        if let Some(y) = year.filter(|s| !s.trim().is_empty()) {
            query.push(format!("year={}", url_encode_query(y.trim())));
        }
        if post_id > 0 {
            query.push(format!("pid={post_id}"));
        }
    } else {
        query.push(format!("season={season}"));
        query.push(format!("episode={episode}"));
        if tid > 0 {
            query.push(format!("tid={tid}"));
        }
    }

    let endpoint = format!(
        "{}/wp-json/coflix/v1/resolve?{}",
        base_url.trim_end_matches('/'),
        query.join("&")
    );

    // Coflix returns {"pending": true} while another worker resolves the same title
    for attempt in 0..10u64 {
        let body = coflix_get_json(base_url, &endpoint).await?;
        if body.get("pending").and_then(|v| v.as_bool()) == Some(true) {
            let wait_ms = 1400 + attempt * 300;
            tokio::time::sleep(Duration::from_millis(wait_ms)).await;
            continue;
        }
        if body.get("ok").and_then(|v| v.as_bool()) != Some(true) {
            let err = body
                .get("error")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Aucun lecteur disponible sur Coflix pour cet élément.");
            return Err(err.to_string());
        }

        let key = body
            .get("key")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let mode = body
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let lang = body
            .get("lang")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase();
        let runtime_secs = body
            .get("runtime")
            .and_then(|v| v.as_u64())
            .filter(|&r| r > 0);
        let stream_type = body
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let play_url = body
            .get("play")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let raw_url = body
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let no_ref = body
            .get("noref")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        let raw_servers: Vec<RawResolveServer> = body
            .get("servers")
            .cloned()
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();

        let servers = raw_servers
            .into_iter()
            .map(|rs| {
                let norm_lang = {
                    let l = rs.lang.trim().to_ascii_uppercase();
                    if l.is_empty() && rs.active {
                        lang.clone()
                    } else {
                        l
                    }
                };
                let is_true_direct = rs.src == 1 && rs.direct;
                CoflixServer {
                    index: rs.index,
                    source_group: rs.src,
                    host: clean_text(&rs.host),
                    language: norm_lang,
                    direct: is_true_direct,
                    active: rs.active,
                    top: rs.top,
                    mode: if rs.active && !mode.is_empty() {
                        Some(mode.clone())
                    } else if is_true_direct {
                        Some("direct".to_string())
                    } else {
                        Some("iframe".to_string())
                    },
                    stream_type: if rs.active && !stream_type.is_empty() {
                        Some(stream_type.clone())
                    } else if is_true_direct {
                        Some("hls".to_string())
                    } else {
                        Some("embed".to_string())
                    },
                }
            })
            .collect();

        return Ok(ResolvePayload {
            key,
            mode,
            runtime_secs,
            stream_type,
            play_url,
            raw_url,
            no_ref,
            servers,
        });
    }

    Err("La résolution Coflix est restée en attente trop longtemps.".to_string())
}

#[derive(Debug, Clone)]
struct PlayPayload {
    stale: bool,
    mode: String,
    stream_type: String,
    play_url: String,
    raw_url: String,
    no_ref: bool,
    runtime_secs: Option<u64>,
}

async fn resolve_coflix_play(
    base_url: &str,
    key: &str,
    index: i32,
) -> Result<PlayPayload, String> {
    let endpoint = format!(
        "{}/wp-json/coflix/v1/play?k={}&i={index}",
        base_url.trim_end_matches('/'),
        url_encode_query(key)
    );
    let body = coflix_get_json(base_url, &endpoint).await?;
    let stale = body.get("stale").and_then(|v| v.as_bool()).unwrap_or(false);
    if stale {
        return Ok(PlayPayload {
            stale: true,
            mode: String::new(),
            stream_type: String::new(),
            play_url: String::new(),
            raw_url: String::new(),
            no_ref: false,
            runtime_secs: None,
        });
    }
    if body.get("ok").and_then(|v| v.as_bool()) != Some(true) {
        let msg = body
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Ce lecteur Coflix est temporairement indisponible.");
        return Err(msg.to_string());
    }
    Ok(PlayPayload {
        stale: false,
        mode: body
            .get("mode")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        stream_type: body
            .get("type")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        play_url: body
            .get("play")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        raw_url: body
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
        no_ref: body
            .get("noref")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        runtime_secs: body
            .get("runtime")
            .and_then(|v| v.as_u64())
            .filter(|&r| r > 0),
    })
}

// ---------------------------------------------------------------------------
// Preload probe entry point (`extract_coflix_media`) & lazy season loaders
// ---------------------------------------------------------------------------

pub async fn extract_coflix_media(
    app: Option<&AppHandle>,
    page_url: &str,
    ffmpeg_path: Option<&Path>,
) -> Result<ProbedMedia, String> {
    let parsed = parse_coflix_url(page_url)
        .ok_or_else(|| "Lien Coflix non reconnu.".to_string())?;
    let base_url = parsed.base_url.clone();

    let (mut work, initial_season, initial_episode) = if parsed.kind == "episode" {
        let (series_slug, s_num, e_num) = get_episode_by_slug(&base_url, &parsed.slug).await?;
        let w = get_content_by_slug(&base_url, "series", &series_slug).await?;
        (w, Some(s_num), Some(e_num))
    } else {
        let w = get_content_by_slug(&base_url, &parsed.kind, &parsed.slug).await?;
        (w, None, None)
    };

    // Emit instant progressive preview before resolving servers / poster colors
    if let Some(app_handle) = app {
        let _ = app_handle.emit(
            "probe-partial",
            &ProbePartialEvent {
                url: page_url.to_string(),
                title: Some(work.title.clone()),
                thumbnail: work.poster.clone(),
                uploader: None,
                duration_secs: None,
                release_year: work.year.clone(),
                extractor: Some("Coflix".to_string()),
                aspect_ratio: Some(2.0 / 3.0),
                referer: Some(format!("{}/", base_url.trim_end_matches('/'))),
            },
        );
    }

    let genre_joined = if work.genres.is_empty() {
        None
    } else {
        Some(work.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
    };

    // Branch A: Movie mode (`/film/<slug>/`)
    if work.media_type == "movies" || work.seasons.is_empty() {
        let (card_colors, resolve_res) = tokio::join!(
            async {
                match work.poster.as_deref() {
                    Some(poster) => extract_card_colors_from_url(poster).await,
                    None => None,
                }
            },
            resolve_coflix_media(
                &base_url,
                &work.tmdb_id,
                "movie",
                work.year.as_deref(),
                work.post_id,
                0,
                0,
                0,
            )
        );

        let mut servers = Vec::new();
        let mut duration_secs: Option<f64> = None;
        let mut detected_quality: Option<String> = None;
        let mut detected_fps: Option<String> = None;
        let mut fps_by_quality = HashMap::new();
        let mut video_sizes = HashMap::new();

        if let Ok(resolved) = resolve_res {
            servers = resolved.servers;
            if let Some(rt) = resolved.runtime_secs {
                duration_secs = Some(rt as f64);
            }
            // If active stream is a direct HLS URL, probe exact resolution/FPS/size in parallel
            let active_target = if !resolved.play_url.is_empty() {
                resolved.play_url.as_str()
            } else {
                resolved.raw_url.as_str()
            };
            if resolved.mode != "iframe"
                && (resolved.stream_type.eq_ignore_ascii_case("hls")
                    || active_target.contains("/coflix/v1/hls")
                    || active_target.to_ascii_lowercase().contains(".m3u8"))
            {
                let (m3u8, ref_opt) = unwrap_hls_proxy_url(active_target)
                    .unwrap_or_else(|| (active_target.to_string(), None));
                let (hls_probe, (m3u8_dur, m3u8_bytes)) = tokio::join!(
                    probe_hls_via_ffprobe_with_referer(ffmpeg_path, &m3u8, ref_opt.as_deref()),
                    probe_hls_manifest_size(&m3u8, ref_opt.as_deref(), duration_secs)
                );
                detected_quality = hls_probe.as_ref().and_then(|p| p.quality.clone());
                detected_fps = hls_probe.as_ref().and_then(|p| p.fps.clone());
                duration_secs = duration_secs
                    .or_else(|| hls_probe.as_ref().and_then(|p| p.duration))
                    .or(m3u8_dur);
                if let (Some(ref q), Some(ref f)) = (&detected_quality, &detected_fps) {
                    fps_by_quality.insert(q.clone(), vec![f.clone()]);
                }
                if let Some(est) =
                    m3u8_bytes.or_else(|| hls_probe.as_ref().and_then(|p| p.estimated_bytes))
                {
                    video_sizes.insert("Max".to_string(), est);
                    if let Some(ref q) = detected_quality {
                        video_sizes.insert(q.clone(), est);
                        if let Some(ref f) = detected_fps {
                            video_sizes.insert(format!("{q}|{f}"), est);
                        }
                    }
                }
            }
        }

        let audio_sizes = build_audio_size_estimates(duration_secs, None);
        let coflix_data = CoflixMediaData {
            base_url: base_url.clone(),
            post_id: work.post_id,
            tmdb_id: work.tmdb_id,
            media_type: work.media_type,
            slug: work.slug,
            original_title: work.original_title,
            rating: work.rating,
            genres: work.genres,
            cast: work.cast,
            description: work.description,
            backdrop: work.backdrop,
            season_count: 0,
            episode_count: 0,
            initial_season: None,
            initial_episode: None,
            servers,
            seasons: Vec::new(),
        };

        return Ok(ProbedMedia {
            url: page_url.to_string(),
            title: work.title.clone(),
            thumbnail: work.poster,
            meta: MediaMeta {
                uploader: None,
                view_count: None,
                like_count: None,
                duration_secs,
                release_year: work.year,
                genre: genre_joined,
                extractor: Some("Coflix".to_string()),
                aspect_ratio: Some(2.0 / 3.0),
            },
            card_colors,
            available_qualities: detected_quality.clone().into_iter().collect(),
            available_fps: detected_fps.clone().into_iter().collect(),
            fps_by_quality,
            max_quality: detected_quality,
            max_fps: detected_fps,
            video_sizes,
            audio_sizes,
            referer: Some(format!("{}/", base_url.trim_end_matches('/'))),
            custom_filename: Some(work.title),
            episodes: Vec::new(),
            coflix: Some(coflix_data),
            playlist: None,
        });
    }

    // Branch B: Series / Anime / Dorama mode
    let target_season = initial_season
        .filter(|s| work.seasons.iter().any(|se| se.number == *s))
        .unwrap_or_else(|| work.seasons[0].number);

    // Fetch poster colors + active season's episode WordPress IDs (`apiflix`) concurrently
    let (card_colors, ep_id_map) = tokio::join!(
        async {
            match work.poster.as_deref() {
                Some(poster) => extract_card_colors_from_url(poster).await,
                None => None,
            }
        },
        get_season_episode_ids(&base_url, work.post_id, target_season)
    );

    // Attach `tid` IDs to the active season and pick the initial episode to resolve right away
    let mut focus_ep_num: Option<u32> = None;
    let mut focus_ep_tid: i64 = 0;
    if let Some(season_obj) = work.seasons.iter_mut().find(|s| s.number == target_season) {
        season_obj.ids_loaded = true;
        for ep in &mut season_obj.episodes {
            if let Some((tid, _)) = ep_id_map.get(&ep.number) {
                ep.episode_id = *tid;
            }
        }
        let target_ep = initial_episode
            .and_then(|en| season_obj.episodes.iter().find(|e| e.number == en))
            .or_else(|| season_obj.episodes.first());
        if let Some(ep) = target_ep {
            focus_ep_num = Some(ep.number);
            focus_ep_tid = ep.episode_id;
        }
    }

    // Resolve the first/focused episode's server list synchronously so the card opens already populated
    if let Some(ep_num) = focus_ep_num {
        let res = resolve_coflix_media(
            &base_url,
            &work.tmdb_id,
            "tv",
            None,
            work.post_id,
            target_season,
            ep_num,
            focus_ep_tid,
        )
        .await;
        if let Some(season_obj) = work.seasons.iter_mut().find(|s| s.number == target_season) {
            if let Some(ep) = season_obj.episodes.iter_mut().find(|e| e.number == ep_num) {
                ep.servers_loaded = true;
                match res {
                    Ok(payload) => ep.servers = payload.servers,
                    Err(e) => ep.resolve_error = Some(e),
                }
            }
        }
    }

    // Progressively resolve the remaining episodes of the active season in the background
    if let Some(app_handle) = app {
        if let Some(season_obj) = work.seasons.iter().find(|s| s.number == target_season) {
            let remaining: Vec<(u32, i64)> = season_obj
                .episodes
                .iter()
                .filter(|e| !e.servers_loaded)
                .map(|e| (e.number, e.episode_id))
                .collect();
            if !remaining.is_empty() {
                spawn_season_servers_loader(
                    app_handle.clone(),
                    page_url.to_string(),
                    base_url.clone(),
                    work.post_id,
                    work.tmdb_id.clone(),
                    target_season,
                    remaining,
                );
            }
        }
    }

    let season_count = work.seasons.len() as u32;
    let episode_count: u32 = work.seasons.iter().map(|s| s.episode_count).sum();

    let coflix_data = CoflixMediaData {
        base_url: base_url.clone(),
        post_id: work.post_id,
        tmdb_id: work.tmdb_id,
        media_type: work.media_type,
        slug: work.slug,
        original_title: work.original_title,
        rating: work.rating,
        genres: work.genres,
        cast: work.cast,
        description: work.description,
        backdrop: work.backdrop,
        season_count,
        episode_count,
        initial_season: Some(target_season),
        initial_episode,
        servers: Vec::new(),
        seasons: work.seasons,
    };

    Ok(ProbedMedia {
        url: page_url.to_string(),
        title: work.title.clone(),
        thumbnail: work.poster,
        meta: MediaMeta {
            uploader: None,
            view_count: None,
            like_count: None,
            duration_secs: None,
            release_year: work.year,
            genre: genre_joined,
            extractor: Some("Coflix".to_string()),
            aspect_ratio: Some(2.0 / 3.0),
        },
        card_colors,
        available_qualities: Vec::new(),
        available_fps: Vec::new(),
        fps_by_quality: HashMap::new(),
        max_quality: None,
        max_fps: None,
        video_sizes: HashMap::new(),
        audio_sizes: HashMap::new(),
        referer: Some(format!("{}/", base_url.trim_end_matches('/'))),
        custom_filename: Some(work.title),
        episodes: Vec::new(),
        coflix: Some(coflix_data),
        playlist: None,
    })
}

fn spawn_season_servers_loader(
    app: AppHandle,
    page_url: String,
    base_url: String,
    post_id: i64,
    tmdb_id: String,
    season: u32,
    episodes: Vec<(u32, i64)>,
) {
    let gen = COFLIX_SEASON_PROBE_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    tokio::spawn(async move {
        // Ensure episode `tid` IDs are loaded if any are missing (0)
        let id_map = if episodes.iter().any(|(_, tid)| *tid <= 0) {
            get_season_episode_ids(&base_url, post_id, season).await
        } else {
            HashMap::new()
        };

        let sem = Arc::new(tokio::sync::Semaphore::new(2));
        let mut handles = Vec::with_capacity(episodes.len());

        for (ep_num, raw_tid) in episodes {
            if COFLIX_SEASON_PROBE_GEN.load(Ordering::SeqCst) != gen {
                break;
            }
            let Ok(permit) = Arc::clone(&sem).acquire_owned().await else {
                break;
            };
            if COFLIX_SEASON_PROBE_GEN.load(Ordering::SeqCst) != gen {
                drop(permit);
                break;
            }

            let tid = if raw_tid > 0 {
                raw_tid
            } else {
                id_map.get(&ep_num).map(|(id, _)| *id).unwrap_or(0)
            };
            let app_c = app.clone();
            let page_url_c = page_url.clone();
            let base_url_c = base_url.clone();
            let tmdb_c = tmdb_id.clone();

            handles.push(tokio::spawn(async move {
                let _permit = permit;
                if COFLIX_SEASON_PROBE_GEN.load(Ordering::SeqCst) != gen {
                    return;
                }
                let res = resolve_coflix_media(
                    &base_url_c,
                    &tmdb_c,
                    "tv",
                    None,
                    post_id,
                    season,
                    ep_num,
                    tid,
                )
                .await;
                if COFLIX_SEASON_PROBE_GEN.load(Ordering::SeqCst) != gen {
                    return;
                }
                let ev = match res {
                    Ok(payload) => CoflixEpisodeServersEvent {
                        url: page_url_c,
                        season,
                        episode: ep_num,
                        episode_id: tid,
                        servers: payload.servers,
                        error: None,
                    },
                    Err(e) => CoflixEpisodeServersEvent {
                        url: page_url_c,
                        season,
                        episode: ep_num,
                        episode_id: tid,
                        servers: Vec::new(),
                        error: Some(e),
                    },
                };
                let _ = app_c.emit("coflix-episode-servers", &ev);
            }));
        }

        for h in handles {
            let _ = h.await;
        }
    });
}

/// Triggered from the frontend when the user switches to another season tab in the Coflix preload card.
pub async fn load_season_servers_cmd(
    app: AppHandle,
    page_url: String,
    base_url: String,
    post_id: i64,
    tmdb_id: String,
    season: u32,
    episode_numbers: Vec<u32>,
) -> Result<(), String> {
    if episode_numbers.is_empty() {
        return Ok(());
    }
    let pairs: Vec<(u32, i64)> = episode_numbers.into_iter().map(|n| (n, 0)).collect();
    spawn_season_servers_loader(app, page_url, base_url, post_id, tmdb_id, season, pairs);
    Ok(())
}

/// High-priority single-episode server resolution when the user clicks an episode's server picker
/// before the background season loader reached it.
pub async fn resolve_single_episode_servers_cmd(
    base_url: String,
    post_id: i64,
    tmdb_id: String,
    season: u32,
    episode: u32,
    tid: i64,
) -> Result<(i64, Vec<CoflixServer>), String> {
    let resolved_tid = if tid > 0 {
        tid
    } else {
        get_season_episode_ids(&base_url, post_id, season)
            .await
            .get(&episode)
            .map(|(id, _)| *id)
            .unwrap_or(0)
    };
    let payload = resolve_coflix_media(
        &base_url,
        &tmdb_id,
        "tv",
        None,
        post_id,
        season,
        episode,
        resolved_tid,
    )
    .await?;
    Ok((resolved_tid, payload.servers))
}

// ---------------------------------------------------------------------------
// Just-in-Time Download Stream Resolution + Native Embed Extractors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
pub struct ResolvedCoflixDownload {
    pub stream_url: String,
    pub referer: Option<String>,
    pub is_hls: bool,
    pub is_direct_http: bool,
    pub runtime_secs: Option<f64>,
    pub server_label: String,
}

fn server_lang_tier(lang: &str) -> u8 {
    match lang.trim().to_ascii_uppercase().as_str() {
        "VF" | "VFF" | "FRENCH" | "FR" => 4,
        "VFQ" | "TRUEFRENCH" => 3,
        "VOSTFR" => 2,
        "VO" => 1,
        _ => 0,
    }
}

fn server_host_tier(host: &str, source_group: i32, direct: bool) -> u8 {
    if source_group == 1 && direct {
        return 10;
    }
    let h = host.to_ascii_lowercase();
    if h.contains("vidzy") {
        9
    } else if h.contains("voe") {
        8
    } else if h.contains("uqload") {
        7
    } else if h.contains("lecteurvideo") {
        6
    } else if h.contains("filemoon")
        || h.contains("lulustream")
        || h.contains("wishonly")
        || h.contains("streamwish")
    {
        5
    } else if h.contains("darkibox")
        || h.contains("vidmoly")
        || h.contains("vidoza")
        || h.contains("emmmmbed")
    {
        3
    } else {
        1
    }
}

fn pick_matching_server<'a>(
    servers: &'a [CoflixServer],
    spec: &CoflixResolveSpec,
) -> Option<&'a CoflixServer> {
    if servers.is_empty() {
        return None;
    }

    // 1. Exact match on (source_group, host, language) — resilient even if indices shift
    if let Some(ref wanted_host) = spec.server_host {
        let wanted_host_trimmed = wanted_host.trim();
        if !wanted_host_trimmed.is_empty() {
            let wanted_lang = spec.server_lang.as_deref().unwrap_or("").trim();
            if let Some(hit) = servers.iter().find(|s| {
                s.host.eq_ignore_ascii_case(wanted_host_trimmed)
                    && (wanted_lang.is_empty() || s.language.eq_ignore_ascii_case(wanted_lang))
                    && spec.server_src.map_or(true, |src| s.source_group == src)
            }) {
                return Some(hit);
            }
            // Relaxed match by host + language regardless of source_group
            if let Some(hit) = servers.iter().find(|s| {
                s.host.eq_ignore_ascii_case(wanted_host_trimmed)
                    && (wanted_lang.is_empty() || s.language.eq_ignore_ascii_case(wanted_lang))
            }) {
                return Some(hit);
            }
            // Relaxed match by host only
            if let Some(hit) = servers
                .iter()
                .find(|s| s.host.eq_ignore_ascii_case(wanted_host_trimmed))
            {
                return Some(hit);
            }
        }
    }

    // 2. Language-only preference (when user picked a language preset without forcing a single host)
    if let Some(wanted_lang) = spec
        .server_lang
        .as_deref()
        .map(str::trim)
        .filter(|l| !l.is_empty())
    {
        if let Some(hit) = servers
            .iter()
            .filter(|s| s.language.eq_ignore_ascii_case(wanted_lang))
            .max_by_key(|s| {
                (
                    if s.source_group == 1 && s.direct { 1u8 } else { 0u8 },
                    server_host_tier(&s.host, s.source_group, s.direct),
                    if s.top { 1u8 } else { 0u8 },
                    if s.active { 1u8 } else { 0u8 },
                )
            })
        {
            return Some(hit);
        }
    }

    // 3. Match by exact server_index
    if let Some(idx) = spec.server_index {
        if let Some(hit) = servers.iter().find(|s| s.index == idx) {
            return Some(hit);
        }
    }

    // 4. Auto-pick best server: prefer true `src=1` direct HLS, then French (VF/VFF/VFQ),
    //    then highest-reliability native HLS extractable host (Vidzy > Voe > Uqload > Lecteurvideo).
    servers.iter().max_by_key(|s| {
        (
            if s.source_group == 1 && s.direct { 1u8 } else { 0u8 },
            server_lang_tier(&s.language),
            server_host_tier(&s.host, s.source_group, s.direct),
            if s.top { 1u8 } else { 0u8 },
            if s.active { 1u8 } else { 0u8 },
        )
    })
}

fn format_server_label(host: &str, lang: &str) -> String {
    let h = host.trim();
    let l = lang.trim();
    match (h.is_empty(), l.is_empty()) {
        (false, false) => format!("{h} • {l}"),
        (false, true) => h.to_string(),
        (true, false) => l.to_string(),
        (true, true) => "Coflix".to_string(),
    }
}

/// Resolves a queued Coflix movie or episode **just-in-time** right when its download slot opens,
/// guaranteeing fresh signed `.m3u8` URLs / JWT tokens even after waiting in a long playlist,
/// and automatically failing over to sibling mirrors if the primary embed was deleted or offline.
pub async fn resolve_coflix_download_stream(
    spec: &CoflixResolveSpec,
) -> Result<ResolvedCoflixDownload, String> {
    let base_url = spec.base_url.trim_end_matches('/');
    let tid = if spec.media_type == "tv" && spec.tid <= 0 && spec.post_id > 0 && spec.season > 0 {
        get_season_episode_ids(base_url, spec.post_id, spec.season)
            .await
            .get(&spec.episode)
            .map(|(id, _)| *id)
            .unwrap_or(0)
    } else {
        spec.tid
    };

    let resolved = resolve_coflix_media(
        base_url,
        &spec.tmdb_id,
        &spec.media_type,
        spec.year.as_deref(),
        spec.post_id,
        spec.season,
        spec.episode,
        tid,
    )
    .await?;

    let primary = pick_matching_server(&resolved.servers, spec)
        .cloned()
        .ok_or_else(|| "Aucun lecteur disponible pour ce contenu Coflix.".to_string())?;

    let preferred_lang = if !primary.language.trim().is_empty() {
        primary.language.trim().to_ascii_uppercase()
    } else {
        spec.server_lang
            .as_deref()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase()
    };

    let mut fallbacks: Vec<CoflixServer> = resolved
        .servers
        .iter()
        .filter(|s| !(s.index == primary.index && s.source_group == primary.source_group))
        .cloned()
        .collect();

    fallbacks.sort_by(|a, b| {
        let lang_match = |s: &CoflixServer| -> u8 {
            if !preferred_lang.is_empty() && s.language.eq_ignore_ascii_case(&preferred_lang) {
                2
            } else if s.language.trim().is_empty() {
                // Aggregator embeds like Lecteurvideo often carry VF mirrors internally
                1
            } else {
                0
            }
        };
        let key_a = (
            lang_match(a),
            if a.source_group == 1 && a.direct { 1u8 } else { 0u8 },
            server_host_tier(&a.host, a.source_group, a.direct),
            server_lang_tier(&a.language),
        );
        let key_b = (
            lang_match(b),
            if b.source_group == 1 && b.direct { 1u8 } else { 0u8 },
            server_host_tier(&b.host, b.source_group, b.direct),
            server_lang_tier(&b.language),
        );
        key_b.cmp(&key_a)
    });

    let mut candidates = Vec::with_capacity(6);
    candidates.push(primary);
    for fb in fallbacks.into_iter().take(6) {
        candidates.push(fb);
    }

    let mut active_key = resolved.key.clone();
    let mut latest_servers = resolved.servers.clone();
    let mut last_label = String::from("Coflix");

    for (attempt_idx, cand) in candidates.iter().enumerate() {
        let server_label = format_server_label(&cand.host, &cand.language);
        last_label = server_label.clone();

        let play_tuple = if attempt_idx == 0
            && cand.active
            && (!resolved.play_url.trim().is_empty() || !resolved.raw_url.trim().is_empty())
        {
            Some((
                resolved.mode.clone(),
                resolved.stream_type.clone(),
                resolved.play_url.clone(),
                resolved.raw_url.clone(),
                resolved.no_ref,
                resolved.runtime_secs,
            ))
        } else {
            let lookup_idx = latest_servers
                .iter()
                .find(|s| {
                    s.source_group == cand.source_group
                        && s.host.eq_ignore_ascii_case(&cand.host)
                        && s.language.eq_ignore_ascii_case(&cand.language)
                })
                .map(|s| s.index)
                .unwrap_or(cand.index);

            match resolve_coflix_play(base_url, &active_key, lookup_idx).await {
                Ok(mut play) => {
                    if play.stale {
                        if let Ok(fresh) = resolve_coflix_media(
                            base_url,
                            &spec.tmdb_id,
                            &spec.media_type,
                            spec.year.as_deref(),
                            spec.post_id,
                            spec.season,
                            spec.episode,
                            tid,
                        )
                        .await
                        {
                            active_key = fresh.key;
                            latest_servers = fresh.servers;
                            let fresh_idx = latest_servers
                                .iter()
                                .find(|s| {
                                    s.source_group == cand.source_group
                                        && s.host.eq_ignore_ascii_case(&cand.host)
                                        && s.language.eq_ignore_ascii_case(&cand.language)
                                })
                                .map(|s| s.index)
                                .unwrap_or(cand.index);
                            if let Ok(p2) = resolve_coflix_play(base_url, &active_key, fresh_idx).await {
                                play = p2;
                            } else {
                                continue;
                            }
                        } else {
                            continue;
                        }
                    }
                    Some((
                        play.mode,
                        play.stream_type,
                        play.play_url,
                        play.raw_url,
                        play.no_ref,
                        play.runtime_secs.or(resolved.runtime_secs),
                    ))
                }
                Err(_) => None,
            }
        };

        let Some((mode, stream_type, play_url, raw_url, no_ref, runtime_secs)) = play_tuple else {
            continue;
        };
        let rt_f64 = runtime_secs.map(|r| r as f64);

        // 1. Direct stream from Coflix (`/play` returned mode != "iframe")
        if !mode.eq_ignore_ascii_case("iframe") {
            let target = if !play_url.trim().is_empty() {
                play_url.trim()
            } else {
                raw_url.trim()
            };
            if !target.is_empty() {
                if let Some((real_m3u8, ref_opt)) = unwrap_hls_proxy_url(target) {
                    let eff_ref = if no_ref { None } else { ref_opt };
                    if verify_extracted_stream(&real_m3u8, eff_ref.as_deref(), true).await {
                        return Ok(ResolvedCoflixDownload {
                            stream_url: real_m3u8,
                            referer: eff_ref,
                            is_hls: true,
                            is_direct_http: false,
                            runtime_secs: rt_f64,
                            server_label,
                        });
                    }
                } else {
                    let lower = target.to_ascii_lowercase();
                    let is_hls =
                        stream_type.eq_ignore_ascii_case("hls") || lower.contains(".m3u8");
                    let eff_ref = if no_ref {
                        None
                    } else {
                        Some(format!("{base_url}/"))
                    };
                    if verify_extracted_stream(target, eff_ref.as_deref(), is_hls).await {
                        return Ok(ResolvedCoflixDownload {
                            stream_url: target.to_string(),
                            referer: eff_ref,
                            is_hls,
                            is_direct_http: !is_hls,
                            runtime_secs: rt_f64,
                            server_label,
                        });
                    }
                }
            }
            continue;
        }

        // 2. Iframe embed mode (Voe, Uqload, Lecteurvideo, Filemoon, Lulustream, Wishonly, Vidmoly...)
        let embed_url = raw_url.trim();
        if embed_url.is_empty() {
            continue;
        }

        if let Some(extracted) =
            extract_direct_stream_from_embed(embed_url, Some(&format!("{base_url}/"))).await
        {
            return Ok(ResolvedCoflixDownload {
                stream_url: extracted.stream_url,
                referer: extracted.referer,
                is_hls: extracted.is_hls,
                is_direct_http: !extracted.is_hls,
                runtime_secs: rt_f64.or(extracted.duration_secs),
                server_label,
            });
        }
    }

    Err(format!(
        "Aucun lecteur Coflix disponible n'a renvoyé un flux vidéo valide (dernier lecteur testé : {last_label})."
    ))
}

// ---------------------------------------------------------------------------
// Native Embed Stream Extractors (Voe decoder, Uqload, Lecteurvideo, p,a,c,k,e,d)
// ---------------------------------------------------------------------------

struct ExtractedEmbedStream {
    stream_url: String,
    referer: Option<String>,
    is_hls: bool,
    duration_secs: Option<f64>,
}

fn origin_of_url(raw: &str) -> Option<String> {
    let (scheme, rest) = if let Some(r) = raw.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        ("http", r)
    } else {
        return None;
    };
    let host = rest.split('/').next()?.trim();
    if host.is_empty() {
        None
    } else {
        Some(format!("{scheme}://{host}/"))
    }
}

fn host_of_url(raw: &str) -> String {
    let rest = raw
        .strip_prefix("https://")
        .or_else(|| raw.strip_prefix("http://"))
        .unwrap_or(raw);
    rest.split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

fn is_dead_or_blocked_embed_html(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    lower.contains("file is no longer available")
        || lower.contains("expired or has been deleted")
        || lower.contains("file was deleted")
        || lower.contains("video embed restricted")
        || lower.contains("automated access is blocked")
        || lower.contains("this video doesn't exist")
        || lower.contains("file not found")
}

fn extract_jwplayer_duration(text: &str) -> Option<f64> {
    for needle in ["duration:\"", "duration:'", "\"duration\":\"", "duration:"] {
        if let Some(pos) = text.find(needle) {
            let after = text[pos + needle.len()..].trim_start();
            let digits: String = after
                .chars()
                .take_while(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            if let Ok(sec) = digits.parse::<f64>() {
                if sec >= 5.0 && sec <= 86_400.0 {
                    return Some(sec);
                }
            }
        }
    }
    None
}

async fn verify_extracted_stream(stream_url: &str, referer: Option<&str>, is_hls: bool) -> bool {
    let client = embed_http_client();
    let mut req = client.get(stream_url).timeout(Duration::from_secs(9));
    if let Some(r) = referer.filter(|s| !s.trim().is_empty()) {
        req = req.header(REFERER, r);
        if let Some(orig) = origin_of_url(r) {
            req = req.header(reqwest::header::ORIGIN, orig.trim_end_matches('/'));
        }
    }
    if !is_hls {
        req = req.header(reqwest::header::RANGE, "bytes=0-1023");
    }

    let Ok(resp) = req.send().await else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }

    if is_hls {
        let Ok(body) = resp.text().await else {
            return false;
        };
        body.contains("#EXTM3U")
    } else {
        let ct = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ct_base = ct.split(';').next().unwrap_or("").trim();
        if matches!(
            ct_base,
            "text/html" | "text/plain" | "application/json" | "application/xhtml+xml"
        ) {
            return false;
        }
        let Ok(bytes) = resp.bytes().await else {
            return false;
        };
        bytes.len() >= 256 && !bytes.starts_with(b"<!") && !bytes.starts_with(b"<html")
    }
}

/// Extracts base64-encoded mirror embed URLs from `lecteurvideo.com/embed.php` (`showVideo('<b64>')`).
fn extract_lecteurvideo_mirrors(html: &str) -> Vec<String> {
    let mut mirrors = Vec::new();
    let mut cursor = 0;
    let marker = "showVideo(";

    while let Some(rel) = html[cursor..].find(marker) {
        let pos = cursor + rel + marker.len();
        let tail = &html[pos..html.len().min(pos + 512)];
        let trimmed = tail.trim_start();
        if let Some(quote) = trimmed.chars().next().filter(|&c| c == '\'' || c == '"') {
            let after_q = &trimmed[quote.len_utf8()..];
            if let Some(end_q) = after_q.find(quote) {
                let token = after_q[..end_q].trim();
                let url_cand = if token.starts_with("https://") || token.starts_with("http://") {
                    Some(token.to_string())
                } else {
                    decode_base64(token)
                        .and_then(|b| String::from_utf8(b).ok())
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
                };
                if let Some(u) = url_cand {
                    if !mirrors.contains(&u) {
                        mirrors.push(u);
                    }
                }
            }
        }
        cursor = pos;
    }

    // Prioritize fastest, highest-uptime HLS hosts inside Lecteurvideo
    mirrors.sort_by(|a, b| {
        let rank = |u: &str| -> u8 {
            let h = host_of_url(u);
            if h.contains("vidzy") {
                9
            } else if h.contains("voe") {
                8
            } else if h.contains("uqload") {
                7
            } else if h.contains("filemoon") || h.contains("lulustream") || h.contains("wishonly")
            {
                5
            } else {
                2
            }
        };
        rank(b).cmp(&rank(a))
    });
    mirrors
}

fn extract_direct_stream_from_embed<'a>(
    embed_url: &'a str,
    referer: Option<&'a str>,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<ExtractedEmbedStream>> + Send + 'a>>
{
    Box::pin(extract_direct_stream_from_embed_inner(embed_url, referer, 0))
}

async fn extract_direct_stream_from_embed_inner(
    embed_url: &str,
    referer: Option<&str>,
    depth: u8,
) -> Option<ExtractedEmbedStream> {
    if depth > 2 {
        return None;
    }
    let client = embed_http_client();
    let mut current_url = embed_url.to_string();
    let mut current_ref = referer.map(String::from);

    // Follow up to 3 JS redirects (e.g. voe.sx -> mirror domain)
    for _hop in 0..3 {
        let host = host_of_url(&current_url);
        // Uqload embeds syndicated via Coflix `src=2` require `Referer: https://lecteurvideo.com/`
        // (otherwise Uqload returns the 38-byte "Video embed restricted for this domain" body).
        let effective_ref = if host.contains("uqload.") {
            Some("https://lecteurvideo.com/".to_string())
        } else {
            current_ref.clone()
        };

        let mut req = client
            .get(&current_url)
            .timeout(Duration::from_secs(12));
        if let Some(ref r) = effective_ref {
            req = req.header(REFERER, r);
        }
        let resp = req.send().await.ok()?;
        let final_url = resp.url().to_string();
        if !resp.status().is_success() {
            return None;
        }
        let mut html = resp.text().await.ok()?;
        // `reqwest` strips custom `Referer` across cross-domain HTTP 301/302 redirects
        // (e.g. `uqload.cx` -> `uqload.vc`), causing Uqload to return the 38-byte
        // "Video embed restricted for this domain" body. Re-send directly to `final_url`!
        if html.contains("Video embed restricted") {
            for retry_ref in [
                Some("https://lecteurvideo.com/".to_string()),
                referer.map(String::from),
                origin_of_url(&final_url),
            ]
            .into_iter()
            .flatten()
            {
                if let Ok(r2) = client
                    .get(&final_url)
                    .header(REFERER, &retry_ref)
                    .timeout(Duration::from_secs(10))
                    .send()
                    .await
                {
                    if let Ok(t2) = r2.text().await {
                        if !t2.contains("Video embed restricted") {
                            html = t2;
                            break;
                        }
                    }
                }
            }
        }

        let page_origin = origin_of_url(&final_url);

        // 0. Aggregator iframe (`lecteurvideo.com/embed.php`): decode `showVideo('<base64>')` mirrors
        if host.contains("lecteurvideo.") {
            let mirrors = extract_lecteurvideo_mirrors(&html);
            for mirror_url in mirrors.into_iter().take(4) {
                if let Some(found) = Box::pin(extract_direct_stream_from_embed_inner(
                    &mirror_url,
                    Some("https://lecteurvideo.com/"),
                    depth + 1,
                ))
                .await
                {
                    return Some(found);
                }
            }
        }

        // 1. Follow JS window.location / meta-refresh redirect BEFORE checking dead text if page is tiny
        //    (e.g. `voe.sx/e/...` 755-byte two-step `window.location.href` redirect stub)
        if html.len() < 4096 {
            if let Some(next_url) = extract_js_redirect(&html) {
                if next_url != current_url && next_url != final_url {
                    current_ref = page_origin;
                    current_url = next_url;
                    continue;
                }
            }
        }

        if is_dead_or_blocked_embed_html(&html) {
            return None;
        }

        // 2. Voe <script type="application/json">["..."]</script> 6-step decoder
        if let Some(voe_url) = extract_voe_stream_from_html(&html) {
            let is_hls = voe_url.to_ascii_lowercase().contains(".m3u8");
            if verify_extracted_stream(&voe_url, page_origin.as_deref(), is_hls).await {
                return Some(ExtractedEmbedStream {
                    stream_url: voe_url,
                    referer: page_origin,
                    is_hls,
                    duration_secs: extract_jwplayer_duration(&html),
                });
            }
        }

        // 3. Unpack Dean Edwards eval(function(p,a,c,k,e,d)...) blocks (Uqload, Filemoon, Lulustream, Wishonly, Vidmoly...)
        for unpacked in unpack_all_packed_js(&html) {
            if let Some((u, is_hls)) = find_media_stream_in_text(&unpacked) {
                if verify_extracted_stream(&u, page_origin.as_deref(), is_hls).await {
                    return Some(ExtractedEmbedStream {
                        stream_url: u,
                        referer: page_origin,
                        is_hls,
                        duration_secs: extract_jwplayer_duration(&unpacked)
                            .or_else(|| extract_jwplayer_duration(&html)),
                    });
                }
            }
        }

        // 4. Direct .m3u8 or playable .mp4 inside HTML / JS
        if let Some((u, is_hls)) = find_media_stream_in_text(&html) {
            if verify_extracted_stream(&u, page_origin.as_deref(), is_hls).await {
                return Some(ExtractedEmbedStream {
                    stream_url: u,
                    referer: page_origin,
                    is_hls,
                    duration_secs: extract_jwplayer_duration(&html),
                });
            }
        }

        // 5. Follow JS redirect on larger pages if no media stream was present yet
        if let Some(next_url) = extract_js_redirect(&html) {
            if next_url != current_url && next_url != final_url {
                current_ref = page_origin;
                current_url = next_url;
                continue;
            }
        }

        break;
    }

    None
}

fn extract_js_redirect(html: &str) -> Option<String> {
    for needle in [
        "window.location.href",
        "window.location.replace(",
        "window.location.assign(",
        "location.href",
        "location.replace(",
    ] {
        let mut cursor = 0;
        while let Some(rel) = html[cursor..].find(needle) {
            let after_needle = cursor + rel + needle.len();
            let rest = &html[after_needle..html.len().min(after_needle + 260)];
            // Bound search to the current JS statement (`;` or newline) so earlier
            // `new URL(window.location.href);` calls never swallow later literal assignments.
            let stmt_end = rest
                .find(|c: char| c == ';' || c == '\n' || c == '\r')
                .unwrap_or(rest.len());
            let stmt = &rest[..stmt_end];

            for quote in ['\'', '"'] {
                if let Some(q1) = stmt.find(quote) {
                    let after_q = &stmt[q1 + 1..];
                    if let Some(q2) = after_q.find(quote) {
                        let candidate = after_q[..q2].trim();
                        if (candidate.starts_with("https://") || candidate.starts_with("http://"))
                            && !candidate.contains(' ')
                        {
                            return Some(candidate.to_string());
                        }
                    }
                }
            }
            cursor = after_needle;
        }
    }

    // Fallback: `<meta http-equiv="refresh" content="0;url=https://...">`
    let lower = html.to_ascii_lowercase();
    if let Some(m_pos) = lower.find("http-equiv=\"refresh\"").or_else(|| lower.find("http-equiv='refresh'")) {
        let window = &html[m_pos..html.len().min(m_pos + 260)];
        let w_lower = window.to_ascii_lowercase();
        if let Some(u_pos) = w_lower.find("url=") {
            let after = window[u_pos + 4..].trim_start_matches(['\'', '"', ' ']);
            let end = after
                .find(|c: char| matches!(c, '"' | '\'' | '>' | ' ' | ';'))
                .unwrap_or(after.len());
            let cand = after[..end].trim();
            if cand.starts_with("https://") || cand.starts_with("http://") {
                return Some(cand.to_string());
            }
        }
    }

    None
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut vals: Vec<u8> = Vec::with_capacity(input.len());
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return None,
        };
        vals.push(v);
    }
    let mut out = Vec::with_capacity((vals.len() * 3) / 4);
    let mut i = 0;
    while i + 1 < vals.len() {
        let b0 = vals[i];
        let b1 = vals[i + 1];
        out.push((b0 << 2) | (b1 >> 4));
        if i + 2 < vals.len() {
            let b2 = vals[i + 2];
            out.push((b1 << 4) | (b2 >> 2));
            if i + 3 < vals.len() {
                let b3 = vals[i + 3];
                out.push((b2 << 6) | b3);
            }
        }
        i += 4;
    }
    Some(out)
}

/// Decodes Voe's obfuscated `<script type="application/json">["..."]</script>` block
/// (ROT13 -> strip junk tokens -> base64 -> ASCII -3 -> reverse -> base64 -> JSON `.source`).
pub fn decode_voe_obfuscated_payload(raw: &str) -> Option<String> {
    // Step 1: ROT13
    let rot13: String = raw
        .chars()
        .map(|c| match c {
            'A'..='Z' => ((((c as u8 - b'A') + 13) % 26) + b'A') as char,
            'a'..='z' => ((((c as u8 - b'a') + 13) % 26) + b'a') as char,
            other => other,
        })
        .collect();

    // Step 2: Strip obfuscation delimiter tokens
    let mut cleaned = rot13;
    for tok in ["@$", "^^", "~@", "#%", "*~", "!!", "#&", "%?"] {
        cleaned = cleaned.replace(tok, "");
    }

    // Step 3: Base64 decode
    let b1 = decode_base64(&cleaned)?;
    let s1 = String::from_utf8(b1).ok()?;

    // Step 4: Shift ASCII code points by -3
    let shifted: String = s1
        .chars()
        .map(|c| {
            let code = (c as u32).saturating_sub(3);
            char::from_u32(code).unwrap_or(c)
        })
        .collect();

    // Step 5: Reverse string
    let reversed: String = shifted.chars().rev().collect();

    // Step 6: Base64 decode -> JSON
    let b2 = decode_base64(&reversed)?;
    let json: Value = serde_json::from_slice(&b2).ok()?;
    let src = json
        .get("source")
        .or_else(|| json.get("direct_access_url"))
        .or_else(|| json.get("hls"))
        .and_then(|v| v.as_str())?
        .trim()
        .to_string();
    if src.starts_with("http://") || src.starts_with("https://") {
        Some(src)
    } else {
        None
    }
}

fn extract_voe_stream_from_html(html: &str) -> Option<String> {
    let mut cursor = 0;
    let marker = r#"type="application/json""#;
    while let Some(rel) = html[cursor..].find(marker) {
        let pos = cursor + rel + marker.len();
        let rest = &html[pos..];
        let Some(gt) = rest.find('>') else { break };
        let inner_start = pos + gt + 1;
        let Some(end_rel) = html[inner_start..].find("</script>") else {
            break;
        };
        let inner = html[inner_start..inner_start + end_rel].trim();
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(inner) {
            if let Some(encoded) = arr.first().and_then(|v| v.as_str()) {
                if let Some(url) = decode_voe_obfuscated_payload(encoded) {
                    return Some(url);
                }
            }
        }
        cursor = inner_start + end_rel;
    }

    // Legacy Voe `'hls': '<base64>'` pattern
    for key in ["'hls':", "\"hls\":"] {
        if let Some(pos) = html.find(key) {
            let tail = &html[pos + key.len()..html.len().min(pos + key.len() + 600)];
            for q in ['\'', '"'] {
                if let Some(s) = tail.find(q) {
                    let after = &tail[s + 1..];
                    if let Some(e) = after.find(q) {
                        let cand = after[..e].trim();
                        if cand.starts_with("http://") || cand.starts_with("https://") {
                            return Some(cand.to_string());
                        }
                        if let Some(bytes) = decode_base64(cand) {
                            if let Ok(decoded) = String::from_utf8(bytes) {
                                let d = decoded.trim();
                                if d.starts_with("http://") || d.starts_with("https://") {
                                    return Some(d.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    None
}

fn to_base_radix(mut n: usize, radix: usize) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
    if radix < 2 || radix > DIGITS.len() {
        return n.to_string();
    }
    if n == 0 {
        return "0".to_string();
    }
    let mut buf = Vec::new();
    while n > 0 {
        buf.push(DIGITS[n % radix] as char);
        n /= radix;
    }
    buf.into_iter().rev().collect()
}

/// Unpacks Dean Edwards `eval(function(p,a,c,k,e,d)...('payload',radix,count,'dict'.split('|')))`
/// blocks commonly used by Filemoon, Lulustream, Wishonly, Darkibox, Vidmoly, and Streamwish.
pub fn unpack_all_packed_js(html: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut cursor = 0;
    let sig = "eval(function(p,a,c,k,e,";

    while let Some(rel) = html[cursor..].find(sig) {
        let start = cursor + rel;
        let window = &html[start..html.len().min(start + 120_000)];
        if let Some(split_pos) = window.find(".split('|')") {
            if let Some(unpacked) = try_unpack_single(&window[..split_pos]) {
                results.push(unpacked);
            }
            cursor = start + split_pos + 10;
        } else {
            break;
        }
    }
    results
}

fn try_unpack_single(prefix: &str) -> Option<String> {
    // Locate the dictionary string `'a|b|c...'` right before `.split('|')`
    let dict_quote = prefix.as_bytes().last().copied()?;
    if dict_quote != b'\'' && dict_quote != b'"' {
        return None;
    }
    let before_end = &prefix[..prefix.len() - 1];
    let dict_start = find_unescaped_quote_rev(before_end, dict_quote)?;
    let dict_raw = &before_end[dict_start + 1..];
    let symtab: Vec<&str> = dict_raw.split('|').collect();

    // Parse `,radix,count,` right before dict_start
    let meta_part = before_end[..dict_start].trim_end();
    let meta_no_comma = meta_part.strip_suffix(',')?.trim_end();
    let count_comma = meta_no_comma.rfind(',')?;
    let count: usize = meta_no_comma[count_comma + 1..].trim().parse().ok()?;
    let radix_part = meta_no_comma[..count_comma].trim_end();
    let radix_comma = radix_part.rfind(',')?;
    let radix: usize = radix_part[radix_comma + 1..].trim().parse().ok()?;

    // Extract the payload string right before `,radix,count,`
    let payload_part = radix_part[..radix_comma].trim_end();
    let payload_quote = payload_part.as_bytes().last().copied()?;
    if payload_quote != b'\'' && payload_quote != b'"' {
        return None;
    }
    let payload_inner = &payload_part[..payload_part.len() - 1];
    let payload_start = find_unescaped_quote_rev(payload_inner, payload_quote)?;
    let payload_raw = &payload_inner[payload_start + 1..];
    let payload = payload_raw
        .replace(r"\'", "'")
        .replace(r#"\""#, "\"")
        .replace(r"\\", "\\");

    // Build replacement map for identifiers in [0..count)
    let mut dict: HashMap<String, &str> = HashMap::with_capacity(count);
    for idx in 0..count {
        if let Some(&word) = symtab.get(idx) {
            if !word.is_empty() {
                dict.insert(to_base_radix(idx, radix), word);
            }
        }
    }

    // Substitute whole word tokens (`[0-9a-zA-Z]+`)
    let mut out = String::with_capacity(payload.len() * 2);
    let bytes = payload.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphanumeric() {
            let start = i;
            while i < bytes.len() && bytes[i].is_ascii_alphanumeric() {
                i += 1;
            }
            let token = &payload[start..i];
            if let Some(&rep) = dict.get(token) {
                out.push_str(rep);
            } else {
                out.push_str(token);
            }
        } else {
            // Copy UTF-8 character safely
            let ch = payload[i..].chars().next()?;
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    Some(out)
}

fn find_unescaped_quote_rev(s: &str, quote: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    while i > 0 {
        i -= 1;
        if bytes[i] == quote {
            // Count preceding backslashes
            let mut bs = 0usize;
            let mut j = i;
            while j > 0 && bytes[j - 1] == b'\\' {
                bs += 1;
                j -= 1;
            }
            if bs % 2 == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn is_download_landing_page(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let path_only = lower.split('?').next().unwrap_or(&lower);
    lower.contains("megaup.net/")
        || lower.contains("1fichier.com/")
        || lower.contains("/download/")
        || lower.contains("storyboard")
        || lower.contains("preview")
        || path_only.ends_with(".html")
        || path_only.ends_with(".htm")
        || path_only.ends_with(".php")
}

fn find_media_stream_in_text(text: &str) -> Option<(String, bool)> {
    let normalized = text.replace(r"\/", "/");
    // Prefer HLS (.m3u8) over direct .mp4
    for (ext, is_hls) in [(".m3u8", true), (".mp4", false)] {
        let mut cursor = 0;
        while let Some(rel) = normalized[cursor..].find(ext) {
            let ext_pos = cursor + rel;
            let after_ext = ext_pos + ext.len();
            // Ensure `.m3u8` / `.mp4` is at the end of the URL path (followed by `?`, `#`, or delimiter)
            if let Some(next_ch) = normalized[after_ext..].chars().next() {
                if !next_ch.is_whitespace()
                    && !matches!(
                        next_ch,
                        '?' | '#' | '"' | '\'' | '<' | '>' | '\\' | ')' | '}' | ']' | ','
                    )
                {
                    cursor = after_ext;
                    continue;
                }
            }
            let prefix = &normalized[..ext_pos];
            if let Some(start) = prefix
                .rfind("https://")
                .or_else(|| prefix.rfind("http://"))
            {
                let between = &normalized[start..ext_pos];
                if !between.chars().any(|c| {
                    c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '{' | '}')
                }) {
                    let bytes = normalized.as_bytes();
                    let mut end = after_ext;
                    while end < bytes.len() {
                        let ch = bytes[end] as char;
                        if ch.is_whitespace()
                            || matches!(ch, '"' | '\'' | '<' | '>' | '\\' | ')' | '}' | ']' | ',')
                        {
                            break;
                        }
                        end += 1;
                    }
                    let candidate = normalized[start..end].trim().to_string();
                    if (candidate.starts_with("https://") || candidate.starts_with("http://"))
                        && !is_download_landing_page(&candidate)
                    {
                        return Some((candidate, is_hls));
                    }
                }
            }
            cursor = after_ext;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_coflix_urls_across_mirrors_and_sections() {
        let s = parse_coflix_url("https://coflix.red/serie/bates-motel/").unwrap();
        assert_eq!(s.base_url, "https://coflix.red");
        assert_eq!(s.kind, "series");
        assert_eq!(s.slug, "bates-motel");

        let m = parse_coflix_url("https://www.coflix.plus/film/dune-troisieme-partie").unwrap();
        assert_eq!(m.base_url, "https://www.coflix.plus");
        assert_eq!(m.kind, "movies");
        assert_eq!(m.slug, "dune-troisieme-partie");

        let a = parse_coflix_url("https://coflix.si/anime/a-will-eternal/").unwrap();
        assert_eq!(a.kind, "animes");
        assert_eq!(a.slug, "a-will-eternal");

        let d = parse_coflix_url("https://coflix.bet/drames/gate24-the-border/").unwrap();
        assert_eq!(d.kind, "doramas");

        let e = parse_coflix_url("https://coflix.red/episode/lupin-1x1/").unwrap();
        assert_eq!(e.kind, "episode");
        assert_eq!(e.slug, "lupin-1x1");

        // Must NOT match HLS proxy API endpoint or unrelated hosts
        assert!(!is_coflix_url(
            "https://coflix.red/wp-json/coflix/v1/hls?u=https%3A%2F%2Fcdn.example%2Fmaster.m3u8"
        ));
        assert!(!is_coflix_url("https://coflix.upn.one/e/abc123"));
        assert!(!is_coflix_url("https://www.youtube.com/watch?v=dQw4w9WgXcQ"));
    }

    #[test]
    fn cleans_duplicated_tmdb_image_urls() {
        assert_eq!(
            clean_image_url(
                "https://image.tmdb.org/t/p/w342https://image.tmdb.org/t/p/w500/abc.jpg"
            )
            .as_deref(),
            Some("https://image.tmdb.org/t/p/w500/abc.jpg")
        );
        assert_eq!(
            clean_image_url("https://image.tmdb.org/t/p/w500/abc.jpg").as_deref(),
            Some("https://image.tmdb.org/t/p/w500/abc.jpg")
        );
    }

    #[test]
    fn unpacks_dean_edwards_packed_js_for_hls_streams() {
        let sample = r#"<script>eval(function(p,a,c,k,e,d){while(c--)if(k[c])p=p.replace(new RegExp('\\b'+c.toString(a)+'\\b','g'),k[c]);return p}('0={1:"2://3.4/5/6.7?8=9"};',10,10,'jw|file|https|cdn|vidmoly|hls|master|m3u8|tok|xyz'.split('|')))</script>"#;
        let unpacked = unpack_all_packed_js(sample);
        assert_eq!(unpacked.len(), 1);
        let found = find_media_stream_in_text(&unpacked[0]).unwrap();
        assert_eq!(found.0, "https://cdn.vidmoly/hls/master.m3u8?tok=xyz");
        assert!(found.1);
    }

    #[test]
    fn decodes_voe_obfuscated_json_payload() {
        // Construct a valid 6-step Voe payload for {"source":"https://cdn.voe.test/master.m3u8"}
        let plain = r#"{"source":"https://cdn.voe.test/master.m3u8"}"#;
        fn b64_enc(data: &[u8]) -> String {
            const TBL: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut out = String::new();
            for chunk in data.chunks(3) {
                let b0 = chunk[0] as u32;
                let b1 = *chunk.get(1).unwrap_or(&0) as u32;
                let b2 = *chunk.get(2).unwrap_or(&0) as u32;
                let n = (b0 << 16) | (b1 << 8) | b2;
                out.push(TBL[((n >> 18) & 63) as usize] as char);
                out.push(TBL[((n >> 12) & 63) as usize] as char);
                out.push(if chunk.len() > 1 {
                    TBL[((n >> 6) & 63) as usize] as char
                } else {
                    '='
                });
                out.push(if chunk.len() > 2 {
                    TBL[(n & 63) as usize] as char
                } else {
                    '='
                });
            }
            out
        }
        let s1 = b64_enc(plain.as_bytes());
        let rev: String = s1.chars().rev().collect();
        let plus3: String = rev
            .chars()
            .map(|c| char::from_u32(c as u32 + 3).unwrap())
            .collect();
        let s2 = b64_enc(plus3.as_bytes());
        let with_junk = format!("{}@$^^~@{}", &s2[..4], &s2[4..]);
        let rot13: String = with_junk
            .chars()
            .map(|c| match c {
                'A'..='Z' => ((((c as u8 - b'A') + 13) % 26) + b'A') as char,
                'a'..='z' => ((((c as u8 - b'a') + 13) % 26) + b'a') as char,
                o => o,
            })
            .collect();
        assert_eq!(
            decode_voe_obfuscated_payload(&rot13).as_deref(),
            Some("https://cdn.voe.test/master.m3u8")
        );
    }

    #[test]
    fn extracts_js_redirect_past_earlier_location_href_reads() {
        let voe_stub = r#"<script>
            const currentUrl = new URL(window.location.href);
            if (false) { window.location.href = currentUrl.toString(); }
            window.location.href = 'https://brittanytotalunder.com/e/kg9liyihncsr';
        </script>"#;
        assert_eq!(
            extract_js_redirect(voe_stub).as_deref(),
            Some("https://brittanytotalunder.com/e/kg9liyihncsr")
        );

        let lecteur_html = r#"<ul>
            <li onclick="showVideo('aHR0cHM6Ly91cWxvYWQudmMvZW1iZWQteXNrZ3Z5YWQ4a3gwLmh0bWw=', '2')">Uqload</li>
            <li onclick="showVideo('aHR0cHM6Ly92b2Uuc3gvZS9rZzlsaXlpaG5jc3I=', '1')">Voe</li>
        </ul>"#;
        let mirrors = extract_lecteurvideo_mirrors(lecteur_html);
        assert_eq!(
            mirrors,
            vec![
                "https://voe.sx/e/kg9liyihncsr".to_string(),
                "https://uqload.vc/embed-yskgvyad8kx0.html".to_string()
            ]
        );
    }

    #[test]
    #[ignore]
    fn live_verify_bates_motel_and_voe_resolution() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();

        rt.block_on(async {
            let parsed = parse_coflix_url("https://coflix.red/serie/bates-motel/").unwrap();
            let work = get_content_by_slug(&parsed.base_url, &parsed.kind, &parsed.slug)
                .await
                .expect("get_content_by_slug should succeed via DoH fallback");

            assert_eq!(work.seasons.len(), 5);
            assert!(work.post_id > 0);

            let id_map = get_season_episode_ids(&parsed.base_url, work.post_id, 1).await;
            let ep1_tid = id_map.get(&1).map(|(id, _)| *id).unwrap_or(0);
            let ep2_tid = id_map.get(&2).map(|(id, _)| *id).unwrap_or(0);
            assert!(ep1_tid > 0 && ep2_tid > 0);

            // 1. Default auto-selection on S01E01 should pick Voe • VF and resolve to a verified HLS .m3u8
            let auto_ep1 = resolve_coflix_download_stream(&CoflixResolveSpec {
                base_url: parsed.base_url.clone(),
                tmdb_id: work.tmdb_id.clone(),
                media_type: "tv".to_string(),
                year: work.year.clone(),
                post_id: work.post_id,
                season: 1,
                episode: 1,
                tid: ep1_tid,
                server_index: None,
                server_host: None,
                server_lang: None,
                server_src: None,
            })
            .await
            .expect("Auto server selection on S01E01 should resolve to verified HLS");
            println!(
                "[LIVE S01E01 AUTO] is_hls={} | label={} | referer={:?} | url={}...",
                auto_ep1.is_hls,
                auto_ep1.server_label,
                auto_ep1.referer,
                &auto_ep1.stream_url[..auto_ep1.stream_url.len().min(85)]
            );
            assert!(auto_ep1.is_hls);
            assert!(auto_ep1.server_label.contains("Voe"));

            // 2. Requesting deleted Uqload on S01E01 must automatically fail over to a live VF mirror!
            let failover_ep1 = resolve_coflix_download_stream(&CoflixResolveSpec {
                base_url: parsed.base_url.clone(),
                tmdb_id: work.tmdb_id.clone(),
                media_type: "tv".to_string(),
                year: work.year.clone(),
                post_id: work.post_id,
                season: 1,
                episode: 1,
                tid: ep1_tid,
                server_index: None,
                server_host: Some("Uqload".to_string()),
                server_lang: Some("VF".to_string()),
                server_src: Some(2),
            })
            .await
            .expect("Dead Uqload on S01E01 must fail over automatically to Voe • VF");
            println!(
                "[LIVE S01E01 FAILOVER] requested=Uqload -> actual={} | is_hls={}",
                failover_ep1.server_label, failover_ep1.is_hls
            );
            assert!(failover_ep1.is_hls);

            // 3. Requesting live Uqload on S01E02 must extract Uqload's own HLS stream + runtime!
            let uqload_ep2 = resolve_coflix_download_stream(&CoflixResolveSpec {
                base_url: parsed.base_url.clone(),
                tmdb_id: work.tmdb_id.clone(),
                media_type: "tv".to_string(),
                year: work.year.clone(),
                post_id: work.post_id,
                season: 1,
                episode: 2,
                tid: ep2_tid,
                server_index: None,
                server_host: Some("Uqload".to_string()),
                server_lang: Some("VF".to_string()),
                server_src: Some(2),
            })
            .await
            .expect("Live Uqload on S01E02 should extract native HLS stream");
            println!(
                "[LIVE S01E02 UQLOAD] label={} | is_hls={} | runtime={:?} | url={}...",
                uqload_ep2.server_label,
                uqload_ep2.is_hls,
                uqload_ep2.runtime_secs,
                &uqload_ep2.stream_url[..uqload_ep2.stream_url.len().min(85)]
            );
            assert!(uqload_ep2.server_label.contains("Uqload"));
            assert!(uqload_ep2.is_hls);

            // 4. Requesting Lecteurvideo aggregator on S01E01 must decode showVideo() mirrors natively!
            let lecteur_ep1 = resolve_coflix_download_stream(&CoflixResolveSpec {
                base_url: parsed.base_url.clone(),
                tmdb_id: work.tmdb_id.clone(),
                media_type: "tv".to_string(),
                year: work.year.clone(),
                post_id: work.post_id,
                season: 1,
                episode: 1,
                tid: ep1_tid,
                server_index: Some(0),
                server_host: Some("Lecteurvideo".to_string()),
                server_lang: None,
                server_src: Some(2),
            })
            .await
            .expect("Lecteurvideo should resolve via showVideo() mirror extraction");
            println!(
                "[LIVE S01E01 LECTEURVIDEO] label={} | is_hls={} | url={}...",
                lecteur_ep1.server_label,
                lecteur_ep1.is_hls,
                &lecteur_ep1.stream_url[..lecteur_ep1.stream_url.len().min(85)]
            );
            assert!(lecteur_ep1.is_hls);

            // 5. Verify a `src=1` direct HLS movie (Vidzy) resolves cleanly
            let mw = get_content_by_slug("https://coflix.red", "movies", "dune-troisieme-partie")
                .await
                .expect("Movie metadata should load");
            let movie_stream = resolve_coflix_download_stream(&CoflixResolveSpec {
                base_url: "https://coflix.red".to_string(),
                tmdb_id: mw.tmdb_id,
                media_type: "movie".to_string(),
                year: mw.year,
                post_id: mw.post_id,
                season: 0,
                episode: 0,
                tid: 0,
                server_index: None,
                server_host: None,
                server_lang: None,
                server_src: None,
            })
            .await
            .expect("Movie src=1 Vidzy stream should resolve to verified HLS");
            println!(
                "[LIVE MOVIE] title={} | label={} | is_hls={} | runtime={:?} | referer={:?}",
                mw.title,
                movie_stream.server_label,
                movie_stream.is_hls,
                movie_stream.runtime_secs,
                movie_stream.referer
            );
            assert!(movie_stream.is_hls);
            assert!(movie_stream.server_label.contains("Vidzy"));
        });
    }
}
