<div align="center">

<sub><a href="README.md">English</a> &nbsp;·&nbsp; <a href="README.fr.md">Français</a> &nbsp;·&nbsp; <strong>Русский</strong></sub>

<br /><br />

<img src="src-tauri/icons/128x128@2x.png" alt="DOWN+" width="84" height="84" />

# DOWN+

### Скачивайте. Конвертируйте. Мгновенно.

<p>
  <a href="https://github.com/enzoenbrrr/down-plus/releases/latest">
    <img src="https://img.shields.io/badge/%D0%A1%D0%BA%D0%B0%D1%87%D0%B0%D1%82%D1%8C-Windows%2010%2F11-ffce89?style=for-the-badge&logo=windows&logoColor=0b0b0b&labelColor=141414" alt="Скачать для Windows" />
  </a>
  &nbsp;
  <a href="https://github.com/enzoenbrrr/down-plus/releases">
    <img src="https://img.shields.io/badge/%D0%92%D0%B5%D1%80%D1%81%D0%B8%D1%8F-v27.0.0--beta-141414?style=for-the-badge&labelColor=1e1e1e" alt="Версия v27.0.0-beta" />
  </a>
</p>

<br />

<img src="docs/screenshots/ru/hero.png" alt="Главный экран DOWN+ — матовое стекло и интерактивный фон" width="100%" />

</div>

<br />

---

<br />

<div align="center">

## Создано для главного.

<br />

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>1 000+ сайтов</strong>
      <br /><br />
      <sub>YouTube, Instagram, TikTok, HLS/M3U8, Sharecloudy и многие другие.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Встроенный конвертер</strong>
      <br /><br />
      <sub>Перетащите файл в поле ввода или нажмите <code>+</code>. На базе FFmpeg.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Мгновенное превью</strong>
      <br /><br />
      <sub>Автоопределение реального качества вплоть до 8K&nbsp;/&nbsp;60&nbsp;к/с.</sub>
      <br /><br />
    </td>
  </tr>
  <tr>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Обложки везде</strong>
      <br /><br />
      <sub>Миниатюра или постер встраивается во все видео- и аудиоформаты.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Плавно и легко</strong>
      <br /><br />
      <sub>Интерфейс матового стекла, плавная прокрутка без отскока, ~3 МБ.</sub>
      <br /><br />
    </td>
    <td width="33%" align="center" valign="top">
      <br />
      <strong>Без мусора</strong>
      <br /><br />
      <sub>Изолированная временная папка очищается автоматически при отмене.</sub>
      <br /><br />
    </td>
  </tr>
</table>

</div>

<br />

---

<br />

<div align="center">

### Превью в реальном времени
<sub>Вставьте ссылку — или нажмите ПКМ в поле ввода. Доступные разрешения появятся сразу.</sub>

<br />

<img src="docs/screenshots/ru/preview.png" alt="Мгновенное превью медиа над полем ввода" width="720" />

<br /><br />

### Живые карточки
<sub>Каждая карточка подстраивается под двухцветную палитру обложки и подсвечивается при наведении.</sub>

<br />

<img src="docs/screenshots/ru/downloads.png" alt="Активные загрузки с градиентными карточками и неоновой подсветкой" width="800" />

<br /><br />

### Минималистичный контроль
<sub>Язык (RU / EN / FR), форматы по умолчанию, многопоточность, cookies анти-403 и обновления в 1 клик.</sub>

<br />

<img src="docs/screenshots/ru/settings.png" alt="Минималистичные настройки и списки из матового стекла" width="800" />

</div>

<br />

---

<br />

## Установка

1. Скачайте [**`DOWN-plus_27.0.0-beta_x64-setup.exe`**](https://github.com/enzoenbrrr/down-plus/releases/latest) *(Windows 10/11 — ~3,5 МБ, без прав администратора)*.
2. Запустите установщик *(если появится SmartScreen: **Подробнее → Выполнить в любом случае**)*.
3. При первом запуске DOWN+ установит `yt-dlp`, `FFmpeg` и `Deno` **в один клик**, если их нет на ПК.

<br />

## Форматы

| Тип | Доступные форматы |
| :--- | :--- |
| **Видео** | `MP4` · `MKV` · `MOV` · `WEBM` *(до 8K / 60 к/с)* |
| **Аудио** | `MP3` · `M4A` · `OPUS` · `FLAC` · `WAV` *(до 320 kbps и Lossless)* |

<br />

<details>
<summary><sub>Сборка из исходного кода</sub></summary>

```powershell
npm install
npm run tauri:dev      # Разработка
npm run tauri:release  # Подписанный установщик Windows
```

</details>

<br />

<div align="center">
  <sub>Tauri · Rust · React · yt-dlp · FFmpeg</sub>
</div>
