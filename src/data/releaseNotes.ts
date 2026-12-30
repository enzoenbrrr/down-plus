import type { UiIconName } from "../components/UiIcon";
import type { AppLanguage } from "../types/kino";

export interface ReleaseHighlight {
  icon: UiIconName;
  title: string;
  description: string;
}

export interface LocalizedReleaseContent {
  headline: string;
  date: string;
  ctaLabel: string;
  closeAria: string;
  highlights: ReleaseHighlight[];
}

export interface ReleaseNoteEntry {
  /** Version identifier without leading "v" (e.g. "27.0.0-beta"). */
  version: string;
  content: Record<AppLanguage, LocalizedReleaseContent>;
}

/**
 * Versioned "What's New" entries (newest first).
 * Add a new entry at the top of this array for every future DOWN+ release:
 * users updating to that version will see the full-screen overview once on launch.
 */
export const RELEASE_NOTES: ReleaseNoteEntry[] = [
  {
    version: "27.0.0-beta",
    content: {
      fr: {
        headline: "Nouveautés",
        date: "30 décembre 2026",
        ctaLabel: "Découvrir",
        closeAria: "Fermer les nouveautés",
        highlights: [
          {
            icon: "film",
            title: "Coflix natif",
            description:
              "Collez un lien de film, série ou animé Coflix pour afficher directement sa fiche et ses lecteurs.",
          },
          {
            icon: "layers",
            title: "Saisons et épisodes",
            description:
              "Parcourez chaque saison dans une vue agrandie et sélectionnez les épisodes en un clic.",
          },
          {
            icon: "play-alt",
            title: "Lecteur au choix",
            description:
              "Choisissez un lecteur différent par épisode ou appliquez une préférence à toute la série.",
          },
          {
            icon: "list-check",
            title: "File d’attente 1 à 1",
            description:
              "Les épisodes lancés ensemble se téléchargent automatiquement un par un à pleine vitesse.",
          },
        ],
      },
      en: {
        headline: "What’s new",
        date: "December 30, 2026",
        ctaLabel: "Explore",
        closeAria: "Close release notes",
        highlights: [
          {
            icon: "film",
            title: "Native Coflix",
            description:
              "Paste any Coflix movie, series, or anime link to load its details and players right away.",
          },
          {
            icon: "layers",
            title: "Seasons & episodes",
            description:
              "Browse every season in an expanded view and pick the episodes you want in one click.",
          },
          {
            icon: "play-alt",
            title: "Player per episode",
            description:
              "Pick a specific player for each episode, or set one default across the entire series.",
          },
          {
            icon: "list-check",
            title: "One-by-one queue",
            description:
              "Selected episodes download automatically one after another at full speed.",
          },
        ],
      },
      ru: {
        headline: "Что нового",
        date: "30 декабря 2026",
        ctaLabel: "Начать",
        closeAria: "Закрыть список изменений",
        highlights: [
          {
            icon: "film",
            title: "Нативный Coflix",
            description:
              "Вставьте ссылку на фильм, сериал или аниме Coflix — карточка и плееры загрузятся сразу.",
          },
          {
            icon: "layers",
            title: "Сезоны и серии",
            description:
              "Переключайтесь между сезонами в расширенном окне и отмечайте нужные серии в один клик.",
          },
          {
            icon: "play-alt",
            title: "Выбор плеера",
            description:
              "Выбирайте отдельный плеер для каждой серии или задайте предпочтение для всего сериала.",
          },
          {
            icon: "list-check",
            title: "Очередь 1 за 1",
            description:
              "Выбранные эпизоды автоматически скачиваются по очереди на максимальной скорости.",
          },
        ],
      },
    },
  },
];

export function normalizeReleaseVersion(version: string): string {
  return version.trim().replace(/^v/i, "");
}

export function getReleaseNoteForVersion(version: string): ReleaseNoteEntry | null {
  const clean = normalizeReleaseVersion(version);
  return (
    RELEASE_NOTES.find((entry) => normalizeReleaseVersion(entry.version) === clean) ??
    RELEASE_NOTES[0] ??
    null
  );
}
