package main

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"html"
	"io"
	"net"
	"net/http"
	"net/http/cookiejar"
	"net/url"
	"os"
	"path/filepath"
	"regexp"
	"runtime"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
)

// Config holds client configuration loaded from .env (with environment fallback).
type Config struct {
	BaseURL     string
	DNSServer   string
	UserAgent   string
	Delay       time.Duration
	MaxRequests int
	Timeout     time.Duration
}

// Client is a reusable HTTP client for the Coflix REST API.
type Client struct {
	cfg        Config
	httpClient *http.Client

	mu           sync.Mutex
	lastRequest  time.Time
	requestCount int
	dnsCache     map[string][]string
}

// FlexString unmarshals JSON strings, numbers, or nulls into a string.
type FlexString string

func (f *FlexString) UnmarshalJSON(b []byte) error {
	s := strings.TrimSpace(string(b))
	if s == "" || s == "null" {
		*f = ""
		return nil
	}
	if strings.HasPrefix(s, `"`) {
		var str string
		if err := json.Unmarshal(b, &str); err != nil {
			return err
		}
		*f = FlexString(str)
		return nil
	}
	var num json.Number
	if err := json.Unmarshal(b, &num); err == nil {
		*f = FlexString(num.String())
		return nil
	}
	*f = FlexString(s)
	return nil
}

// OriginalTitle handles Coflix's inconsistent schema:
// movies return a plain string, whereas series/animes/doramas return {"name": "..."}.
type OriginalTitle string

func (o *OriginalTitle) UnmarshalJSON(b []byte) error {
	s := strings.TrimSpace(string(b))
	if s == "" || s == "null" {
		*o = ""
		return nil
	}
	if strings.HasPrefix(s, `"`) {
		var str string
		if err := json.Unmarshal(b, &str); err != nil {
			return err
		}
		*o = OriginalTitle(str)
		return nil
	}
	var obj struct {
		Name string `json:"name"`
	}
	if err := json.Unmarshal(b, &obj); err == nil {
		*o = OriginalTitle(obj.Name)
		return nil
	}
	*o = ""
	return nil
}

// FlexFloat unmarshals JSON numbers, numeric strings, or nulls into float64.
type FlexFloat float64

func (f *FlexFloat) UnmarshalJSON(b []byte) error {
	s := strings.TrimSpace(string(b))
	if s == "" || s == "null" || s == `""` {
		*f = 0
		return nil
	}
	var num float64
	if err := json.Unmarshal(b, &num); err == nil {
		*f = FlexFloat(num)
		return nil
	}
	var str string
	if err := json.Unmarshal(b, &str); err == nil {
		if str == "" {
			*f = 0
			return nil
		}
		parsed, err := strconv.ParseFloat(strings.TrimSpace(str), 64)
		if err == nil {
			*f = FlexFloat(parsed)
			return nil
		}
	}
	return nil
}

// --- Raw API response structs ---

type rawTitles struct {
	Name     string        `json:"name"`
	Original OriginalTitle `json:"original"`
}

type rawImages struct {
	Poster   string `json:"poster"`
	Backdrop string `json:"backdrop"`
}

type rawRate struct {
	Average FlexFloat `json:"average"`
	Votes   int       `json:"votes"`
}

type rawGenre struct {
	ID   int    `json:"id"`
	Name string `json:"name"`
	Slug string `json:"slug"`
}

type rawPerson struct {
	ID   int    `json:"id"`
	Name string `json:"name"`
}

type rawCast struct {
	Acting []rawPerson `json:"acting"`
}

type rawMeta struct {
	ID     int    `json:"id"`
	Slug   string `json:"slug"`
	Type   string `json:"type"`
	Status string `json:"status"`
}

type rawURL struct {
	Slug string `json:"slug"`
}

type rawContentItem struct {
	ID          int         `json:"id"`
	Titles      rawTitles   `json:"titles"`
	Images      rawImages   `json:"images"`
	Overview    string      `json:"overview"`
	TMDbID      FlexString  `json:"TMDbId"`
	ReleaseDate string      `json:"releaseDate"`
	Type        string      `json:"type"`
	URL         rawURL      `json:"url"`
	Rate        rawRate     `json:"rate"`
	Genres      []rawGenre  `json:"genres"`
	Cast        rawCast     `json:"cast"`
	Meta        rawMeta     `json:"_meta"`
	Seasons     []rawSeason `json:"seasons"`
}

type rawSeason struct {
	Number   int          `json:"number"`
	Episodes []rawEpisode `json:"episodes"`
}

type rawEpisode struct {
	Title       string     `json:"title"`
	TMDbID      FlexString `json:"TMDbId"`
	Number      int        `json:"number"`
	ReleaseDate string     `json:"releaseDate"`
	Image       string     `json:"image"`
	URL         rawURL     `json:"url"`
}

type rawSeriesWrapper struct {
	Serie  *rawContentItem `json:"serie"`
	Anime  *rawContentItem `json:"anime"`
	Dorama *rawContentItem `json:"dorama"`
}

type rawEpisodeDetail struct {
	TMDbID FlexString      `json:"TMDbId"`
	Title  string          `json:"title"`
	Number int             `json:"number"`
	Season int             `json:"season"`
	Image  string          `json:"image"`
	URL    rawURL          `json:"url"`
	Player string          `json:"player"`
	Serie  *rawContentItem `json:"serie"`
}

type rawAPIFlixSeason struct {
	PostID   FlexString `json:"post_id"`
	Title    string     `json:"title"`
	Episodes []struct {
		ID     int        `json:"id"`
		Title  string     `json:"title"`
		Number FlexString `json:"number"`
		Season FlexString `json:"season"`
		Links  string     `json:"links"`
		Image  string     `json:"image"`
	} `json:"episodes"`
}

type rawResolveServer struct {
	Index  int    `json:"i"`
	Src    int    `json:"src"`
	Host   string `json:"host"`
	Lang   string `json:"lang"`
	Direct bool   `json:"direct"`
	Active bool   `json:"active"`
	Top    bool   `json:"top"`
}

type rawDownload struct {
	URL  string `json:"url"`
	Name string `json:"name"`
	Lang string `json:"lang"`
	Note string `json:"note"`
}

type rawResolveResponse struct {
	OK        bool               `json:"ok"`
	Pending   bool               `json:"pending"`
	Error     string             `json:"error"`
	Mode      string             `json:"mode"`
	Host      string             `json:"host"`
	Lang      string             `json:"lang"`
	Runtime   int                `json:"runtime"`
	Type      string             `json:"type"`
	Play      string             `json:"play"`
	URL       string             `json:"url"`
	NoRef     bool               `json:"noref"`
	Display   string             `json:"display"`
	Poster    string             `json:"poster"`
	Backdrop  string             `json:"backdrop"`
	Key       string             `json:"key"`
	Expires   int64              `json:"expires"`
	Servers   []rawResolveServer `json:"servers"`
	Downloads []rawDownload      `json:"downloads"`
}

type rawPlayResponse struct {
	OK      bool   `json:"ok"`
	Stale   bool   `json:"stale"`
	Error   string `json:"error"`
	Index   *int   `json:"i"`
	Mode    string `json:"mode"`
	Host    string `json:"host"`
	Lang    string `json:"lang"`
	Type    string `json:"type"`
	Play    string `json:"play"`
	URL     string `json:"url"`
	NoRef   bool   `json:"noref"`
	Runtime int    `json:"runtime"`
}

// --- Clean public output structs ---

// SearchResult represents a single item from /wp-json/coflix/v1/content search.
type SearchResult struct {
	PostID        int      `json:"post_id"`
	TMDbID        string   `json:"tmdb_id"`
	Type          string   `json:"type"`
	Slug          string   `json:"slug"`
	URL           string   `json:"url"`
	Title         string   `json:"title"`
	OriginalTitle string   `json:"original_title,omitempty"`
	Poster        string   `json:"poster,omitempty"`
	Backdrop      string   `json:"backdrop,omitempty"`
	ReleaseDate   string   `json:"release_date,omitempty"`
	Year          string   `json:"year,omitempty"`
	Rating        float64  `json:"rating,omitempty"`
	Genres        []string `json:"genres,omitempty"`
	Description   string   `json:"description,omitempty"`
}

// SearchResponse holds paginated search results from /wp-json/coflix/v1/content.
type SearchResponse struct {
	Query      string         `json:"query"`
	Page       int            `json:"page"`
	PerPage    int            `json:"per_page"`
	Total      int            `json:"total"`
	TotalPages int            `json:"total_pages"`
	Results    []SearchResult `json:"results"`
}

// StreamServer represents one streaming server entry with its resolved HLS/M3U8, MP4, or embed URL.
type StreamServer struct {
	Index        int    `json:"index"`
	SourceGroup  int    `json:"source_group"`
	Host         string `json:"host"`
	ResolvedHost string `json:"resolved_host,omitempty"`
	Language     string `json:"language,omitempty"`
	Mode         string `json:"mode,omitempty"`
	StreamType   string `json:"stream_type,omitempty"`
	Direct       bool   `json:"direct"`
	HLSURL       string `json:"hls_url,omitempty"`
	HLSProxyURL  string `json:"hls_proxy_url,omitempty"`
	Referer      string `json:"referer,omitempty"`
	StreamURL    string `json:"stream_url,omitempty"`
	NoReferer    bool   `json:"no_referer,omitempty"`
	EmbedURL     string `json:"embed_url,omitempty"`
	Error        string `json:"error,omitempty"`
}

// DownloadLink represents an external download mirror listed by Coflix.
type DownloadLink struct {
	Name     string `json:"name"`
	Language string `json:"language,omitempty"`
	URL      string `json:"url"`
	Note     string `json:"note,omitempty"`
}

// EpisodeInfo represents an episode of a series/anime/dorama along with its streaming servers.
type EpisodeInfo struct {
	EpisodeID    int            `json:"episode_id,omitempty"`
	Season       int            `json:"season"`
	Number       int            `json:"number"`
	Title        string         `json:"title"`
	Slug         string         `json:"slug,omitempty"`
	URL          string         `json:"url,omitempty"`
	ReleaseDate  string         `json:"release_date,omitempty"`
	Image        string         `json:"image,omitempty"`
	Servers      []StreamServer `json:"servers,omitempty"`
	Downloads    []DownloadLink `json:"downloads,omitempty"`
	ResolveError string         `json:"resolve_error,omitempty"`
}

// SeasonInfo groups episodes belonging to a single season.
type SeasonInfo struct {
	Number       int           `json:"number"`
	EpisodeCount int           `json:"episode_count"`
	Episodes     []EpisodeInfo `json:"episodes"`
}

// WorkDetails is the complete structured record for a movie, series, anime, or dorama.
type WorkDetails struct {
	PostID          int            `json:"post_id"`
	TMDbID          string         `json:"tmdb_id"`
	Type            string         `json:"type"`
	Slug            string         `json:"slug"`
	URL             string         `json:"url"`
	Title           string         `json:"title"`
	OriginalTitle   string         `json:"original_title,omitempty"`
	Poster          string         `json:"poster,omitempty"`
	Backdrop        string         `json:"backdrop,omitempty"`
	ReleaseDate     string         `json:"release_date,omitempty"`
	Year            string         `json:"year,omitempty"`
	DurationSeconds int            `json:"duration_seconds,omitempty"`
	Duration        string         `json:"duration,omitempty"`
	Rating          float64        `json:"rating,omitempty"`
	Genres          []string       `json:"genres,omitempty"`
	Cast            []string       `json:"cast,omitempty"`
	Description     string         `json:"description,omitempty"`
	SeasonCount     int            `json:"season_count,omitempty"`
	EpisodeCount    int            `json:"episode_count,omitempty"`
	Servers         []StreamServer `json:"servers,omitempty"`
	Downloads       []DownloadLink `json:"downloads,omitempty"`
	Seasons         []SeasonInfo   `json:"seasons,omitempty"`
	ResolveError    string         `json:"resolve_error,omitempty"`
}

// ResolveParams are the query parameters passed to /wp-json/coflix/v1/resolve.
type ResolveParams struct {
	TMDbID  string
	Type    string // "movie" or "tv"
	Year    string // movies only
	PostID  int    // movies only (pid)
	Season  int    // tv only
	Episode int    // tv only
	TID     int    // tv only (episode WP post ID)
}

// SearchOptions configures Search / SearchAll.
type SearchOptions struct {
	Types   string // comma-separated: movies,series,animes,doramas
	Page    int
	PerPage int
	Year    string
}

// ResolveOptions configures how streaming servers and seasons are fetched.
type ResolveOptions struct {
	SeasonFilter   string // "all", a season number like "1", or "none"/"0" to skip episode server resolution
	EpisodeFilter  int    // optional: > 0 resolves only that episode number within the selected season(s)
	OnlyDirect     bool   // if true, only call /play for servers flagged direct=true
	SkipAllServers bool   // if true, skip /resolve completely (metadata only)
}

// --- Configuration & .env loading ---

func scriptDir() string {
	if _, file, _, ok := runtime.Caller(0); ok {
		return filepath.Dir(file)
	}
	if wd, err := os.Getwd(); err == nil {
		return wd
	}
	return "."
}

// loadDotEnv reads NAME=value lines from .env beside api_client.go.
// Values in .env take precedence; os.Getenv only fills in names not set by .env.
func loadDotEnv() map[string]string {
	values := make(map[string]string)
	envPath := filepath.Join(scriptDir(), ".env")
	f, err := os.Open(envPath)
	if err != nil {
		return values
	}
	defer f.Close()

	sc := bufio.NewScanner(f)
	for sc.Scan() {
		line := strings.TrimSpace(sc.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		line = strings.TrimPrefix(line, "\xef\xbb\xbf") // strip UTF-8 BOM if present
		idx := strings.IndexByte(line, '=')
		if idx <= 0 {
			continue
		}
		k := strings.TrimSpace(line[:idx])
		v := strings.TrimSpace(line[idx+1:])
		if len(v) >= 2 && ((v[0] == '"' && v[len(v)-1] == '"') || (v[0] == '\'' && v[len(v)-1] == '\'')) {
			v = v[1 : len(v)-1]
		}
		values[k] = v
	}
	return values
}

func getConfigValue(fileVals map[string]string, key, fallback string) string {
	if v, ok := fileVals[key]; ok && strings.TrimSpace(v) != "" {
		return strings.TrimSpace(v)
	}
	if v := strings.TrimSpace(os.Getenv(key)); v != "" {
		return v
	}
	return fallback
}

func loadConfig() Config {
	fv := loadDotEnv()
	delayMs, err := strconv.Atoi(getConfigValue(fv, "COFLIX_DELAY_MS", "300"))
	if err != nil || delayMs < 0 {
		delayMs = 300
	}
	maxReqs, err := strconv.Atoi(getConfigValue(fv, "COFLIX_MAX_REQUESTS", "300"))
	if err != nil || maxReqs < 1 {
		maxReqs = 300
	}
	timeoutSec, err := strconv.Atoi(getConfigValue(fv, "COFLIX_TIMEOUT_SEC", "20"))
	if err != nil || timeoutSec < 1 {
		timeoutSec = 20
	}
	baseURL := strings.TrimRight(getConfigValue(fv, "COFLIX_BASE_URL", "https://coflix.red"), "/")
	return Config{
		BaseURL:     baseURL,
		DNSServer:   getConfigValue(fv, "COFLIX_DNS_SERVER", "1.1.1.1:53"),
		UserAgent:   getConfigValue(fv, "COFLIX_USER_AGENT", "api-client/1.0"),
		Delay:       time.Duration(delayMs) * time.Millisecond,
		MaxRequests: maxReqs,
		Timeout:     time.Duration(timeoutSec) * time.Second,
	}
}

// --- Client construction & DNS fallback ---

func NewClient(cfg Config) (*Client, error) {
	jar, err := cookiejar.New(nil)
	if err != nil {
		return nil, fmt.Errorf("create cookie jar: %w", err)
	}
	c := &Client{
		cfg:      cfg,
		dnsCache: make(map[string][]string),
	}
	baseDialer := &net.Dialer{
		Timeout:   10 * time.Second,
		KeepAlive: 30 * time.Second,
	}
	transport := &http.Transport{
		Proxy:                 http.ProxyFromEnvironment,
		DialContext:           c.dialContext(baseDialer),
		ForceAttemptHTTP2:     true,
		MaxIdleConns:          10,
		IdleConnTimeout:       60 * time.Second,
		TLSHandshakeTimeout:   10 * time.Second,
		ExpectContinueTimeout: 1 * time.Second,
	}
	c.httpClient = &http.Client{
		Transport: transport,
		Jar:       jar,
		Timeout:   cfg.Timeout,
	}
	return c, nil
}

func (c *Client) dialContext(baseDialer *net.Dialer) func(ctx context.Context, network, addr string) (net.Conn, error) {
	return func(ctx context.Context, network, addr string) (net.Conn, error) {
		host, port, err := net.SplitHostPort(addr)
		if err != nil {
			return baseDialer.DialContext(ctx, network, addr)
		}
		if net.ParseIP(host) != nil {
			return baseDialer.DialContext(ctx, network, addr)
		}
		ips, err := c.resolveHost(ctx, host)
		if err != nil || len(ips) == 0 {
			return baseDialer.DialContext(ctx, network, addr)
		}
		var lastErr error
		for _, ip := range ips {
			conn, derr := baseDialer.DialContext(ctx, network, net.JoinHostPort(ip, port))
			if derr == nil {
				return conn, nil
			}
			lastErr = derr
		}
		return nil, lastErr
	}
}

func isValidPublicIP(ipStr string) bool {
	ip := net.ParseIP(ipStr)
	if ip == nil {
		return false
	}
	return !ip.IsLoopback() && !ip.IsUnspecified()
}

func (c *Client) resolveHost(ctx context.Context, host string) ([]string, error) {
	c.mu.Lock()
	if cached, ok := c.dnsCache[host]; ok {
		c.mu.Unlock()
		return cached, nil
	}
	c.mu.Unlock()

	var resolved []string
	dnsServer := strings.TrimSpace(c.cfg.DNSServer)

	// 1. If "system", use system DNS only.
	if strings.EqualFold(dnsServer, "system") {
		ips, err := net.DefaultResolver.LookupHost(ctx, host)
		if err != nil {
			return nil, err
		}
		resolved = ips
	} else {
		// 2. Try configured DNS server first (or fallback if empty).
		tryUDP := func(server string) []string {
			if !strings.Contains(server, ":") {
				server += ":53"
			}
			r := &net.Resolver{
				PreferGo: true,
				Dial: func(ctx context.Context, network, address string) (net.Conn, error) {
					d := net.Dialer{Timeout: 4 * time.Second}
					return d.DialContext(ctx, "udp", server)
				},
			}
			ips, err := r.LookupHost(ctx, host)
			if err != nil {
				return nil
			}
			var out []string
			for _, ip := range ips {
				if isValidPublicIP(ip) {
					out = append(out, ip)
				}
			}
			return out
		}

		if dnsServer == "" {
			// Try system DNS first; if loopback/failed, fall back to 1.1.1.1:53.
			if sysIPs, err := net.DefaultResolver.LookupHost(ctx, host); err == nil {
				for _, ip := range sysIPs {
					if isValidPublicIP(ip) {
						resolved = append(resolved, ip)
					}
				}
			}
			if len(resolved) == 0 {
				resolved = tryUDP("1.1.1.1:53")
			}
		} else {
			resolved = tryUDP(dnsServer)
		}

		// 3. Final fallback: Cloudflare DNS-over-HTTPS JSON API using direct IP 1.1.1.1.
		if len(resolved) == 0 {
			resolved = lookupDoH(ctx, host)
		}
	}

	if len(resolved) > 0 {
		// Prefer IPv4 first for broad Windows compatibility.
		sort.SliceStable(resolved, func(i, j int) bool {
			i4 := net.ParseIP(resolved[i]).To4() != nil
			j4 := net.ParseIP(resolved[j]).To4() != nil
			return i4 && !j4
		})
		c.mu.Lock()
		c.dnsCache[host] = resolved
		c.mu.Unlock()
	}
	return resolved, nil
}

func lookupDoH(ctx context.Context, host string) []string {
	req, err := http.NewRequestWithContext(ctx, http.MethodGet,
		"https://1.1.1.1/dns-query?name="+url.QueryEscape(host)+"&type=A", nil)
	if err != nil {
		return nil
	}
	req.Header.Set("Accept", "application/dns-json")
	hc := &http.Client{Timeout: 5 * time.Second}
	resp, err := hc.Do(req)
	if err != nil {
		return nil
	}
	defer resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return nil
	}
	var payload struct {
		Answer []struct {
			Type int    `json:"type"`
			Data string `json:"data"`
		} `json:"Answer"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&payload); err != nil {
		return nil
	}
	var ips []string
	for _, ans := range payload.Answer {
		if ans.Type == 1 && isValidPublicIP(ans.Data) {
			ips = append(ips, ans.Data)
		}
	}
	return ips
}

// --- Core HTTP helper with pacing, request cap, and status handling ---

type httpError struct {
	StatusCode int
	URL        string
	Body       string
}

func (e *httpError) Error() string {
	return fmt.Sprintf("HTTP %d for %s: %s", e.StatusCode, e.URL, e.Body)
}

func (c *Client) waitPace(ctx context.Context) error {
	c.mu.Lock()
	if c.requestCount >= c.cfg.MaxRequests {
		c.mu.Unlock()
		return fmt.Errorf("request limit reached (%d requests; raise COFLIX_MAX_REQUESTS or -max-requests to fetch more)", c.cfg.MaxRequests)
	}
	var wait time.Duration
	if !c.lastRequest.IsZero() && c.cfg.Delay > 0 {
		elapsed := time.Since(c.lastRequest)
		if elapsed < c.cfg.Delay {
			wait = c.cfg.Delay - elapsed
		}
	}
	c.mu.Unlock()

	if wait > 0 {
		timer := time.NewTimer(wait)
		defer timer.Stop()
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-timer.C:
		}
	}

	c.mu.Lock()
	c.lastRequest = time.Now()
	c.requestCount++
	c.mu.Unlock()
	return nil
}

func parseRetryAfter(val string) time.Duration {
	val = strings.TrimSpace(val)
	if val == "" {
		return 0
	}
	if secs, err := strconv.Atoi(val); err == nil && secs > 0 {
		return time.Duration(secs) * time.Second
	}
	if t, err := http.ParseTime(val); err == nil {
		if d := time.Until(t); d > 0 {
			return d
		}
	}
	return 0
}

func (c *Client) doGET(ctx context.Context, rawURL string) ([]byte, http.Header, error) {
	const maxRetries = 3
	var lastErr error

	for attempt := 0; attempt <= maxRetries; attempt++ {
		if err := c.waitPace(ctx); err != nil {
			return nil, nil, err
		}

		req, err := http.NewRequestWithContext(ctx, http.MethodGet, rawURL, nil)
		if err != nil {
			return nil, nil, fmt.Errorf("build request %s: %w", rawURL, err)
		}
		req.Header.Set("User-Agent", c.cfg.UserAgent)
		req.Header.Set("Accept", "application/json, text/plain, */*")
		req.Header.Set("Referer", c.cfg.BaseURL+"/")

		resp, err := c.httpClient.Do(req)
		if err != nil {
			lastErr = fmt.Errorf("GET %s: %w", rawURL, err)
			if attempt < maxRetries {
				backoff := time.Duration(attempt+1) * 1500 * time.Millisecond
				select {
				case <-ctx.Done():
					return nil, nil, ctx.Err()
				case <-time.After(backoff):
					continue
				}
			}
			return nil, nil, lastErr
		}

		body, readErr := io.ReadAll(resp.Body)
		resp.Body.Close()
		if readErr != nil {
			return nil, resp.Header, fmt.Errorf("read body %s: %w", rawURL, readErr)
		}

		if resp.StatusCode == http.StatusOK {
			return body, resp.Header, nil
		}

		snippet := strings.TrimSpace(string(body))
		if len(snippet) > 200 {
			snippet = snippet[:200] + "..."
		}

		// Stop immediately on 401/403 (auth/access refusal) and non-retryable 4xx.
		if resp.StatusCode == http.StatusUnauthorized || resp.StatusCode == http.StatusForbidden {
			return nil, resp.Header, &httpError{StatusCode: resp.StatusCode, URL: rawURL, Body: snippet}
		}

		// Respect Retry-After on 429 Too Many Requests.
		if resp.StatusCode == http.StatusTooManyRequests {
			if attempt >= maxRetries {
				return nil, resp.Header, &httpError{StatusCode: resp.StatusCode, URL: rawURL, Body: snippet}
			}
			wait := parseRetryAfter(resp.Header.Get("Retry-After"))
			if wait == 0 {
				wait = time.Duration(attempt+1) * 3 * time.Second
			}
			fmt.Fprintf(os.Stderr, "[coflix] HTTP 429 on %s; waiting %s before retry %d/%d\n", rawURL, wait.Round(time.Second), attempt+1, maxRetries)
			select {
			case <-ctx.Done():
				return nil, resp.Header, ctx.Err()
			case <-time.After(wait):
				continue
			}
		}

		// Retry transient 5xx responses.
		if resp.StatusCode >= 500 && attempt < maxRetries {
			lastErr = &httpError{StatusCode: resp.StatusCode, URL: rawURL, Body: snippet}
			wait := time.Duration(attempt+1) * 1500 * time.Millisecond
			select {
			case <-ctx.Done():
				return nil, resp.Header, ctx.Err()
			case <-time.After(wait):
				continue
			}
		}

		return nil, resp.Header, &httpError{StatusCode: resp.StatusCode, URL: rawURL, Body: snippet}
	}

	return nil, nil, lastErr
}

// --- Data cleaning helpers ---

var htmlTagRe = regexp.MustCompile(`<[^>]*>`)
var multiSpaceRe = regexp.MustCompile(`\s+`)

func cleanText(s string) string {
	if s == "" {
		return ""
	}
	s = htmlTagRe.ReplaceAllString(s, " ")
	s = html.UnescapeString(s)
	s = strings.ReplaceAll(s, "\ufeff", "")
	s = multiSpaceRe.ReplaceAllString(s, " ")
	return strings.TrimSpace(s)
}

// cleanImageURL fixes Coflix's duplicated TMDB prefix bug, e.g.:
// "https://image.tmdb.org/t/p/w342https://image.tmdb.org/t/p/w500/abc.jpg"
// -> "https://image.tmdb.org/t/p/w500/abc.jpg".
func cleanImageURL(raw string) string {
	raw = strings.TrimSpace(raw)
	if raw == "" {
		return ""
	}
	if idx := strings.LastIndex(raw, "https://"); idx > 0 {
		return raw[idx:]
	}
	if idx := strings.LastIndex(raw, "http://"); idx > 0 {
		return raw[idx:]
	}
	return raw
}

func formatDuration(seconds int) string {
	if seconds <= 0 {
		return ""
	}
	h := seconds / 3600
	m := (seconds % 3600) / 60
	if h > 0 {
		return fmt.Sprintf("%dh%02dm", h, m)
	}
	return fmt.Sprintf("%dmin", m)
}

func extractYear(releaseDate string) string {
	releaseDate = strings.TrimSpace(releaseDate)
	if len(releaseDate) >= 4 {
		if _, err := strconv.Atoi(releaseDate[:4]); err == nil {
			return releaseDate[:4]
		}
	}
	return ""
}

func buildWebURL(baseURL, contentType, slug string) string {
	slug = strings.Trim(slug, "/")
	if slug == "" {
		return ""
	}
	prefix := "film"
	switch normalizeType(contentType) {
	case "movies":
		prefix = "film"
	case "series":
		prefix = "serie"
	case "animes":
		prefix = "anime"
	case "doramas":
		prefix = "drames"
	}
	return fmt.Sprintf("%s/%s/%s/", baseURL, prefix, slug)
}

func normalizeType(t string) string {
	switch strings.ToLower(strings.TrimSpace(t)) {
	case "movie", "movies", "film", "films", "pelicula":
		return "movies"
	case "serie", "series", "tv", "show":
		return "series"
	case "anime", "animes":
		return "animes"
	case "dorama", "doramas", "drame", "drames":
		return "doramas"
	default:
		return strings.ToLower(strings.TrimSpace(t))
	}
}

func extractSlugFromRaw(item *rawContentItem) string {
	if item.Meta.Slug != "" {
		return strings.Trim(item.Meta.Slug, "/")
	}
	if item.URL.Slug != "" {
		parts := strings.Split(strings.Trim(item.URL.Slug, "/"), "/")
		return parts[len(parts)-1]
	}
	return ""
}

// ParseCoflixURL extracts (kind, slug) from a Coflix web URL.
// kind is one of "movies", "series", "animes", "doramas", or "episode".
func ParseCoflixURL(rawURL string) (kind string, slug string, err error) {
	u, err := url.Parse(strings.TrimSpace(rawURL))
	if err != nil {
		return "", "", fmt.Errorf("invalid URL %q: %w", rawURL, err)
	}
	parts := strings.Split(strings.Trim(u.EscapedPath(), "/"), "/")
	if len(parts) < 2 {
		return "", "", fmt.Errorf("unrecognized Coflix URL path %q (expected /film/<slug>/, /serie/<slug>/, /anime/<slug>/, /drames/<slug>/, or /episode/<slug>/)", u.Path)
	}
	switch strings.ToLower(parts[0]) {
	case "film", "films", "movie", "movies":
		return "movies", parts[1], nil
	case "serie", "series":
		return "series", parts[1], nil
	case "anime", "animes":
		return "animes", parts[1], nil
	case "drame", "drames", "dorama", "doramas":
		return "doramas", parts[1], nil
	case "episode", "episodes":
		return "episode", parts[1], nil
	default:
		return "", "", fmt.Errorf("unsupported Coflix URL section %q in %q", parts[0], rawURL)
	}
}

// --- API Endpoint 1: Search (/wp-json/coflix/v1/content) ---

// Search queries Coflix's catalog via GET /wp-json/coflix/v1/content.
func (c *Client) Search(ctx context.Context, query string, opts SearchOptions) (*SearchResponse, error) {
	page := opts.Page
	if page <= 0 {
		page = 1
	}
	perPage := opts.PerPage
	if perPage <= 0 {
		perPage = 20
	}
	types := opts.Types
	if types == "" {
		types = "movies,series,animes,doramas"
	}

	q := url.Values{}
	if strings.TrimSpace(query) != "" {
		q.Set("search", strings.TrimSpace(query))
	}
	q.Set("types", types)
	q.Set("page", strconv.Itoa(page))
	q.Set("per_page", strconv.Itoa(perPage))
	if opts.Year != "" {
		q.Set("year", opts.Year)
	}

	endpoint := c.cfg.BaseURL + "/wp-json/coflix/v1/content?" + q.Encode()
	body, hdrs, err := c.doGET(ctx, endpoint)
	if err != nil {
		return nil, fmt.Errorf("search %q (page %d): %w", query, page, err)
	}

	var rawItems []rawContentItem
	if err := json.Unmarshal(body, &rawItems); err != nil {
		return nil, fmt.Errorf("decode search response for %q: %w", query, err)
	}

	total, _ := strconv.Atoi(hdrs.Get("X-WP-Total"))
	totalPages, _ := strconv.Atoi(hdrs.Get("X-WP-TotalPages"))
	if total == 0 {
		total = len(rawItems)
	}
	if totalPages == 0 && len(rawItems) > 0 {
		totalPages = 1
	}

	results := make([]SearchResult, 0, len(rawItems))
	for i := range rawItems {
		it := &rawItems[i]
		cType := normalizeType(it.Type)
		if cType == "" {
			cType = normalizeType(it.Meta.Type)
		}
		slug := extractSlugFromRaw(it)
		postID := it.Meta.ID
		if postID == 0 {
			postID = it.ID
		}
		genres := make([]string, 0, len(it.Genres))
		for _, g := range it.Genres {
			if name := cleanText(g.Name); name != "" {
				genres = append(genres, name)
			}
		}
		results = append(results, SearchResult{
			PostID:        postID,
			TMDbID:        strings.TrimSpace(string(it.TMDbID)),
			Type:          cType,
			Slug:          slug,
			URL:           buildWebURL(c.cfg.BaseURL, cType, slug),
			Title:         cleanText(it.Titles.Name),
			OriginalTitle: cleanText(string(it.Titles.Original)),
			Poster:        cleanImageURL(it.Images.Poster),
			Backdrop:      cleanImageURL(it.Images.Backdrop),
			ReleaseDate:   strings.TrimSpace(it.ReleaseDate),
			Year:          extractYear(it.ReleaseDate),
			Rating:        float64(it.Rate.Average),
			Genres:        genres,
			Description:   cleanText(it.Overview),
		})
	}

	return &SearchResponse{
		Query:      query,
		Page:       page,
		PerPage:    perPage,
		Total:      total,
		TotalPages: totalPages,
		Results:    results,
	}, nil
}

// SearchAll fetches all pages of a search query up to maxPages (0 = all pages).
func (c *Client) SearchAll(ctx context.Context, query string, opts SearchOptions, maxPages int) (*SearchResponse, error) {
	if opts.PerPage <= 0 {
		opts.PerPage = 20
	}
	opts.Page = 1
	first, err := c.Search(ctx, query, opts)
	if err != nil {
		return nil, err
	}
	seen := make(map[string]struct{}, len(first.Results))
	all := make([]SearchResult, 0, first.Total)
	for _, r := range first.Results {
		key := fmt.Sprintf("%s:%d:%s", r.Type, r.PostID, r.Slug)
		seen[key] = struct{}{}
		all = append(all, r)
	}

	lastPage := first.TotalPages
	if maxPages > 0 && lastPage > maxPages {
		lastPage = maxPages
	}
	for p := 2; p <= lastPage; p++ {
		opts.Page = p
		next, err := c.Search(ctx, query, opts)
		if err != nil {
			return nil, fmt.Errorf("search %q page %d/%d: %w", query, p, lastPage, err)
		}
		added := 0
		for _, r := range next.Results {
			key := fmt.Sprintf("%s:%d:%s", r.Type, r.PostID, r.Slug)
			if _, dup := seen[key]; !dup {
				seen[key] = struct{}{}
				all = append(all, r)
				added++
			}
		}
		if added == 0 {
			break
		}
	}
	first.Results = all
	return first, nil
}

// --- API Endpoint 2: Content detail (/wp-json/coflix/v1/content/<type>/<slug>) ---

func (c *Client) GetContentBySlug(ctx context.Context, contentType, slug string) (*WorkDetails, error) {
	cType := normalizeType(contentType)
	cleanSlug := strings.Trim(slug, "/")
	endpoint := fmt.Sprintf("%s/wp-json/coflix/v1/content/%s/%s", c.cfg.BaseURL, cType, cleanSlug)
	body, _, err := c.doGET(ctx, endpoint)
	if err != nil {
		return nil, fmt.Errorf("get content %s/%s: %w", cType, cleanSlug, err)
	}

	var item *rawContentItem
	if cType == "movies" {
		var m rawContentItem
		if err := json.Unmarshal(body, &m); err != nil {
			return nil, fmt.Errorf("decode movie %s: %w", cleanSlug, err)
		}
		item = &m
	} else {
		var wrap rawSeriesWrapper
		if err := json.Unmarshal(body, &wrap); err != nil {
			return nil, fmt.Errorf("decode %s %s: %w", cType, cleanSlug, err)
		}
		switch {
		case wrap.Serie != nil:
			item = wrap.Serie
		case wrap.Anime != nil:
			item = wrap.Anime
		case wrap.Dorama != nil:
			item = wrap.Dorama
		default:
			var fallback rawContentItem
			if err := json.Unmarshal(body, &fallback); err == nil && fallback.Titles.Name != "" {
				item = &fallback
			}
		}
	}

	if item == nil || (item.Titles.Name == "" && item.TMDbID == "" && item.ID == 0 && item.Meta.ID == 0) {
		return nil, fmt.Errorf("empty content payload for %s/%s", cType, cleanSlug)
	}

	returnedSlug := extractSlugFromRaw(item)
	if returnedSlug != "" && !strings.EqualFold(returnedSlug, cleanSlug) {
		return nil, fmt.Errorf("slug mismatch: requested %q, API returned %q", cleanSlug, returnedSlug)
	}
	if returnedSlug == "" {
		returnedSlug = cleanSlug
	}

	postID := item.Meta.ID
	if postID == 0 {
		postID = item.ID
	}

	genres := make([]string, 0, len(item.Genres))
	for _, g := range item.Genres {
		if name := cleanText(g.Name); name != "" {
			genres = append(genres, name)
		}
	}
	cast := make([]string, 0, len(item.Cast.Acting))
	for _, p := range item.Cast.Acting {
		if name := cleanText(p.Name); name != "" {
			cast = append(cast, name)
		}
	}

	work := &WorkDetails{
		PostID:        postID,
		TMDbID:        strings.TrimSpace(string(item.TMDbID)),
		Type:          cType,
		Slug:          returnedSlug,
		URL:           buildWebURL(c.cfg.BaseURL, cType, returnedSlug),
		Title:         cleanText(item.Titles.Name),
		OriginalTitle: cleanText(string(item.Titles.Original)),
		Poster:        cleanImageURL(item.Images.Poster),
		Backdrop:      cleanImageURL(item.Images.Backdrop),
		ReleaseDate:   strings.TrimSpace(item.ReleaseDate),
		Year:          extractYear(item.ReleaseDate),
		Rating:        float64(item.Rate.Average),
		Genres:        genres,
		Cast:          cast,
		Description:   cleanText(item.Overview),
	}

	if len(item.Seasons) > 0 {
		totalEps := 0
		seasons := make([]SeasonInfo, 0, len(item.Seasons))
		for _, rs := range item.Seasons {
			eps := make([]EpisodeInfo, 0, len(rs.Episodes))
			for _, re := range rs.Episodes {
				epSlug := strings.Trim(re.URL.Slug, "/")
				epURL := ""
				if epSlug != "" {
					epURL = fmt.Sprintf("%s/episode/%s/", c.cfg.BaseURL, epSlug)
				}
				eps = append(eps, EpisodeInfo{
					Season:      rs.Number,
					Number:      re.Number,
					Title:       cleanText(re.Title),
					Slug:        epSlug,
					URL:         epURL,
					ReleaseDate: strings.TrimSpace(re.ReleaseDate),
					Image:       cleanImageURL(re.Image),
				})
			}
			totalEps += len(eps)
			seasons = append(seasons, SeasonInfo{
				Number:       rs.Number,
				EpisodeCount: len(eps),
				Episodes:     eps,
			})
		}
		sort.Slice(seasons, func(i, j int) bool { return seasons[i].Number < seasons[j].Number })
		work.Seasons = seasons
		work.SeasonCount = len(seasons)
		work.EpisodeCount = totalEps
	}

	return work, nil
}

// --- API Endpoint 3: Episode detail (/wp-json/coflix/v1/episodes/<slug>) ---

func (c *Client) GetEpisodeBySlug(ctx context.Context, episodeSlug string) (*rawEpisodeDetail, error) {
	cleanSlug := strings.Trim(episodeSlug, "/")
	endpoint := fmt.Sprintf("%s/wp-json/coflix/v1/episodes/%s", c.cfg.BaseURL, cleanSlug)
	body, _, err := c.doGET(ctx, endpoint)
	if err != nil {
		return nil, fmt.Errorf("get episode %s: %w", cleanSlug, err)
	}
	var ep rawEpisodeDetail
	if err := json.Unmarshal(body, &ep); err != nil {
		return nil, fmt.Errorf("decode episode %s: %w", cleanSlug, err)
	}
	return &ep, nil
}

// --- API Endpoint 4: Season episode IDs (/wp-json/apiflix/v1/series/<post_id>/<season>) ---

// GetSeasonEpisodeIDs returns a map of episodeNumber -> (episodePostID, episodeURL)
// so that /coflix/v1/resolve receives tid=<episodePostID> and unlocks src=2 servers.
func (c *Client) GetSeasonEpisodeIDs(ctx context.Context, postID, season int) (map[int]struct {
	ID  int
	URL string
}, error) {
	out := make(map[int]struct {
		ID  int
		URL string
	})
	if postID <= 0 || season <= 0 {
		return out, nil
	}
	endpoint := fmt.Sprintf("%s/wp-json/apiflix/v1/series/%d/%d", c.cfg.BaseURL, postID, season)
	body, _, err := c.doGET(ctx, endpoint)
	if err != nil {
		return out, fmt.Errorf("get season episode IDs (post=%d season=%d): %w", postID, season, err)
	}
	var raw rawAPIFlixSeason
	if err := json.Unmarshal(body, &raw); err != nil {
		return out, fmt.Errorf("decode season episode IDs (post=%d season=%d): %w", postID, season, err)
	}
	for _, ep := range raw.Episodes {
		epNum, err := strconv.Atoi(strings.TrimSpace(string(ep.Number)))
		if err != nil || epNum <= 0 {
			continue
		}
		out[epNum] = struct {
			ID  int
			URL string
		}{ID: ep.ID, URL: strings.TrimSpace(ep.Links)}
	}
	return out, nil
}

// --- API Endpoint 5: Resolve streaming servers (/wp-json/coflix/v1/resolve) ---

func (c *Client) ResolveMedia(ctx context.Context, params ResolveParams) (*rawResolveResponse, error) {
	q := url.Values{}
	if params.TMDbID != "" {
		q.Set("tmdb", params.TMDbID)
	}
	q.Set("type", params.Type)
	if params.Type == "movie" {
		if params.Year != "" {
			q.Set("year", params.Year)
		}
		if params.PostID > 0 {
			q.Set("pid", strconv.Itoa(params.PostID))
		}
	} else {
		q.Set("season", strconv.Itoa(params.Season))
		q.Set("episode", strconv.Itoa(params.Episode))
		if params.TID > 0 {
			q.Set("tid", strconv.Itoa(params.TID))
		}
	}

	endpoint := c.cfg.BaseURL + "/wp-json/coflix/v1/resolve?" + q.Encode()

	// Coflix's backend returns {"pending": true} while another request is resolving the same title.
	const maxPendingAttempts = 10
	for attempt := 0; attempt < maxPendingAttempts; attempt++ {
		body, _, err := c.doGET(ctx, endpoint)
		if err != nil {
			return nil, fmt.Errorf("resolve %s (tmdb=%s): %w", params.Type, params.TMDbID, err)
		}
		var res rawResolveResponse
		if err := json.Unmarshal(body, &res); err != nil {
			return nil, fmt.Errorf("decode resolve response: %w", err)
		}
		if res.Pending {
			wait := time.Duration(1500+attempt*300) * time.Millisecond
			fmt.Fprintf(os.Stderr, "[coflix] resolve pending for tmdb=%s; retrying in %s\n", params.TMDbID, wait)
			select {
			case <-ctx.Done():
				return nil, ctx.Err()
			case <-time.After(wait):
				continue
			}
		}
		if !res.OK {
			msg := res.Error
			if msg == "" {
				msg = "no streaming servers available"
			}
			return &res, errors.New(msg)
		}
		return &res, nil
	}
	return nil, fmt.Errorf("resolve stayed pending after %d attempts", maxPendingAttempts)
}

// --- API Endpoint 6: Resolve individual server (/wp-json/coflix/v1/play) ---

func (c *Client) ResolveServer(ctx context.Context, key string, index int) (*rawPlayResponse, error) {
	q := url.Values{}
	q.Set("k", key)
	q.Set("i", strconv.Itoa(index))
	endpoint := c.cfg.BaseURL + "/wp-json/coflix/v1/play?" + q.Encode()
	body, _, err := c.doGET(ctx, endpoint)
	if err != nil {
		return nil, fmt.Errorf("play key=%s index=%d: %w", key, index, err)
	}
	var res rawPlayResponse
	if err := json.Unmarshal(body, &res); err != nil {
		return nil, fmt.Errorf("decode play response (index=%d): %w", index, err)
	}
	return &res, nil
}

// populateStreamFields extracts M3U8/HLS URLs, Coflix HLS proxy URLs, referers, MP4 URLs, or iframe embed URLs.
func populateStreamFields(srv *StreamServer, mode, resolvedHost, streamType, playURL, rawURL string, noRef bool) {
	srv.Mode = strings.TrimSpace(mode)
	if resolvedHost != "" {
		srv.ResolvedHost = strings.TrimSpace(resolvedHost)
	}
	srv.NoReferer = noRef

	if srv.Mode == "iframe" {
		srv.StreamType = "embed"
		srv.EmbedURL = strings.TrimSpace(rawURL)
		return
	}

	target := strings.TrimSpace(playURL)
	if target == "" {
		target = strings.TrimSpace(rawURL)
	}
	st := strings.ToLower(strings.TrimSpace(streamType))
	if st == "" && strings.Contains(strings.ToLower(target), ".m3u8") {
		st = "hls"
	}
	srv.StreamType = st

	if st == "hls" || strings.Contains(target, "/coflix/v1/hls") {
		srv.StreamType = "hls"
		if strings.Contains(target, "/coflix/v1/hls") {
			srv.HLSProxyURL = target
			if parsed, err := url.Parse(target); err == nil {
				if u := parsed.Query().Get("u"); u != "" {
					srv.HLSURL = u
				}
				if r := parsed.Query().Get("r"); r != "" {
					srv.Referer = r
				}
			}
		} else {
			srv.HLSURL = target
		}
		return
	}

	if target != "" {
		srv.StreamURL = target
	}
}

// ResolveAllServers fetches the server list from /resolve and resolves every server via /play.
func (c *Client) ResolveAllServers(ctx context.Context, params ResolveParams, onlyDirect bool) (servers []StreamServer, downloads []DownloadLink, runtimeSec int, failedCount int, err error) {
	res, err := c.ResolveMedia(ctx, params)
	if err != nil {
		return nil, nil, 0, 0, err
	}
	runtimeSec = res.Runtime
	key := res.Key

	for _, d := range res.Downloads {
		downloads = append(downloads, DownloadLink{
			Name:     cleanText(d.Name),
			Language: strings.ToUpper(strings.TrimSpace(d.Lang)),
			URL:      strings.TrimSpace(d.URL),
			Note:     cleanText(d.Note),
		})
	}

	servers = make([]StreamServer, 0, len(res.Servers))
	for _, rs := range res.Servers {
		srv := StreamServer{
			Index:       rs.Index,
			SourceGroup: rs.Src,
			Host:        cleanText(rs.Host),
			Language:    strings.ToUpper(strings.TrimSpace(rs.Lang)),
			Direct:      rs.Direct,
		}

		// The active server is already resolved in the /resolve response.
		if rs.Active {
			if srv.Language == "" && res.Lang != "" {
				srv.Language = strings.ToUpper(strings.TrimSpace(res.Lang))
			}
			populateStreamFields(&srv, res.Mode, res.Host, res.Type, res.Play, res.URL, res.NoRef)
			servers = append(servers, srv)
			continue
		}

		if onlyDirect && !rs.Direct {
			srv.Mode = "iframe"
			srv.StreamType = "embed"
			servers = append(servers, srv)
			continue
		}

		playRes, perr := c.ResolveServer(ctx, key, rs.Index)
		// Handle expired resolve key by re-resolving once, matching player.js behavior.
		if perr == nil && playRes.Stale {
			if fresh, rerr := c.ResolveMedia(ctx, params); rerr == nil && fresh.OK {
				key = fresh.Key
				newIdx := rs.Index
				for _, fs := range fresh.Servers {
					if fs.Src == rs.Src && strings.EqualFold(fs.Host, rs.Host) && strings.EqualFold(fs.Lang, rs.Lang) {
						newIdx = fs.Index
						break
					}
				}
				playRes, perr = c.ResolveServer(ctx, key, newIdx)
			}
		}

		if perr != nil {
			srv.Error = perr.Error()
			failedCount++
		} else if !playRes.OK {
			msg := playRes.Error
			if msg == "" {
				msg = "server unavailable"
			}
			srv.Error = msg
			failedCount++
		} else {
			if srv.Language == "" && playRes.Lang != "" {
				srv.Language = strings.ToUpper(strings.TrimSpace(playRes.Lang))
			}
			if runtimeSec == 0 && playRes.Runtime > 0 {
				runtimeSec = playRes.Runtime
			}
			populateStreamFields(&srv, playRes.Mode, playRes.Host, playRes.Type, playRes.Play, playRes.URL, playRes.NoRef)
		}

		servers = append(servers, srv)
	}

	return servers, downloads, runtimeSec, failedCount, nil
}

// --- High-level orchestrator ---

func (c *Client) EnrichWork(ctx context.Context, work *WorkDetails, opts ResolveOptions) error {
	if opts.SkipAllServers {
		return nil
	}

	if work.Type == "movies" {
		fmt.Fprintf(os.Stderr, "[coflix] resolving streaming servers for movie %q (tmdb=%s, pid=%d)...\n", work.Title, work.TMDbID, work.PostID)
		servers, downloads, runtimeSec, failed, err := c.ResolveAllServers(ctx, ResolveParams{
			TMDbID: work.TMDbID,
			Type:   "movie",
			Year:   work.Year,
			PostID: work.PostID,
		}, opts.OnlyDirect)
		if err != nil {
			work.ResolveError = err.Error()
			fmt.Fprintf(os.Stderr, "[coflix] warning: could not resolve servers for %q: %v\n", work.Title, err)
			return nil
		}
		work.Servers = servers
		work.Downloads = downloads
		if runtimeSec > 0 {
			work.DurationSeconds = runtimeSec
			work.Duration = formatDuration(runtimeSec)
		}
		if failed > 0 {
			fmt.Fprintf(os.Stderr, "[coflix] warning: %d/%d servers returned an error for %q\n", failed, len(servers), work.Title)
		}
		return nil
	}

	// Series, animes, doramas: filter seasons according to opts.SeasonFilter.
	filter := strings.ToLower(strings.TrimSpace(opts.SeasonFilter))
	if filter == "" {
		filter = "all"
	}
	if filter == "none" || filter == "0" {
		return nil
	}

	targetSeason := -1
	if filter != "all" {
		n, err := strconv.Atoi(filter)
		if err != nil || n <= 0 {
			return fmt.Errorf("invalid -season value %q (use 'all', 'none', or a positive season number)", opts.SeasonFilter)
		}
		targetSeason = n
	}

	filtered := make([]SeasonInfo, 0, len(work.Seasons))
	for _, s := range work.Seasons {
		if targetSeason > 0 && s.Number != targetSeason {
			continue
		}
		filtered = append(filtered, s)
	}
	if targetSeason > 0 && len(filtered) == 0 {
		return fmt.Errorf("season %d not found for %q (available seasons: %d)", targetSeason, work.Title, work.SeasonCount)
	}

	failedEpisodes := 0
	failedServers := 0
	for si := range filtered {
		season := &filtered[si]
		epIDMap, idErr := c.GetSeasonEpisodeIDs(ctx, work.PostID, season.Number)
		if idErr != nil {
			fmt.Fprintf(os.Stderr, "[coflix] warning: could not fetch episode IDs for season %d (%v); falling back to src=1 servers\n", season.Number, idErr)
		}

		var selectedEps []EpisodeInfo
		for _, ep := range season.Episodes {
			if opts.EpisodeFilter > 0 && ep.Number != opts.EpisodeFilter {
				continue
			}
			if meta, ok := epIDMap[ep.Number]; ok {
				ep.EpisodeID = meta.ID
				if ep.URL == "" && meta.URL != "" {
					ep.URL = meta.URL
				}
			}
			fmt.Fprintf(os.Stderr, "[coflix] resolving %q S%02dE%02d (tmdb=%s, tid=%d)...\n", work.Title, season.Number, ep.Number, work.TMDbID, ep.EpisodeID)
			servers, downloads, runtimeSec, srvFailed, rerr := c.ResolveAllServers(ctx, ResolveParams{
				TMDbID:  work.TMDbID,
				Type:    "tv",
				Season:  season.Number,
				Episode: ep.Number,
				TID:     ep.EpisodeID,
			}, opts.OnlyDirect)
			if rerr != nil {
				ep.ResolveError = rerr.Error()
				failedEpisodes++
				fmt.Fprintf(os.Stderr, "[coflix] warning: failed to resolve S%02dE%02d: %v\n", season.Number, ep.Number, rerr)
			} else {
				ep.Servers = servers
				ep.Downloads = downloads
				failedServers += srvFailed
				if work.DurationSeconds == 0 && runtimeSec > 0 {
					work.DurationSeconds = runtimeSec
					work.Duration = formatDuration(runtimeSec)
				}
			}
			selectedEps = append(selectedEps, ep)
		}
		season.Episodes = selectedEps
	}

	work.Seasons = filtered
	if failedEpisodes > 0 || failedServers > 0 {
		fmt.Fprintf(os.Stderr, "[coflix] summary warnings for %q: %d failed episodes, %d failed server lookups\n", work.Title, failedEpisodes, failedServers)
	}
	return nil
}

// GetByURL fetches full metadata and streaming servers from any Coflix movie, series, anime, dorama, or episode URL.
func (c *Client) GetByURL(ctx context.Context, rawURL string, opts ResolveOptions) (*WorkDetails, error) {
	kind, slug, err := ParseCoflixURL(rawURL)
	if err != nil {
		return nil, err
	}

	if kind == "episode" {
		ep, err := c.GetEpisodeBySlug(ctx, slug)
		if err != nil {
			return nil, err
		}
		if ep.Serie == nil || ep.Serie.URL.Slug == "" {
			return nil, fmt.Errorf("episode %q did not include parent series metadata", slug)
		}
		work, err := c.GetContentBySlug(ctx, "series", ep.Serie.URL.Slug)
		if err != nil {
			return nil, err
		}
		epOpts := opts
		epOpts.SeasonFilter = strconv.Itoa(ep.Season)
		epOpts.EpisodeFilter = ep.Number
		if err := c.EnrichWork(ctx, work, epOpts); err != nil {
			return nil, err
		}
		return work, nil
	}

	work, err := c.GetContentBySlug(ctx, kind, slug)
	if err != nil {
		return nil, err
	}
	if err := c.EnrichWork(ctx, work, opts); err != nil {
		return nil, err
	}
	return work, nil
}

func rankSearchResults(results []SearchResult, query string) []SearchResult {
	q := strings.ToLower(strings.TrimSpace(query))
	if q == "" || len(results) <= 1 {
		return results
	}
	tier := func(r SearchResult) int {
		t := strings.ToLower(r.Title)
		o := strings.ToLower(r.OriginalTitle)
		if t == q || o == q {
			return 0
		}
		if strings.HasPrefix(t, q) || strings.HasPrefix(o, q) {
			return 1
		}
		if strings.Contains(t, q) || strings.Contains(o, q) {
			return 2
		}
		return 3
	}
	ranked := make([]SearchResult, len(results))
	copy(ranked, results)
	sort.SliceStable(ranked, func(i, j int) bool {
		return tier(ranked[i]) < tier(ranked[j])
	})
	return ranked
}

// --- CLI Entry Point ---

func main() {
	cfg := loadConfig()

	var (
		flagURL         = flag.String("url", "", "Coflix URL of a movie, series, anime, dorama, or episode (e.g. https://coflix.red/film/dune-troisieme-partie/)")
		flagQuery       = flag.String("query", "", "Search movie/series by name")
		flagSearchOnly  = flag.Bool("search-only", false, "Return the search results list without resolving streaming servers")
		flagTypes       = flag.String("types", "movies,series,animes,doramas", "Comma-separated content types for search: movies,series,animes,doramas")
		flagPick        = flag.Int("pick", 1, "1-based index of the search result to resolve when using -query")
		flagSeason      = flag.String("season", "all", "For series/animes/doramas: 'all', a season number (e.g. '1'), or 'none' (metadata only)")
		flagEpisode     = flag.Int("episode", 0, "Optional episode number to resolve within the selected season(s) (0 = all episodes in selected season)")
		flagOnlyDirect  = flag.Bool("only-direct", false, "Only call /play for servers flagged direct=true (faster, skips iframe embed URLs)")
		flagNoServers   = flag.Bool("no-servers", false, "Fetch metadata and season/episode lists without calling /resolve")
		flagMaxPages    = flag.Int("max-pages", 5, "Maximum search pages to fetch with -search-only (0 = all pages)")
		flagDelayMs     = flag.Int("delay-ms", int(cfg.Delay/time.Millisecond), "Delay in milliseconds between HTTP requests")
		flagMaxRequests = flag.Int("max-requests", cfg.MaxRequests, "Maximum HTTP requests allowed in one run")
	)
	flag.Parse()

	if *flagDelayMs >= 0 {
		cfg.Delay = time.Duration(*flagDelayMs) * time.Millisecond
	}
	if *flagMaxRequests > 0 {
		cfg.MaxRequests = *flagMaxRequests
	}

	client, err := NewClient(cfg)
	if err != nil {
		fmt.Fprintf(os.Stderr, "error: %v\n", err)
		os.Exit(1)
	}

	ctx := context.Background()
	resolveOpts := ResolveOptions{
		SeasonFilter:   *flagSeason,
		EpisodeFilter:  *flagEpisode,
		OnlyDirect:     *flagOnlyDirect,
		SkipAllServers: *flagNoServers,
	}

	var output any

	switch {
	case strings.TrimSpace(*flagURL) != "":
		work, err := client.GetByURL(ctx, *flagURL, resolveOpts)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		output = work

	case strings.TrimSpace(*flagQuery) != "" && *flagSearchOnly:
		res, err := client.SearchAll(ctx, *flagQuery, SearchOptions{
			Types:   *flagTypes,
			PerPage: 20,
		}, *flagMaxPages)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		fmt.Fprintf(os.Stderr, "[coflix] search %q returned %d/%d items across %d page(s)\n", res.Query, len(res.Results), res.Total, res.TotalPages)
		output = res.Results

	case strings.TrimSpace(*flagQuery) != "":
		res, err := client.Search(ctx, *flagQuery, SearchOptions{
			Types:   *flagTypes,
			Page:    1,
			PerPage: 20,
		})
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		if len(res.Results) == 0 {
			fmt.Fprintf(os.Stderr, "error: no results found for %q\n", *flagQuery)
			os.Exit(1)
		}
		ranked := rankSearchResults(res.Results, *flagQuery)
		idx := *flagPick - 1
		if idx < 0 || idx >= len(ranked) {
			fmt.Fprintf(os.Stderr, "error: -pick %d out of range (got %d results)\n", *flagPick, len(ranked))
			os.Exit(1)
		}
		chosen := ranked[idx]
		fmt.Fprintf(os.Stderr, "[coflix] matched %q (%s, %s) from %d total results\n", chosen.Title, chosen.Type, chosen.URL, res.Total)
		work, err := client.GetContentBySlug(ctx, chosen.Type, chosen.Slug)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		if err := client.EnrichWork(ctx, work, resolveOpts); err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		output = work

	default:
		// Default zero-flag run: search for "dune" and resolve the top movie with all streaming servers.
		fmt.Fprintf(os.Stderr, "[coflix] running default example: search 'dune' and resolve top movie + all servers\n")
		res, err := client.Search(ctx, "dune", SearchOptions{
			Types:   "movies",
			Page:    1,
			PerPage: 10,
		})
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		if len(res.Results) == 0 {
			fmt.Fprintf(os.Stderr, "error: default search returned 0 results\n")
			os.Exit(1)
		}
		chosen := res.Results[0]
		work, err := client.GetContentBySlug(ctx, chosen.Type, chosen.Slug)
		if err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		if err := client.EnrichWork(ctx, work, resolveOpts); err != nil {
			fmt.Fprintf(os.Stderr, "error: %v\n", err)
			os.Exit(1)
		}
		output = work
	}

	enc := json.NewEncoder(os.Stdout)
	enc.SetIndent("", "  ")
	enc.SetEscapeHTML(false)
	if err := enc.Encode(output); err != nil {
		fmt.Fprintf(os.Stderr, "error encoding JSON: %v\n", err)
		os.Exit(1)
	}
}
