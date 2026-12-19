/**
 * Rozwiązywanie grafiki gry dowolnego rodzaju (grid/hero/logo/header/icon),
 * współdzielone przez przyszłe komponenty grafik (Etap B4F).
 * Priorytet: backend (`get_game_art` → jednorazowe `ensure_game_art`: cache →
 * Steam CDN → SGDB; deduplikacja + throttling w module; oba normalizują
 * nadpisania grid spoza cache do `%LOCALAPPDATA%\FinalLauncher\covers\...`) →
 * fallback `game.cover` (tylko grid, gdy backend nic nie zwrócił) → `null`.
 * Ścieżka `placeholder.svg` (atrapa generowana przez backend) jest traktowana
 * jak brak grafiki. Fallback ikony .exe zostaje w `useGameCover` — tu go
 * nie duplikujemy.
 */
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { emit, listen } from "@tauri-apps/api/event";
import type { Game } from "../data/mock";
import { ensureGameArt, getGameArt, setGameArt } from "./api";
import type { ArtKind } from "./api";
import { t } from "./i18n";
import { refetchAllGames, refreshLibrary } from "./library";
import { hasTauri } from "./tauri";

export interface GameArt {
  /** Grafika gotowa dla `<img src>` (po `convertFileSrc`); `null` gdy brak. */
  src: string | null;
  /** `true` dopóki trwa rozwiązywanie w tle — nie blokuje renderu. */
  loading: boolean;
  /** Komunikat błędu backendu (poza Tauri → `null`). */
  error: string | null;
  /** Wymusza ponowne pobranie grafiki (np. po ustawieniu własnej grafiki). */
  refresh: () => void;
}

/* --- Współdzielony cache ensure (siatka + dock → jedna gra = jeden request) --- */

/** Wynik pusty (`""`) cache'ujemy krótko — po dodaniu grafiki ręcznie da się odświeżyć. */
const NEG_TTL_MS = 5 * 60 * 1000;
/** Maks. równoległych wywołań `ensure_game_art` — start z 200 grami nie zalewa CDN. */
const MAX_PARALLEL = 3;

interface CacheEntry {
  promise: Promise<string>;
  /** `true` = wiadomo, że wynik jest pusty — wpis wygasa po NEG_TTL_MS. */
  neg: boolean;
  /** Moment zapisu (tylko dla `neg`). */
  at?: number;
}

const cache = new Map<string, CacheEntry>();
/** Wspólne `ensure_game_art` w locie — klucz bez wariantu `thumb`, żeby kafel
 *  i pełny podgląd tej samej grafiki nie dublowały pobierania z sieci. */
const ensureInFlight = new Map<string, Promise<string>>();
/** Rozwiązane ścieżki per `artKey` — render czyta je **synchronicznie**, więc
 *  zmiana gry w slocie taśmy (commit karuzeli) nie mruga atrapą/inicjałem. */
const resolved = new Map<string, string | null>();
let running = 0;
const waiters: Array<() => void> = [];

/** Prosta kolejka: zwalnia slot po osiągnięciu MAX_PARALLEL. */
function acquire(): Promise<() => void> {
  return new Promise((release) => {
    const start = () => {
      running += 1;
      release(() => {
        running -= 1;
        waiters.shift()?.();
      });
    };
    if (running < MAX_PARALLEL) start();
    else waiters.push(start);
  });
}

/** Klucz cache/resolved; wariant `thumb` ma własny wpis (`…:thumb`), żeby
 *  miniatura kafila nigdy nie „przeciekała” do pełnego podglądu i odwrotnie. */
function cacheKey(platform: string, id: string, kind: ArtKind, thumb = false): string {
  return `${platform}:${id}:${kind}${thumb ? ":thumb" : ""}`;
}

/* --- Rewizja grafiki: cache-bust URL + zdarzenie między oknami ------------ */

/** Zdarzenie Tauri po zapisie grafiki. Dock to osobny webview — ma własny
 *  moduł i własny cache, więc bez zdarzenia w ogóle nie wie o zmianie pliku. */
const ART_EVENT = "fl:game-art-changed";

/** Identyfikator tego webview — pozwala pominąć własne echo zdarzenia. */
const SELF = `w${Math.random().toString(36).slice(2)}`;

interface ArtEventPayload {
  platform: string;
  id: string;
  from: string;
}

/** Licznik wersji per gra (grid i icon razem). Trafia do query URL obrazka, więc
 *  WebView2 nie podaje starej bitmapy z cache po nadpisaniu pliku tą samą ścieżką. */
const revs = new Map<string, number>();
const revListeners = new Set<() => void>();

function revKey(platform: string | undefined, id: string): string {
  return `${platform ?? ""}:${id}`;
}

function bumpRev(platform: string | undefined, id: string | undefined): void {
  if (!id) return;
  const key = revKey(platform, id);
  revs.set(key, (revs.get(key) ?? 0) + 1);
  revListeners.forEach((fn) => fn());
}

function subscribeRevs(listener: () => void): () => void {
  revListeners.add(listener);
  return () => revListeners.delete(listener);
}

function revOf(platform: string | undefined, id: string | undefined): number {
  return id ? (revs.get(revKey(platform, id)) ?? 0) : 0;
}

/** Dopisuje wersję do URL-a grafiki (`?v=N`) — nowy URL = ponowne wczytanie. */
function withRev(url: string | null, rev: number): string | null {
  if (!url || rev <= 0) return url;
  return `${url}${url.includes("?") ? "&" : "?"}v=${rev}`;
}

/** Jednorazowy nasłuch zapisu grafiki z innego okna (main ↔ dock). Idempotentny. */
let listening = false;
function listenArtEvents(): void {
  if (listening || !hasTauri()) return;
  listening = true;
  void listen<ArtEventPayload>(ART_EVENT, ({ payload }) => {
    if (!payload || payload.from === SELF) return; // własne echo — już obsłużone
    invalidateGameArt(payload.platform, payload.id, "grid"); // kasuje grid + icon
    bumpRev(payload.platform, payload.id); // nowy URL → świeża bitmapa
    void refetchAllGames(); // ścieżki okładek z library.json też się mogły zmienić
    void refreshLibrary(); // mapy `covers`/`art` w library.json (decyzje menu) też
  }).catch((err) => {
    listening = false;
    console.warn("[useGameArt] nasłuch zmiany grafiki nie powiódł się:", err);
  });
}

/** Usuwa wpis cache dla klucza (oraz wariantu miniatury) — kolejne `useGameArt`
 *  pobierze grafikę od zera. */
export function invalidateGameArt(platform: string, id: string, kind: ArtKind): void {
  for (const k of [kind, kind === "grid" ? "icon" : "grid"] as const) {
    ensureInFlight.delete(cacheKey(platform, id, k, false));
    for (const thumb of [false, true]) {
      const key = cacheKey(platform, id, k, thumb);
      cache.delete(key);
      resolved.delete(key);
    }
  }
}

const ALL_ART_KINDS: readonly ArtKind[] = ["grid", "hero", "logo", "header", "icon"];

/** Sprząta wszystkie wpisy modułowe (`cache`, `resolved`, rewizje) usuniętej gry.
 *  Inne gry zostają — nie czyści całego cache. Zwykły re-render tego nie woła. */
export function forgetGameArt(platform: string | undefined, id: string): void {
  const p = platform ?? "";
  for (const kind of ALL_ART_KINDS) {
    ensureInFlight.delete(cacheKey(p, id, kind, false));
    for (const thumb of [false, true]) {
      const key = cacheKey(p, id, kind, thumb); // ten sam format co `resolved` (artKey)
      cache.delete(key);
      resolved.delete(key);
    }
  }
  // Rewizji NIE kasujemy: reset licznika mógłby wrócić do `?v=0` i trafić
  // w starą bitmapę z cache WebView2 po ponownym dodaniu tej samej gry.
}

/**
 * Jedyne miejsce emisji zmiany grafiki po `set_game_art` (zapis/reset).
 * Kasuje cache obu rodzajów (grid + icon), podbija rewizję URL-i tej gry
 * (cache-bust `<img src>` bez remountu) i rozgłasza zdarzenie Tauri, więc
 * dock w osobnym webview odświeża kafelki bez restartu; w tym oknie rewizja
 * gier (`refetchAllGames` → `useGamesRev`) wystarcza.
 */
export function notifyArtChanged(platform: string, id: string, kind: ArtKind = "grid"): void {
  invalidateGameArt(platform, id, kind);
  bumpRev(platform, id);
  void refetchAllGames();
  void refreshLibrary(); // `covers`/`art` zmieniają widoczność pozycji „Przywróć domyślną"
  if (!hasTauri()) return;
  const payload: ArtEventPayload = { platform, id, from: SELF };
  void emit(ART_EVENT, payload).catch((err) => {
    console.warn("[useGameArt] emisja zmiany grafiki nie powiodła się:", err);
  });
}

/**
 * Reset grafiki do domyślnej (`set_game_art` z `path = null`) — jedna ścieżka dla
 * menu kontekstowego i dialogu: po sukcesie `notifyArtChanged` (cache + rewizja +
 * zdarzenie do docka). Zwraca komunikat błędu backendu albo `null` przy sukcesie.
 */
export async function resetGameArt(
  platform: string,
  id: string,
  kind: ArtKind = "grid",
): Promise<string | null> {
  const err = await setGameArt(platform, id, kind, null);
  if (!err) notifyArtChanged(platform, id, kind);
  return err;
}

/** Ścieżka kończąca się na `placeholder.svg` = backend nie znalazł grafiki
 *  i wygenerował atrapę (case-insensitive, ukośnik `/` lub `\`). */
export function isPlaceholderArt(path: string | null | undefined): boolean {
  if (!path) return false;
  const last = path.split(/[\\/]/).pop() ?? "";
  return last.toLowerCase() === "placeholder.svg";
}

/** `ensureGameArt` z deduplikacją: równoległe wywołania tej samej gry/rodzaju
 *  (także wariant `thumb` i bez niego) dzielą jedno pobranie z sieci. */
function ensureShared(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
): Promise<string> {
  const key = cacheKey(platform, id, kind, false);
  const existing = ensureInFlight.get(key);
  if (existing) return existing;
  const promise = acquire().then((release) =>
    ensureGameArt(platform, id, name, kind).finally(release),
  );
  ensureInFlight.set(key, promise);
  void promise.finally(() => {
    if (ensureInFlight.get(key) === promise) ensureInFlight.delete(key);
  });
  return promise;
}

/** `ensureGameArt` z deduplikacją: równoległe kafelki tej samej gry dzielą promise.
 *  Dla `thumb=true` po pobraniu oryginału pyta backend o miniaturę (`getGameArt`
 *  z `thumb=true`); brak/null/placeholder → oryginał. */
function ensureCached(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
  thumb: boolean,
): Promise<string> {
  const key = cacheKey(platform, id, kind, thumb);
  const hit = cache.get(key);
  if (hit && (!hit.neg || hit.at === undefined || Date.now() - hit.at < NEG_TTL_MS)) {
    return hit.promise;
  }
  const entry: CacheEntry = {
    promise: ensureShared(platform, id, name, kind).then(async (result) => {
      if (!thumb || !result || isPlaceholderArt(result)) return result;
      const mini = await getGameArt(platform, id, name, kind, undefined, true);
      return mini && !isPlaceholderArt(mini) ? mini : result;
    }),
    neg: false,
  };
  cache.set(key, entry);
  // Wynik dopisujemy do SWOJEGO wpisu — po invalidate nie nadpisujemy świeższego.
  void entry.promise.then((result) => {
    if (cache.get(key) !== entry) return;
    entry.neg = !result || isPlaceholderArt(result);
    entry.at = result ? undefined : Date.now();
  });
  return entry.promise;
}

/** `thumb = true` → miniatura pochodna (kafle/ikony); domyślnie `false` (pełny obraz). */
export function useGameArt(
  game: Game | undefined,
  kind: ArtKind,
  accent?: string,
  thumb = false,
): GameArt {
  const [pathState, setPathState] = useState<{ key: string; path: string | null }>({
    key: "",
    path: null,
  });
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [tick, setTick] = useState(0);
  const tickRef = useRef(tick);

  // Wersja URL-a tej gry: rośnie po zapisie grafiki (lokalnie lub w innym oknie).
  const rev = useSyncExternalStore(subscribeRevs, () => revOf(game?.platform, game?.id));

  // Ten sam cel grafiki po refetchu (nowy obiekt gry) nie czyści obrazu — bez mrugania.
  const artKey = game ? cacheKey(game.platform ?? "", game.id, kind, thumb) : "";
  const lastKey = useRef("");

  /** Zapis ścieżki: cache modułowy (render czyta go synchronicznie) + stan. */
  const setPath = (value: string | null) => {
    resolved.set(artKey, value);
    setPathState({ key: artKey, path: value });
  };

  // Grafika zmieniona w oknie main → dock (osobny webview) dostaje zdarzenie.
  useEffect(() => {
    listenArtEvents();
  }, []);

  // Lokalna grafika własna — obecna tylko dla siatki (okładka 2:3 z library.json).
  // Cover wskazujący `placeholder.svg` = brak grafiki → leci dalej ścieżką backendu.
  const coverPath = kind === "grid" ? (game?.cover ?? null) : null;
  const local = coverPath && !isPlaceholderArt(coverPath) ? coverPath : null;

  useEffect(() => {
    let alive = true;
    // Reset tylko przy zmianie gry/rodzaju — obraz nowej gry pochodzi z cache
    // modułowego (`resolved`) albo z `pathState` (guard `alive`).
    if (lastKey.current !== artKey) {
      lastKey.current = artKey;
      setError(null);
    }
    setLoading(true);
    if (!game || !game.platform || !hasTauri()) {
      // Brak backendu (poza Tauri / dev w przeglądarce) — ewentualny `game.cover`
      // jako jedyny fallback; komponent pokaże własną atrapę, gdy i go brak.
      setPath(local);
      setError(null);
      setLoading(false);
      return;
    }
    const platform = game.platform;
    const gameId = game.id;
    const title = game.title;
    // refresh() (zmiana `tick`) czyści cache ensure — pełna ścieżka od zera.
    if (tick !== tickRef.current) {
      tickRef.current = tick;
      invalidateGameArt(platform, gameId, kind);
    }
    // 1. Lokalny stan backendu (`get_game_art`) — user_override normalizuje też
    // nadpisania grid spoza cache do katalogu w zakresie assetProtocol.
    void getGameArt(platform, gameId, title, kind, accent, thumb).then((cached) => {
      if (!alive) return;
      if (cached && !isPlaceholderArt(cached)) {
        setPath(cached);
        setError(null);
        setLoading(false);
        return;
      }
      // 2. Brak lokalnie (lub tylko atrapa) → RAZ `ensure_game_art` (dedup +
      // throttle; normalizuje nadpisania i czyści martwe wpisy z library.json).
      void ensureCached(platform, gameId, title, kind, thumb).then((fetched) => {
        if (!alive) return;
        if (fetched && !isPlaceholderArt(fetched)) {
          setPath(fetched);
          setError(null);
        } else if (local) {
          // Backend nic nie zwrócił → fallback na własną okładkę z `game.cover`.
          setPath(local);
          setError(null);
        } else {
          // Placeholder po ensure = brak grafiki → `src = null` + błąd,
          // komponent pokaże własną atrapę (inicjały/ikona), nie zepsuty `<img>`.
          setPath(null);
          setError(t("artDialog.notFound"));
        }
        setLoading(false);
      });
    });
    return () => {
      alive = false;
    };
    // `tick` wymusza ponowne pobranie po refresh(); `rev` — po zapisie grafiki
    // w tym lub innym oknie (reset = inna ścieżka domyślna, więc sam cache-bust
    // URL-a nie wystarczy: trzeba zapytać backend o nową ścieżkę).
  }, [game, game?.id, game?.title, game?.platform, game?.cover, kind, accent, thumb, local, tick, rev]);

  const refresh = () => {
    // Wymuszenie ponownego pobrania = nowa zawartość pliku → nowy URL (cache-bust).
    resolved.delete(artKey);
    bumpRev(game?.platform, game?.id);
    setTick((t) => t + 1);
  };

  // Ścieżka FS → URL czytelny dla `<img>` (protokół asset); guard na `null`.
  // `?v=<rev>` po zapisie grafiki omija cache bitmap w WebView2 (asset protocol
  // ignoruje query — plik rozwiązywany z `uri().path()`).
  // `resolved` czytany w renderze: zmiana gry w slocie nie czeka na backend,
  // więc kafle taśmy nie mrugają atrapą przy commitcie karuzeli.
  const cachedPath = artKey ? resolved.get(artKey) : undefined;
  const shownPath =
    pathState.key === artKey ? pathState.path : cachedPath !== undefined ? cachedPath : null;
  const src = shownPath ? withRev(convertFileSrcSafe(shownPath), rev) : null;

  return { src, loading, error, refresh };
}

/** `convertFileSrc` zamiast `fileSrc` z api.ts, żeby nie importować cyklicznie. */
function convertFileSrcSafe(path: string): string | null {
  if (!hasTauri()) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}
