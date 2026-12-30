import { useEffect, useState } from "react";
import { useI18n } from "../i18n";
import { UiIcon } from "./UiIcon";

interface SourceBadgeProps {
  url: string;
  extractor?: string | null;
  referer?: string | null;
  showLabel?: boolean;
}

const DOMAIN_ALIASES: Record<string, string> = {
  "youtu.be": "youtube.com",
  "instagr.am": "instagram.com",
  "dai.ly": "dailymotion.com",
  "twitter.com": "x.com",
  "mobile.twitter.com": "x.com",
  "vm.tiktok.com": "tiktok.com",
  "vt.tiktok.com": "tiktok.com",
  "on.soundcloud.com": "soundcloud.com",
  "clips.twitch.tv": "twitch.tv",
  "redd.it": "reddit.com",
  "fb.watch": "facebook.com",
};

const BRAND_CASING: Record<string, string> = {
  "youtube.com": "YouTube",
  "music.youtube.com": "YouTube Music",
  "instagram.com": "Instagram",
  "tiktok.com": "TikTok",
  "dailymotion.com": "Dailymotion",
  "soundcloud.com": "SoundCloud",
  "sharecloudy.com": "Sharecloudy",
  "coflix.red": "Coflix",
  "twitch.tv": "Twitch",
  "vimeo.com": "Vimeo",
  "x.com": "X",
  "facebook.com": "Facebook",
  "reddit.com": "Reddit",
  "kick.com": "Kick",
  "rumble.com": "Rumble",
  "bilibili.com": "Bilibili",
};

function parseHostname(rawUrl?: string | null): string | null {
  if (!rawUrl) return null;
  try {
    const host = new URL(rawUrl).hostname.toLowerCase().replace(/^(www|m|mobile)\./, "");
    return host || null;
  } catch {
    return null;
  }
}

function canonicalizeDomain(host: string): string {
  if (DOMAIN_ALIASES[host]) return DOMAIN_ALIASES[host];
  if (host.endsWith(".cdninstagram.com") || host.endsWith(".instagram.com")) return "instagram.com";
  if (host.endsWith(".youtube.com") && host !== "music.youtube.com") return "youtube.com";
  if (host.endsWith(".tiktok.com")) return "tiktok.com";
  if (host.endsWith(".dailymotion.com")) return "dailymotion.com";
  if (host.endsWith(".sharecloudy.com")) return "sharecloudy.com";
  if (/^(?:[a-z0-9-]+\.)?coflix\.[a-z]{2,10}$/i.test(host)) return "coflix.red";
  return host;
}

function formatDomainLabel(domain: string): string {
  if (BRAND_CASING[domain]) return BRAND_CASING[domain];
  const parts = domain.split(".");
  if (parts.length >= 2) {
    const core = parts[parts.length - 2];
    if (core && core.length > 0) {
      return core.charAt(0).toUpperCase() + core.slice(1);
    }
  }
  return domain;
}

function resolveSourceInfo(
  url: string,
  extractor: string | null | undefined,
  referer: string | null | undefined,
  converterLabel: string
): { isLocal: boolean; domain: string | null; label: string } {
  const ext = (extractor ?? "").trim();
  const extLower = ext.toLowerCase();

  if (
    extLower.includes("convertisseur") ||
    extLower.includes("converter") ||
    extLower.startsWith("local") ||
    /^[a-z]:[\\/]/i.test(url)
  ) {
    return { isLocal: true, domain: null, label: converterLabel };
  }

  const lowerUrl = url.toLowerCase();
  const isStreamUrl = lowerUrl.includes(".m3u8") || lowerUrl.includes("/hls/");
  const refHost = parseHostname(referer);
  const urlHost = parseHostname(url);

  // For extracted HLS streams (e.g. Sharecloudy), prefer the originating site's domain when known
  let rawHost = isStreamUrl && refHost ? refHost : urlHost ?? refHost;
  if (!rawHost && extLower.includes("sharecloudy")) {
    rawHost = "sharecloudy.com";
  } else if (!rawHost && extLower.includes("coflix")) {
    rawHost = "coflix.red";
  }

  if (!rawHost) {
    return {
      isLocal: false,
      domain: null,
      label: isStreamUrl ? "HLS / M3U8" : ext || "Source média",
    };
  }

  const domain = canonicalizeDomain(rawHost);
  const isIpAddress = /^\d{1,3}(\.\d{1,3}){3}$/.test(domain) || domain === "localhost";
  if (isIpAddress) {
    return {
      isLocal: false,
      domain: null,
      label: isStreamUrl ? "HLS / M3U8" : domain,
    };
  }

  return {
    isLocal: false,
    domain,
    label: formatDomainLabel(domain),
  };
}

export function SourceBadge({
  url,
  extractor,
  referer,
  showLabel = true,
}: SourceBadgeProps) {
  const { t } = useI18n();
  const { isLocal, domain, label } = resolveSourceInfo(
    url,
    extractor,
    referer,
    t.card.converterSource
  );
  // 0 = Google live favicon CDN (64px PNG), 1 = direct origin /favicon.ico, 2 = globe fallback
  const [fallbackTier, setFallbackTier] = useState<0 | 1 | 2>(0);

  useEffect(() => {
    setFallbackTier(0);
  }, [domain]);

  const faviconSrc =
    !isLocal && domain
      ? fallbackTier === 0
        ? `https://www.google.com/s2/favicons?domain=${encodeURIComponent(domain)}&sz=64`
        : fallbackTier === 1
          ? `https://${domain}/favicon.ico`
          : null
      : null;

  const titleLabel = t.card.sourcePrefix(label);

  return (
    <span
      className={`download-source-badge ${isLocal ? "is-local" : "is-web"} ${showLabel ? "has-label" : ""}`}
      title={titleLabel}
      aria-label={titleLabel}
    >
      {isLocal ? (
        <UiIcon name="exchange" size={13} className="kino-source-local-icon" />
      ) : faviconSrc ? (
        <img
          src={faviconSrc}
          alt=""
          width={14}
          height={14}
          className="download-source-favicon"
          loading="lazy"
          decoding="async"
          referrerPolicy="no-referrer"
          onLoad={(e) => {
            const img = e.currentTarget;
            // Google's favicon CDN returns HTTP 200 with a generic 16×16 grey globe when a
            // domain has no icon; step down to origin /favicon.ico (then our blue Flaticon globe).
            if (fallbackTier === 0 && img.naturalWidth <= 16 && img.naturalHeight <= 16) {
              setFallbackTier(1);
            } else if (img.naturalWidth === 0 || img.naturalHeight === 0) {
              setFallbackTier((prev) => (prev < 2 ? ((prev + 1) as 1 | 2) : 2));
            }
          }}
          onError={() => setFallbackTier((prev) => (prev < 2 ? ((prev + 1) as 1 | 2) : 2))}
        />
      ) : (
        <UiIcon name="globe" size={13} className="kino-source-globe-icon" />
      )}

      {showLabel && <span className="download-source-label">{label}</span>}
    </span>
  );
}
