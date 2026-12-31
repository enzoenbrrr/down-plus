import type { AppLanguage } from "../types/kino";

export function formatCompactCount(
  count: number | null,
  lang: AppLanguage = "fr"
): string | null {
  if (count === null || count === undefined || Number.isNaN(count)) return null;
  const decimalSep = lang === "en" ? "." : ",";
  const fmt = (n: number) =>
    n.toFixed(1).replace(".", decimalSep).replace(`${decimalSep}0`, "");

  if (count >= 1_000_000_000) {
    const unit = lang === "ru" ? " млрд" : lang === "en" ? "B" : " Md";
    return `${fmt(count / 1_000_000_000)}${unit}`;
  }
  if (count >= 1_000_000) {
    const unit = lang === "ru" ? " млн" : lang === "en" ? "M" : " M";
    return `${fmt(count / 1_000_000)}${unit}`;
  }
  if (count >= 1_000) {
    const val = count >= 100_000 ? Math.round(count / 1_000).toString() : fmt(count / 1_000);
    const unit = lang === "ru" ? " тыс." : lang === "en" ? "K" : " K";
    return `${val}${unit}`;
  }
  const locale = lang === "ru" ? "ru-RU" : lang === "en" ? "en-US" : "fr-FR";
  return count.toLocaleString(locale);
}

export function formatDuration(
  seconds: number | null,
  lang: AppLanguage = "fr"
): string | null {
  if (seconds === null || seconds === undefined || !Number.isFinite(seconds) || seconds <= 0) {
    return null;
  }
  const total = Math.round(seconds);
  const hours = Math.floor(total / 3600);
  const mins = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const h = lang === "ru" ? "ч" : "h";
  const m = lang === "ru" ? "м" : "m";
  const s = lang === "ru" ? "с" : "s";
  if (hours > 0) {
    return `${hours}${h} ${mins.toString().padStart(2, "0")}${m}`;
  }
  if (mins > 0) {
    return `${mins}${m} ${secs.toString().padStart(2, "0")}${s}`;
  }
  return `${secs}${s}`;
}

export function formatFileSize(
  bytes: number | null,
  lang: AppLanguage = "fr"
): string | null {
  if (!bytes || bytes <= 0) return null;
  const units =
    lang === "ru"
      ? ["Б", "КБ", "МБ", "ГБ"]
      : lang === "en"
        ? ["B", "KB", "MB", "GB"]
        : ["o", "Ko", "Mo", "Go"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  const formatted = value.toFixed(idx === 0 ? 0 : 1);
  return `${lang === "en" ? formatted : formatted.replace(".", ",")} ${units[idx]}`;
}

/** Localizes internal FPS strings like "60 IPS" or "Max" for display without mutating stored values. */
export function formatFpsLabel(raw: string, lang: AppLanguage = "fr"): string {
  if (raw === "Max") {
    return lang === "ru" ? "Макс" : "Max";
  }
  if (lang === "en") return raw.replace(/\bIPS\b/g, "FPS");
  if (lang === "ru") return raw.replace(/\bIPS\b/g, "к/с");
  return raw;
}

/** Localizes internal quality strings like "Max" or "Originale" for display. */
export function formatQualityLabel(raw: string, lang: AppLanguage = "fr"): string {
  if (raw === "Max") return lang === "ru" ? "Макс" : "Max";
  if (raw === "Originale") {
    return lang === "ru" ? "Оригинал" : lang === "en" ? "Original" : "Originale";
  }
  if (raw === "Lossless") {
    return lang === "ru" ? "Без потерь" : "Lossless";
  }
  return raw;
}

/** Localizes backend French status/stage strings into the active UI language. */
export function localizeStageLabel(
  raw: string | null | undefined,
  lang: AppLanguage = "fr"
): string | null {
  if (!raw) return null;

  // Normalize verbose legacy cancellation strings saved in history across all languages
  if (raw === "Annulé (fichiers temporaires nettoyés)" || raw === "Annulé") {
    return lang === "en" ? "Cancelled" : lang === "ru" ? "Отменено" : "Annulé";
  }
  if (
    raw === "Interrompu lors de la fermeture (nettoyé)" ||
    raw === "Interrompu lors de la fermeture" ||
    raw === "Interrompu"
  ) {
    return lang === "en" ? "Interrupted" : lang === "ru" ? "Прервано" : "Interrompu";
  }

  if (lang === "fr") return raw;

  const exact: Record<string, { en: string; ru: string }> = {
    "Téléchargement...": { en: "Downloading...", ru: "Загрузка..." },
    "Téléchargement HTTP rapide...": {
      en: "Fast HTTP download...",
      ru: "Быстрая HTTP-загрузка...",
    },
    "Téléchargement HLS natif...": {
      en: "Native HLS download...",
      ru: "Быстрая HLS-загрузка...",
    },
    "Assemblage FFmpeg...": {
      en: "FFmpeg muxing...",
      ru: "Сборка FFmpeg...",
    },
    "En attente...": { en: "Queued...", ru: "В очереди..." },
    "En attente dans la file...": {
      en: "Waiting in queue...",
      ru: "Ожидание в очереди...",
    },
    "Démarrage du téléchargement...": {
      en: "Starting download...",
      ru: "Запуск загрузки...",
    },
    "Résolution du lecteur Coflix...": {
      en: "Resolving Coflix server...",
      ru: "Поиск потока Coflix...",
    },
    "Renouvellement du flux Coflix...": {
      en: "Refreshing Coflix stream...",
      ru: "Обновление потока Coflix...",
    },
    "Extraction du flux Sharecloudy...": {
      en: "Extracting Sharecloudy stream...",
      ru: "Извлечение потока Sharecloudy...",
    },
    "Actualisation du flux YouTube...": {
      en: "Refreshing YouTube stream...",
      ru: "Обновление потока YouTube...",
    },
    "Analyse du média...": { en: "Analyzing media...", ru: "Анализ медиа..." },
    "Analyse du fichier local...": {
      en: "Analyzing local file...",
      ru: "Анализ локального файла...",
    },
    "Encodage FFmpeg...": { en: "FFmpeg encoding...", ru: "Кодирование FFmpeg..." },
    "Intégration de la miniature...": {
      en: "Embedding cover art...",
      ru: "Встраивание обложки...",
    },
    "Téléchargement direct FFmpeg (HLS)...": {
      en: "Direct FFmpeg download (HLS)...",
      ru: "Прямая загрузка FFmpeg (HLS)...",
    },
    "Contournement 403 YouTube...": {
      en: "Bypassing YouTube 403...",
      ru: "Обход ошибки 403 YouTube...",
    },
    "Erreur 403 détectée — purge du cache et nouvel essai...": {
      en: "403 detected — clearing cache and retrying...",
      ru: "Ошибка 403 — очистка кэша и повтор...",
    },
  };

  const hit = exact[raw];
  if (hit) return hit[lang];

  const remuxMatch = raw.match(/^Remuxage rapide en (.+)\.\.\.$/);
  if (remuxMatch) {
    return lang === "ru"
      ? `Быстрая переупаковка в ${remuxMatch[1]}...`
      : `Fast remux to ${remuxMatch[1]}...`;
  }
  const convMatch = raw.match(/^Conversion en (.+)\.\.\.$/);
  if (convMatch) {
    return lang === "ru"
      ? `Конвертация в ${convMatch[1]}...`
      : `Converting to ${convMatch[1]}...`;
  }
  const reencMatch = raw.match(/^Ré-encodage en (.+)\.\.\.$/);
  if (reencMatch) {
    return lang === "ru"
      ? `Перекодирование в ${reencMatch[1]}...`
      : `Re-encoding to ${reencMatch[1]}...`;
  }

  return raw;
}

export function isActiveStatus(status: string): boolean {
  return (
    status === "queued" ||
    status === "fetching_info" ||
    status === "downloading" ||
    status === "encoding"
  );
}
