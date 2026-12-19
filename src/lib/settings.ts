/**
 * Ustawienia aplikacji (`widget_config.json`) — wzorzec jak `library.ts`:
 * modułowy store na `useSyncExternalStore`, bez contextu. Stan wczytywany
 * z `getConfig()` przy pierwszym użyciu; akcje zmieniają stan optymistycznie
 * i zapisują patch w tle (`setConfig`), a gdy backend zwróci `false` — cofają zmianę.
 * Poza Tauri (dev w przeglądarce) działa na domyślnych wartościach.
 */
import { useEffect, useSyncExternalStore } from "react";
import { getConfig, setConfig } from "./api";
import { normalizeHex } from "./customPalette";

/** Maksymalna liczba przypiętych kont Steam (tyle samo co backend w `config.rs`). */
export const MAX_PINNED_STEAM_ACCOUNTS = 6;

/** Ile ostatnio wybranych kolorów własnej palety pamiętamy (`ui_palette_recent`). */
export const MAX_CUSTOM_PALETTE_RECENT = 6;

/** Domyślna baza własnej palety (`ui_palette_custom`) — fiolet z palety `plum`. */
const DEFAULT_CUSTOM_PALETTE = "#8f7bf0";

/** Klucz `localStorage` rozgłaszający zmianę ustawień między webview (dock to
 *  osobne okno i ma własny store); `storage` to jedyny kanał, jak `uiFlags`. */
export const SETTINGS_CHANGED_KEY = "fl_settings_rev";

/** Krawędź ekranu dla docka (`edge`); `"floating"` = swobodne pozycjonowanie. */
export type DockEdge = "top" | "bottom" | "left" | "right" | "floating";

const DOCK_EDGES: readonly DockEdge[] = ["top", "bottom", "left", "right", "floating"];

/** Sposób przewijania taśmy docka (`dock_scroll`); brak klucza → `"both"`. */
export type DockScroll = "arrows" | "scroll" | "both";

const DOCK_SCROLL_MODES: readonly DockScroll[] = ["arrows", "scroll", "both"];

/** Kolorystyka (`ui_palette`); brak klucza / inna wartość → `graphite`. */
export type UiPalette = "graphite" | "navy" | "plum" | "moss" | "amber" | "custom";

const UI_PALETTES: readonly UiPalette[] = [
  "graphite",
  "navy",
  "plum",
  "moss",
  "amber",
  "custom",
];

/**
 * Tło okna v2 (`ui_backdrop`) — wyłącznie **intensywność** gradientu; kolory
 * poświat pochodzą z palety (`ui_palette`, tokeny `--v2-glow-*` w `index.css`).
 * Brak klucza / inna wartość → `light`.
 */
export type UiBackdrop = "flat" | "light" | "medium" | "strong";

const UI_BACKDROPS: readonly UiBackdrop[] = ["flat", "light", "medium", "strong"];

/**
 * Wzór tła v2 (`ui_backdrop_pattern`) — **geometria** gradientu, ortogonalna do
 * intensywności (`ui_backdrop`): `glow` = dotychczasowe trzy radialne poświaty,
 * `ribbon` = wstęga po skosie, `nebula` = rozproszone elipsy. Kolory nadal
 * pochodzą z palety (`--v2-glow-*`). Brak klucza / inna wartość → `glow`.
 */
export type UiBackdropPattern = "glow" | "ribbon" | "nebula";

const UI_BACKDROP_PATTERNS: readonly UiBackdropPattern[] = ["glow", "ribbon", "nebula"];

export interface Settings {
  /** Kolorystyka powierzchni (`ui_palette`, domyślnie `graphite`). */
  uiPalette: UiPalette;
  /** Baza własnej palety (`ui_palette_custom`, hex `#rrggbb`) — powierzchnie
   *  i poświaty gradientu są z niej derivowane (`customPalette.ts`). */
  uiPaletteCustom: string;
  /** Ostatnio wybrane bazy własnej palety (`ui_palette_recent`): max 6,
   *  najnowszy pierwszy, bez duplikatów, tylko poprawne hexy. */
  uiPaletteRecent: string[];
  /** Intensywność tła okna v2 (`ui_backdrop`, domyślnie `light` = dotychczasowy
   *  subtelny gradient). */
  uiBackdrop: UiBackdrop;
  /** Wzór tła okna v2 (`ui_backdrop_pattern`, domyślnie `glow` = dotychczasowa
   *  geometria poświat). Niezależny od intensywności `uiBackdrop`. */
  uiBackdropPattern: UiBackdropPattern;
  /** Liczba kafelków w docku (3–12). */
  slots: number;
  /** Skala docka w % (72–208; `scale = percent/160`, sync z `normalize_dock_scale`
   *  w `src-tauri/src/dock.rs`; 80% = scale 0.5 = okno 480×66). */
  dockScale: number;
  /** Przezroczystość tła w spoczynku (0.2–0.9). */
  idleOpacity: number;
  /** Przezroczystość tła pod kursorem (0.3–1). */
  activeOpacity: number;
  /** Krawędź ekranu / tryb swobodny. */
  edge: DockEdge;
  /** Orientacja kapsuły przy `edge: "floating"` (klucz `dock_vertical`; backend
   *  zapisuje ją przy przeciąganiu i odtwarza po restarcie). Brak klucza →
   *  `undefined`, wtedy dock zgaduje orientację z kształtu okna. Przy
   *  przyklejonych krawędziach pole jest ignorowane — orientację dyktuje `edge`. */
  dockVertical?: boolean;
  /** Przewijanie taśmy: `arrows` (tylko strzałki), `scroll` (tylko kółko/
   *  trackpad) albo `both` (jedno i drugie; domyślne). */
  dockScroll: DockScroll;
  /** TTL okładek w cache (dni; 0 = nigdy nie wygasaj). */
  coverTtlDays: number;
  /** Auto-pobieranie grafiki dla nowych gier (`remote_art_auto`; brak = włączone).
   *  Niezależne od `artWebSources` — własny przełącznik w Ustawieniach. */
  remoteArtAuto: boolean;
  /** Zgoda na źródła sieciowe grafiki (`art_web_sources`; tylko jawne `true`).
   *  Steruje sekcją „Z sieci" w `ArtworkDialog` i komendami `web_art_candidates`/
   *  `stage_web_art` — backend przy `false` odrzuca je bez żądania HTTP.
   *  Niezależne od `remoteArtAuto` (osobny przełącznik, bez wymogu klucza SGDB). */
  artWebSources: boolean;
  /** Klucz API SteamGridDB (`steamgriddb_api_key`); pusty/brak = nieustawiony. */
  steamgriddbApiKey?: string;
  /** IGDB Client ID (`igdb_client_id`). */
  igdbClientId?: string;
  /** IGDB Client Secret (`igdb_client_secret`). */
  igdbClientSecret?: string;
  /** Przypięte konta Steam (SteamID64, max 6; kolejność = kolejność na liście). */
  pinnedSteamAccounts: string[];
}

/** Domyślne ustawienia (poza Tauri / przed załadowaniem configu). */
export function defaultSettings(): Settings {
  return {
    uiPalette: "graphite",
    uiPaletteCustom: DEFAULT_CUSTOM_PALETTE,
    uiPaletteRecent: [],
    uiBackdrop: "light",
    uiBackdropPattern: "glow",
    slots: 6,
    dockScale: 80,
    idleOpacity: 0.4,
    activeOpacity: 0.98,
    edge: "bottom",
    dockScroll: "both",
    coverTtlDays: 30,
    remoteArtAuto: true,
    artWebSources: false,
    pinnedSteamAccounts: [],
  };
}

/* --- Parsowanie configu ---------------------------------------------------- */

/** Liczba → int w [min, max]; nie-numer / NaN → default. */
function clampInt(raw: unknown, min: number, max: number, def: number): number {
  if (typeof raw !== "number" || !Number.isFinite(raw)) return def;
  return Math.min(max, Math.max(min, Math.round(raw)));
}

/** Liczba → zaokrąglona do 2 miejsc wartość w [min, max]; nie-numer → default. */
function clampFloat(raw: unknown, min: number, max: number, def: number): number {
  if (typeof raw !== "number" || !Number.isFinite(raw)) return def;
  const v = Math.min(max, Math.max(min, raw));
  return Math.round(v * 100) / 100;
}

/** Tekst → niepusty string albo `undefined` (pusty klucz = nieustawiony). */
function optString(raw: unknown): string | undefined {
  if (typeof raw !== "string") return undefined;
  const v = raw.trim();
  return v ? v : undefined;
}

/**
 * Normalizuje `ui_backdrop` z configu, migrując stare wartości sprzed
 * rozdzielenia koloru (paleta) od intensywności (backdrop):
 * `subtle`→`light`, `moody`→`strong`, `ocean`/`aurora`/`ember`→`medium`,
 * nieznane / brak → `light`. Stare configi wczytują się bez błędu.
 */
function normalizeBackdrop(raw: unknown): UiBackdrop {
  if (raw === "subtle") return "light";
  if (raw === "moody") return "strong";
  if (raw === "ocean" || raw === "aurora" || raw === "ember") return "medium";
  return UI_BACKDROPS.includes(raw as UiBackdrop) ? (raw as UiBackdrop) : "light";
}

/**
 * Normalizuje `ui_backdrop_pattern`: tylko `glow`/`ribbon`/`nebula`, a brak
 * klucza lub nieznana wartość → `glow` (dotychczasowa geometria). Świadomie
 * **nie** mapuje legacy nazw tła (`subtle`/`moody`/`ocean`/`aurora`/`ember`) —
 * te należą do `ui_backdrop` i migruje je `normalizeBackdrop`.
 */
function normalizeBackdropPattern(raw: unknown): UiBackdropPattern {
  return UI_BACKDROP_PATTERNS.includes(raw as UiBackdropPattern)
    ? (raw as UiBackdropPattern)
    : "glow";
}

/**
 * Normalizuje `ui_palette_custom`: akceptuje `#`/bez, 6 cyfr i 3-cyfrowy
 * shorthand (rozszerzany), lowercase; zły/brak → domyślna baza.
 */
function normalizeCustomHex(raw: unknown): string {
  if (typeof raw !== "string") return DEFAULT_CUSTOM_PALETTE;
  return normalizeHex(raw) ?? DEFAULT_CUSTOM_PALETTE;
}

/**
 * Normalizuje `ui_palette_recent`: tylko poprawne hexy (`#rrggbb`), bez
 * duplikatów, max 6, kolejność zachowana (najnowszy pierwszy).
 */
function normalizeRecentPalette(raw: unknown): string[] {
  if (!Array.isArray(raw)) return [];
  const out: string[] = [];
  for (const item of raw) {
    if (typeof item !== "string") continue;
    const hex = normalizeHex(item);
    if (!hex || out.includes(hex)) continue;
    out.push(hex);
    if (out.length === MAX_CUSTOM_PALETTE_RECENT) break;
  }
  return out;
}

/** Mapuje config na kształt ustawień; nieznane wartości → fallback. */
function settingsFromConfig(config: Record<string, unknown>): Settings {
  const rawEdge = config["edge"];
  // Brak klucza / inny typ niż bool → `undefined` (dock zgadnie z kształtu okna).
  const rawVertical = config["dock_vertical"];
  const rawScroll = config["dock_scroll"];
  return {
    // Klucze spoza listy (m.in. stary przełącznik wariantu) są ignorowane —
    // wariant jest jeden.
    uiPalette: UI_PALETTES.includes(config["ui_palette"] as UiPalette)
      ? (config["ui_palette"] as UiPalette)
      : "graphite",
    uiPaletteCustom: normalizeCustomHex(config["ui_palette_custom"]),
    uiPaletteRecent: normalizeRecentPalette(config["ui_palette_recent"]),
    uiBackdrop: normalizeBackdrop(config["ui_backdrop"]),
    uiBackdropPattern: normalizeBackdropPattern(config["ui_backdrop_pattern"]),
    slots: clampInt(config["slots"], 3, 12, 6),
    dockScale: clampInt(config["dock_scale"], 72, 208, 80),
    idleOpacity: clampFloat(config["idle_opacity"], 0.2, 0.9, 0.4),
    activeOpacity: clampFloat(config["active_opacity"], 0.3, 1, 0.98),
    edge: DOCK_EDGES.includes(rawEdge as DockEdge) ? (rawEdge as DockEdge) : "bottom",
    dockVertical: typeof rawVertical === "boolean" ? rawVertical : undefined,
    dockScroll: DOCK_SCROLL_MODES.includes(rawScroll as DockScroll)
      ? (rawScroll as DockScroll)
      : "both",
    coverTtlDays: clampInt(config["cover_ttl_days"], 0, 365, 30),
    // Brak klucza / inny typ niż bool → włączone (jak backend w `remote_art::auto_enabled`).
    remoteArtAuto: config["remote_art_auto"] !== false,
    // Tylko jawne `true` (bool) włącza źródła sieciowe — spójnie z
    // `art_web_sources_enabled()` w `src-tauri/src/config.rs`.
    artWebSources: config["art_web_sources"] === true,
    steamgriddbApiKey: optString(config["steamgriddb_api_key"]),
    igdbClientId: optString(config["igdb_client_id"]),
    igdbClientSecret: optString(config["igdb_client_secret"]),
    // Backend sanityzuje listę (17 cyfr, bez duplikatów, max 6); tu tylko
    // odsiewamy nie-teksty na wypadek dev poza Tauri.
    pinnedSteamAccounts: Array.isArray(config["pinned_steam_accounts"])
      ? (config["pinned_steam_accounts"] as unknown[])
          .filter((v): v is string => typeof v === "string")
          .slice(0, MAX_PINNED_STEAM_ACCOUNTS)
      : [],
  };
}

/* --- Store --------------------------------------------------------------- */

interface SettingsState {
  settings: Settings;
  loaded: boolean;
}

let state: SettingsState = { settings: defaultSettings(), loaded: false };
const listeners = new Set<() => void>();

function getState(): SettingsState {
  return state;
}

function setState(next: SettingsState): void {
  state = next;
  listeners.forEach((fn) => fn());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/* --- Ładowanie ----------------------------------------------------------- */

/** Współdzielona obietnica ładowania — równoległe wołania nie dublują invoke. */
let pending: Promise<void> | null = null;

/**
 * Surowa wartość `pinned_steam_accounts`: `null` = **klucza nie ma w configu**
 * (świeża instalacja), tablica = klucz istnieje (także pusta, gdy użytkownik
 * świadomie wszystko odpiął). Potrzebne do auto-pinowania przy pierwszym starcie.
 */
let rawPinnedSteamAccounts: string[] | null = null;

/** Ustawia stan z configu i zapamiętuje obecność klucza przypięć. */
function applyConfig(config: Record<string, unknown>): void {
  const next = settingsFromConfig(config);
  rawPinnedSteamAccounts = Array.isArray(config["pinned_steam_accounts"])
    ? [...next.pinnedSteamAccounts]
    : null;
  setState({ settings: next, loaded: true });
}

/** Jednorazowe wczytanie configu; kolejne wołania są no-op.
 *  Poza Tauri / przy błędzie → domyślne wartości (fallback `"play"`). */
export function loadSettings(): Promise<void> {
  if (state.loaded) return Promise.resolve();
  if (!pending) {
    pending = (async () => {
      applyConfig(await getConfig());
    })().finally(() => {
      pending = null;
    });
  }
  return pending;
}

/**
 * Wymusza ponowne wczytanie configu z backendu.
 * Potrzebne w osobnym oknie (dock): zmiana ustawień w oknie głównym nie
 * propaguje się między webview, więc dock odświeża je, gdy staje się widoczny.
 */
export function reloadSettings(): Promise<void> {
  pending = (async () => {
    applyConfig(await getConfig());
  })().finally(() => {
    pending = null;
  });
  return pending;
}

/* --- Akcje --------------------------------------------------------------- */

/**
 * Wspólny szkielet akcji: zmiana optymistyczna + `set_config` w tle.
 * Backend zwróci `false` (błąd albo brak Tauri) → cofamy do poprzedniej
 * wartości, UI nie blokujemy. `patch` to jeden płaski klucz configu.
 */
function commit(key: keyof Settings, next: unknown, patch: Record<string, unknown>): void {
  const prev = state.settings[key];
  if (prev === next) return;
  setState({ ...state, settings: { ...state.settings, [key]: next } as Settings });
  // Dock i popup to osobne webview — `storage` budzi ich `reloadSettings()` bez
  // czekania na focus okna (np. podczas przeciągania suwaka `slots`).
  try {
    localStorage.setItem(SETTINGS_CHANGED_KEY, Date.now().toString());
  } catch {
    /* brak magazynu (np. ograniczony profil) — zostaje synchronizacja na focus */
  }
  void (async () => {
    const ok = await setConfig(patch);
    if (!ok && state.settings[key] === next) {
      setState({ ...state, settings: { ...state.settings, [key]: prev } as Settings });
    }
  })();
}

/** Kolorystyka (klucz `ui_palette`); działa od razu. */
export function setUiPalette(next: UiPalette): void {
  commit("uiPalette", next, { ui_palette: next });
}

/**
 * Własna paleta (klucz `ui_palette: "custom"` + `ui_palette_custom` +
 * `ui_palette_recent`). Jeden zapis, trzy klucze: wybrany hex jest **bazą**
 * palety (powierzchnie i poświaty derivowane w `customPalette.ts`), a nie
 * osobnym akcentem. Optymistycznie ustawia stan i listę „ostatnio wybranych";
 * `set_config` zwróci `false` (błąd / brak Tauri) → pełny `reloadSettings()`
 * zamiast pojedynczego rollbacku, bo zmieniamy trzy pola naraz.
 */
export function applyCustomPalette(hex: string): void {
  const normalized = normalizeHex(hex);
  if (!normalized) return;
  const recent = [
    normalized,
    ...state.settings.uiPaletteRecent.filter((v) => v !== normalized),
  ].slice(0, MAX_CUSTOM_PALETTE_RECENT);
  setState({
    ...state,
    settings: {
      ...state.settings,
      uiPalette: "custom",
      uiPaletteCustom: normalized,
      uiPaletteRecent: recent,
    },
  });
  // Dock i popupy to osobne webview — budzimy ich `reloadSettings()` (jak `commit`).
  try {
    localStorage.setItem(SETTINGS_CHANGED_KEY, Date.now().toString());
  } catch {
    /* brak magazynu — zostaje synchronizacja na focus */
  }
  void (async () => {
    const ok = await setConfig({
      ui_palette: "custom",
      ui_palette_custom: normalized,
      ui_palette_recent: recent,
    });
    if (!ok) void reloadSettings();
  })();
}

/** Tło okna v2 (klucz `ui_backdrop`); działa tylko w wariancie v2. */
export function setUiBackdrop(next: UiBackdrop): void {
  commit("uiBackdrop", next, { ui_backdrop: next });
}

/** Wzór tła okna v2 (klucz `ui_backdrop_pattern`); działa tylko w v2. */
export function setUiBackdropPattern(next: UiBackdropPattern): void {
  commit("uiBackdropPattern", next, { ui_backdrop_pattern: next });
}

/** Liczba kafelków docka (klucz `slots`). */
export function setSlots(slots: number): void {
  commit("slots", slots, { slots });
}

/** Skala docka w % (klucz `dock_scale`). */
export function setDockScale(scale: number): void {
  commit("dockScale", scale, { dock_scale: scale });
}

/** Przezroczystość w spoczynku (klucz `idle_opacity`), 2 miejsca po przecinku. */
export function setIdleOpacity(v: number): void {
  commit("idleOpacity", Math.round(v * 100) / 100, { idle_opacity: Math.round(v * 100) / 100 });
}

/** Przezroczystość pod kursorem (klucz `active_opacity`), 2 miejsca. */
export function setActiveOpacity(v: number): void {
  commit("activeOpacity", Math.round(v * 100) / 100, {
    active_opacity: Math.round(v * 100) / 100,
  });
}

/** Krawędź ekranu docka (klucz `edge`). */
export function setEdge(edge: DockEdge): void {
  commit("edge", edge, { edge });
}

/** Tryb przewijania taśmy docka (klucz `dock_scroll`). */
export function setDockScroll(mode: DockScroll): void {
  commit("dockScroll", mode, { dock_scroll: mode });
}

/** TTL okładek w dni (klucz `cover_ttl_days`); 0 = nigdy nie wygasaj. */
export function setCoverTtlDays(days: number): void {
  commit("coverTtlDays", days, { cover_ttl_days: days });
}

/**
 * Auto-pobieranie grafiki dla nowych gier (klucz `remote_art_auto`).
 * Commit-uje **tylko** ten klucz — źródła sieciowe mają własny przełącznik
 * (`setArtWebSources`), żeby włączenie auto nie poszerzało zgody użytkownika.
 */
export function setRemoteArtAuto(on: boolean): void {
  commit("remoteArtAuto", on, { remote_art_auto: on });
}

/**
 * Zgoda na źródła sieciowe grafiki (klucz `art_web_sources`): sekcja „Z sieci"
 * w `ArtworkDialog`. Commit-uje **tylko** ten klucz; niezależna od
 * `remoteArtAuto` i od obecności klucza SteamGridDB.
 */
export function setArtWebSources(on: boolean): void {
  commit("artWebSources", on, { art_web_sources: on });
}

/**
 * Klucze grafik (SteamGridDB / IGDB) — zapis płaskich kluczy configu.
 * Pusty tekst = wyczyszczenie wartości (zapis `""`, nie `undefined`).
 */
export function setSteamgriddbApiKey(key: string): void {
  commit("steamgriddbApiKey", key.trim() || undefined, { steamgriddb_api_key: key.trim() });
}

export function setIgdbClientId(id: string): void {
  commit("igdbClientId", id.trim() || undefined, { igdb_client_id: id.trim() });
}

export function setIgdbClientSecret(secret: string): void {
  commit("igdbClientSecret", secret.trim() || undefined, { igdb_client_secret: secret.trim() });
}

/**
 * Przypięte konta Steam (klucz `pinned_steam_accounts`): SteamID64, kolejność = kolejność slotów.
 * Duplikaty odsiewamy, limit `MAX_PINNED_STEAM_ACCOUNTS` przycinany tutaj i w backendzie.
 */
export function setPinnedSteamAccounts(ids: string[]): void {
  const next = Array.from(new Set(ids)).slice(0, MAX_PINNED_STEAM_ACCOUNTS);
  rawPinnedSteamAccounts = next; // klucz od teraz istnieje (także jako `[]`)
  commit("pinnedSteamAccounts", next, { pinned_steam_accounts: next });
}

/**
 * Surowa wartość klucza `pinned_steam_accounts`: `null` = klucza **nie ma**
 * (świeża instalacja / starsza wersja configu), tablica = klucz istnieje
 * (`[]` = użytkownik świadomie odpiął wszystko). Wołać po `loadSettings()`
 * — przed wczytaniem zwraca `[]`, żeby nie auto-przypinać na nieznanym stanie.
 */
export function getPinnedSteamAccountsRaw(): string[] | null {
  if (!state.loaded) return [];
  return rawPinnedSteamAccounts === null ? null : [...rawPinnedSteamAccounts];
}

/**
 * Przesuwa przypięte konto o `delta` miejsc (`-1` = w górę, `1` = w dół).
 * Poza zakresem / brak konta → `false` bez zapisu.
 */
export function movePinnedSteamAccount(id: string, delta: number): boolean {
  const prev = state.settings.pinnedSteamAccounts;
  const from = prev.indexOf(id);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= prev.length) return false;
  const next = [...prev];
  next.splice(from, 1);
  next.splice(to, 0, id);
  setPinnedSteamAccounts(next);
  return true;
}

/**
 * Przypnij/odepnij konto. Przy limicie 6 zwraca `false` i nic nie zmienia —
 * UI pokazuje wtedy sam podpowiedź (`title`), bez alertu.
 */
export function togglePinnedSteamAccount(id: string): boolean {
  const prev = state.settings.pinnedSteamAccounts;
  if (prev.includes(id)) {
    setPinnedSteamAccounts(prev.filter((v) => v !== id));
    return true;
  }
  if (prev.length >= MAX_PINNED_STEAM_ACCOUNTS) return false;
  setPinnedSteamAccounts([...prev, id]);
  return true;
}

/**
 * Usuwa z listy przypiętych konta, których nie ma już w `loginusers.vdf`
 * (po odczycie listy — żeby nie zostawiał martwego slotu bez nazwy).
 */
export function prunePinnedSteamAccounts(existingIds: string[]): void {
  const prev = state.settings.pinnedSteamAccounts;
  const next = prev.filter((id) => existingIds.includes(id));
  if (next.length !== prev.length) setPinnedSteamAccounts(next);
}

/* --- Hook ---------------------------------------------------------------- */

/** Re-render przy zmianie ustawień; przy montowaniu dopina jednorazowe ładowanie. */
export function useSettings() {
  const snap = useSyncExternalStore(subscribe, getState, getState);
  useEffect(() => {
    void loadSettings();
  }, []);
  return {
    settings: snap.settings,
    loaded: snap.loaded,
    setUiPalette,
    applyCustomPalette,
    setUiBackdrop,
    setUiBackdropPattern,
    setSlots,
    setDockScale,
    setIdleOpacity,
    setActiveOpacity,
    setEdge,
    setDockScroll,
    setCoverTtlDays,
    setRemoteArtAuto,
    setArtWebSources,
    setSteamgriddbApiKey,
    setIgdbClientId,
    setIgdbClientSecret,
    setPinnedSteamAccounts,
    togglePinnedSteamAccount,
    movePinnedSteamAccount,
    prunePinnedSteamAccounts,
  };
}
