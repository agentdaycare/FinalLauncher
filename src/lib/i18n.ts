import { useSyncExternalStore } from "react";
import { getConfig, setConfig } from "./api";
import { pl, type TranslationKey } from "./locales/pl";
import { en } from "./locales/en";

/** Obsługiwane języki. Nowy język = nowy plik w `locales/` + wpis tutaj; komponenty bez zmian. */
export type Lang = "pl" | "en";

const STORAGE_KEY = "fl_lang"; // cache ostatniego jawnego wyboru; fallback, gdy system nic nie mówi
const PREF_KEY = "fl_lang_pref"; // jawna preferencja: "auto" | "pl" | "en"

const DICTS: Record<Lang, Record<TranslationKey, string>> = { pl, en };

export type { TranslationKey };

// --- Preferencja języka ----------------------------------------------------

/** Jawny wybór użytkownika (`"pl"`/`"en"`) lub `"auto"` — wykrywanie systemowe. */
export type LangPref = "auto" | "pl" | "en";

// --- Store ---------------------------------------------------------------

let current: Lang | null = null; // leniwa inicjalizacja: wykrycie przy 1. użyciu
let pref: LangPref = "auto";
const listeners = new Set<() => void>();

function readPref(): LangPref {
  try {
    const stored = localStorage.getItem(PREF_KEY);
    if (stored === "auto" || stored === "pl" || stored === "en") return stored;
  } catch {
    // brak dostępu do localStorage — ignorujemy
  }
  return "auto";
}

function writePref(next: LangPref): void {
  try {
    localStorage.setItem(PREF_KEY, next);
  } catch {
    // brak dostępu do localStorage — preferencja działa tylko w pamięci
  }
}

function writeLangCache(lang: Lang): void {
  try {
    localStorage.setItem(STORAGE_KEY, lang);
  } catch {
    // brak dostępu do localStorage — brak cache
  }
}

/** Bez wykrycia języka systemowego: cache `fl_lang` (bez nadpisywania "auto"), inaczej `en`. */
function cachedLang(): Lang {
  try {
    const cached = localStorage.getItem(STORAGE_KEY);
    if (cached === "pl" || cached === "en") return cached;
  } catch {
    // brak dostępu do localStorage — ignorujemy
  }
  return "en";
}

/**
 * Wykrywa język systemu (`pl` tylko dla polskiego, w każdym innym przypadku `en`);
 * gdy system nic nie mówi, sięga po cache `fl_lang`. NIE utrwala wyniku.
 */
export function detectLang(): Lang {
  const sys = typeof navigator.language === "string" ? navigator.language.toLowerCase() : null;
  if (sys) return sys.startsWith("pl") ? "pl" : "en";
  return cachedLang();
}

/** Aktualny język (rozwiązany z preferencji przy pierwszym wywołaniu). */
export function getLang(): Lang {
  if (current === null) {
    pref = readPref();
    current = pref === "auto" ? detectLang() : pref;
  }
  return current;
}

/** Preferencja użytkownika (nie rozwiązywany język). */
export function getLangPref(): LangPref {
  if (current === null) getLang(); // leniwa inicjalizacja pref
  return pref;
}

/** Ustawia preferencję, zapisuje localStorage + `set_config` w tle, powiadamia subskrybentów. */
export function setLangPref(next: LangPref): void {
  if (next !== "auto" && next !== "pl" && next !== "en") return;
  pref = next;
  writePref(next);
  if (next !== "auto") writeLangCache(next); // cache jawnego wyboru; "auto" go nie rusza
  void setConfig({ lang: next }).then((ok) => {
    if (!ok) console.warn("[i18n] set_config(lang) nie powiódł się — zapisano tylko lokalnie");
  });
  current = next === "auto" ? detectLang() : next;
  listeners.forEach((fn) => fn());
}

/** Czyta preferencję z configu (`lang`); błąd/brak/nieznana wartość → `"auto"`. */
export async function loadLangPref(): Promise<void> {
  let value: unknown;
  try {
    value = (await getConfig())["lang"];
  } catch {
    value = undefined;
  }
  const next: LangPref =
    value === "auto" || value === "pl" || value === "en" ? value : "auto";
  const target = next === "auto" ? detectLang() : next;
  pref = next;
  writePref(next);
  const changed = current !== null && current !== target;
  current = target;
  listeners.forEach((fn) => fn());
  if (changed) writeLangCache(target);
}

export function subscribeLang(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

// --- Hook ---------------------------------------------------------------

/** Re-render komponentu przy zmianie języka (`useSyncExternalStore`, bez contextu). */
export function useLang(): Lang {
  return useSyncExternalStore(subscribeLang, getLang, getLang);
}

/** Re-render komponentu przy zmianie preferencji języka (`"auto" | "pl" | "en"`). */
export function useLangPref(): LangPref {
  return useSyncExternalStore(subscribeLang, getLangPref, getLangPref);
}

// --- Tłumaczenie ---------------------------------------------------------

/** Podstawia zmienne `{nazwa}` w tekście. */
function interpolate(text: string, vars?: Record<string, string | number>): string {
  if (!vars) return text;
  let out = text;
  for (const [name, value] of Object.entries(vars)) {
    out = out.replaceAll(`{${name}}`, String(value));
  }
  return out;
}

/** Tłumaczy klucz w bieżącym języku; fallback: słownik PL, potem sam klucz. */
export function t(key: TranslationKey, vars?: Record<string, string | number>): string {
  const dict = DICTS[getLang()];
  return interpolate(dict[key] ?? pl[key] ?? key, vars);
}
