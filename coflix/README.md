# Coflix Go API Client

Pure standard-library Go client (`api_client.go`) for searching movies, series, animes, and doramas on `https://coflix.red/`, retrieving full work metadata, and resolving all available streaming servers (including M3U8/HLS links and audio/subtitle languages) for movies and series episodes.

## Features

- **Zero external dependencies**: uses only the Go standard library (`net/http`, `net/http/cookiejar`, `encoding/json`, `net`, etc.).
- **Search by name or fetch by URL**:
  - Search the Coflix catalog via `GET /wp-json/coflix/v1/content?search=...` with full pagination (`X-WP-Total` / `X-WP-TotalPages`).
  - Fetch directly from any Coflix URL (`/film/<slug>/`, `/serie/<slug>/`, `/anime/<slug>/`, `/drames/<slug>/`, or `/episode/<slug>/`).
- **Complete metadata**: poster (`poster`), backdrop (`backdrop`), title (`title`), original title (`original_title`), duration (`duration_seconds` / `duration` when provided by the API), release date/year, rating, genres, cast, description, season count (`season_count`), episode count (`episode_count`), and external download mirrors.
- **All streaming servers + M3U8/HLS + languages**:
  - Calls `GET /wp-json/coflix/v1/resolve` (with automatic retry when the server responds `{"pending": true}`) to obtain the full server list (`src=1` and `src=2`), runtime, and the default active stream.
  - Calls `GET /wp-json/coflix/v1/play?k=<key>&i=<i>` for every remaining server (with automatic stale-key refresh) to extract direct M3U8/HLS URLs (`hls_url`), Coflix HLS proxy URLs (`hls_proxy_url`), upstream referers (`referer`), direct MP4 URLs (`stream_url`), or iframe embed URLs (`embed_url`), along with each server's language (`VF`, `VFF`, `VFQ`, `VOSTFR`, `VO`, etc.).
- **Series season & episode selection**:
  - Choose `-season all` (all seasons), `-season <N>` (a specific season, e.g., `-season 1`), or `-season none` (metadata and season/episode index without resolving servers), plus optional `-episode <E>`.
  - Automatically looks up each season's WordPress episode IDs via `GET /wp-json/apiflix/v1/series/<post_id>/<season>` so `tid=<episode_id>` is passed to `/resolve`, unlocking both `src=1` and `src=2` server groups.
- **DNS fallback**: if the system DNS resolver returns a loopback address (`127.0.0.1` / `::1`) or fails, the client resolves via `COFLIX_DNS_SERVER` (default `1.1.1.1:53`) with an HTTPS DNS-over-HTTPS fallback to `1.1.1.1`.

## Configuration (`.env`)

Configuration is loaded from `.env` in the same directory as `api_client.go` (environment variables only fill in keys not set in `.env`). See `.env.example`:

```dotenv
COFLIX_BASE_URL=https://coflix.red
COFLIX_DNS_SERVER=1.1.1.1:53
COFLIX_USER_AGENT=api-client/1.0
COFLIX_DELAY_MS=300
COFLIX_MAX_REQUESTS=300
COFLIX_TIMEOUT_SEC=20
```

No login, cookies, or API keys are required for public catalog and stream resolution endpoints.

## Usage

All JSON output is written to **stdout**; progress logs, totals, and warnings are written to **stderr**.

### Default example (zero flags)

Searches for `"dune"` in movies and resolves the top match with all streaming servers:

```bash
go run api_client.go
```

### Search by name (list only)

```bash
go run api_client.go -query "dune" -search-only
go run api_client.go -query "star" -search-only -types movies,series -max-pages 3
```

### Search by name and resolve a movie or series

```bash
# Movie by name
go run api_client.go -query "dune" -types movies

# Series by name, resolving Season 1 only
go run api_client.go -query "lupin" -types series -season 1

# Series by name, resolving all seasons (raise -max-requests for large series)
go run api_client.go -query "lupin" -types series -season all -max-requests 600
```

### Fetch by Coflix URL

```bash
# Movie URL
go run api_client.go -url "https://coflix.red/film/dune-troisieme-partie/"

# Series URL — specific season
go run api_client.go -url "https://coflix.red/serie/lupin-2025/" -season 2

# Series URL — specific season and episode
go run api_client.go -url "https://coflix.red/serie/lupin-2025/" -season 1 -episode 1

# Series URL — all seasons, direct HLS/MP4 servers only (faster)
go run api_client.go -url "https://coflix.red/serie/lupin-2025/" -season all -only-direct

# Series URL — metadata + full season/episode list without calling /resolve
go run api_client.go -url "https://coflix.red/serie/lupin-2025/" -season none

# Single episode URL directly
go run api_client.go -url "https://coflix.red/episode/lupin-1x1/"

# Anime or dorama URL
go run api_client.go -url "https://coflix.red/anime/a-will-eternal/" -season 1 -episode 1
go run api_client.go -url "https://coflix.red/drames/gate24-the-border/" -season none
```

### CLI Flags

| Flag | Default | Description |
|------|---------|-------------|
| `-url` | `""` | Coflix URL of a movie, series, anime, dorama, or episode |
| `-query` | `""` | Search query by name |
| `-search-only` | `false` | Return only the JSON list of search results |
| `-types` | `movies,series,animes,doramas` | Comma-separated content types to search |
| `-pick` | `1` | 1-based result index to resolve when using `-query` (ranked by title relevance) |
| `-season` | `all` | For series/animes/doramas: `all`, a season number (e.g. `1`), or `none` |
| `-episode` | `0` | Optional episode number filter within the selected season(s) (`0` = all episodes) |
| `-only-direct` | `false` | Only call `/play` for servers marked `direct: true` |
| `-no-servers` | `false` | Skip `/resolve` and return metadata only |
| `-max-pages` | `5` | Max pages to fetch with `-search-only` (`0` = all pages) |
| `-delay-ms` | `300` | Delay in milliseconds between HTTP requests (overrides `COFLIX_DELAY_MS`) |
| `-max-requests` | `300` | Max HTTP requests per run (overrides `COFLIX_MAX_REQUESTS`) |

## API Endpoints Discovered

| Method | Endpoint | Purpose |
|--------|----------|---------|
| `GET` | `/wp-json/coflix/v1/content` | Paginated search & catalog listing (`search`, `types`, `page`, `per_page`, `year`). Headers `X-WP-Total` and `X-WP-TotalPages` report totals. |
| `GET` | `/wp-json/coflix/v1/content/{type}/{slug}` | Full work details for `movies`, `series`, `animes`, or `doramas` (including full seasons & episodes list for episodic works). |
| `GET` | `/wp-json/coflix/v1/episodes/{episode_slug}` | Episode metadata and parent series link. |
| `GET` | `/wp-json/apiflix/v1/series/{post_id}/{season}` | Season episode list with WordPress episode `id` (`tid`) values required for `src=2` servers. |
| `GET` | `/wp-json/coflix/v1/resolve` | Resolves streaming server list (`tmdb`, `type`, `year`/`pid` for movies; `tmdb`, `type=tv`, `season`, `episode`, `tid` for episodes), returns `key`, `runtime`, `servers`, `downloads`, and active stream. |
| `GET` | `/wp-json/coflix/v1/play` | Resolves a single server by resolve `k` (key) and `i` (server index) into a direct HLS/MP4 URL or iframe embed URL. |
| `GET` | `/wp-json/coflix/v1/hls` | Coflix's HLS playlist proxy (`u` = upstream `.m3u8` URL, `r` = upstream `Referer`). |

## Field Notes & Caveats

- **Duration (`duration_seconds` / `duration`)**: sourced from the `runtime` field (in seconds) returned by `/wp-json/coflix/v1/resolve`. Coflix returns `runtime` for movies (e.g., `9000` -> `2h30m`), whereas series and episodes do not expose a runtime/duration key anywhere in the API or page markup, so `duration_seconds` and `duration` are omitted for series/episodes.
- **Image URLs (`poster` / `backdrop`)**: Coflix's `/content` endpoint sometimes prefixes `https://image.tmdb.org/t/p/w342` onto an already-complete TMDB URL; the client normalizes this to the valid image URL.
- **M3U8/HLS vs. embed servers**: servers where Coflix's backend resolves a direct HLS stream populate `hls_url` (raw `.m3u8`), `hls_proxy_url` (when proxied via `/wp-json/coflix/v1/hls`), and `referer`. Note that signed M3U8 URLs carry short-lived expiry parameters (`e=...`) and may require the returned `referer` header (or playback through `hls_proxy_url`). Servers that Coflix serves in an iframe populate `embed_url` (`mode: "iframe"`, `stream_type: "embed"`).
- **Non-ASCII slugs**: `/wp-json/coflix/v1/content/{type}/{slug}` enforces an ASCII route pattern `[a-zA-Z0-9\-_]+`, so rare catalog entries with non-ASCII percent-encoded slugs cannot be fetched by that route directly.
- **Large series request budget**: resolving every server for every episode of a multi-season series makes roughly `1 + num_servers` requests per episode. Raise `-max-requests` (or `COFLIX_MAX_REQUESTS`) or pass `-only-direct` when resolving full multi-season series.

## Permission and limits

- **Permission**: reads publicly accessible pages and WordPress REST API endpoints on `https://coflix.red/` with no user account or login; whether you own the site or have its written permission is to confirm before you run it.
- **Terms and robots.txt**: `https://coflix.red/robots.txt` (read 2026-12-30) sets `User-agent: *` with `Allow: /`, `Content-Signal: search=yes,ai-train=no,use=reference`, and `Crawl-delay: 10` (while disallowing specific AI-training crawlers by name). The footer link labeled "Conditions et Politique" points only to `#` and no standalone Terms of Service page was found among the site's published pages; no terms document was read, and you must review any applicable terms yourself before running this client.
- **Pace**: defaults to `300ms` between requests (`COFLIX_DELAY_MS` in `.env` or `-delay-ms`; set to `10000` to match the `Crawl-delay: 10` directive in `robots.txt`) and caps each run at `300` HTTP requests (`COFLIX_MAX_REQUESTS` in `.env` or `-max-requests`), with `-max-pages` defaulting to `5` for `-search-only`.
- **When it stops**: stops immediately and returns an error on HTTP `401` and `403`; on HTTP `429` it waits as long as the `Retry-After` header asks (both seconds and HTTP-date formats supported, or incremental backoff if absent) for up to 3 retries before failing; on `5xx` or network errors it retries up to 3 times with backoff.
- **How it presents itself**: sends `User-Agent: api-client/1.0` by default (configurable via `COFLIX_USER_AGENT` in `.env`).
- **What it changes**: it only reads (HTTP `GET` requests only).
- **Personal data**: returns public film/TV cast and crew names as listed in the catalog; retention and handling of any returned data is to be decided by the user.
