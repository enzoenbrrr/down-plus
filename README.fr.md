<div align="center">

<sub><a href="README.md">English</a> &nbsp;·&nbsp; <strong>Français</strong> &nbsp;·&nbsp; <a href="README.ru.md">Русский</a></sub>

<br /><br />

<img src="src-tauri/icons/128x128@2x.png" alt="DOWN+" width="84" height="84" />

# DOWN+

### Téléchargez. Convertissez. Instantanément.

<p>
  <a href="https://github.com/enzoenbrrr/down-plus/releases/latest">
    <img src="https://img.shields.io/badge/T%C3%A9l%C3%A9charger-Windows%2010%2F11-ffce89?style=for-the-badge&logo=windows&logoColor=0b0b0b&labelColor=141414" alt="Télécharger pour Windows" />
  </a>
  &nbsp;
  <a href="https://github.com/enzoenbrrr/down-plus/releases">
    <img src="https://img.shields.io/badge/B%C3%AAta-v26.12.26--beta.5-141414?style=for-the-badge&labelColor=1e1e1e" alt="Version Bêta" />
  </a>
</p>

<br />

<img src="docs/screenshots/fr/hero.png" alt="Accueil DOWN+ — design verre dépoli et fond réactif" width="100%" />

</div>

<br />

---

<br />

<div align="center">

## Pensé pour aller à l'essentiel.

<br />

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>+1 000 sites</strong>
      <br /><br />
      <sub>YouTube, Instagram, TikTok, HLS/M3U8, Sharecloudy et bien plus.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Convertisseur intégré</strong>
      <br /><br />
      <sub>Glissez un média dans l'input ou cliquez sur <code>+</code>. Propulsé par FFmpeg.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Aperçu instantané</strong>
      <br /><br />
      <sub>Détection automatique des vraies qualités jusqu'en 8K&nbsp;/&nbsp;60&nbsp;IPS.</sub>
      <br /><br />
    </td>
  </tr>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Pochettes partout</strong>
      <br /><br />
      <sub>Miniature ou affiche intégrée dans tous les formats vidéo et audio.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Fluide &amp; léger</strong>
      <br /><br />
      <sub>Interface verre dépoli, scroll smooth sans rebond, ~3 Mo à l'installation.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Zéro résidu</strong>
      <br /><br />
      <sub>Espace temporaire isolé nettoyé automatiquement en cas d'annulation.</sub>
      <br /><br />
    </td>
  </tr>
</table>

</div>

<br />

---

<br />

<div align="center">

### Aperçu en direct
<sub>Collez un lien — ou clic droit dans l'input. Les vraies résolutions apparaissent aussitôt.</sub>

<br />

<img src="docs/screenshots/fr/preview.png" alt="Aperçu instantané du média au-dessus de l'input" width="720" />

<br /><br />

### Cartes vivantes
<sub>Chaque carte adopte la palette bicolore de sa miniature et s'illumine au survol.</sub>

<br />

<img src="docs/screenshots/fr/downloads.png" alt="Téléchargements en cours avec cartes teintées et halo néon" width="800" />

<br /><br />

### Contrôle minimaliste
<sub>Langue (FR / EN / RU), formats par défaut, multi-threading, cookies anti-403 et mises à jour en un clic.</sub>

<br />

<img src="docs/screenshots/fr/settings.png" alt="Paramètres épurés et menus déroulants en verre dépoli" width="800" />

</div>

<br />

---

<br />

## Installation

1. Téléchargez [**`DOWN-plus_26.12.26-beta.5_x64-setup.exe`**](https://github.com/enzoenbrrr/down-plus/releases/latest) *(Windows 10/11 — ~3,5 Mo, sans droits admin)*.
2. Lancez l'installateur *(si SmartScreen s'affiche : **Informations complémentaires → Exécuter quand même**)*.
3. Au premier démarrage, DOWN+ installe `yt-dlp`, `FFmpeg` et `Deno` **en un clic** si besoin.

<br />

## Formats

| Type | Formats disponibles |
| :--- | :--- |
| **Vidéo** | `MP4` · `MKV` · `MOV` · `WEBM` *(jusqu'en 8K / 60 IPS)* |
| **Audio** | `MP3` · `M4A` · `OPUS` · `FLAC` · `WAV` *(jusqu'en 320 kbps & Lossless)* |

<br />

<details>
<summary><sub>Compiler depuis les sources</sub></summary>

```powershell
npm install
npm run tauri:dev      # Développement
npm run tauri:release  # Build Windows signé
```

</details>

<br />

<div align="center">
  <sub>Tauri · Rust · React · yt-dlp · FFmpeg</sub>
</div>
