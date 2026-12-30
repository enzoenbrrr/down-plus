<div align="center">

<sub><strong>English</strong> &nbsp;·&nbsp; <a href="README.fr.md">Français</a> &nbsp;·&nbsp; <a href="README.ru.md">Русский</a></sub>

<br /><br />

<img src="src-tauri/icons/128x128@2x.png" alt="DOWN+" width="84" height="84" />

# DOWN+

### Download. Convert. Instantly.

<p>
  <a href="https://github.com/enzoenbrrr/down-plus/releases/latest">
    <img src="https://img.shields.io/badge/Download-Windows%2010%2F11-ffce89?style=for-the-badge&logo=windows&logoColor=0b0b0b&labelColor=141414" alt="Download for Windows" />
  </a>
  &nbsp;
  <a href="https://github.com/enzoenbrrr/down-plus/releases">
    <img src="https://img.shields.io/badge/Release-v27.0.0--beta-141414?style=for-the-badge&labelColor=1e1e1e" alt="Release v27.0.0-beta" />
  </a>
</p>

<br />

<img src="docs/screenshots/hero.png" alt="DOWN+ Home — frosted glass design and reactive backdrop" width="100%" />

</div>

<br />

---

<br />

<div align="center">

## Built for what matters.

<br />

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>1,000+ sites</strong>
      <br /><br />
      <sub>YouTube, Instagram, TikTok, HLS/M3U8, Sharecloudy, and more.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Built-in converter</strong>
      <br /><br />
      <sub>Drop media right into the input or click <code>+</code>. Powered by FFmpeg.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Instant preview</strong>
      <br /><br />
      <sub>Auto-detects real available qualities up to 8K&nbsp;/&nbsp;60&nbsp;FPS.</sub>
      <br /><br />
    </td>
  </tr>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Cover art everywhere</strong>
      <br /><br />
      <sub>Thumbnails and posters embedded in every video and audio format.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Fast &amp; light</strong>
      <br /><br />
      <sub>Frosted glass UI, smooth bounce-free scroll, ~3 MB installer.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Zero clutter</strong>
      <br /><br />
      <sub>Isolated temp workspace cleaned automatically if cancelled.</sub>
      <br /><br />
    </td>
  </tr>
</table>

</div>

<br />

---

<br />

<div align="center">

### Live preview
<sub>Paste a link — or right-click the input. Real resolutions appear immediately.</sub>

<br />

<img src="docs/screenshots/preview.png" alt="Instant media preview card above the input" width="720" />

<br /><br />

### Adaptive cards
<sub>Every card blends the two dominant colors of its thumbnail and glows on hover.</sub>

<br />

<img src="docs/screenshots/downloads.png" alt="Active downloads with tinted cards and bicolor hover glow" width="800" />

<br /><br />

### Minimal control
<sub>Language (EN / FR / RU), default formats, multi-threading, anti-403 cookies, and one-click updates.</sub>

<br />

<img src="docs/screenshots/settings.png" alt="Clean settings with frosted glass dropdowns" width="800" />

</div>

<br />

---

<br />

## Installation

1. Download [**`DOWN-plus_27.0.0-beta_x64-setup.exe`**](https://github.com/enzoenbrrr/down-plus/releases/latest) *(Windows 10/11 — ~3.5 MB, no admin required)*.
2. Run the installer *(if SmartScreen appears: **More info → Run anyway**)*.
3. On first launch, DOWN+ installs `yt-dlp`, `FFmpeg`, and `Deno` **in one click** if missing.

<br />

## Formats

| Type | Supported formats |
| :--- | :--- |
| **Video** | `MP4` · `MKV` · `MOV` · `WEBM` *(up to 8K / 60 FPS)* |
| **Audio** | `MP3` · `M4A` · `OPUS` · `FLAC` · `WAV` *(up to 320 kbps & Lossless)* |

<br />

<details>
<summary><sub>Build from source</sub></summary>

```powershell
npm install
npm run tauri:dev      # Development
npm run tauri:release  # Signed Windows installer
```

</details>

<br />

<div align="center">
  <sub>Tauri · Rust · React · yt-dlp · FFmpeg</sub>
</div>
