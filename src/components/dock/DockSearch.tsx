/**
 * Okno `#/dock-search` — wyszukiwanie gier dla docka w osobnym webview
 * (520×470, tło przezroczyste, ramka wyłączona; wyższe okno od 2026-12-11, żeby
 * kategoria „Dock" w ustawieniach mieściła się bez scrolla). Dock zostaje bazowy:
 * popup nie zmienia jego rozmiaru ani taśmy.
 * Zamknięcie wyłącznie `Escape` albo wyborem gry — utrata fokusu okna NIE zamyka
 * (fokus wędruje do webview przy każdym kliknięciu w panel).
 */
import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { Game } from "../../data/mock";
import { closeDockSearch, launchGameSafe } from "../../lib/api";
import { t, useLang } from "../../lib/i18n";
import {
  getAllGames,
  refetchAllGames,
  refreshLibrary,
  sortGames,
  useGamesRev,
  useLibrary,
} from "../../lib/library";
import { normalizeSearchText } from "../../lib/search";
import { hasTauri } from "../../lib/tauri";
import { DOCK_SEARCH_QUERY_EVENT, setDockSearchOpen } from "../../lib/uiFlags";
import { emit } from "@tauri-apps/api/event";
import { useStartError } from "../../lib/startError";
import GameIcon from "../GameIcon";
import LibraryLoadError from "../LibraryLoadError";
import { DockSearchIcon } from "../icons";
import StartErrorNotice from "./StartErrorNotice";

/** Stały krok wiersza listy wyników: `min-h-8` (32 px) + `gap-1` (4 px). */
const ROW_HEIGHT = 32;
const ROW_GAP = 4;
const ROW_STEP = ROW_HEIGHT + ROW_GAP;
/** Nadmiarowe wiersze nad i pod oknem przewijania renderowane w DOM. */
const OVERSCAN = 5;

export default function DockSearch() {
  useLang(); // osobny webview: re-render po zmianie języka w oknie głównym
  const { library, loadError } = useLibrary();
  const gamesRev = useGamesRev();
  const [allGames, setAllGames] = useState<Game[]>([]);
  const [ready, setReady] = useState(false);
  const [query, setQuery] = useState("");
  const [index, setIndex] = useState(0);
  const [retrying, setRetrying] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const retryRef = useRef<HTMLButtonElement>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewportH, setViewportH] = useState(0);
  const scrollRafRef = useRef<number | null>(null);
  // Nieudany start: czerwony napis na wierszu gry przez ~4 s (okno zostaje otwarte).
  const { failedId, fail } = useStartError();

  // Wysokość okna listy mierzymy przed malowaniem i reagujemy na zmianę rozmiaru okna.
  useLayoutEffect(() => {
    const el = listRef.current;
    if (!el) return;
    const measure = () => setViewportH(el.clientHeight);
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(
    () => () => {
      if (scrollRafRef.current !== null) cancelAnimationFrame(scrollRafRef.current);
    },
    [],
  );

  // To samo wspólne źródło co taśma i siatka (cache w library.ts) — bez drugiego skanu.
  useEffect(() => {
    let cancelled = false;
    void getAllGames().then((games) => {
      if (cancelled) return;
      setAllGames(games);
      setReady(true);
    });
    return () => {
      cancelled = true;
    };
  }, [gamesRev]);

  // Filtr po tytule z tą samą normalizacją co dawne pole w docku (polskie znaki,
  // wielkość liter); ukryte gry odpadają, wynik alfabetycznie.
  const results = useMemo(() => {
    const hidden = new Set(library.hidden);
    const needle = normalizeSearchText(query.trim());
    const visible = allGames.filter((game) => !hidden.has(game.id));
    const found = needle
      ? visible.filter((game) => normalizeSearchText(game.title).includes(needle))
      : visible;
    return sortGames(found, "name_asc", library.last_played);
  }, [allGames, library.hidden, library.last_played, query]);

  // Zakres wierszy w oknie przewijania (z overscanem) — reszta tylko jako padding.
  const visible = useMemo(() => {
    const count = results.length;
    if (count === 0) return { start: 0, end: 0 };
    const rawStart = Math.floor(scrollTop / ROW_STEP) - OVERSCAN;
    const start = Math.max(0, Math.min(rawStart, count - 1));
    const end = Math.min(
      count,
      Math.max(start + 1, Math.ceil((scrollTop + viewportH) / ROW_STEP) + OVERSCAN),
    );
    return { start, end };
  }, [results.length, scrollTop, viewportH]);

  // Nowa fraza → zaznaczenie wraca na pierwszy wynik, a lista na górę.
  useEffect(() => {
    setIndex(0);
    const el = listRef.current;
    if (el) el.scrollTop = 0;
    setScrollTop(0);
  }, [query]);

  // Zmiana frazy sygnalizuje oknu docka, żeby karuzela taśmy wróciła na start
  // (legacy `_on_search_text`: `scroll_index = 0`). Popup żyje w osobnym
  // webview, więc jedynym nośnikiem jest event; pierwszy render pomijamy.
  const lastQueryRef = useRef(query);
  useEffect(() => {
    if (lastQueryRef.current === query) return;
    lastQueryRef.current = query;
    if (!hasTauri()) return;
    void emit(DOCK_SEARCH_QUERY_EVENT).catch((err) => {
      console.warn("[dock-search] emisja fl:dock-search-query nie powiodła się:", err);
    });
  }, [query]);

  // Autofocus po montażu i po każdym ponownym pokazaniu okna (webview żyje
  // między otwarciami — komponent nie montuje się od nowa). Przy `loadError`
  // fokus trafia na akcję „Spróbuj ponownie”, żeby Enter działał bez Tab;
  // pole szukania zostaje, ale nie przechwytuje wtedy strzałek/Enter.
  const loadErrorRef = useRef(loadError);
  loadErrorRef.current = loadError;
  useEffect(() => {
    const focus = () => {
      if (loadErrorRef.current) {
        retryRef.current?.focus();
        return;
      }
      inputRef.current?.focus();
      inputRef.current?.select();
    };
    focus();
    window.addEventListener("focus", focus);
    return () => window.removeEventListener("focus", focus);
  }, [loadError]);

  // Zaznaczony wiersz zawsze w widoku listy. Gdy wiersz jest poza wyrenderowanym
  // oknem wirtualizacji, najpierw przewijamy po stałym kroku wiersza — po
  // przeliczeniu zakresu wiersz trafia do DOM (scrollIntoView działa dla widocznych).
  useEffect(() => {
    const container = listRef.current;
    if (!container) return;
    if (index < 0 || index >= results.length) return;
    const row = container.querySelector<HTMLElement>(`[data-row="${index}"]`);
    if (row) {
      row.scrollIntoView({ block: "nearest" });
      return;
    }
    const rowTop = index * ROW_STEP;
    const rowBottom = rowTop + ROW_HEIGHT;
    const viewTop = container.scrollTop;
    const viewBottom = viewTop + container.clientHeight;
    let nextTop = viewTop;
    if (rowTop < viewTop) nextTop = rowTop;
    else if (rowBottom > viewBottom) nextTop = rowBottom - container.clientHeight;
    nextTop = Math.max(0, nextTop);
    container.scrollTop = nextTop;
    setScrollTop(nextTop);
  }, [index]);

  /** Zamyka popup i zostawia ślad dla docka — lupa musi wiedzieć, że następny
   *  klik ma otwierać, a nie zamykać już zamknięte okno. */
  const closeSearch = () => {
    setDockSearchOpen(false);
    void closeDockSearch();
  };

  /** Uruchamia grę tym samym `launch_game` co kafle docka; okno zamyka się po starcie. */
  const choose = (game: Game | undefined) => {
    if (!game?.launchTarget) return;
    const target = game.launchTarget;
    void (async () => {
      const result = await launchGameSafe(game.id, target, game.exePath);
      if (!result.ok) {
        // Błąd zostaje w oknie (lista się nie zamyka) — użytkownik widzi, co się stało.
        fail(game, result.error, "dock-search");
        return;
      }
      await refreshLibrary();
      closeSearch();
    })();
  };

  /** „Spróbuj ponownie” po błędzie odczytu biblioteki: ponawia `get_library`, a po sukcesie
   *  unieważnia cache gier (mógł powstać ze skanu przy domyślnej bibliotece). Guard `retrying`
   *  blokuje podwójny start; przycisk zostaje widoczny, tylko `disabled` na czas przebiegu. */
  const retryLibrary = async () => {
    if (retrying) return;
    setRetrying(true);
    try {
      await refreshLibrary();
      void refetchAllGames();
    } finally {
      setRetrying(false);
    }
  };

  // Escape zamyka także wtedy, gdy fokus opuścił pole (np. po kliknięciu wiersza).
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      setQuery("");
      setDockSearchOpen(false);
      void closeDockSearch();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, []);

  const onKeyDown = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    // W bloku błędu biblioteki strzałki/Enter należą do akcji „Spróbuj ponownie”
    // (ma fokus), nie do listy ani do pola szukania.
    if (loadError) return;
    if (results.length === 0) return;
    if (e.key === "ArrowDown") {
      e.preventDefault();
      setIndex((i) => (i + 1) % results.length);
      return;
    }
    if (e.key === "ArrowUp") {
      e.preventDefault();
      setIndex((i) => (i - 1 + results.length) % results.length);
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      choose(results[index]);
    }
  };

  // Przewinięcie listy → aktualizacja zakresu najwyżej raz na ramkę.
  const onListScroll = () => {
    if (scrollRafRef.current !== null) return;
    scrollRafRef.current = requestAnimationFrame(() => {
      scrollRafRef.current = null;
      const el = listRef.current;
      if (el) setScrollTop(el.scrollTop);
    });
  };

  const visibleResults = results.slice(visible.start, visible.end);
  const padTop = visible.start * ROW_STEP;
  const padBottom = (results.length - visible.end) * ROW_STEP;
  // Pasek przewijania pojawia się dopiero przy nadmiarze wysokości — wtedy wiersze
  // dostają 8 px odstępu od paska (`pr-2`); przy małej liście bez paska układ bez zmian.
  const hasScrollbar =
    viewportH > 0 && results.length * ROW_STEP - ROW_GAP > viewportH;

  return (
    // 8 px przezroczystego marginesu wokół panelu — okno ma tło transparent.
    <div className="h-full w-full select-none p-2" onKeyDown={onKeyDown}>
      <div
        role="search"
        aria-label={t("dock.search")}
        className="flex h-full w-full flex-col gap-2 overflow-hidden rounded-xl border border-line-strong bg-panel p-3"
      >
        <div className="flex h-9 flex-shrink-0 items-center gap-2 rounded-lg border border-line-strong bg-panel-deep px-2 focus-within:border-accent">
          <DockSearchIcon className="h-4 w-4 flex-shrink-0 text-muted" />
          <input
            ref={inputRef}
            type="text"
            role="searchbox"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t("dockSearch.placeholder")}
            aria-label={t("dockSearch.placeholder")}
            className="h-full w-full min-w-0 bg-transparent text-sm text-ink caret-accent placeholder:text-muted focus:outline-none"
          />
        </div>

        <div
          ref={listRef}
          onScroll={onListScroll}
          className="scroll-thin min-h-0 flex-1 overflow-y-auto"
        >
          {loadError ? (
            // Wspólny blok z `GameGrid` (ikona + zdanie + akcje, DESIGN §6.5): dopóki
            // `get_library` nie wróci, lista byłaby pusta bez wyjaśnienia. Fokus na
            // „Spróbuj ponownie" (Enter bez Tab); ratunkowy reset biblioteki w tym samym bloku.
            <LibraryLoadError
              className="h-full"
              message={loadError}
              onRetry={() => void retryLibrary()}
              retrying={retrying}
              retryButtonRef={retryRef}
            />
          ) : !ready ? null : results.length === 0 ? (
            <p className="grid h-full place-items-center text-xs text-muted">
              {t("dockSearch.empty")}
            </p>
          ) : (
            <div
              className={"flex flex-col gap-1" + (hasScrollbar ? " pr-2" : "")}
              style={padTop || padBottom ? { paddingTop: padTop, paddingBottom: padBottom } : undefined}
            >
              {visibleResults.map((game, offset) => {
                const i = visible.start + offset;
                const selected = i === index;
                return (
                  <button
                    key={game.id}
                    type="button"
                    data-row={i}
                    aria-current={selected ? "true" : undefined}
                    tabIndex={-1}
                    disabled={!game.launchTarget}
                    onMouseMove={() => {
                      if (index !== i) setIndex(i);
                    }}
                    onClick={() => choose(game)}
                    className={
                      "relative flex min-h-8 w-full items-center gap-2 rounded-md px-2 text-left transition-colors disabled:cursor-default disabled:opacity-50 " +
                      (selected ? "bg-control" : "hover:bg-control")
                    }
                  >
                    {/* Slot paska zaznaczenia — zawsze 2 px, więc wiersz nie skacze. */}
                    <span
                      aria-hidden="true"
                      className={
                        "w-0.5 self-stretch rounded-full " +
                        (selected ? "bg-accent" : "bg-transparent")
                      }
                    />
                    <span className="grid h-6 w-6 flex-shrink-0 place-items-center overflow-hidden rounded-md border border-line bg-panel-deep text-hint font-bold text-muted">
                      <GameIcon game={game} textClassName="text-hint" />
                    </span>
                    <span className="min-w-0 flex-1 truncate text-xs text-ink">{game.title}</span>
                    <span className="flex-shrink-0 text-hint text-muted">{game.source}</span>
                    {failedId === game.id && <StartErrorNotice variant="row" />}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
