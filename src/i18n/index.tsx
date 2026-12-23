import { createContext, useContext, useEffect, useMemo, type ReactNode } from "react";
import type { AppLanguage } from "../types/kino";
import { TRANSLATIONS, type Translations } from "./translations";

export const LANGUAGE_STORAGE_KEY = "downplus-lang";

export function normalizeLanguage(raw?: string | null): AppLanguage {
  const lower = (raw ?? "").trim().toLowerCase();
  if (lower.startsWith("en")) return "en";
  if (lower.startsWith("ru")) return "ru";
  return "fr";
}

export function getInitialLanguage(): AppLanguage {
  if (typeof window !== "undefined") {
    const param = new URLSearchParams(window.location.search).get("lang");
    if (param) return normalizeLanguage(param);
    try {
      const stored = localStorage.getItem(LANGUAGE_STORAGE_KEY);
      if (stored) return normalizeLanguage(stored);
    } catch {
      // Ignore storage access errors
    }
  }
  return "fr";
}

interface I18nContextValue {
  lang: AppLanguage;
  t: Translations;
}

const I18nContext = createContext<I18nContextValue>({
  lang: "fr",
  t: TRANSLATIONS.fr,
});

export function I18nProvider({
  lang,
  children,
}: {
  lang: AppLanguage;
  children: ReactNode;
}) {
  useEffect(() => {
    document.documentElement.lang = lang;
    try {
      localStorage.setItem(LANGUAGE_STORAGE_KEY, lang);
    } catch {
      // Ignore storage errors
    }
  }, [lang]);

  const value = useMemo<I18nContextValue>(
    () => ({ lang, t: TRANSLATIONS[lang] }),
    [lang]
  );

  return <I18nContext.Provider value={value}>{children}</I18nContext.Provider>;
}

export function useI18n(): I18nContextValue {
  return useContext(I18nContext);
}
