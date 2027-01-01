import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import type { Game } from "../data/mock";
import { launchGameSafe, listSteamAccounts, STEAM_ACCOUNTS_CHANGED } from "../lib/api";
import { t, useLang } from "../lib/i18n";
import { filterGames, getGamesResult, refetchAllGames, refreshLibrary, sortGames, useGamesRev, useLibrary } from "../lib/library";
import { pickAndRepairCustomGame } from "../lib/repairGame";
import { useStartError } from "../lib/startError";
import { useVirtualGrid } from "../lib/useVirtualGrid";
import type { GridFilter } from "./TabBar";
import { GridIcon, EyeIcon, SearchIcon, AlertIcon } from "./icons";
import CoverTileV2 from "./v2/CoverTileV2";
import GameContextMenu from "./GameContextMenu";
import ArtworkDialog from "./ArtworkDialog";
import LibraryLoadError from "./LibraryLoadError";
import { Tooltip } from "./Tooltip";

/** Akcja pustego stanu i błędu skanu — jeden styl (DESIGN §6.5, wzorzec `LibrarySection`). */
const EMPTY_ACTION_CLASS =
  "rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";

interface GameGridProps {
  /** Wyszukiwana fraza z paska zakładek (TabBar). */
  search: string;
  /** Aktywne zawężenia z chipów TabBar: `favorites` (ulubione), `recent` (historia uruchomień), `hidden` (tylko ukryte). */
  filter: GridFilter;
  /** Wybrane źródła/launchery (`game.source`); pusta lista = wszystkie. */
  launchers: string[];
  /** Pusta siatka przy niepustej bibliotece → „Wyczyść filtry" (fraza + chipy + launchery). */
  onClearFilters: () => void;
  /** Pusta biblioteka → „Odśwież bibliotekę" (ponowny skan platform + `library.json`). */
  onRefreshLibrary: () => void;
  /** Wszystkie gry odfiltrowane przez `library.hidden` → „Pokaż ukryte gry". */
  onUnhideAll: () => void;
}

/**
 * Siatka okładek: auto-fill kafli 208×97 px (≈460:215), bez podpisów, odstępy
 * 16 px (x) × 14 px (y); ramka `accent` wyłącznie na hoverze (brak trwałego zaznaczenia).
 * 5 kolumn przy oknie 1280, 4 przy minWidth 1024.
 * Dane z backendu (skan + gry własne).
 * Nawigacja klawiatury: roving tabindex — dokładnie jeden kafel ma `tabIndex=0` (aktywny),
 * Tab wchodzi na niego; strzałki ←/→/↑/↓ oraz Home/End przenoszą fokus (i wirtualne okno)
 * na dowolny kafel biblioteki, Enter = start. CTA `▶ Graj` nakładki nie jest przystankiem Tab.
 * Filtr `recent`: gry z wpisem w `library.last_played` (bez limitu i bez progu),
 * zawsze malejąco po `last_played`; select sortowania jest wtedy wyłączony.
 * Filtr `favorites`: gry z `library.favorites`, sortowane wybranym trybem.
 * Widok „Ukryte” (`filter.hidden`): wyłącznie gry z `library.hidden` (przywracanie przez PPM → Pokaż).
 * Chipy są niezależne i nakładają się na siebie oraz na wybór launcherów (AND).
 */
export default function GameGrid({
  search,
  filter,
  launchers,
  onClearFilters,
  onRefreshLibrary,
  onUnhideAll,
}: GameGridProps) {
  useLang();
  const { library, loadError, saveError, clearSaveError } = useLibrary();
  const [allGames, setAllGames] = useState<Game[] | null>(null); // null = ładowanie
  // Nieudany skan (≠ pusta biblioteka) — UI pokazuje błąd z akcją „Ponów” zamiast pustej siatki.
  const [scanError, setScanError] = useState<string | null>(null);
  // Konto aktualnie zalogowane w Steam (`most_recent` / AutoLoginUser) — do hinta „restart Steam"
  // przy kafelkach z innym kontem. `null` = nieznane (brak backendu) → bez hinta.
  const [activeAccount, setActiveAccount] = useState<string | null>(null);
  // Nieudany start gry — ten sam sygnał co w docku: `failedId` gaśnie po 4 s
  // (`useStartError`), a czerwony `StartErrorNotice` rysuje się na kaflu, który zawiódł.
  const { failedId, fail, clear } = useStartError();
  // Gry, których `launch_game` trwa. Drugie wywołanie tej samej gry (klik w trybie `single`,
  // dwuklik, Enter) mogłoby zawieść po fakcie i pomalować kafel mimo uruchomionej gry.
  const launching = useRef<Set<string>>(new Set());
  // Roving tabindex siatki: `activeIndex` = jedyny kafel z `tabIndex=0` (przystanek Tab),
  // `focusedIndex` = kafel faktycznie sfokusowany (przypięty w oknie wirtualizacji).
  const [activeIndex, setActiveIndex] = useState(0);
  const [focusedIndex, setFocusedIndex] = useState<number | null>(null);
  const pendingFocus = useRef<number | null>(null);
  const scrollNodeRef = useRef<HTMLDivElement | null>(null);
  // Menu kontekstowe kafelka: gra + pozycja kursora (e.clientX/Y); null = zamknięte.
  const [menu, setMenu] = useState<{ game: Game; x: number; y: number } | null>(null);
  // Dialog grafiki (ArtworkDialog); null = zamknięty. Stan tu, nie w menu —
  // menu znika po wyborze pozycji, dialog musi zostać w drzewie.
  const [artGame, setArtGame] = useState<Game | null>(null);
  const closeArtDialog = useCallback(() => setArtGame(null), []);
  // Rewizja cache gier — zmiana (np. po zmianie okładki) = ponowny refetch.
  const gamesRev = useGamesRev();
  // Stabilne zamknięcie — bez resubskrypcji listenerów w GameContextMenu.
  const closeMenu = useCallback(() => setMenu(null), []);

  // Jedno wspólne źródło gier (cache w library.ts) — dock korzysta z tego samego.
  // Wynik jest jawny: `ok: false` = błąd skanu (nie cache'owany → „Ponów” ponawia).
  useEffect(() => {
    let cancelled = false;
    void getGamesResult().then((result) => {
      if (cancelled) return;
      if (result.ok) {
        setScanError(null);
        setAllGames(result.games);
      } else {
        setScanError(result.error);
        setAllGames(null);
      }
    });
    return () => {
      cancelled = true;
    };
  }, [gamesRev]);

  // Aktywne konto Steam — odczyt obok ładowania biblioteki (nie per kafel), powtarzany po
  // przełączeniu konta w SteamSwitcher (event `STEAM_ACCOUNTS_CHANGED`).
  // Błąd/brak backendu (`vite dev`) → `null` = brak hinta restartu.
  useEffect(() => {
    let cancelled = false;
    const load = () => {
      listSteamAccounts()
        .then((list) => {
          if (!cancelled) setActiveAccount(list.find((a) => a.active)?.name ?? null);
        })
        .catch(() => undefined);
    };
    load();
    window.addEventListener(STEAM_ACCOUNTS_CHANGED, load);
    return () => {
      cancelled = true;
      window.removeEventListener(STEAM_ACCOUNTS_CHANGED, load);
    };
  }, []);

  const visible = useMemo(() => {
    if (!allGames) return [];
    // Zwykle ukryte odpadają; w widoku „Ukryte" zostają wyłącznie gry z library.hidden.
    const hiddenSet = new Set(library.hidden);
    let base = filterGames(allGames, { search, hidden: filter.hidden ? [] : library.hidden });
    if (filter.hidden) base = base.filter((g) => hiddenSet.has(g.id));
    // Launchery: pusta lista = wszystkie; inaczej tylko wybrane źródła.
    if (launchers.length > 0) {
      const selected = new Set(launchers);
      base = base.filter((g) => selected.has(g.source));
    }
    // Chipy zawężają dodatkowo i kumulują się (ulubione AND ostatnio grane).
    if (filter.favorites) {
      const favorites = new Set(library.favorites);
      base = base.filter((g) => favorites.has(g.id));
    }
    if (filter.recent) {
      // Cała historia uruchomień — bez limitu 6 i bez progu 2 gier, zawsze malejąco.
      return base
        .filter((g) => (library.last_played[g.id] ?? 0) > 0)
        .sort(
          (a, b) =>
            (library.last_played[b.id] ?? 0) - (library.last_played[a.id] ?? 0) ||
            a.title.localeCompare(b.title),
        );
    }
    return sortGames(base, library.sort_mode, library.last_played);
  }, [allGames, search, filter, launchers, library.hidden, library.sort_mode, library.last_played, library.favorites]);

  // Sygnatura listy (kolejność + identyfikatory) — zmiana np. po ulubionych/historii cofa roving.
  const visibleKey = useMemo(() => visible.map((g) => g.id).join("\u0000"), [visible]);

  // Wirtualizacja wierszowa (2026-12-18): renderuje tylko wiersze widoczne w kontenerze
  // przewijania + 2 wiersze overscanu. Liczba kolumn z auto-fill minmax(260px,1fr) gap-3,
  // wysokość wiersza mierzona z kafla (fallback 16:9). Pełną wysokość listy dają
  // paddingTop/paddingBottom na siatce; przy małej bibliotece `virtualized=false` = układ 1:1.
  // Szerokość treści do liczenia kolumn uwzględnia padding-right kontenera (8 px przy pasku).
  // `visibleStart`/`visibleEnd` z hooka = widoczny fragment (bez overscanu) do czyszczenia fokusa.
  const virtual = useVirtualGrid({ count: visible.length });
  const activeTile = visible.length > 0 ? Math.min(activeIndex, visible.length - 1) : 0;
  // Gdy fokus jest poza siatką i lista jest przewinięta, przystanek Tab nie może zostać
  // w wierszu poza oknem wirtualizacji (inaczej Tab pominąłby siatkę) — clamp do okna.
  const tabStop =
    focusedIndex === null && virtual.virtualized
      ? Math.max(virtual.startIndex, Math.min(activeTile, virtual.endIndex - 1))
      : activeTile;

  // Po zmianie filtra/danych nie ma już zaznaczenia do przenoszenia (brak trwałego stanu).

  // Pusty stan ma trzy warianty (jeden warunek, bez powtórek w JSX):
  // - `library`  — skan nie znalazł żadnej gry,
  // - `hidden`   — gry są, ale wszystkie odfiltrowane przez `library.hidden` (brak frazy/chipów/launcherów),
  // - `filtered` — fraza / chip / launcher zostawiły zero trafień (tylko tu „Wyczyść filtry" ma sens).
  // Widok „Ukryte" nie jest stanem „wszystkie gry ukryte" — brak trafień to zwykły `filtered` z `emptyHiddenList`.
  const emptyLibrary = allGames !== null && allGames.length === 0;
  const noRefinements = !search.trim() && !filter.favorites && !filter.recent && !filter.hidden && launchers.length === 0;
  const allHidden = !emptyLibrary && allGames !== null && visible.length === 0 && noRefinements;
  const emptyKind: "library" | "hidden" | "filtered" = emptyLibrary
    ? "library"
    : allHidden
      ? "hidden"
      : "filtered";

  // Zmiana widoku (zakładka/filtr/szukanie/sortowanie/nowa lista gier) może usunąć kafel spod
  // kursora bez `pointerleave`/`blur` — napis błędu startu zostałby „przyklejony”, więc czyścimy.
  useEffect(() => {
    clear();
    pendingFocus.current = null;
    setActiveIndex(0);
    setFocusedIndex(null);
  }, [filter, search, launchers, library.sort_mode, library.hidden, gamesRev, clear, visibleKey]);

  /** „Ponów” po błędzie skanu — czyści cache gier i podbija rewizję, więc efekt wyżej
   *  woła `getGamesResult` jeszcze raz (nieudany przebieg nie był cache'owany). */
  const retryScan = useCallback(() => {
    setScanError(null);
    setAllGames(null);
    void refetchAllGames();
  }, []);

  /** „Spróbuj ponownie" po błędzie odczytu biblioteki: ponawia `get_library`, a po
   *  sukcesie unieważnia cache gier (mógł powstać ze skanu przy domyślnej bibliotece). */
  const retryLibrary = useCallback(async () => {
    await refreshLibrary();
    void refetchAllGames();
  }, []);

  /** Uruchamia grę; po sukcesie odświeża bibliotekę (last_played) i gasi poprzedni sygnał błędu,
   *  po błędzie pokazuje ten sam notice co dock (`useStartError` → 4 s TTL, log z kontekstem gry).
   *  Brak `launchTarget` nie jest tu wyciszany — backend odrzuci pusty cel (`Err`), więc komunikat
   *  trafia w notice zamiast ginąć. */
  const launch = useCallback(
    async (game: Game) => {
      if (launching.current.has(game.id)) return;
      launching.current.add(game.id);
      try {
        // Gra własna bez pliku (import profilu z innego PC): klik/dwuklik/Enter
        // i nakładka prowadzą do wskazania `.exe`, nie do startu. Sukces odświeża
        // listę w helperze; anulowanie i zapis nie są błędem.
        if (game.needsRepair) {
          const error = await pickAndRepairCustomGame(game);
          if (error && error !== "cancel") fail(game, error, "GameGrid");
          return;
        }
        const result = await launchGameSafe(game.id, game.launchTarget ?? "", game.exePath);
        if (result.ok) {
          clear();
          await refreshLibrary();
        } else {
          fail(game, result.error, "GameGrid");
        }
      } finally {
        launching.current.delete(game.id);
      }
    },
    [clear, fail],
  );

  const onTileKeyDown = (game: Game, index: number) => (e: KeyboardEvent<HTMLButtonElement>) => {
    if (e.key === "Enter") {
      e.preventDefault();
      void launch(game);
      return;
    }
    const cols = Math.max(1, virtual.columns);
    const last = visible.length - 1;
    let target: number;
    switch (e.key) {
      case "ArrowRight":
        target = index + 1;
        break;
      case "ArrowLeft":
        target = index - 1;
        break;
      case "ArrowDown":
        target = index + cols;
        break;
      case "ArrowUp":
        target = index - cols;
        break;
      case "Home":
        target = 0;
        break;
      case "End":
        target = last;
        break;
      default:
        return;
    }
    e.preventDefault();
    if (target < 0 || target > last || target === index) return;
    pendingFocus.current = target;
    setActiveIndex(target);
    virtual.scrollToIndex(target);
  };

  // Tytuł gry z trwającym błędem startu — treść trwałego live-regionu pod slotem (patrz JSX).
  const failedTitle = failedId ? (allGames?.find((g) => g.id === failedId)?.title ?? null) : null;

  const rendered = virtual.virtualized
    ? visible.slice(virtual.startIndex, virtual.endIndex)
    : visible;

  // Stabilny callback ref kontenera przewijania (nie inline arrow — zmieniający się ref
  // powoduje pętle detach/attach i gubi pomiar hooka).
  const setScrollNode = useCallback(
    (node: HTMLDivElement | null) => {
      scrollNodeRef.current = node;
      virtual.scrollRef(node);
    },
    [virtual.scrollRef],
  );

  // Po każdym renderze: jeśli nawigacja zażądała fokusa, znajdź kafel w DOM (okno
  // wirtualizacji mógł jeszcze nie objąć wiersza — wtedy kolejny render po `scrollToIndex`)
  // i przenieś fokus bez przewijania (scroll robi `scrollToIndex`).
  useEffect(() => {
    const idx = pendingFocus.current;
    if (idx === null) return;
    if (idx < 0 || idx >= visible.length) {
      pendingFocus.current = null;
      return;
    }
    const btn = scrollNodeRef.current?.querySelector<HTMLButtonElement>(
      `button[data-grid-index="${idx}"]`,
    );
    if (!btn) return;
    pendingFocus.current = null;
    btn.focus({ preventScroll: true });
    btn.scrollIntoView({ block: "nearest", inline: "nearest" });
  });

  // Kafel z fokusem: (1) zniknął z DOM (przewinięcie poza overscan) — przeglądarka cicho
  // przeniosła fokus na body; (2) wyjechał poza widoczny fragment (przewinięcie kółkiem o 1–2
  // wiersze, nadal w overscanie) — zdejmij fokus, żeby Enter nie uruchomił niewidocznej gry;
  // Tab wróci na kafel z okna (tabStop). Fokus na CTA nakładki (poza button[data-grid-index])
  // nie jest ruszany.
  // Kolejność efektów: `pendingFocus` jest zadeklarowany wyżej, więc w tym samym commicie
  // najpierw przenosi fokus — `document.activeElement` to już nowy, widoczny kafel (stąd
  // warunek patrzy na `document.activeElement`, nie na `focusedIndex` z tego renderu).
  useEffect(() => {
    if (focusedIndex === null) return;
    const container = scrollNodeRef.current;
    const active = document.activeElement;
    if (!container || !container.contains(active)) {
      setFocusedIndex(null);
      return;
    }
    const btn = active instanceof HTMLElement ? active.closest<HTMLButtonElement>("button[data-grid-index]") : null;
    if (!btn) return;
    const idx = Number(btn.dataset.gridIndex);
    if (Number.isFinite(idx) && (idx < virtual.visibleStart || idx >= virtual.visibleEnd)) {
      btn.blur();
      setFocusedIndex(null);
    }
  });

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      {/* Trwały live-region błędu startu (`role="alert"`, ukryty wizualnie): kontener jest
          w DOM zawsze, zmienia się tylko jego treść — alert wstawiony razem z tekstem bywa
          pomijany przez czytniki. Widoczny komunikat zostaje na kaflu (`StartErrorNotice`). */}
      <div role="alert" className="sr-only">
        {failedId ? `${t("dock.launchFailed")}${failedTitle ? `: ${failedTitle}` : ""}` : ""}
      </div>

      {loadError ? (
        // Błąd odczytu biblioteki ma pierwszeństwo nad skanem: dopóki `get_library` nie
        // wróci, mutacje są zablokowane, więc nie pokazujemy kafli ani pustego stanu.
        // Wspólny blok z drugą akcją ratunkową (reset biblioteki, DESIGN §6.5).
        <LibraryLoadError message={loadError} onRetry={() => void retryLibrary()} className="min-h-0 flex-1" />
      ) : saveError ? (
        // Backend odrzucił zapis (np. „odmowa nadpisania pustą biblioteką"); stan jest
        // już przywrócony z dysku przez `refreshLibrary()`. Ten sam blok co błąd odczytu
        // (ikona + jedno zdanie + jedna akcja, DESIGN §6.5) — treść to komunikat backendu.
        <div className="grid min-h-0 flex-1 place-items-center">
          <div className="flex max-w-xs flex-col items-center gap-3 text-center">
            <span aria-hidden="true" className="text-danger">
              <AlertIcon className="h-5 w-5" />
            </span>
            <Tooltip content={saveError} variant="multiline" describe>
            <p role="alert" className="m-0 text-value text-muted">
              {saveError}
            </p>
            </Tooltip>
            <button
              type="button"
              onClick={() => {
                clearSaveError();
                void retryLibrary();
              }}
              className={EMPTY_ACTION_CLASS}
            >
              {t("library.loadErrorAction")}
            </button>
          </div>
        </div>
      ) : scanError ? (
        // Błąd skanu (≠ pusta biblioteka): ten sam blok co pusty stan — ikona + jedno zdanie
        // + jedna akcja (DESIGN §6.5) — tylko treść i akcja „Ponów”. Bez nowego komponentu.
        <div className="grid min-h-0 flex-1 place-items-center">
          <div className="flex max-w-xs flex-col items-center gap-3 text-center">
            <span aria-hidden="true" className="text-danger">
              <AlertIcon className="h-5 w-5" />
            </span>
            <Tooltip content={scanError} variant="multiline" describe>
            <p role="alert" className="m-0 text-value text-muted">
              {t("grid.scanError")}
            </p>
            </Tooltip>
            <button type="button" onClick={retryScan} className={EMPTY_ACTION_CLASS}>
              {t("grid.scanErrorAction")}
            </button>
          </div>
        </div>
      ) : allGames === null || visible.length > 0 ? (
        <div
          ref={setScrollNode}
          // Pasek tylko gdy potrzeba (`scroll-thin`): bez rezerwacji obu krawędzi,
          // więc siatka stoi symetrycznie w panelu — wcześniejsze
          // `[scrollbar-gutter:stable_both-edges]` zostawiało 10 px pasa po obu
          // stronach także bez przewijania (DESIGN §6).
          // Gdy pasek jest widoczny, `padding-right: 8 px` (scrollbarGap z hooka) daje
          // odstęp kafli od paska; mała biblioteka bez paska nie dostaje żadnego paddingu.
          style={
            virtual.scrollbarGap > 0 ? { paddingRight: virtual.scrollbarGap } : undefined
          }
          // `pt-1` (4 px): zapas u góry na hover kafla (`translateY(-2px)`) i obwódkę
          // fokusa (outline 2 px + offset 2 px) — bez tego pierwszy rząd był ucinany
          // górną krawędzią kontenera przy `scrollTop = 0` (2027-01-01).
          className="scroll-thin min-h-0 flex-1 overflow-y-auto overflow-x-hidden pt-1"
        >
          <div
            ref={virtual.gridRef}
            onFocus={(e) => {
              const btn = (e.target as HTMLElement).closest<HTMLButtonElement>(
                "button[data-grid-index]",
              );
              if (!btn) return;
              const idx = Number(btn.dataset.gridIndex);
              if (!Number.isFinite(idx)) return;
              setActiveIndex(idx);
              setFocusedIndex(idx);
            }}
            onBlur={(e) => {
              const next = e.relatedTarget as Node | null;
              if (!next || !e.currentTarget.contains(next)) setFocusedIndex(null);
            }}
            // Wysokość pustych pasów (scroll spacer) tylko gdy lista jest przycięta;
            // mała biblioteka nie dostaje żadnego inline style.
            style={
              virtual.virtualized
                ? { paddingTop: virtual.paddingTop, paddingBottom: virtual.paddingBottom }
                : undefined
            }
            className={
              // v2: auto-fill od 260 px, `gap-3` (12 px). Przy wnętrzu 1142 px
              // (okno 1200 − paddingi paneli) wychodzą 4 kolumny po ~276 px;
              // 5. kolumna wymagałaby 1300 + 48 px odstępów.
              "grid justify-start grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3"
            }
          >
            {rendered.map((game: Game, i: number) => {
              const idx = virtual.virtualized ? virtual.startIndex + i : i;
              return (
                <CoverTileV2
                  key={game.id}
                  game={game}
                  tabIndex={idx === tabStop ? 0 : -1}
                  gridIndex={idx}
                  onKeyDown={onTileKeyDown(game, idx)}
                  // `▶ Graj` w nakładce hovera (wspólny `TileHoverOverlay`) — jedyna akcja startu.
                  onLaunch={() => void launch(game)}
                  // Konto Steam przypisane w PPM → dyskretna podpowiedź przy PLAY (null = auto).
                  account={library.accounts[game.id] ?? null}
                  // Konto aktywne w Steam → kafel sam pokazuje w nakładce hovera dopisek
                  // o przelogowaniu (`gameGrid.steamRestartNotice`); pasek nad siatką nie istnieje.
                  activeAccount={activeAccount}
                  // PPM na kafelku → menu kontekstowe (pin/ukryj/ulubione), patrz GameContextMenu.
                  onContextMenu={(e) => {
                    e.preventDefault();
                    setMenu({ game, x: e.clientX, y: e.clientY });
                  }}
                  // Serduszko w rogu — wskaźnik, nie przycisk (stan z `library.favorites`).
                  favorite={library.favorites.includes(game.id)}
                  // Nieudany start tej gry → ten sam `StartErrorNotice` co kafel docka.
                  failed={failedId === game.id}
                />
              );
            })}
          </div>
        </div>
      ) : (
        // Pusty stan (DESIGN.md §6.5 — ikona + jedno zdanie + jedna akcja). Trzy warianty
        // (`emptyKind`): brak gier w bibliotece → odśwież skan; wszystkie gry ukryte →
        // pokaż ukryte; fraza/chipy/launchery bez trafień → wyczyść zawężenia.
        // W widoku „Ukryte" pustka ma własny tekst (`grid.emptyHiddenList`), akcja bez zmian.
        <div className="grid min-h-0 flex-1 place-items-center">
          <div className="flex max-w-xs flex-col items-center gap-3 text-center">
            <span aria-hidden="true" className="text-muted">
              {emptyKind === "library" ? (
                <GridIcon className="h-5 w-5" />
              ) : emptyKind === "hidden" ? (
                <EyeIcon className="h-5 w-5" />
              ) : (
                <SearchIcon className="h-5 w-5" />
              )}
            </span>
            <p className="m-0 text-value text-muted">
              {emptyKind === "library"
                ? t("grid.emptyLibrary")
                : emptyKind === "hidden"
                  ? t("grid.emptyHidden")
                  : !search.trim() && filter.hidden
                    ? t("grid.emptyHiddenList")
                    : !search.trim() && filter.favorites
                      ? t("grid.emptyFavorites")
                      : !search.trim() && filter.recent
                        ? t("grid.emptyRecent")
                        : t("grid.empty")}
            </p>
            <button
              type="button"
              onClick={
                emptyKind === "library"
                  ? onRefreshLibrary
                  : emptyKind === "hidden"
                    ? onUnhideAll
                    : onClearFilters
              }
              className={EMPTY_ACTION_CLASS}
            >
              {emptyKind === "library"
                ? t("grid.emptyLibraryAction")
                : emptyKind === "hidden"
                  ? t("grid.emptyHiddenAction")
                  : t("grid.emptyClearFilters")}
            </button>
          </div>
        </div>
      )}

      {/* Menu kontekstowe kafelka (fixed względem viewportu, nad siatką). */}
      {menu && (
        <GameContextMenu
          game={menu.game}
          position={{ x: menu.x, y: menu.y }}
          onChangeArtwork={(g) => setArtGame(g)}
          onClose={closeMenu}
        />
      )}

      {/* Dialog grafiki gry (PPM → „Zmień grafikę…") */}
      {artGame && <ArtworkDialog game={artGame} onClose={closeArtDialog} />}
    </div>
  );
}
