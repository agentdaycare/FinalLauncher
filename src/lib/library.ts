/**
 * Magazyn biblioteki gier (Etap 3) — wzorzec jak `i18n.ts`: modułowy store
 * na `useSyncExternalStore`, bez contextu. Akcje aktualizują stan optymistycznie
 * i zapisują całą bibliotekę w tle (`saveLibrary`); odrzucony zapis ustawia
 * `saveError`, wraca do stanu z dysku (`refreshLibrary`) i pokazuje komunikat w UI.
 * Poza Tauri (dev w przeglądarce) działa na domyślnych wartościach.
 */
import { useSyncExternalStore } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import {
  getLibrary,
  isPlatform,
  platformToSource,
  saveLibrary,
  scanAllGames,
  type LibraryData,
} from "./api";
import { hasTauri } from "./tauri";
import { t } from "./i18n";
import type { Game } from "../data/mock";

/* --- Domyślna biblioteka (poza Tauri / przed załadowaniem) --- */

export function defaultLibrary(): LibraryData {
  return {
    favorites: [],
    hidden: [],
    pinned: [],
    custom_games: [],
    last_played: {},
    accounts: {},
    sort_mode: "name_asc",
  };
}

/** Czy biblioteka ma jakiekolwiek dane użytkownika (poza `sort_mode`).
 *  Pusta = jedyny przypadek, gdy wolno wysłać `force: true` (celowe wyczyszczenie
 *  biblioteki przez użytkownika); backend nadal blokuje resztę pustych nadpisań. */
export function hasUserData(lib: LibraryData): boolean {
  return (
    lib.favorites.length > 0 ||
    lib.hidden.length > 0 ||
    lib.pinned.length > 0 ||
    lib.custom_games.length > 0 ||
    Object.keys(lib.last_played).length > 0 ||
    Object.keys(lib.accounts).length > 0 ||
    Object.keys(lib.covers ?? {}).length > 0 ||
    Object.keys(lib.art ?? {}).length > 0
  );
}

/* --- Store --------------------------------------------------------------- */

interface LibraryState {
  library: LibraryData;
  loaded: boolean;
  /** Komunikat błędu odczytu `get_library`; dopóki nie zniknie, mutacje są wstrzymane. */
  loadError: string | null;
  /** Komunikat odrzuconego zapisu `set_library` (np. „odmowa nadpisania pustą
   *  biblioteką"); biblioteka jest już przywrócona z dysku. Kasowany przy udanym zapisie. */
  saveError: string | null;
}

let state: LibraryState = {
  library: defaultLibrary(),
  loaded: false,
  loadError: null,
  saveError: null,
};
const listeners = new Set<() => void>();

function getState(): LibraryState {
  return state;
}

function setState(next: LibraryState): void {
  state = next;
  listeners.forEach((fn) => fn());
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => listeners.delete(listener);
}

/** Aktualizuje bibliotekę optymistycznie i zapisuje w tle.
 *  Nieudany zapis (backend odrzucił `set_library`) → `saveError` + `console.error`
 *  i `refreshLibrary()`, żeby stan wrócił do zawartości na dysku (mutacja nie może
 *  zostać tylko w pamięci). Udany zapis kasuje `saveError`.
 *  Po zapisie rozgłasza `fl:library-changed` — dock to osobny webview z własną
 *  kopią stanu, więc bez zdarzenia trzymałby stary `hidden`/`pinned`.
 *  Gdy biblioteka nie została odczytana, **nie wysyła zapisu** (front nie może
 *  nadpisać `library.json` domyślnym stanem) i zwraca `false`. */
function updateLibrary(mutate: (lib: LibraryData) => LibraryData): boolean {
  if (!state.loaded) {
    console.error(
      "[library] zapis wstrzymany: biblioteka nie została odczytana (get_library nie powiodło się) — mutacja nie trafi do library.json",
    );
    setState({ ...state, loadError: state.loadError ?? t("library.loadError") });
    return false;
  }
  const next = mutate(state.library);
  // Celowe wyczyszczenie całej biblioteki (np. usunięcie ostatniego ulubionego)
  // musi przejść przez bramkę pustego nadpisu — tylko wtedy `force: true`.
  const allowClear = hasUserData(state.library) && !hasUserData(next);
  setState({ ...state, library: next });
  // Gry własne zmienione w tym oknie: podbij rewizję listy, żeby widoki
  // `useGamesRev()` przeliczyły się bez ponownego `scan_all_games`.
  syncCustomGames(next);
  void saveLibrary(next, allowClear ? { allowClear: true } : undefined)
    .then(() => {
      if (state.saveError) setState({ ...state, saveError: null });
      if (!hasTauri()) return;
      void emit(LIB_EVENT, { from: SELF }).catch((err) => {
        console.warn("[library] emisja zmiany biblioteki nie powiodła się:", err);
      });
    })
    .catch((err) => {
      const message = err instanceof Error ? err.message : String(err);
      console.error("[library] zapis biblioteki odrzucony — wracam do stanu z dysku:", err);
      setState({ ...state, saveError: message });
      void refreshLibrary();
    });
  return true;
}

/* --- Normalizacja --------------------------------------------------------- */

/** `pinned` i `hidden` wykluczają się: przypięta gra nie może być ukryta
 *  (inaczej znika z siatki „Wszystkie launchery", a dock dalej ją pokazuje —
 *  brak drogi powrotu z UI). Zwraca ten sam obiekt, gdy nie ma czego naprawiać;
 *  wołane przy każdym wczytaniu biblioteki (self-heal istniejących danych). */
export function normalizeLibrary(lib: LibraryData): LibraryData {
  if (lib.pinned.length === 0 || lib.hidden.length === 0) return lib;
  const pinned = new Set(lib.pinned);
  const hidden = lib.hidden.filter((id) => !pinned.has(id));
  if (hidden.length === lib.hidden.length) return lib;
  return { ...lib, hidden };
}

/* --- Zmiana gier własnych w rewizji listy -------------------------------- */

/** Podpis zawartości `custom_games`; JSON wystarcza — obiekty są płaskie,
 *  a kolejność listy ma znaczenie (jest widoczna w UI). */
function customGamesSignature(lib: LibraryData): string {
  return JSON.stringify(lib.custom_games);
}

/** Ostatnio widziany podpis; start = domyślna (pusta) biblioteka. */
let customGamesSig = customGamesSignature(defaultLibrary());

/** Podbija rewizję listy gier **tylko** przy realnej zmianie `custom_games`
 *  (własny zapis albo event z innego okna). Widoki `useGamesRev()` pobierają wtedy
 *  listę ponownie — skan zostaje z cache, a gry własne dokleja `mergeGames()`. */
function syncCustomGames(lib: LibraryData): void {
  const sig = customGamesSignature(lib);
  if (sig === customGamesSig) return;
  customGamesSig = sig;
  bumpGamesRev();
}

/* --- Ładowanie ----------------------------------------------------------- */

/** Współdzielona obietnica ładowania — równoległe wołania nie dublują invoke. */
let pending: Promise<void> | null = null;

/** Ponownie wczytuje bibliotekę z backendu (np. po uruchomieniu gry). */
export function refreshLibrary(): Promise<void> {
  if (pending) return pending;
  pending = (async () => {
    // Poza Tauri nie ma `get_library` — to nie jest błąd odczytu, dev działa dalej.
    if (!hasTauri()) {
      setState({ ...state, loaded: true, loadError: null });
      return;
    }
    const lib = await getLibrary();
    if (lib) {
      // „Ostatnio grane" nie jest już trybem selecta (jest zakładką). Stary
      // `sort_mode: "last_played"` z `library.json` spada na `name_asc` w froncie;
      // backend zostaje bez zmian, a zapis nadpisze wartość przy następnej akcji.
      const merged: LibraryData = {
        ...lib,
        // Starsze `library.json` nie mają mapy kont — brak = „auto" dla każdej gry.
        accounts: lib.accounts ?? {},
        sort_mode: lib.sort_mode === "last_played" ? "name_asc" : lib.sort_mode,
      };
      const normalized = normalizeLibrary(merged);
      setState({
        library: normalized,
        loaded: true,
        loadError: null,
        saveError: state.saveError,
      });
      // Event `fl:library-changed` z innego okna (i pierwszy odczyt z dysku) też
      // przechodzi tędy: zmiana `custom_games` = nowy podpis = nowa rewizja listy.
      syncCustomGames(normalized);
      // Self-heal `hidden ∩ pinned` zapisujemy tylko, gdy coś odfiltrowano —
      // bez zapisu przy każdym starcie.
      if (normalized !== merged) {
        void saveLibrary(normalized).catch((err) => {
          console.warn("[library] zapis normalizacji nie powiódł się — stan zostaje:", err);
        });
      }
    } else {
      // Błąd odczytu: zostaw poprzednią bibliotekę (nie podstawiaj domyślnej) —
      // inaczej pierwsza mutacja nadpisałaby `library.json` pustym stanem.
      console.error(
        "[library] odczyt biblioteki nie powiódł się (get_library) — zapis wstrzymany do udanego odczytu",
      );
      setState({ ...state, loaded: false, loadError: t("library.loadError") });
    }
  })().finally(() => {
    pending = null;
  });
  return pending;
}

/** Jednorazowe ładowanie biblioteki; kolejne wołania są no-op. */
export function loadLibrary(): Promise<void> {
  return state.loaded ? Promise.resolve() : refreshLibrary();
}

/* --- Synchronizacja między oknami (main ↔ dock) --------------------------- */

const LIB_EVENT = "fl:library-changed";
/** Token webview — własne echo ignorujemy (stan już zaktualizowany lokalnie). */
const SELF = `w${Math.random().toString(36).slice(2)}`;

/** Jednorazowy nasłuch zapisu biblioteki z innego okna (main ↔ dock). Idempotentny.
 *  Reaguje tylko `refreshLibrary()` (odczyt `get_library`), więc nie ma pętli zdarzeń. */
let listening = false;
function listenLibraryEvents(): void {
  if (listening || !hasTauri()) return;
  listening = true;
  void listen<{ from: string }>(LIB_EVENT, ({ payload }) => {
    if (payload?.from === SELF) return;
    // Inne okno zapisało bibliotekę — lokalny `saveError` jest już nieaktualny.
    clearSaveError();
    void refreshLibrary();
  }).catch((err) => {
    listening = false;
    console.warn("[library] nasłuch zmiany biblioteki nie powiódł się:", err);
  });
}

// Raz na webview, przy imporcie modułu — nie w hooku komponentu.
listenLibraryEvents();

/* --- Akcje --------------------------------------------------------------- */

function toggleInList(list: string[], id: string): string[] {
  return list.includes(id) ? list.filter((x) => x !== id) : [...list, id];
}

export function toggleFavorite(id: string): void {
  updateLibrary((lib) => ({ ...lib, favorites: toggleInList(lib.favorites, id) }));
}

/** Limit 12 pinów — 13. próba jest ignorowana (bez zapisu).
 *  Przypięcie usuwa grę z `hidden` (listy wykluczają się; `favorites` bez zmian). */
export function togglePinned(id: string): void {
  updateLibrary((lib) => {
    if (lib.pinned.includes(id)) {
      return { ...lib, pinned: lib.pinned.filter((x) => x !== id) };
    }
    if (lib.pinned.length >= 12) {
      console.warn("[library] limit 12 pinów osiągnięty — pomijam:", id);
      return lib;
    }
    return {
      ...lib,
      pinned: [...lib.pinned, id],
      hidden: lib.hidden.filter((x) => x !== id),
    };
  });
}

/** Przenosi pin na indeks `toIndex` w kolejności po usunięciu go z listy
 *  (drag w taśmie docka). Ten sam zapis co `togglePinned`; poza zakresem →
 *  koniec listy, brak zmiany = brak zapisu. */
export function movePinned(id: string, toIndex: number): void {
  updateLibrary((lib) => {
    const from = lib.pinned.indexOf(id);
    if (from < 0) return lib;
    const next = lib.pinned.filter((x) => x !== id);
    const idx = Math.max(0, Math.min(toIndex, next.length));
    if (idx === from) return lib;
    next.splice(idx, 0, id);
    return { ...lib, pinned: next };
  });
}

/** Ukrycie usuwa grę z `pinned` (listy wykluczają się, więc znika też z docka). */
export function toggleHidden(id: string): void {
  updateLibrary((lib) => {
    if (lib.hidden.includes(id)) {
      return { ...lib, hidden: lib.hidden.filter((x) => x !== id) };
    }
    return {
      ...lib,
      hidden: [...lib.hidden, id],
      pinned: lib.pinned.filter((x) => x !== id),
    };
  });
}

export function setSortMode(mode: LibraryData["sort_mode"]): void {
  if (state.library.sort_mode === mode) return;
  updateLibrary((lib) => ({ ...lib, sort_mode: mode }));
}

/** Przypisuje grze konto Steam (`library.json` → `accounts[id]`).
 *  `null` usuwa klucz — start wraca do heurystyki `LastOwner` z ACF („auto").
 *  Brak zmiany = brak zapisu (klik w już zaznaczoną pozycję nic nie robi). */
export function setGameAccount(id: string, account: string | null): void {
  updateLibrary((lib) => {
    const current = lib.accounts[id];
    if (account === null) {
      if (current === undefined) return lib;
      const next = { ...lib.accounts };
      delete next[id];
      return { ...lib, accounts: next };
    }
    if (current === account) return lib;
    return { ...lib, accounts: { ...lib.accounts, [id]: account } };
  });
}

/** Kasuje komunikat odrzuconego zapisu (użytkownik go potwierdził); biblioteka jest
 *  już przywrócona z dysku przez `refreshLibrary()`. */
export function clearSaveError(): void {
  if (!state.saveError) return;
  setState({ ...state, saveError: null });
}

/* --- Hook ---------------------------------------------------------------- */

/** Re-render przy każdej zmianie biblioteki; akcje przygotowane do wywołań onClick. */
export function useLibrary() {
  const snap = useSyncExternalStore(subscribe, getState, getState);
  return {
    library: snap.library,
    loaded: snap.loaded,
    loadError: snap.loadError,
    saveError: snap.saveError,
    clearSaveError,
    toggleFavorite,
    togglePinned,
    movePinned,
    toggleHidden,
    setSortMode,
    setGameAccount,
  };
}

/* --- Filtrowanie i sortowanie (czyste funkcje) ---------------------------- */

/** Odrzuca ukryte gry i filtruje po tytule (case-insensitive). */
export function filterGames(
  games: Game[],
  { search, hidden }: { search: string; hidden: readonly string[] },
): Game[] {
  const hiddenSet = new Set(hidden);
  const needle = search.trim().toLowerCase();
  return games.filter(
    (g) => !hiddenSet.has(g.id) && (!needle || g.title.toLowerCase().includes(needle)),
  );
}

/** Porównanie nazw — stabilne dla polskich znaków.
 *  Jeśli sortowanie ma wymusić kolejność alfabetyczną lokalną, ustawiaj `localeCompare`. */
function byTitle(a: Game, b: Game): number {
  return a.title.localeCompare(b.title, undefined, { sensitivity: "base" });
}

/** 5 trybów sortowania z backendu (`Library.sort_mode`).
 *  `date_added` — kolejność wejściowa (skan nie niesie daty dodania). */
export function sortGames(
  games: Game[],
  mode: LibraryData["sort_mode"],
  lastPlayed: Readonly<Record<string, number>>,
): Game[] {
  const sorted = [...games];
  switch (mode) {
    case "name_asc":
      sorted.sort(byTitle);
      break;
    case "name_desc":
      sorted.sort((a, b) => byTitle(b, a));
      break;
    case "last_played":
      sorted.sort(
        (a, b) => (lastPlayed[b.id] ?? 0) - (lastPlayed[a.id] ?? 0) || byTitle(a, b),
      );
      break;
    case "platform":
      sorted.sort(
        (a, b) =>
          (a.platform ?? "other").localeCompare(b.platform ?? "other") || byTitle(a, b),
      );
      break;
    case "date_added":
      break; // brak danych o dacie w widoku gry — zostaje kolejność wejściowa
  }
  return sorted;
}

/* --- Wspólne źródło gier (siatka + dock) ----------------------------------- */

/** Wynik wspólnego źródła gier: jawny błąd zamiast pustej listy
 *  (pusta biblioteka i nieudany skan wyglądają w UI inaczej). */
export type GamesResult =
  | { ok: true; games: Game[] }
  | { ok: false; error: string };

/** Cache **samego skanu** (tylko sukces): wynik `scan_all_games()`, bez gier własnych.
 *  Gry własne doklejane są przy każdym `getGamesResult()` z bieżącego
 *  `state.library`, więc zmiana `custom_games` nie wymaga nowego skanu.
 *  Dock i GameGrid korzystają z tego samego wyniku, żeby nie dublować `scan_all_games`. */
let scanCache: Promise<GamesResult> | null = null;

/** Scala wynik skanu z gry własnymi z `library.json` (`custom_games`). */
function mergeGames(scanned: Game[], custom: LibraryData["custom_games"]): Game[] {
  const customGames = custom.map(
    (c): Game => {
      // `custom_games[].platform` to w `library.json` luzem `string`; znana wartość
      // idzie do widoku (filtr launcherów, zapytania o okładkę), nieznana znika.
      const platform = isPlatform(c.platform) ? c.platform : undefined;
      return {
        id: c.id,
        title: c.name,
        installed: true,
        source: platformToSource(c.platform),
        exePath: c.exe_path,
        launchTarget: c.exe_path,
        cover: c.banner ?? undefined,
        platform,
        // Import profilu z innym `exe_path`: kafel pokazuje naprawę ścieżki.
        // Sygnatura rewizji obejmuje całe `custom_games`, więc po naprawie
        // (zmiana `exe_path` + wyczyszczony `needs_repair`) lista odświeży się sama.
        needsRepair: c.needs_repair === true,
      };
    },
  );
  return [...scanned, ...customGames];
}

/** Wersja z jawnym wynikiem. Skan jest cache'owany osobno, a scalanie z aktualnym
 *  `state.library.custom_games` dzieje się przy każdym wywołaniu (po `loadLibrary()`),
 *  więc podbicie rewizji odświeża listę bez nowego skanu. Nieudany skan **nie jest
 *  cache'owany**, więc kolejne wywołanie (np. „Ponów” po błędzie) ponawia skan. */
export function getGamesResult(): Promise<GamesResult> {
  if (!scanCache) {
    scanCache = scanAllGames().then((result): GamesResult => {
      if (!result.ok) scanCache = null; // błąd nie jest cache'owany
      return result;
    });
  }
  const scan = scanCache;
  return (async (): Promise<GamesResult> => {
    await loadLibrary(); // gry własne przychodzą z biblioteki
    const scanned = await scan;
    if (!scanned.ok) return scanned;
    return { ok: true, games: mergeGames(scanned.games, state.library.custom_games) };
  })();
}

/** Kontrakt dla konsumentów, którzy nie pokazują błędu skanu (dock, menu, wyszukiwanie):
 *  sama lista; nieudany skan = `[]` i brak cache, więc następne wołanie ponawia. */
export function getAllGames(): Promise<Game[]> {
  return getGamesResult().then((result) => (result.ok ? result.games : []));
}

/* --- Odświeżanie listy gier ----------------------------------------------- */

/** Numer rewizji listy gier — rośnie po pełnym unieważnieniu (`refetchAllGames`)
 *  i po zmianie `custom_games` (`syncCustomGames`). */
let gamesRev = 0;
const gamesListeners = new Set<() => void>();

/** Podbija rewizję i budzi widoki; nie rusza cache skanu. */
function bumpGamesRev(): void {
  gamesRev++;
  gamesListeners.forEach((fn) => fn());
}

/** Stabilna referencja subskrypcji — poza hookiem, więc `useSyncExternalStore`
 *  nie re-subskrybuje przy każdym renderze. */
function subscribeGamesRev(onChange: () => void): () => void {
  gamesListeners.add(onChange);
  return () => {
    gamesListeners.delete(onChange);
  };
}

/** Hook dla widoków trzymanych na `getAllGames()` — zmiana rewizji = ponowne pobranie
 *  listy (skan z cache, gry własne scalane na bieżąco). */
export function useGamesRev(): number {
  return useSyncExternalStore(subscribeGamesRev, () => gamesRev);
}

/** Unieważnia cache skanu i pobiera gry ponownie z backendu (np. po zmianie okładki).
 *  Widoki zasubskrybowane `useGamesRev()` odświeżą się automatycznie. */
export function refetchAllGames(): Promise<Game[]> {
  scanCache = null;
  bumpGamesRev();
  return getAllGames();
}
