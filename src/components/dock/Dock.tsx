import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal, flushSync } from "react-dom";
import type { Game } from "../../data/mock";
import {
  dockEffectiveScale,
  dockSetTrim,
  hideDockTooltip,
  launchGameSafe,
  layoutDock,
  closeDockSearch,
  openDockSearch,
  setStartMode,
  showDockMenu,
  showDockTooltip,
} from "../../lib/api";
import { measureTooltipWidth } from "../../lib/dockTooltipMeasure";
import { t, useLang } from "../../lib/i18n";
import {
  getAllGames,
  movePinned,
  refreshLibrary,
  sortGames,
  useGamesRev,
  useLibrary,
} from "../../lib/library";
import {
  countSlots,
  rotated,
  rotatedRepeat,
  STRIP_PAD_PX,
  stripContentPx,
  TILE_PX,
  TILE_STEP_PX,
} from "../../lib/dockCarousel";
import {
  startDockDrag,
  type DockDragController,
  type DockDragState,
  type DockOrientation,
} from "../../lib/dockDrag";
import { listen } from "@tauri-apps/api/event";
import { hasTauri } from "../../lib/tauri";
import { reloadSettings, SETTINGS_CHANGED_KEY, useSettings, type DockEdge } from "../../lib/settings";
import { DOCK_MENU_INITIAL_SIZE, type DockMenuPayload } from "../../lib/dockMenu";
import { useStartError } from "../../lib/startError";
import StartErrorNotice from "./StartErrorNotice";
import { AlertIcon, DockSearchIcon, GearIcon, GridIcon } from "../icons";
import GameIcon from "../GameIcon";
import { SquircleClipDefs, SQUIRCLE_CLIP_STYLE } from "./SquircleClip";
import {
  DOCK_SEARCH_QUERY_EVENT,
  getDockPopupMode,
  isDockSearchOpen,
  setDockPopupMode,
  setDockSearchOpen,
} from "../../lib/uiFlags";

const WHEEL_NOTCH = 24; // px akumulacji kółka na jeden krok karuzeli
const WHEEL_STEP_MS = 80; // ms — najwyżej jeden krok kółka w tym oknie (bez migotania)
const WHEEL_PAGE = 264; // px zastępczy dla `deltaMode: 2` bez zmierzonej taśmy
const TIP_DELAY = 250; // ms — opóźnienie pokazania okna tooltipa z nazwą gry
/** Dojazd taśmy po kroku — jedno źródło ruchu: CSS transition na `transform`. */
const SLIDE_MS = 260;
const SLIDE_EASE = "cubic-bezier(0.25, 1, 0.5, 1)";
/** Hover kafla (efekt macOS): skale 1.14 / 1.03 żyją w klasach Tailwind niżej. */
const TILE_BASE = TILE_PX; // bok kafla taśmy w jednostkach kapsuły
const DRAG_THRESHOLD = 4; // px — poniżej tego pointerdown to zwykły klik (start gry)
const GHOST_SCALE = 1.15; // duch ikony ~1.15× kafla (legacy: 48 × 1.15)
const INSERT_REACH = 15; // połowa długości linii wstawienia (× dockScale, jak legacy)
const CLICK_SUPPRESS_MS = 300; // po przeciągnięciu klik nie może uruchomić gry

/** Powrót do pełnej aplikacji (bez otwierania ustawień). */
function goToApp() {
  void setStartMode("app").catch((err) => {
    console.warn("setStartMode(app) nie powiódł się:", err);
  });
}

/** Punkt w prostokącie ekranowym elementu — upuszczenie „w taśmie” vs poza dockiem. */
function isInsideRect(el: HTMLElement | null, x: number, y: number): boolean {
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return x >= r.left && x <= r.right && y >= r.top && y <= r.bottom;
}

/** Geometria taśmy zmierzona w chwili startu przeciągania (screen coords).
 *  Oś liczona z realnych rectów kafli, więc działa w obu orientacjach i skali. */
interface DragGeom {
  ids: string[];
  centers: Array<{ x: number; y: number }>;
  /** Rzut środka kafla na oś taśmy (0 = środek pierwszego kafla). */
  proj: number[];
  axis: { x: number; y: number };
  /** Średni odstęp środków sąsiednich kafli wzdłuż osi (ekran, po skali). */
  step: number;
  dragIndex: number;
  /** Migawka `pinned` ze startu — kolejność nie zmienia się w trakcie przeciągania. */
  pinned: readonly string[];
}

/** Linia wstawienia: środek + kąt osi taśmy (div pionowy obrócony o ten kąt). */
interface DragLine {
  x: number;
  y: number;
  angle: number;
}

/** Which container holds the dragged tiles: pinned tiles live in their own group
 *  (`pinsRef`), the carousel lives inside the strip (`stripRef`). */
type DragKind = "pins" | "strip";

interface DragPending {
  id: string;
  pointerId: number;
  x: number;
  y: number;
  el: HTMLButtonElement;
  pinned: readonly string[];
  kind: DragKind;
}

interface DragActive {
  id: string;
  pointerId: number;
  el: HTMLButtonElement;
  kind: DragKind;
  geom: DragGeom;
  insert: number;
  line: DragLine;
}

interface DragView {
  id: string;
  x: number;
  y: number;
  line: DragLine;
}

function GripDots({
  vertical = false,
}: {
  /** Pionowa kapsuła: ten sam wzór 6×2 czytany w poprzek osi taśmy. */
  vertical?: boolean;
}) {
  // Ten sam wzór kropek, tylko czytany wzdłuż osi taśmy: w pionie 6 kolumn × 2 rzędy.
  // Kropki są zwykłym tłem: przeciąganie okna startuje z `onPointerDown` kontenera
  // uchwytu (bąbelkuje do powłoki docka), nie z natywnego `data-tauri-drag-region`.
  // Jeden `<svg>` zamiast siatki `<span>`: przy skali kapsuły (~0,51) kwadraty 2,5 px
  // antyaliasowały się w postrzępioną kreskę; wektorowe okręgi (r = 1,25 CSS px)
  // zostają gładkie w każdej skali. Rytm jak w poprzedniej siatce spanów: `gap-x`
  // 4,5 px, `gap-y` 4 px (osie ekranu, w obu orientacjach) — `viewBox` w skali ×2.
  // Sam `<svg>` ma `pointer-events-none` (klasa niżej): `pointerdown` zawsze trafia
  // w kontener uchwytu, więc chwyt za kropki i za tło uchwytu startuje tak samo.
  const dots = Array.from({ length: 12 }, (_, i) => {
    const six = Math.floor(i / 2); // przebieg 6 kropek, wzdłuż osi taśmy
    const two = i % 2; // para 2 kropek, w poprzek osi taśmy
    return vertical
      ? { cx: 2.5 + six * 14, cy: 2.5 + two * 13, key: i }
      : { cx: 2.5 + two * 14, cy: 2.5 + six * 13, key: i };
  });
  return (
    <svg
      aria-hidden="true"
      viewBox={vertical ? "0 0 75 18" : "0 0 19 70"}
      width={vertical ? 37.5 : 9.5}
      height={vertical ? 9 : 35}
      fill="currentColor"
      className="pointer-events-none block flex-shrink-0 text-ink"
    >
      {dots.map((d) => (
        <circle key={d.key} cx={d.cx} cy={d.cy} r={2.5} />
      ))}
    </svg>
  );
}

function StripArrow({
  dir,
  vertical = false,
  onClick,
  onHover,
}: {
  /** -1 = wstecz (lewo/góra), 1 = dalej (prawo/dół). */
  dir: -1 | 1;
  /** Pionowa taśma: strzałki nad i pod taśmą, trójkąt obrócony o ±90°. */
  vertical?: boolean;
  /** Zawsze aktywna: jeden krok karuzeli z zawijaniem modulo (także przy kilku kaflach). */
  onClick: () => void;
  /** Tooltip docka (ten sam `handleTip` co kafle): tytuł = `aria-label`, `null` = schowaj. */
  onHover: (title: string | null, el?: HTMLElement) => void;
  /** Cienki chevron (stroke 1.75) zamiast wypełnionego trójkąta. */
}) {
  useLang();
  const label = vertical
    ? dir === -1
      ? t("dock.scrollUp")
      : t("dock.scrollDown")
    : dir === -1
      ? t("dock.scrollLeft")
      : t("dock.scrollRight");
  // Chevron rysowany od prawej (`M9 5l7 7-7 7`), więc obrót liczy się od „w prawo”.
  const chevronTurn = vertical
    ? dir === -1
      ? "-rotate-90"
      : "rotate-90"
    : dir === -1
      ? "rotate-180"
      : "";
  // Margines tylko po stronie taśmy: granicę z separatorem (16 px) trzyma separator,
  // inaczej marginesy sumują się (8 + 16 = 24 zamiast 16). Wartości ze skali §4.
  const spacing = vertical
    ? dir === -1
      ? "mt-2 mb-2"
      : "mt-2 mb-0"
    : dir === -1
      ? "ml-2 mr-2"
      : "ml-2 mr-0";
  return (
    <button
      type="button"
      onClick={onClick}
      onPointerEnter={(e) => onHover(label, e.currentTarget)}
      onPointerLeave={() => onHover(null)}
      onFocus={(e) => {
        // Dymek z fokusa tylko przy nawigacji klawiaturą (`:focus-visible`) —
        // fokus po kliknięciu/po zamknięciu menu nie zostawia wiszącego dymka.
        if (e.currentTarget.matches(":focus-visible")) onHover(label, e.currentTarget);
      }}
      onBlur={() => onHover(null)}
      aria-label={label}
      className={
        // Hit-area 48 px wzdłuż osi (24 px renderowane przy skali 0,5) bez
        // powiększania trójkąta: pudełko rośnie tylko o 4 px, resztę dokłada
        // `::before` w negatywnym insetcie — dokładnie do krawędzi marginesu 8 px,
        // więc nie nachodzi na taśmę ani separator.
        "relative grid flex-shrink-0 cursor-pointer place-items-center text-muted opacity-100 transition-colors before:absolute before:-inset-2 before:content-[''] hover:text-ink " +
        (vertical ? "h-8 w-9 " : "h-9 w-8 ") +
        spacing
      }
    >
      <svg
        // Cienki chevron na siatce 24 px — czytelny także po skali docka.
        viewBox="0 0 24 24"
        aria-hidden="true"
        fill="none"
        stroke="currentColor"
        strokeWidth={1.75}
        strokeLinecap="round"
        strokeLinejoin="round"
        className={"h-5 w-5 " + chevronTurn}
      >
        <path d="M9 5l7 7-7 7" />
      </svg>
    </button>
  );
}

/** Hover kafla (2026-12-11): rośnie **tylko rozmiar**, środek kafla stoi w miejscu
 *  — kursor `scale(1.14)`, sąsiedzi ±1 `scale(1.03)`. Wcześniej hover skalował
 *  i wysuwał kafel o 4 px w głąb ekranu; na pionowym docku przy krawędzi ikona
 *  odjeżdżała od osi kolumny, więc przesunięcie usunięto. Wszystko CSS
 *  (`hover:` + `:has(+ *:hover)` / `&:hover + *`) — zero stanu React i zero
 *  re-renderu na `mousemove`. Animowany jest wyłącznie transform (180 ms);
 *  cień i `z-index` wchodzą od razu. To lokalny wyjątek od reguły „hover nie
 *  zmienia rozmiaru ani pozycji” z `docs/DESIGN.md` §5 — patrz adnotacja. */
function tileHoverClasses(): string {
  // (2026-12-13): 1.10 → 1.13 na prośbę użytkownika („odrobinę bardziej”).
  // Zapas wystarcza: kafel 86 px w kapsule 116 px ma 15 px marginesu + 8 px
  // przezroczystego okna, a taśma tnie dopiero 14 px poza obrysem
  // (`overflow-clip-margin`); nawet aktywny kafel 86 px rośnie ~6 px/stronę.
  // Sąsiedzi tylko drgają (1.02).
  return (
    "transition-transform duration-[180ms] ease-[cubic-bezier(0.22,1,0.36,1)] " +
    "hover:z-20 hover:shadow-[0_12px_28px_rgb(0_0_0/0.55)] " +
    "hover:scale-[1.13] has-[+*:hover]:scale-[1.02] [&:hover+*]:scale-[1.02]"
  );
}

/** Powierzchnia kafla docka: tło, 1-px obrys i wewnętrzny highlight — **wszystko
 *  przycięte do squircle**. Wcześniej warstwy te siedziały na prostokątnym
 *  `<button>` (`rounded-[10px]`), więc na hover (scale) wokół squirclowej ikony
 *  było widać „większy kwadrat" (runda 7). `group/tile` dodaje button. */
function TileSurface() {
  return (
    <span
      aria-hidden="true"
      className="pointer-events-none absolute inset-0 bg-edge group-hover/tile:bg-line-edge"
      style={SQUIRCLE_CLIP_STYLE}
    >
      <span
        className="absolute inset-px bg-panel shadow-[inset_0_1px_0_rgb(255_255_255/0.08)] group-hover/tile:bg-control"
        style={SQUIRCLE_CLIP_STYLE}
      />
    </span>
  );
}

/** Hover ikony w przyciskach akcji docka (lupa · zębatka · grid): skaluje się
 *  **sama ikona**, nie pudełko 48 px — więc nic się nie przesuwa, a `hover:bg-control`
 *  przycisku zostaje w stałym rozmiarze. Ten sam czas i krzywa co kafel (180 ms,
 *  `cubic-bezier(0.22, 1, 0.36, 1)`), tylko mniejsza amplituda (1.10).
 *  Nazwany `group/act`, żeby nie łapać się innych `group` w drzewie docka. */
const DOCK_BUTTON_ICON_HOVER =
  "transition-transform duration-[180ms] ease-[cubic-bezier(0.22,1,0.36,1)] group-hover/act:scale-110";

/** Linia podziału wewnątrz kapsuły — **jeden wygląd** dla obu separatorów
 *  (przypięte ↔ karuzela i taśma ↔ akcje). Wcześniej górna była 2 px `bg-line-strong`
 *  bez gradientu i 94 px, dolna 1 px z gradientem i 84 px: przy skali docka 72 %
 *  (k = 0,45) 2 px CSS dawało 0,9 px fizycznego i rasteryzowało się jako **przerywana**
 *  kreska, a twarde końce ucinały linię. Jedno źródło: 1 px w poprzek osi, 84 px
 *  długości, gradient `transparent → line-strong → transparent`. Marginesy zostają
 *  lokalne — rytm odstępów (`my-2` vs `my-4`) pilnuje DESIGN.md. */
const DOCK_DIVIDER_V =
  "flex-shrink-0 h-px w-[84px] bg-gradient-to-r from-transparent via-line-strong to-transparent";
const DOCK_DIVIDER_H =
  "flex-shrink-0 w-px h-[84px] bg-gradient-to-b from-transparent via-line-strong to-transparent";

function DockTile({
  game,
  onLaunch,
  onHover,
  onContextMenu,
  pinDraggable = false,
  dragging = false,
  active = false,
  failed = false,
  offscreen = false,
  onDragStart,
}: {
  game: Game;
  onLaunch: (game: Game) => void;
  onHover: (game: Game | null, el?: HTMLElement) => void;
  /** PPM na kaflu → menu kontekstowe (pozycja kursora z `clientX/Y`). */
  onContextMenu: (game: Game, e: MouseEvent<HTMLButtonElement>) => void;
  /** Kafel jest przypięty → można go przeciągać w taśmie (zmiana kolejności). */
  pinDraggable?: boolean;
  /** Trwa przeciąganie tego kafla — źródło wyszarzone, duch pod kursorem. */
  dragging?: boolean;
  /** Gra aktywna (najnowszy `last_played`) — tylko semantyka, bez malowania (2026-12-12). */
  active?: boolean;
  /** Ostatni start tej gry się nie udał — kafel pokazuje czerwony komunikat. */
  failed?: boolean;
  /** Kafel zapasu poza kadrem taśmy — nie w tab-order i `aria-hidden`. */
  offscreen?: boolean;
  onDragStart?: (game: Game, e: ReactPointerEvent<HTMLButtonElement>) => void;
}) {
  // Wspólny resolver ikony (backend → `cover` → inicjał) — ten sam co lista wyszukiwania.
  return (
    <button
      type="button"
      data-pin-id={pinDraggable ? game.id : undefined}
      onClick={() => onLaunch(game)}
      // LPM na przypiętym kaflu: kandydat na przeciągnięcie (próg ruchu w Dock).
      onPointerDown={pinDraggable ? (e) => onDragStart?.(game, e) : undefined}
      // PPM: bez natywnego menu; przeciąganie okna docka startuje wyłącznie
      // z tła kapsuły / uchwytu, a kafel jest `button`, więc go nie łapie.
      onContextMenu={(e) => {
        e.preventDefault();
        onContextMenu(game, e);
      }}
      onPointerEnter={(e) => onHover(game, e.currentTarget)}
      onPointerLeave={() => onHover(null)}
      onFocus={(e) => {
        if (e.currentTarget.matches(":focus-visible")) onHover(game, e.currentTarget);
      }}
      onBlur={() => onHover(null)}
      aria-label={game.title}
      aria-current={active ? "true" : undefined}
      aria-hidden={offscreen || undefined}
      data-offscreen={offscreen || undefined}
      tabIndex={offscreen ? -1 : undefined}
      data-active={active || undefined}
      className={
        // Neutralny hover i fokus `accent`; aktywna gra bez glow/kropki
        // (usunięte 2026-12-12). Tło/ramka/highlight żyją w `TileSurface`
        // (squircle) — sam button jest przezroczysty, żeby jego prostokąt nie
        // wystawał poza obrys ikony.
        "group/tile relative h-[86px] w-[86px] flex-shrink-0 cursor-pointer v2-sq-sm p-0 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent " +
        tileHoverClasses() +
        " " +
        (dragging ? "cursor-grabbing opacity-40" : "")
      }
    >
      <TileSurface />
      {/* Ikona w squirclu kurczy się na hover do 0.93 (ten sam element, więc clip
          skaluje się razem z nią): rozjaśnione tło `TileSurface` odsłania się jako
          **równa** ramka ze wszystkich stron. Powód: alpha plików ikon bywa
          asymetryczna (np. WARDOGS bez marginesu u góry), a tło prześwitywało
          tylko z lewej/prawej/dołu. Scale kafla (`tileHoverClasses`) bez zmian. */}
      <div className="relative h-full w-full transition-transform duration-[180ms] ease-[cubic-bezier(0.22,1,0.36,1)] group-hover/tile:scale-[0.93]" style={SQUIRCLE_CLIP_STYLE}>
        <GameIcon game={game} />
      </div>
      {failed && <StartErrorNotice style={SQUIRCLE_CLIP_STYLE} />}
    </button>
  );
}

/** Bazowe wymiary kapsuły docka (skalowane przez `dock_scale` z ustawień). */
const DOCK_BASE_W = 924;
const DOCK_BASE_H = 116;
/** Górna granica `extra_long` — ta sama co `DOCK_EXTRA_LONG_MAX` w `src-tauri/src/dock.rs`
 *  (większa wartość jest tam przycinana, więc CSS musiałby się rozjechać z oknem). */
const DOCK_EXTRA_LONG_MAX = 1440;

/**
 * Twarde cięcie taśmy na czas kroku (`stripSliding`): `overflow-clip-margin: 0`
 * (`.dock-strip-sliding` w `src/index.css`) — kafel wyjeżdża pod krawędź zamiast
 * blednąć maską; po zatrzymaniu wraca 14-px zapas na hover kafla.
 */
const STRIP_SLIDING = " dock-strip-sliding";
/** Lekki fade końców taśmy — zakładany **tylko na czas ruchu** (maski 10 px):
 *  ikona wjeżdża/wyjeżdża miękko zamiast twardego cięcia clipem. W spoczynku
 *  klas nie ma, więc hover nie jest przygaszany. */
const STRIP_FADE_V = " dock-strip-fade-v";
const STRIP_FADE_H = " dock-strip-fade-h";

/** Kafle zapasu poza kadrem taśmy (po `CAROUSEL_EXTRA` z każdej strony). Dzięki
 *  nim krok animuje wyjazd skrajnego kafla pod krawędź, a rotacja indeksu
 *  następuje dopiero po animacji (`scrollStrip`) — bez „dziury" w pierwszym
 *  slocie. Trzy z każdej strony pokrywają dohamowanie kilku notchów kółka. */
const CAROUSEL_EXTRA = 3;

/**
 * `extra_long` idzie do Rusta jako `i32` i tam jest przycinane do `0..=1440` —
 * zaokrąglenie i przycięcie musi się stać **przed** użyciem w CSS, żeby wysokość
 * kapsuły i okno Tauri liczyły dokładnie tę samą wartość.
 */
function clampExtraLong(extra: number): number {
  return Math.min(DOCK_EXTRA_LONG_MAX, Math.max(0, Math.round(extra)));
}

/** Najkrótsza widoczna kapsuła (chrom + jeden kafel) — ta sama dolna granica co
 *  `DOCK_CAPSULE_MIN_LONG` w `src-tauri/src/dock.rs`; backend przycina tam okno do
 *  `DOCK_MIN_LONG_SIDE`, więc CSS kapsuły musi zatrzymać się na tym samym progu. */
const DOCK_CAPSULE_MIN_LONG = 454;

/** Długi bok kapsuły w jednostkach kapsuły: baza + `extraLong` + `trim` (≤ 0),
 *  gdzie `trim` liczy ten sam render z pomiaru taśmy. Dolna granica jak w `dock.rs`. */
function capsuleLongSide(extraLong: number, trim: number): number {
  return Math.max(DOCK_CAPSULE_MIN_LONG, DOCK_BASE_W + extraLong + trim);
}

/**
 * Dock (GEMINI_dock_v1.html + spec §10, poprawka z docs/DO_POPRAWY_UI.md):
 * strzałki scrolla po OBU stronach rzędu, poza obszarem kafelków.
 * Okno przezroczyste — kapsuła rysuje własne tło (półprzezroczyste + blur).
 * Skala z ustawień (`dock_scale`) przez transform; kafelki mają stałe rozmiary.
 *
 * Krawędzie `left`/`right` (etap 4a): kapsuła NIE jest już obracana — to prawdziwy
 * układ pionowy (`flex-col`): kafle jeden pod drugim, strzałki nad/pod taśmą,
 * kontrolki w kolumnie na dole. Ikony i teksty zostają w normalnej orientacji;
 * obrócony o ±90° jest wyłącznie trójkąt strzałki przewijania.
 * Tooltip nazwy gry jest rysowany POZA `nav` (warstwa w oknie), więc nie przesuwa
 * kafelków i nie zależy od orientacji.
 */
export default function Dock() {
  useLang();
  const { library, loadError, saveError } = useLibrary();
  const { settings, loaded: settingsLoaded } = useSettings();
  const { slots, dockScale, idleOpacity, activeOpacity } = settings;
  // Błąd startu: czerwony napis na kaflu gry przez ~4 s; `remote` łapie
  // nieudany start z okna `dock-menu` (event `fl:start-error`).
  const { failedId, fail: failStart } = useStartError({ remote: true });
  const gamesRev = useGamesRev();
  const stripRef = useRef<HTMLDivElement>(null);
  // Pinned tiles render in their own group, outside the strip — drag geometry
  // and the drop test must measure that group, not `stripRef`.
  const pinsRef = useRef<HTMLDivElement>(null);
  const navRef = useRef<HTMLElement>(null);
  const shellRef = useRef<HTMLDivElement>(null);
  // Wrapper rezerwujący bbox kapsuły — jego wymiary zmieniamy też imperatywnie
  // w ticku zwrotki `dock_drag_delta` (bez czekania na render).
  const wrapRef = useRef<HTMLDivElement>(null);
  const [allGames, setAllGames] = useState<Game[]>([]);
  const [hover, setHover] = useState(false);
  // Popup `dock-search` to osobne okno — dock trzyma jego stan, żeby lupa działała
  // jako przełącznik. `searchOpenRef` czyta bieżącą wartość w handlerze (bez zależności
  // od re-renderu), `searchOpen` tylko dla `aria-expanded`.
  const searchOpenRef = useRef(false);
  const [searchOpen, setSearchOpen] = useState(false);
  // Nazwa gry idzie do osobnego okna `dock-tooltip` — w oknie docka nie ma już
  // lokalnego tooltipa DOM (przycinał się do 116 px wysokości i nie działał w pionie).
  const tipTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const tipShown = useRef(false);
  // Rosnący numer żądania tooltipa (show i hide) — backend odrzuca starsze,
  // żeby spóźnione hide/show nie wygrało z nowszym stanem. Start od zegara
  // (`Date.now`), żeby po przeładowaniu okna docka (HMR / reload WebView)
  // numer dalej rósł względem stanu zapamiętanego w backendzie.
  const tipSeq = useRef(0);
  const nextTipSeq = () => {
    tipSeq.current = Math.max(tipSeq.current + 1, Date.now());
    return tipSeq.current;
  };

  // Karuzela taśmy (port legacy): pozycja kafla wynika z indeksu `(index + j) % len`,
  // a krok to jedna CSS transition na `transform` (bez rAF). `slotCount` = ile kafli
  // mieści taśma (pomiar), `carRef` = grupa nieprzypiętych kafli (tylko ona się przesuwa).
  const carRef = useRef<HTMLDivElement>(null);
  const [carIndex, setCarIndex] = useState(0);
  const [slotCount, setSlotCount] = useState(0);
  /** Odroczony krok kółka — jedna decyzja na `WHEEL_STEP_MS` (T3). */
  const wheelStepTimer = useRef<number | null>(null);
  /** Taśma w ruchu — tylko wtedy tniemy twardo przy krawędzi (`STRIP_SLIDING`).
   *  Po zatrzymaniu wraca zapas clipu, żeby hover nie ucinał powiększonego kafla. */
  const [stripSliding, setStripSliding] = useState(false);
  const slideEndTimer = useRef<number | null>(null);
  /** Offset taśmy w jednostkach kapsuły: cel (kółko dodaje ±krok) i pozycja
   *  bieżąca wygładzana w rAF. Commit rotacji dzieje się po drodze co cały kafel,
   *  więc ruch zależy tylko od tempa kółka — bez sztucznych czasów na krok. */
  const carTarget = useRef(0);
  const carOffset = useRef(0);
  const carRaf = useRef(0);
  const lastCarTick = useRef(0);

  // Wymiary taśmy i `extra_long` liczone są niżej — po `tiles`/pinned, bo pojemność
  // taśmy zależy od liczby przypiętych kafli stojących POZA nią (patrz `carouselTarget`).
  // `stripBase` = ile treści taśma daje PRZY `extra_long = 0`, osobno dla każdej
  // orientacji (`null` = jeszcze nie zmierzone). Wartość ujemna jest poprawna:
  // chrom kapsuły (przypięte + kontrolki) bywa większy niż baza, a `extra_long`
  // musi pokryć i brakujące kafle, i ten nadmiar.
  const [stripBase, setStripBase] = useState<{
    horizontal: number | null;
    vertical: number | null;
  }>({ horizontal: null, vertical: null });
  // Skrócenie długiego boku liczone **lokalnie** w tym samym renderze co CSS:
  // `stripContentPx(target) - stripBase - extraLong`. Backend tylko je stosuje
  // (`dock_set_trim`), bo nie zna przypiętych kafli ani orientacji.
  /** Ostatnio zastosowany `trim` — pomiar taśmy musi odjąć go razem z `extraLong`. */
  const appliedTrim = useRef(0);
  /** Ostatnia wartość wysłana do backendu (guard pętli: `trim` zmienia render). */
  const lastSentTrim = useRef<number | null>(null);
  const appliedExtra = useRef(0);
  // Zamrożone `extra_long` na czas sesji dragu: przeliczanie z pomiaru w trakcie
  // ruchu pchało okno i domykało pętlę sprzężenia (`extra_long` ↔ rozmiar okna).
  const dragFrozenExtra = useRef<number | null>(null);

  /** Przerywa odroczony krok kółka (nowy krok, reset, unmount). */
  const stopSlide = useCallback(() => {
    if (wheelStepTimer.current !== null) {
      window.clearTimeout(wheelStepTimer.current);
      wheelStepTimer.current = null;
    }
  }, []);

  /** Indeks na początek i zero offsetu — przy otwarciu/zamknięciu szukania. */
  const resetCarousel = useCallback(() => {
    stopSlide();
    if (carRaf.current !== 0) {
      cancelAnimationFrame(carRaf.current);
      carRaf.current = 0;
    }
    carTarget.current = 0;
    carOffset.current = 0;
    if (slideEndTimer.current !== null) {
      window.clearTimeout(slideEndTimer.current);
      slideEndTimer.current = null;
    }
    setStripSliding(false);
    setCarIndex(0);
    const el = carRef.current;
    if (el) {
      el.style.transition = "none";
      el.style.transform = "translate3d(0, 0, 0)";
    }
  }, [stopSlide]);

  // Zmiana kolejności przypiętych kafli (drag w taśmie). `pending` = pointerdown
  // bez przekroczonego progu (zwykły klik ma dalej startować grę), `active` =
  // trwa przeciąganie; `dragView` to tylko to, co widać (duch + linia).
  const pendingDrag = useRef<DragPending | null>(null);
  const activeDrag = useRef<DragActive | null>(null);
  const clickGuardUntil = useRef(0);
  const [dragView, setDragView] = useState<DragView | null>(null);

  // Osobne webview: ustawienia zmienione w oknie głównym wchodzą dopiero po
  // ponownym pokazaniu docka. Odświeżamy config, gdy okno staje się widoczne.
  useEffect(() => {
    const refresh = () => {
      if (document.visibilityState !== "visible") return;
      void reloadSettings().catch((err) => {
        console.warn("[dock] reloadSettings nie powiódł się:", err);
      });
    };
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("focus", refresh);
    return () => {
      document.removeEventListener("visibilitychange", refresh);
      window.removeEventListener("focus", refresh);
    };
  }, []);

  // Po błędzie odczytu biblioteki dock próbuje ponownie przy każdym pokazaniu okna
  // (main ↔ dock to osobne webview; sukces „Spróbuj ponownie" w oknie głównym nie
  // emituje zapisu, więc bez tego dock zostałby na ostrzeżeniu do restartu).
  useEffect(() => {
    if (!loadError) return;
    const retry = () => {
      if (document.visibilityState === "visible") void refreshLibrary();
    };
    document.addEventListener("visibilitychange", retry);
    window.addEventListener("focus", retry);
    return () => {
      document.removeEventListener("visibilitychange", retry);
      window.removeEventListener("focus", retry);
    };
  }, [loadError]);

  // Zmiana ustawień w INNYM webview (okno główne / popup ustawień docka) — bez
  // czekania na focus okna. `storage` to jedyny kanał między webview (jak
  // `uiFlags`); `commit()` w `settings.ts` podbija ten klucz po każdym zapisie.
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key !== null && e.key !== SETTINGS_CHANGED_KEY) return;
      void reloadSettings().catch((err) => {
        console.warn("[dock] reloadSettings po zmianie ustawień nie powiódł się:", err);
      });
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  /** Lupa = przełącznik popupu. Stan ląduje w `localStorage`, bo popup zamyka się
   *  także z własnego webview (Esc, wybór gry) i dock musi o tym wiedzieć. */
  const toggleSearch = useCallback(() => {
    resetCarousel(); // legacy: otwarcie/zamknięcie szukania zeruje przewinięcie
    // Popup otwarty po zębatce: lupa tylko przełącza treść na wyszukiwanie —
    // okno zostaje otwarte, więc zmiana trybu leci przez `storage` do popupu.
    if (searchOpenRef.current && getDockPopupMode() === "settings") {
      setDockPopupMode("search");
      return;
    }
    const next = !searchOpenRef.current;
    searchOpenRef.current = next;
    setSearchOpen(next);
    setDockSearchOpen(next);
    if (next) setDockPopupMode("search");
    void (next ? openDockSearch() : closeDockSearch());
  }, [resetCarousel]);

  /** Zębatka: ustawienia docka w oknie-popupie docka (zakładka „Dock").
   *  Dock zostaje widoczny, okno główne bez zmian — drugie kliknięcie zamyka panel. */
  const openDockSettings = useCallback(() => {
    resetCarousel(); // panel w tym samym oknie co szukanie — taśma wraca na start
    if (searchOpenRef.current && getDockPopupMode() === "settings") {
      searchOpenRef.current = false;
      setSearchOpen(false);
      setDockSearchOpen(false);
      void closeDockSearch();
      return;
    }
    setDockPopupMode("settings");
    searchOpenRef.current = true;
    setSearchOpen(true);
    setDockSearchOpen(true);
    void openDockSearch();
  }, [resetCarousel]);

  // Start: popup nie może być otwarty przed pierwszym klikiem (flaga z poprzedniej
  // sesji), a po powrocie fokusu do docka stan czytamy z flagi zapisanej przez popup.
  useEffect(() => {
    searchOpenRef.current = false;
    setSearchOpen(false);
    setDockSearchOpen(false);
    // Popup startuje zawsze w trybie wyszukiwania (tryb ustawień ustawia dopiero
    // zębatka), więc stara flaga z poprzedniej sesji nie może przestawić treści.
    setDockPopupMode("search");
    const sync = () => {
      if (document.visibilityState !== "visible") return;
      const open = isDockSearchOpen();
      if (open === searchOpenRef.current) return;
      searchOpenRef.current = open;
      setSearchOpen(open);
    };
    window.addEventListener("focus", sync);
    document.addEventListener("visibilitychange", sync);
    return () => {
      window.removeEventListener("focus", sync);
      document.removeEventListener("visibilitychange", sync);
    };
  }, []);

  // Ostatnia znana krawędź — nasłuch eventu czyta ją przez ref, żeby efekt nie
  // zależał od `settings.edge` (inaczej subskrypcja byłaby odtwarzana po każdej
  // zmianie krawędzi).
  const edgeRef = useRef<DockEdge>(settings.edge);
  useEffect(() => {
    edgeRef.current = settings.edge;
  }, [settings.edge]);

  // Po zapisie pozycji przeciągania backend emituje `fl:dock-edge` z nową krawędzią
  // (`src-tauri/src/lib.rs`, payload `{ edge }`). Dock to osobne webview, więc bez
  // tego kapsuła obracałaby się w pion/poziom dopiero po focusie okna.
  useEffect(() => {
    if (!hasTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<{ edge: DockEdge }>("fl:dock-edge", ({ payload }) => {
      if (disposed || !payload?.edge) return;
      // Bez filtra „ta sama krawędź”: przy `floating → floating` nazwa krawędzi
      // się nie zmienia, ale backend zapisuje wtedy nowe `dock_vertical` (i to
      // ono decyduje o orientacji kapsuły) — reload musi polecieć także wtedy.
      void reloadSettings().catch((err) => {
        console.warn("[dock] reloadSettings po fl:dock-edge nie powiódł się:", err);
      });
    })
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch((err) => {
        console.warn("[dock] nasłuch fl:dock-edge nie powiódł się:", err);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [reloadSettings]);

  // Backend emituje `fl:dock-search-closed` po KAŻDYM zamknięciu popupu — także
  // gdy zamyka go blur (popup traci fokus, np. klik w pulpit). Bez tego lupa
  // myślałaby, że popup wciąż jest otwarty, a flaga w `localStorage` zostałaby
  // na `"1"`. Payload jest pusty; wystarczy zsynchronizować stan lokalny.
  useEffect(() => {
    if (!hasTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen("fl:dock-search-closed", () => {
      if (disposed) return;
      searchOpenRef.current = false;
      setSearchOpen(false);
      setDockSearchOpen(false);
      resetCarousel();
    })
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch((err) => {
        console.warn("[dock] nasłuch fl:dock-search-closed nie powiódł się:", err);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [resetCarousel]);

  // Popup `dock-search` emituje `fl:dock-search-query` przy każdej zmianie frazy
  // (osobne webview). Legacy `_on_search_text` zerowało wtedy przewinięcie taśmy —
  // dock wraca na początek karuzeli, bez zmiany wyglądu.
  useEffect(() => {
    if (!hasTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen(DOCK_SEARCH_QUERY_EVENT, () => {
      if (disposed) return;
      resetCarousel();
    })
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch((err) => {
        console.warn("[dock] nasłuch fl:dock-search-query nie powiódł się:", err);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [resetCarousel]);

  // To samo wspólne źródło gier co siatka (cache w library.ts).
  useEffect(() => {
    let cancelled = false;
    void getAllGames().then((games) => {
      if (!cancelled) setAllGames(games);
    });
    return () => {
      cancelled = true;
    };
  }, [gamesRev]);

  // Kafelki: przypięte = priorytet (nie filtr, kolejność z `library.pinned`),
  // reszta biblioteki **alfabetycznie** (2027-01-01: wcześniej wg „ostatnio
  // grane", przez co uruchomiona gra wskakiwała na początek taśmy). Kolejność
  // nie zależy od `last_played`, więc ikony nie zmieniają pozycji po starcie
  // gry. Ukryte i duplikaty odpadają.
  // Lista NIE jest obcinana do `slots`: `slots` wyznacza tylko widoczne okno
  // taśmy (pojemność kapsuły), a karuzela obraca się po całej reszcie biblioteki
  // (strzałki i kółko kręcą nią modulo, niezależnie od liczby widocznych slotów).
  const tiles = useMemo(() => {
    const byId = new Map(allGames.map((g) => [g.id, g]));
    const toGames = (ids: string[]) =>
      ids.map((id) => byId.get(id)).filter((g): g is Game => g !== undefined);
    const pinnedGames = toGames(library.pinned);
    // Reszta alfabetycznie (localeCompare z `sortGames`); piny zostają na czele
    // w kolejności przeciągania z `library.pinned`.
    const recent = sortGames(allGames, "name_asc", library.last_played);
    if (pinnedGames.length === 0) return recent;
    // Piny to jawna decyzja użytkownika — zostają nawet po ukryciu w siatce.
    const pinnedIds = new Set(pinnedGames.map((g) => g.id));
    const hiddenSet = new Set(library.hidden);
    const seen = new Set<string>();
    const out: Game[] = [];
    for (const game of [...pinnedGames, ...recent]) {
      if (seen.has(game.id)) continue;
      if (!pinnedIds.has(game.id) && hiddenSet.has(game.id)) continue;
      seen.add(game.id);
      out.push(game);
    }
    return out;
  }, [
    allGames,
    library.pinned,
    library.hidden,
    library.last_played,
  ]);

  // Aktywna gra = najnowszy last_played; bez historii — pierwsza z listy.
  const activeGame = useMemo(() => {
    const recent = sortGames(allGames, "last_played", library.last_played);
    return recent.find((g) => (library.last_played[g.id] ?? 0) > 0) ?? recent[0];
  }, [allGames, library.last_played]);
  const activeId = activeGame?.id ?? null;

  // Przypięte stoją na stałych pozycjach poza taśmą; obraca się tylko reszta.
  const pinnedSet = useMemo(() => new Set(library.pinned), [library.pinned]);
  const pinnedTiles = useMemo(
    () => tiles.filter((g) => pinnedSet.has(g.id)),
    [tiles, pinnedSet],
  );
  // Aktywna gra nieprzypięta jest zwykłą grą taśmy karuzeli — stan aktywności
  // niesie `DockTile active` (`aria-current`/`data-active`). Przypięta aktywna
  // zostaje w grupie pinów.
  const carouselGames = useMemo(
    () => tiles.filter((g) => !pinnedSet.has(g.id)),
    [tiles, pinnedSet],
  );
  const pinnedShown = pinnedTiles;

  // Przestawiać można wyłącznie kafle już przypięte (taśma = kolejność `pinned`).
  const pinnedMode = library.pinned.length > 0;

  // Skala docka: stała baza 924×116 skalowana jednym transformem.
  // `percent / 160` (nie /100) — ten sam dzielnik co `normalize_dock_scale` w `dock.rs`,
  // więc CSS `scale(k)` = fizyczna skala okna (80% → k = 0.5, okno 480×66).
  /** Skala faktycznie użyta przez backend po clampie (`dock_effective_scale`).
   *  `null` = brak odczytu (start, poza Tauri) → liczymy z configu jak dotąd.
   *  Bez clampy backend zwraca `dock_scale`, więc zachowanie się nie zmienia. */
  const [effScale, setEffScale] = useState<number | null>(null);
  /** `dock_effective_scale` zwraca gotową **proporcję** (np. 0.45 — tak samo jak
   *  `dock_preview_scale` w `DockCapsulePreview`), a nie procent. Dzielnik 160
   *  dotyczy wyłącznie `dock_scale` z configu; wcześniejszy `(effScale ?? dockScale) / 160`
   *  zwijał kapsułę do `scale(0.0028)` = 3×0 px (dock niewidoczny przy żywym DOM-ie). */
  const k = effScale ?? dockScale / 160;
  // Przezroczystość kapsuły: spoczynek ↔ pod kursorem. Jedna wartość steruje
  // korpusem tła ORAZ treścią (kafle/strzałki/akcje) — obie warstwy mają własne
  // `transition-opacity` 200 ms, więc przejście jest płynne i spójne.
  const alpha = hover ? activeOpacity : idleOpacity;

  // Orientacja: `left`/`right` = pionowa kapsuła (prawdziwy `flex-col`), `top`/`bottom` bez zmian.
  // W trakcie przeciągania okna obowiązuje krawędź ze zwrotki `dock_drag_delta`
  // (Rust obraca okno programowo), dopóki `fl:dock-edge` → `reloadSettings` nie
  // przyniesie tej samej wartości — bez tego layout wracałby na jedną klatkę do
  // starej orientacji i ucinał treść.
  /** `floating` nie niesie orientacji w krawędzi, a okno może stać pionowo także
   *  po restarcie — autorytatywne jest więc `dock_vertical` zapisane przez backend
   *  (`settings.dockVertical`). Kształt okna jest tylko fallbackiem dla configu bez
   *  tego klucza (stara instalacja). Przyklejone krawędzie jak dotąd: z `edge`. */
  const [windowVertical, setWindowVertical] = useState(
    () => window.innerHeight > window.innerWidth,
  );
  useEffect(() => {
    const measure = () => {
      const next = window.innerHeight > window.innerWidth;
      setWindowVertical((prev) => (prev === next ? prev : next));
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);
  const settingsVertical =
    settings.edge === "floating"
      ? (settings.dockVertical ?? windowVertical)
      : settings.edge === "left" || settings.edge === "right";

  const [draggedDock, setDraggedDock] = useState<{
    edge: DockEdge;
    orientation: DockOrientation;
  } | null>(null);
  const [windowDragging, setWindowDragging] = useState(false);
  // Lustro `draggedDock` — pozwala pominąć `flushSync`, gdy krawędź się nie
  // zmieniła (przeciąganie wzdłuż tej samej krawędzi to same no-op aktualizacje).
  const dockOverride = useRef<{
    edge: DockEdge;
    orientation: DockOrientation;
  } | null>(null);
  const dockDrag = useRef<DockDragController | null>(null);
  const dockDragPointer = useRef<number | null>(null);
  const dockDragCapture = useRef<{ el: HTMLElement; id: number } | null>(null);
  const dockDragLast = useRef({ x: 0, y: 0 });
  // Ostatnia autorytatywna klatka `dock_drag_delta` — z niej (a nie z configu,
  // gdzie `floating` gubi pion) `finish` odtwarza bbox wrappera po puszczeniu.
  const lastDockState = useRef<DockDragState | null>(null);

  const vertical = draggedDock
    ? draggedDock.orientation === "vertical"
    : settingsVertical;

  // `slots` z ustawień to cel widocznego okna taśmy, ale nie większy niż realna
  // liczba nieprzypiętych gier (przypięte są dodatkowe) — okno nie renderuje
  // kafli, których nie ma. Minimum 1 chroni długość taśmy przed zerem.
  const carouselTarget = Math.max(1, Math.min(slots, carouselGames.length));
  /** Sufit długości kapsuły = PEŁNE `slots` z opcji (nie `min`); mniejszą bibliotekę
   *  skraca osobno `trim` z backendu, więc sufit i skrócenie nie sumują się podwójnie. */
  const capsuleTarget = Math.max(1, slots);
  /** Baza taśmy dla bieżącej orientacji; `null` do pierwszego pomiaru. */
  const baseStripPx = vertical ? stripBase.vertical : stripBase.horizontal;
  // `baseStripPx` = treść taśmy BEZ `extra_long` i BEZ `trim`; dopełniamy ją do kafli,
  // które mieszczą pełne `slots`. W pionie dłuższy bok kapsuły to wysokość: ostatni
  // krok domyka dokładnie brakującą różnicę, więc pod taśmą nie zostaje ogon
  // (pętla po całych kaflach zostawiała do 93 px). Poziomo zostaje dotychczasowy
  // rytm całych kafli — szerokość okna i wygląd taśmy bez zmian.
  const extraLong = useMemo(() => {
    if (dragFrozenExtra.current !== null) return dragFrozenExtra.current;
    // Brak pomiaru (pierwszy render) → bazowa kapsuła. Zmierzona baza 0 (taśma
    // ściśnięta przez chrom) jest zwykłą wartością i NIE może wyłączyć karuzeli.
    if (baseStripPx === null) return 0;
    // Pusta karuzela = cel 0 (kapsuła nie rośnie na pusty pas obok slotu aktywnej).
    const tapeTarget = carouselGames.length > 0 ? capsuleTarget : 0;
    // Pomiar daje `content = base + extra + trim`, więc różnica jest stała
    // niezależnie od tego, ile `extra` już dołożyliśmy — brak sprzężenia zwrotnego.
    const need = stripContentPx(tapeTarget);
    if (vertical) return clampExtraLong(need - baseStripPx);
    let extra = 0;
    // Bezpiecznik `DOCK_EXTRA_LONG_MAX`: Rust przycina `extra_long`, więc pętla
    // przy `slots` ponad limit (1440 px) kończy się, nie kręci w kółko.
    while (countSlots(baseStripPx + extra) < tapeTarget && extra < DOCK_EXTRA_LONG_MAX) {
      extra += TILE_STEP_PX;
    }
    return clampExtraLong(extra);
  }, [baseStripPx, capsuleTarget, carouselGames.length, vertical]);

  /** Skrócenie do kafli, które faktycznie renderujemy. `stripBase` to zmierzona
   *  pojemność taśmy przy `extra = trim = 0` — uwzględnia przypięte kafle i
   *  orientację, czego backend nie zna. `extraLong` dociąga ją do `slots`, więc
   *  `stripContentPx(target) - stripBase - extraLong` daje dokładnie brakujące
   *  (ujemne) piksele: kapsuła i taśma mają tyle samo miejsca i na końcu nie
   *  zostaje pusta przestrzeń. Pusta karuzela przy znanej bibliotece liczy cel
   *  0 kafli; przy nieznanej bibliotece (0) — pełna długość. */
  const localTrim = useMemo(() => {
    if (baseStripPx === null || tiles.length === 0) return 0;
    const target = carouselGames.length > 0 ? carouselTarget : 0;
    return Math.min(0, stripContentPx(target) - baseStripPx - extraLong);
  }, [baseStripPx, tiles.length, carouselGames.length, carouselTarget, extraLong]);

  useLayoutEffect(() => {
    appliedExtra.current = extraLong;
    appliedTrim.current = localTrim;
  }, [extraLong, localTrim]);
  // Długi bok kapsuły w jednostkach kapsuły (CSS): ta sama liczba co okno Tauri.
  const capsuleLong = capsuleLongSide(extraLong, localTrim);

  // Rozmiar/pozycja okna docka zależy od krawędzi, skali i liczby kafli
  // w karuzeli (`extraLong`). Szukanie jest osobnym oknem (`dock-search`).
  // Po layoucie dociągamy skalę, którą backend faktycznie użył: przy clampie okno
  // jest mniejsze niż `dockScale` i kapsuła w CSS musi się skurczyć tak samo,
  // inaczej prawa/końcowa treść zostaje ucięta.
  useEffect(() => {
    if (dragFrozenExtra.current !== null) return;
    let alive = true;
    void layoutDock(extraLong)
      .then(async () => {
        const scale = await dockEffectiveScale();
        if (alive && typeof scale === "number") setEffScale(scale);
      })
      .catch((err) => {
        console.warn("[dock] layout_dock nie powiódł się:", err);
      });
    return () => {
      alive = false;
    };
  }, [settings.edge, settings.dockScale, extraLong]);

  // Start z systemem: `setup` ustawia okno, zanim pulpit (pasek zadań,
  // docelowy monitor/DPI) jest w pełni gotowy — okno i skala mogą zostać
  // policzone z innego `work_area` niż finalny. Trzy opóźnione przeliczenia
  // po wczytaniu ustawień dociągają okno i CSS `k` do stanu docelowego (ta
  // sama ścieżka `layout_dock` co przy zmianie ustawień). Bez tego przy
  // pionowym docku oba końce kapsuły bywają ucięte po autostarcie.
  useEffect(() => {
    if (!settingsLoaded) return;
    const timers = [1000, 3000, 8000].map((ms) =>
      window.setTimeout(() => {
        if (dragFrozenExtra.current !== null) return;
        void layoutDock(appliedExtra.current)
          .then(() => dockEffectiveScale())
          .then((scale) => {
            if (typeof scale === "number") setEffScale(scale);
          })
          .catch((err) => {
            console.warn("[dock] startowy relayout nie powiódł się:", err);
          });
      }, ms),
    );
    return () => timers.forEach((t) => window.clearTimeout(t));
  }, [settingsLoaded]);

  // Clamp zmienia rozmiar okna (backend przelicza layout) — po każdym `resize`
  // odczytujemy faktyczną skalę. Bez clampy wartość równa `dockScale`.
  useEffect(() => {
    let alive = true;
    const sync = () => {
      void dockEffectiveScale().then((scale) => {
        if (alive && typeof scale === "number") setEffScale(scale);
      });
    };
    window.addEventListener("resize", sync);
    return () => {
      alive = false;
      window.removeEventListener("resize", sync);
    };
  }, []);

  // Finalne `trim` (z CSS) trafia do backendu, żeby okno miało dokładnie tę samą
  // długość co kapsuła. Wysyłamy tylko przy zmianie — guard blokuje pętlę, bo
  // `trim` zmienia render i pomiar taśmy. Po restarcie/czyszczeniu stanu okno
  // dostaje wartość po pierwszym pomiarze, więc nie ma „pełnej" kapsuły na starcie.
  useEffect(() => {
    if (!settingsLoaded || baseStripPx === null) return;
    if (lastSentTrim.current === localTrim) return;
    lastSentTrim.current = localTrim;
    void dockSetTrim(localTrim).catch((err) => {
      console.warn("[dock] dock_set_trim nie powiódł się:", err);
    });
  }, [settingsLoaded, baseStripPx, localTrim]);

  // W pionie bryła kapsuły ma zamienione wymiary — rezerwujemy dokładnie jej bbox.
  const boxW = (vertical ? DOCK_BASE_H : capsuleLong) * k;
  const boxH = (vertical ? capsuleLong : DOCK_BASE_H) * k;
  // Jedyny transform kapsuły to skala — zero obrotu, więc ikony i teksty są pionowo.
  const navTransform = `scale(${k})`;
  // Ostatnia geometria bboxa kapsuły — `finish` przeciągania (nasłuchy `window`
  // rejestrowane raz) przywraca z niej rozmiar wrappera po puszczeniu.
  const dockGeom = useRef({ vertical, k, capsuleLong });
  dockGeom.current = { vertical, k, capsuleLong };

  /** Zero offsetu taśmy bez animacji — nowa orientacja / otwarcie szukania. */
  const resetSlideOffset = useCallback(() => {
    if (carRaf.current !== 0) {
      cancelAnimationFrame(carRaf.current);
      carRaf.current = 0;
    }
    carTarget.current = 0;
    carOffset.current = 0;
    if (slideEndTimer.current !== null) {
      window.clearTimeout(slideEndTimer.current);
      slideEndTimer.current = null;
    }
    setStripSliding(false);
    const el = carRef.current;
    if (!el) return;
    el.style.transition = "none";
    el.style.transform = "translate3d(0, 0, 0)";
  }, []);

  // Ile kafli mieści taśma: `clientWidth/Height` jest w jednostkach kapsuły
  // (`transform: scale` go nie zmienia), więc pomiar działa przy każdej skali.
  // `stripBase` trzyma treść PRZY `extra_long = 0` i `trim = 0` (stabilne wejście
  // do wyliczenia `extraLong` — pomiar nie zależy od własnego wyniku).
  useLayoutEffect(() => {
    const el = stripRef.current;
    if (!el) return;
    const axis = vertical ? "vertical" : "horizontal";
    const measure = () => {
      const content = (vertical ? el.clientHeight : el.clientWidth) - STRIP_PAD_PX * 2;
      setSlotCount(countSlots(content));
      // `content = base + appliedExtra + appliedTrim`, więc base = content - extra
      // - trim (stała baza, także ujemna, gdy chrom nie mieści się w kapsule).
      // Oba człony odejmujemy, inaczej skrócenie z backendu wracałoby jako większy
      // `extra_long` (podwójne liczenie). Taśma ściśnięta do zera nie zdradza, ile
      // brakuje — bierzemy base = -(extra + trim), żeby `extraLong` rósł zamiast
      // utykać na zerowej pojemności (i zerwał karuzelę).
      const applied = appliedExtra.current + appliedTrim.current;
      const next = content > 0 ? content - applied : -applied;
      setStripBase((prev) => (prev[axis] === next ? prev : { ...prev, [axis]: next }));
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  }, [vertical]);

  // Nowa orientacja: stary offset dotyczy drugiej osi — gasimy go.
  useLayoutEffect(() => {
    stopSlide();
    resetSlideOffset();
  }, [resetSlideOffset, stopSlide]);

  // Unmount: żaden odroczony krok kółka nie może zostać.
  useEffect(() => stopSlide, [stopSlide]);

  // Taśma rysuje `carouselTarget` kafli (cel już przycięty do realnej liczby
  // nieprzypiętych gier); `slotCount` to tylko bezpiecznik, gdy `extra_long`
  // trafi w limit Rusta (1440 px), więc kafle nie wychodzą poza kapsułę.
  const carouselSlots = Math.max(0, Math.min(carouselTarget, carouselGames.length, slotCount));
  // Taśma z zapasem: gdy gier jest co najmniej tyle co slotów, rysujemy po jednym
  // kaflu POZA kadrem z każdej strony (clip je chowa). Krok animuje wtedy wyjazd
  // skrajnego kafla pod krawędź, a rotacja indeksu idzie dopiero po animacji
  // (`scrollStrip`) — bez dziury w pierwszym slocie. Przy mniejszej bibliotece
  // zostaje dawny mechanizm (obrót widocznych kafli z kompensacją offsetu).
  const carouselTape = carouselSlots > 0 && carouselGames.length >= carouselSlots;
  const carouselShown = useMemo(
    () =>
      carouselTape
        ? rotatedRepeat(carouselGames, carIndex - CAROUSEL_EXTRA, carouselSlots + 2 * CAROUSEL_EXTRA)
        : rotated(carouselGames, carIndex, carouselSlots),
    [carouselGames, carIndex, carouselSlots, carouselTape],
  );
  // `scroll` = bez strzałek, tylko kółko; `arrows` = tylko strzałki (zawsze
  // aktywne, przewijanie cykliczne), bez kółka; `both` = strzałki zawsze ORAZ
  // kółko. Czyli `arrows` i `both` różnią się wyłącznie obsługą kółka. Strzałki
  // nie mają stanu `disabled` — także przy mniejszej liczbie gier niż slotów
  // klik obraca taśmę modulo (kolejność kafli zmienia się na ekranie).
  const showArrows =
    settings.dockScroll === "arrows" || settings.dockScroll === "both";
  /** Kółko/trackpad przewija taśmę poza trybem `arrows` (tam zostają przyciski). */
  const wheelEnabled = settings.dockScroll !== "arrows";

  // Gra dla ducha przeciąganego kafla (grafikę rozwiązuje `GameIcon`, ten sam cache).
  const dragGame = dragView ? (allGames.find((g) => g.id === dragView.id) ?? null) : null;
  const ghostPx = TILE_BASE * k * GHOST_SCALE;

  /** Wygasza tooltip (backend sam emituje fade-out i chowa okno po 140 ms)
   *  i anuluje oczekujące opóźnienie. */
  const hideTip = useCallback(() => {
    if (tipTimer.current !== null) {
      clearTimeout(tipTimer.current);
      tipTimer.current = null;
    }
    if (!tipShown.current) return;
    tipShown.current = false;
    void hideDockTooltip(nextTipSeq());
  }, []);

  /* --- Przeciąganie okna docka (pointer-events, bez drag-region) ------------ */

  /** Ustawia wymiary bryły docka bezpośrednio w DOM — wołane w ticku zwrotki
   *  `dock_drag_delta`, więc przy zmianie orientacji wrapper i `nav` mają nowe
   *  wymiary zanim Rust dokończy resize okna (brak mignięcia przyciętej treści). */
  const applyDockBoxes = useCallback(
    (isVertical: boolean, scaleK: number, long: number, winW?: number, winH?: number) => {
      const wrap = wrapRef.current;
      if (wrap) {
        // W trakcie dragu jedynym źródłem prawdy jest rozmiar okna z Rusta.
        wrap.style.width = `${winW ?? (isVertical ? DOCK_BASE_H : long) * scaleK}px`;
        wrap.style.height = `${winH ?? (isVertical ? long : DOCK_BASE_H) * scaleK}px`;
      }
      const nav = navRef.current;
      if (!nav) return;
      nav.style.width = `${isVertical ? DOCK_BASE_H : long}px`;
      nav.style.height = `${isVertical ? long : DOCK_BASE_H}px`;
      nav.style.transform = `scale(${scaleK})`;
    },
    [],
  );

  /** Po puszczeniu/rotacji wrapper wraca do bboxa kapsuły: kontener docka jest
   *  `flex items-center justify-center`, więc kapsuła ląduje na środku okna,
   *  a przezroczysty zapas (`DOCK_CAPSULE_PAD` w Ruscie) rozkłada się równo.
   *  Bez tego kapsuła zostawała w lewym-górnym rogu okna i nie dotykała krawędzi. */
  const resetDockBoxes = useCallback(() => {
    const g = dockGeom.current;
    applyDockBoxes(g.vertical, g.k, g.capsuleLong);
  }, [applyDockBoxes]);

  /** Nadpisanie orientacji z przeciągania: ref + stan w jednym ticku. */
  const applyDockOverride = useCallback(
    (next: { edge: DockEdge; orientation: DockOrientation } | null) => {
      const prev = dockOverride.current;
      if (prev === next) return;
      if (
        prev !== null &&
        next !== null &&
        prev.edge === next.edge &&
        prev.orientation === next.orientation
      ) {
        return;
      }
      dockOverride.current = next;
      flushSync(() => setDraggedDock(next));
    },
    [],
  );

  // Krawędź z configu dogoniła tę z przeciągania — lokalne nadpisanie zbędne.
  // Porównujemy też orientację: przy `floating` nazwa krawędzi nie zmienia się
  // w trakcie gestu, a `dock_vertical` dochodzi dopiero po `dock_drag_end` —
  // zdjęcie nadpisania na samą zgodność `edge` mrugnęłoby kapsułą.
  useEffect(() => {
    const override = draggedDock;
    if (override === null || override.edge !== settings.edge) return;
    if ((override.orientation === "vertical") !== settingsVertical) return;
    dockOverride.current = null;
    setDraggedDock(null);
  }, [draggedDock, settings.edge, settingsVertical]);

  /** Zwrotka `dock_drag_delta`: rozmiar bryły idzie do DOM od razu, a `flushSync`
   *  domyka render Reacta w tym samym ticku (bez czekania na kolejną ramkę), więc
   *  po obrocie nie ma klatki z przyciętą treścią. */
  const onDockDragState = useCallback(
    (state: DockDragState) => {
      lastDockState.current = state;
      const isVertical = state.orientation === "vertical";
      // `DockDragState` jest w px fizycznych — bryła docka w px CSS.
      const dpr = window.devicePixelRatio || 1;
      applyDockBoxes(isVertical, k, capsuleLong, state.width / dpr, state.height / dpr);
      // Ta sama krawędź co w configu → nadpisanie zbędne (czyścimy ewentualne
      // wcześniejsze: dock mógł wrócić do krawędzi wyjściowej w trakcie ruchu).
      const knownEdge = edgeRef.current;
      const knownVertical = knownEdge === "left" || knownEdge === "right";
      const sameAsSettings = state.edge === knownEdge && isVertical === knownVertical;
      applyDockOverride(
        sameAsSettings ? null : { edge: state.edge, orientation: state.orientation },
      );
    },
    [applyDockBoxes, applyDockOverride, capsuleLong, k],
  );

  /** Pointerdown na tle kapsuły / uchwycie: przejmuje wskaźnik i startuje sesję.
   *  Kafle (`button`), przyciski akcji i taśma mają własne zachowanie — dla nich
   *  handler kończy się bez ruchu okna. */
  const startWindowDrag = useCallback(
    (e: ReactPointerEvent<HTMLElement>) => {
      if (e.button !== 0 || dockDrag.current) return;
      if (pendingDrag.current || activeDrag.current) return; // trwa drag kafla
      // `Element`, nie `HTMLElement`: kropki uchwytu to `<svg>`/`<circle>`
      // (`SVGElement` nie jest `HTMLElement`) i to tam trafia `pointerdown`
      // przy chwycie za kropki — dawniej zdarzenie wypadało z testu i dock
      // nie startował, choć kursor nad uchwytem pokazywał `grab`.
      const target = e.target instanceof Element ? e.target : null;
      if (!target) return;
      if (target.closest("button, input, textarea, select, a, [role='menu']")) return;
      if (stripRef.current?.contains(target)) return;
      hideTip();
      // `extra_long` zamrożone na całą sesję — przeliczamy dopiero po puszczeniu.
      dragFrozenExtra.current = appliedExtra.current;
      const el = e.currentTarget;
      dockDrag.current = startDockDrag(onDockDragState);
      dockDragPointer.current = e.pointerId;
      dockDragLast.current = { x: e.screenX, y: e.screenY };
      try {
        el.setPointerCapture(e.pointerId);
        dockDragCapture.current = { el, id: e.pointerId };
      } catch {
        dockDragCapture.current = null; // brak capture — zostają nasłuchy okna
      }
      setWindowDragging(true);
    },
    [hideTip, onDockDragState],
  );

  // Delty liczone z `screenX/screenY` (px logiczne — okno jedzie pod kursorem,
  // więc współrzędne ekranowe są jedyną stabilną bazą). Nasłuchy na `window`,
  // bo w trakcie ruchu kursor bywa poza kapsułą.
  useEffect(() => {
    const onMove = (e: PointerEvent) => {
      const ctl = dockDrag.current;
      if (!ctl || e.pointerId !== dockDragPointer.current) return;
      const dx = e.screenX - dockDragLast.current.x;
      const dy = e.screenY - dockDragLast.current.y;
      if (dx === 0 && dy === 0) return;
      dockDragLast.current = { x: e.screenX, y: e.screenY };
      ctl.move(dx, dy);
    };
    const finish = (e: PointerEvent) => {
      const ctl = dockDrag.current;
      if (!ctl || e.pointerId !== dockDragPointer.current) return;
      dockDrag.current = null;
      dockDragPointer.current = null;
      const cap = dockDragCapture.current;
      dockDragCapture.current = null;
      if (cap) {
        try {
          cap.el.releasePointerCapture(cap.id);
        } catch {
          /* pointerup zwalnia capture sam */
        }
      }
      setWindowDragging(false);
      // Zdejmujemy zamrożenie, ale NIE wywołujemy tu `layout_dock`: backend i tak
      // zapisał nową krawędź, a przeliczenie ustawień przyjdzie z `fl:dock-edge`.
      // Bump stanu w tym miejscu wołał `layout_dock` ze starą krawędzią z configu
      // i `WindowEvent::Moved` nadpisywał świeżo zapisany drop.
      dragFrozenExtra.current = null;
      // Kolejność ma znaczenie: najpierw domykamy sesję (`dock_drag_end` może
      // jeszcze raz ustawić geometrię okna), a dopiero potem zwijamy wrapper do
      // bboxa kapsuły — z orientacji ostatniej autorytatywnej klatki, bo config
      // przy `floating` nie niesie pionu/poziomu. Wcześniej `resetDockBoxes()`
      // biegło PRZED `end()` i wrapper zostawał w rozmiarze sprzed puszczenia.
      const last = lastDockState.current;
      lastDockState.current = null;
      ctl.end(() => {
        if (!last) {
          resetDockBoxes();
          return;
        }
        const g = dockGeom.current;
        applyDockBoxes(last.orientation === "vertical", g.k, g.capsuleLong);
      });
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", finish);
    return () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", finish);
    };
  }, [applyDockBoxes, resetDockBoxes]);

  /* --- Zmiana kolejności przypiętych kafli (drag) -------------------------- */

  /** Container owning the draggable tiles for a given drag section. */
  const containerFor = (kind: DragKind): HTMLDivElement | null =>
    kind === "pins" ? pinsRef.current : stripRef.current;

  /** Pomiar taśmy w chwili startu przeciągania: oś z realnych rectów kafli,
   *  więc skala i orientacja (rzędu vs kolumny) wychodzą same (bez indeksów i stałych). */
  const buildDragGeom = (
    kind: DragKind,
    id: string,
    pinned: readonly string[],
  ): DragGeom | null => {
    const strip = containerFor(kind);
    if (!strip) return null;
    const els = Array.from(strip.querySelectorAll<HTMLButtonElement>("[data-pin-id]"));
    if (els.length < 2) return null; // z jednym kaflem nie ma czego przestawiać
    const centers = els.map((el) => {
      const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
    });
    const first = centers[0];
    const last = centers[centers.length - 1];
    const len = Math.hypot(last.x - first.x, last.y - first.y);
    if (len < 1) return null;
    const axis = { x: (last.x - first.x) / len, y: (last.y - first.y) / len };
    const proj = centers.map((c) => (c.x - first.x) * axis.x + (c.y - first.y) * axis.y);
    const ids = els.map((el) => el.dataset.pinId ?? "");
    const dragIndex = ids.indexOf(id);
    if (dragIndex < 0) return null;
    return {
      ids,
      centers,
      proj,
      axis,
      step: (proj[proj.length - 1] - proj[0]) / (centers.length - 1),
      dragIndex,
      pinned,
    };
  };

  /** Rzut kursora na oś taśmy → najbliższy slot; linia w połowie odległości
   *  między sąsiednimi kaflami (krawędź 0/n = pół odstępu poza skrajnym kaflem). */
  const measureDrag = (active: DragActive, px: number, py: number): DragActive => {
    const g = active.geom;
    const first = g.centers[0];
    const pointer = (px - first.x) * g.axis.x + (py - first.y) * g.axis.y;
    const n = g.centers.length;
    let boundary = 0;
    while (boundary < n && g.proj[boundary] < pointer) boundary += 1;
    // Indeks w kolejności BEZ przeciąganego kafla (usunięcie źródła przesuwa ogon).
    const insert = boundary <= g.dragIndex ? boundary : boundary - 1;
    let mid: { x: number; y: number };
    if (boundary <= 0) {
      mid = { x: first.x - (g.axis.x * g.step) / 2, y: first.y - (g.axis.y * g.step) / 2 };
    } else if (boundary >= n) {
      const last = g.centers[n - 1];
      mid = { x: last.x + (g.axis.x * g.step) / 2, y: last.y + (g.axis.y * g.step) / 2 };
    } else {
      const a = g.centers[boundary - 1];
      const b = g.centers[boundary];
      mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    }
    const angle = (Math.atan2(g.axis.y, g.axis.x) * 180) / Math.PI;
    return { ...active, insert, line: { ...mid, angle } };
  };

  /** Zapis nowej kolejności: przeciągnięty pin wstawiony przed kafla docelowego
   *  (widoczne przypięte = podciąg `pinned`, więc działa też przy filtrze search). */
  const commitDrag = (active: DragActive): void => {
    const g = active.geom;
    const rest = g.ids.filter((id) => id !== active.id);
    const beforeId: string | null = rest[active.insert] ?? null;
    const without = g.pinned.filter((id) => id !== active.id);
    let toIndex: number;
    if (beforeId) {
      const at = without.indexOf(beforeId);
      toIndex = at >= 0 ? at : without.length;
    } else {
      const lastVisible = rest[rest.length - 1];
      const at = lastVisible ? without.indexOf(lastVisible) : -1;
      toIndex = at >= 0 ? at + 1 : without.length;
    }
    movePinned(active.id, toIndex);
  };

  /** Pointerdown na przypiętym kaflu: zapamiętaj start i przejmij wskaźnik.
   *  Dopiero ruch > progu robi z tego przeciąganie (klik dalej uruchamia grę). */
  const startDrag = useCallback(
    (game: Game, e: ReactPointerEvent<HTMLButtonElement>) => {
      if (e.button !== 0) return; // PPM zostaje menu kontekstowe
      if (activeDrag.current) return;
      if (!library.pinned.includes(game.id)) return;
      hideTip();
      pendingDrag.current = {
        id: game.id,
        pointerId: e.pointerId,
        x: e.clientX,
        y: e.clientY,
        el: e.currentTarget,
        pinned: [...library.pinned],
        // Only pinned tiles start a drag (`pinDraggable`), so the pinned group
        // is the container whose geometry gets measured.
        kind: "pins",
      };
      e.currentTarget.setPointerCapture(e.pointerId);
      e.stopPropagation();
    },
    [hideTip, library.pinned],
  );

  // Nasłuch przeciągania: pointermove/up/cancel, Escape i utrata fokusu okna.
  // Jedna rejestracja — handlery czytają wyłącznie refy i moduł `movePinned`.
  useEffect(() => {
    const release = (id: number, el: HTMLButtonElement | null) => {
      try {
        el?.releasePointerCapture(id);
      } catch {
        /* wskaźnik już zwolniony (pointerup zwalnia capture sam) */
      }
    };

    // Auto-scroll taśmy przy przeciąganiu usunięty razem z natywnym scrollem:
    // karuzela pokazuje stałą liczbę slotów, a przypięte kafle (jedyne przeciągalne)
    // stoją poza nią — nie ma czego odsłaniać przy krawędzi.

    /** Kończy przeciąganie; `commit` tylko dla pointerup (Escape/blur/cancel anulują). */
    const endDrag = (e: PointerEvent | null, commit: boolean) => {
      const pending = pendingDrag.current;
      const active = activeDrag.current;
      if (e) {
        const expected = active?.pointerId ?? pending?.pointerId;
        if (expected === undefined || e.pointerId !== expected) return;
      }
      pendingDrag.current = null;
      activeDrag.current = null;
      if (!active) {
        // Próg nie przekroczony — zwykły klik, grę uruchomi `onClick` kafla.
        if (pending) release(pending.pointerId, pending.el);
        return;
      }
      clickGuardUntil.current = performance.now() + CLICK_SUPPRESS_MS;
      release(active.pointerId, active.el);
      setDragView(null);
      if (!commit || !e) return;
      // Upuszczenie poza taśmą/dockiem = anulowanie, zero zmian w bibliotece.
      if (!isInsideRect(containerFor(active.kind), e.clientX, e.clientY)) return;
      commitDrag(active);
    };

    const onPointerMove = (e: PointerEvent) => {
      const pending = pendingDrag.current;
      if (!pending || e.pointerId !== pending.pointerId) return;
      const active = activeDrag.current;
      if (!active) {
        if (Math.hypot(e.clientX - pending.x, e.clientY - pending.y) < DRAG_THRESHOLD) return;
        const geom = buildDragGeom(pending.kind, pending.id, pending.pinned);
        if (!geom) {
          // Mniej niż 2 kafle — nie ma czego przestawiać.
          pendingDrag.current = null;
          release(pending.pointerId, pending.el);
          return;
        }
        hideTip();
        const fresh: DragActive = {
          id: pending.id,
          pointerId: pending.pointerId,
          el: pending.el,
          kind: pending.kind,
          geom,
          insert: geom.dragIndex,
          line: { x: e.clientX, y: e.clientY, angle: 0 },
        };
        const measured = measureDrag(fresh, e.clientX, e.clientY);
        activeDrag.current = measured;
        setDragView({ id: measured.id, x: e.clientX, y: e.clientY, line: measured.line });
        return;
      }
      const measured = measureDrag(active, e.clientX, e.clientY);
      activeDrag.current = measured;
      setDragView({ id: measured.id, x: e.clientX, y: e.clientY, line: measured.line });
    };

    const onPointerUp = (e: PointerEvent) => endDrag(e, true);
    const onPointerCancel = (e: PointerEvent) => endDrag(e, false);
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (!pendingDrag.current && !activeDrag.current) return;
      e.preventDefault();
      endDrag(null, false);
    };
    const onBlur = () => {
      if (!pendingDrag.current && !activeDrag.current) return;
      endDrag(null, false);
    };

    window.addEventListener("pointermove", onPointerMove);
    window.addEventListener("pointerup", onPointerUp);
    window.addEventListener("pointercancel", onPointerCancel);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onBlur);
    return () => {
      window.removeEventListener("pointermove", onPointerMove);
      window.removeEventListener("pointerup", onPointerUp);
      window.removeEventListener("pointercancel", onPointerCancel);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onBlur);
    };
  }, [hideTip]);

  /** Uruchamia grę; po sukcesie odświeża bibliotkę (last_played → aktywna gra). */
  const launch = async (game: Game) => {
    hideTip();
    if (!game.launchTarget) return;
    const result = await launchGameSafe(game.id, game.launchTarget, game.exePath);
    if (result.ok) await refreshLibrary();
    else failStart(game, result.error, "dock");
  };

  // Menu kontekstowe kafla (PPM) żyje w osobnym oknie `dock-menu`: kapsuła ma
  // transform i 132 px grubości, więc `fixed`/podmenu kont byłyby przycięte.
  // Dock przekazuje grę w `payload` do `show_dock_menu` (Rust emituje event po
  // gotowości okna) i pokazuje okno przy prostokącie kafla (px logiczne).
  const openMenu = useCallback(
    (game: Game, e: MouseEvent<HTMLButtonElement>) => {
      hideTip();
      const r = e.currentTarget.getBoundingClientRect();
      const payload: DockMenuPayload = { gameId: game.id, game };
      void showDockMenu(
        { x: r.left, y: r.top, width: r.width, height: r.height },
        DOCK_MENU_INITIAL_SIZE,
        payload,
      ).catch((err) => {
        console.warn("[dock] show_dock_menu nie powiódł się:", err);
      });
    },
    [hideTip],
  );

  // Widoczność okna ustawia backend (tryb startu app/dock) — dock NIE pokazuje się sam.

  /** Krok taśmy z zapasem: kółko/strzałki przesuwają **cel** o `TILE_STEP_PX`,
   *  a offset dogania go wygładzeniem w rAF (jak natywny scroll — zero kolejek
   *  i stałych czasów na krok). W trakcie ruchu co cały kafel rotacja indeksu
   *  i przesunięcie celu/offsetu o kafel — wizualnie niewidoczne dzięki kaflom
   *  zapasu; po wyhamowaniu offset wraca do zera (2026-12-12, runda 6c). */
  const applyCarouselOffset = useCallback(
    (px: number) => {
      const el = carRef.current;
      if (!el) return;
      el.style.transition = "none";
      el.style.transform = vertical
        ? `translate3d(0, ${px}px, 0)`
        : `translate3d(${px}px, 0, 0)`;
    },
    [vertical],
  );

  const runCarousel = useCallback(() => {
    if (carRaf.current !== 0) return;
    const T = TILE_STEP_PX;
    lastCarTick.current = 0;
    const tick = (now: number) => {
      carRaf.current = 0;
      const count = carouselGames.length;
      if (count === 0) {
        setStripSliding(false);
        return;
      }
      // Wygładzenie niezależne od odświeżania: 34% dystansu na 16,7 ms.
      const dt = lastCarTick.current ? Math.min(50, now - lastCarTick.current) : 16.7;
      lastCarTick.current = now;
      const k = 1 - Math.pow(0.66, dt / 16.7);
      let c = carOffset.current;
      c += (carTarget.current - c) * k;
      let guard = 0;
      while (c <= -T + 0.5 && guard < 8) {
        c += T;
        carTarget.current += T;
        flushSync(() => setCarIndex((prev) => (prev + 1 + count) % count));
        guard += 1;
      }
      while (c >= T - 0.5 && guard < 8) {
        c -= T;
        carTarget.current -= T;
        flushSync(() => setCarIndex((prev) => (prev - 1 + count) % count));
        guard += 1;
      }
      carOffset.current = c;
      applyCarouselOffset(c);
      const moving = Math.abs(carTarget.current - c) > 0.4 || Math.abs(c) > 0.4;
      if (moving) {
        carRaf.current = requestAnimationFrame(tick);
      } else {
        carOffset.current = 0;
        carTarget.current = 0;
        applyCarouselOffset(0);
        setStripSliding(false);
      }
    };
    carRaf.current = requestAnimationFrame(tick);
  }, [applyCarouselOffset, carouselGames.length]);

  /** Jedyna ścieżka przewijania taśmy — kółko i obie strzałki wołają tę funkcję.
   *  Taśma z zapasem (`carouselTape`): notch od razu dokłada krok do celu
   *  (`runCarousel`), więc szybkie kółko przyspiesza ruch zamiast czekać w kolejce.
   *  Mała biblioteka (mniej gier niż slotów): dawny mechanizm — obrót widocznych
   *  kafli z kompensacją offsetu, bo nie ma kafli zapasu. */
  const scrollStrip = useCallback(
    (dir: -1 | 1) => {
      hideTip();
      const count = carouselGames.length;
      if (count === 0) return;
      if (carouselTape) {
        carTarget.current += -dir * TILE_STEP_PX;
        // Zapas kafli ogranicza maksymalne wyprzedzenie celu; commit i tak
        // odsuwa cel o kafel w trakcie ruchu, więc to tylko bezpiecznik.
        const max = CAROUSEL_EXTRA * TILE_STEP_PX;
        if (carTarget.current < -max) carTarget.current = -max;
        if (carTarget.current > max) carTarget.current = max;
        setStripSliding(true);
        runCarousel();
        return;
      }
      // Cięcie taśmy na czas ruchu: bez maski fade (usunięta 2026-12-12) — kafel
      // wyjeżdża pod krawędź (twardy clip), po zatrzymaniu wraca 14-px zapas.
      if (slideEndTimer.current !== null) window.clearTimeout(slideEndTimer.current);
      setStripSliding(true);
      slideEndTimer.current = window.setTimeout(() => {
        slideEndTimer.current = null;
        setStripSliding(false);
      }, SLIDE_MS + 40);
      const el = carRef.current;
      let start = 0;
      if (el) {
        const matrix = getComputedStyle(el).transform;
        if (matrix && matrix !== "none") {
          const m = new DOMMatrixReadOnly(matrix);
          start = vertical ? m.m42 : m.m41;
        }
        // Klatka startowa: treść przesunięta o krok wstecz (jeszcze przed obrotem
        // indeksu), więc po obrocie kafle stoją dokładnie tam, gdzie były.
        el.style.transition = "none";
        el.style.transform = vertical
          ? `translate3d(0, ${start + dir * TILE_STEP_PX}px, 0)`
          : `translate3d(${start + dir * TILE_STEP_PX}px, 0, 0)`;
      }
      flushSync(() => setCarIndex((prev) => (prev + dir + count) % count));
      if (el) {
        void el.offsetWidth; // wymuszenie klatki startowej przed transition
        el.style.transition = `transform ${SLIDE_MS}ms ${SLIDE_EASE}`;
        el.style.transform = "translate3d(0, 0, 0)";
      }
    },
    [carouselGames.length, hideTip, vertical, carouselTape, runCarousel],
  );

  // Sprzątanie timera ruchu taśmy i pętli rAF przy odmontowaniu okna docka.
  useEffect(
    () => () => {
      if (slideEndTimer.current !== null) window.clearTimeout(slideEndTimer.current);
      if (carRaf.current !== 0) cancelAnimationFrame(carRaf.current);
    },
    [],
  );

  // Tooltip po ~250 ms nad kaflem/przyciskiem: osobne okno `dock-tooltip`
  // dostaje tytuł, prostokąt najechanego elementu i zmierzoną szerokość pigułki
  // w CSS px okna docka (backend skaluje przez DPI i stawia okno przy zewnętrznej
  // krawędzi docka).
  const handleTip = useCallback((title: string | null, el?: HTMLElement) => {
    if (pendingDrag.current || activeDrag.current) return; // w trakcie przeciągania bez tooltipa
    if (tipTimer.current !== null) {
      clearTimeout(tipTimer.current);
      tipTimer.current = null;
    }
    if (!title || !el) {
      if (tipShown.current) {
        tipShown.current = false;
        void hideDockTooltip(nextTipSeq());
      }
      return;
    }
    tipTimer.current = setTimeout(() => {
      tipTimer.current = null;
      const r = el.getBoundingClientRect();
      tipShown.current = true;
      // Szerokość pigułki mierzy dock (okno tooltipa dostaje ją w invoke) —
      // backend stawia je 10 px od krawędzi docka, a tekst > 260 px jest ucinany.
      void showDockTooltip(
        title,
        { x: r.left, y: r.top, width: r.width, height: r.height },
        measureTooltipWidth(title),
        nextTipSeq(),
      );
    }, TIP_DELAY);
  }, []);

  /** Kafel taśmy/aktywna gra — tytułem jest nazwa gry. */
  const handleHover = useCallback(
    (game: Game | null, el?: HTMLElement) => {
      handleTip(game?.title ?? null, el);
    },
    [handleTip],
  );

  useEffect(() => {
    const onResize = () => hideTip();
    window.addEventListener("resize", onResize);
    return () => window.removeEventListener("resize", onResize);
  }, [hideTip]);

  // Utrata fokusu okna docka (klik w inną aplikację / otwarcie menu) chowa
  // dymek — dymek z `:focus-visible` nie może wisieć, gdy dock nie jest aktywny.
  useEffect(() => {
    const onBlur = () => hideTip();
    window.addEventListener("blur", onBlur);
    return () => window.removeEventListener("blur", onBlur);
  }, [hideTip]);

  // Odmontowanie okna docka: nie zostawiamy wiszącego tooltipa (okno jest
  // `alwaysOnTop` i pokazywane przez backend). Bez animacji — okna już nie ma.
  useEffect(
    () => () => {
      if (tipTimer.current !== null) clearTimeout(tipTimer.current);
      tipShown.current = false;
      void hideDockTooltip(nextTipSeq());
    },
    [],
  );

  // Kółko myszy nad kapsułą = krok karuzeli (bez przewijania strony i bez startu
  // gry). Delty akumulują się do progu `WHEEL_NOTCH`, więc jedno muśnięcie
  // trackpada nie przeskakuje kilku kafli, a rowek kółka daje dokładnie jeden krok.
  // T3: decyzja o kroku zapada najwyżej raz na `WHEEL_STEP_MS` (80 ms) — szybki
  // scroll nie migocze taśmą, a nadmiar delt zostaje w `acc` (modulo progu), więc
  // kroki nie giną. Krok oczekujący jest najwyżej jeden (scalony).
  useEffect(() => {
    const nav = navRef.current;
    if (!nav) return;
    let acc = 0;
    let lastStepAt = 0;
    let pendingDir: -1 | 1 | null = null;

    const step = (dir: -1 | 1, at: number) => {
      lastStepAt = at;
      scrollStrip(dir);
    };

    const onWheel = (e: WheelEvent) => {
      // Tryb `arrows`: kółko nie przewija taśmy (zostają wyłącznie przyciski).
      if (!wheelEnabled) {
        e.preventDefault();
        return;
      }
      // Przeciąganie kafla: kółko nie może przestawić taśmy pod kursorem.
      if (pendingDrag.current || activeDrag.current) {
        e.preventDefault();
        return;
      }
      const strip = stripRef.current;
      const unit =
        e.deltaMode === 1
          ? 16
          : e.deltaMode === 2
            ? (vertical ? (strip?.clientHeight ?? WHEEL_PAGE) : (strip?.clientWidth ?? WHEEL_PAGE))
            : 1;
      const raw = Math.abs(e.deltaY) >= Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      const delta = raw * unit;
      if (delta === 0) return;
      e.preventDefault();
      acc += delta;
      if (Math.abs(acc) < WHEEL_NOTCH) return;
      const dir: -1 | 1 = acc > 0 ? 1 : -1;
      acc %= WHEEL_NOTCH; // zużyta jedna działka; resztę zostawiamy na kolejne zdarzenia
      const now = performance.now();
      const wait = WHEEL_STEP_MS - (now - lastStepAt);
      if (wait <= 0) {
        step(dir, now);
        return;
      }
      pendingDir = dir;
      if (wheelStepTimer.current !== null) return;
      wheelStepTimer.current = window.setTimeout(() => {
        wheelStepTimer.current = null;
        const next = pendingDir;
        pendingDir = null;
        if (next !== null) step(next, performance.now());
      }, wait);
    };

    nav.addEventListener("wheel", onWheel, { passive: false });
    return () => {
      nav.removeEventListener("wheel", onWheel);
      if (wheelStepTimer.current !== null) {
        window.clearTimeout(wheelStepTimer.current);
        wheelStepTimer.current = null;
      }
    };
  }, [scrollStrip, vertical, wheelEnabled]);

  /** Kafel taśmy — wspólny dla stałych przypiętych i obracającej się karuzeli.
   *  `keyValue` pozwala nadać klucze slotom taśmy z zapasem (te same gry mogą
   *  wystąpić dwa razy), `offscreen` wyłącza kafel zapasu z tab-order. */
  const renderTile = (
    game: Game,
    draggable: boolean,
    keyValue: string | number = game.id,
    offscreen = false,
  ) => (
    <DockTile
      key={keyValue}
      game={game}
      offscreen={offscreen}
      onLaunch={(g) => {
        // Po przeciągnięciu klik nie może uruchomić gry (próg 300 ms).
        if (performance.now() < clickGuardUntil.current) return;
        void launch(g);
      }}
      onHover={handleHover}
      onContextMenu={openMenu}
      pinDraggable={draggable}
      dragging={dragView?.id === game.id}
      active={game.id === activeId}
      failed={game.id === failedId}
      onDragStart={startDrag}
    />
  );

  return (
    <div
      ref={shellRef}
      // Przeciąganie okna własnym mechanizmem (pointer-events → `dock_drag_delta`);
      // natywnego `data-tauri-drag-region` tu nie ma, bo nadpisywał programowy
      // rozmiar okna przy obrocie pion↔poziom. Handler puszcza kafle i przyciski.
      // `select-none` — brak zaznaczania tekstu przy próbie złapania docka.
      onPointerDown={startWindowDrag}
      className={
        "relative flex h-full w-full select-none items-center justify-center " +
        (windowDragging ? "cursor-grabbing" : "")
      }
    >
      <SquircleClipDefs />
      {/* Zewnętrzny wrapper rezerwuje miejsce po skali; nav skaluje się jednym transformem.
          Hover liczymy na CAŁEJ powłoce (kapsuła + strzałki + grupa akcji), a nie na
          pojedynczych kaflach — przejście kursora między nimi nie zmienia krycia. */}
      <div
        ref={wrapRef}
        style={{ width: boxW, height: boxH }}
        onPointerEnter={() => setHover(true)}
        onPointerLeave={() => {
          setHover(false);
          hideTip();
        }}
      >
        <nav
          ref={navRef}
          aria-label={t("dock.aria")}
          // `backdrop-blur-xl` świadomie wyłączony: korpus kapsuły (warstwa tła niżej)
          // jest nieprzezroczystym gradientem, więc `backdrop-filter` nie ma czego
          // próbkować — dokłada tylko warstwę kompozycji na elemencie ze `scale(k)`.
          // Chromium 571674322 (blur nieobcinany do `border-box`) jest Fixed/Verified
          // od milestone 157 i runtime WebView2 158.0.4370.61 ma poprawkę; powrót bluru
          // blokuje już tylko krycie korpusu (potrzebne alpha < 1).
          className="overscroll-contain relative rounded-[30px]"
          style={{
            width: vertical ? DOCK_BASE_H : capsuleLong,
            height: vertical ? capsuleLong : DOCK_BASE_H,
            transform: navTransform,
            transformOrigin: "top left",
          }}
        >
          {/* Tło w dwóch warstwach: przebarwienie palety zostaje stałe, a korpus
              z pierścieniem 1 px ma własne krycie `idleOpacity → activeOpacity`
              z przejściem 200 ms; warstwy animowane przez `opacity` mają
              `will-change: opacity` (utility w `index.css`). Pierścień rysuje
              warstwa korpusu (nie zewnętrzny `<nav>`), więc w spoczynku gaśnie
              razem z nim. */}
          <div
            aria-hidden="true"
            className="pointer-events-none absolute inset-0 rounded-[30px]"
            style={{
              // Poświata w odcieniu palety (`--v2-glow-1`, także dla `custom`).
              background:
                "radial-gradient(ellipse 46% 85% at 46% 32%, rgb(var(--v2-glow-1) / 0.14) 0%, transparent 76%)",
            }}
          />
          <div
            aria-hidden="true"
            className="will-change-opacity pointer-events-none absolute inset-0 rounded-[30px] transition-opacity duration-200 ease-out"
            style={{
              opacity: alpha,
              // Highlight górnej krawędzi rysowany w warstwie tła (`linear-gradient`),
              // nie jako `inset 0 1px`: cień w niecałkowitej skali urywa się przy repaincie.
              // Korpus z tokenów palety; pierścień 1 px (`--color-control`) leży na tej
              // samej warstwie co korpus, więc w idle (opacity 0.25) gaśnie z nim.
              background:
                "linear-gradient(180deg, rgb(255 255 255 / 7%) 0, rgb(255 255 255 / 0%) 1px)," +
                "linear-gradient(180deg, var(--color-panel) 0%, var(--color-panel-deep) 100%)",
              boxShadow:
                "0 0 0 1px var(--color-control), inset 0 -1px 0 rgb(0 0 0 / 45%)",
            }}
          />
          {/* Treść kapsuły: krycie animowane razem z korpusem (ikony gasną w spoczynku). */}
          <div
            className={
              "will-change-opacity relative flex h-full w-full transition-opacity duration-200 ease-out " +
              (vertical
                ? "flex-col items-center py-4"
                : "items-center pl-4 pr-4")
            }
            style={{ opacity: alpha }}
          >
            {/* Uchwyt: oba warianty rysują ten sam `GripDots` (siatka 12 okręgów
                2×6 / 6×2) — mikro-grip z 3 kropek wycofany w v2 2026-12-12.
                Baza 58 px w obu orientacjach, zamieniona tylko oś: poziomo
                `w-[58px] h-full` (odstęp mr-2), pionowo `h-[58px] w-full` (mb-2). */}
            {/* Tooltip celowo nie jest pokazywany na uchwycie — okno `dock-tooltip`
                rysowało 1-px krawędź przy kropkach; `aria-label` wystarcza dla czytników. */}
            <div
              onPointerDown={startWindowDrag}
              className={
                "grid flex-shrink-0 place-items-center " +
                (windowDragging ? "cursor-grabbing " : "cursor-grab ") +
                (vertical ? "mb-2 h-[58px] w-full" : "mr-2 h-full w-[58px]")
              }
              aria-label={t("dock.dragAria")}
            >
              <GripDots vertical={vertical} />
            </div>

            {loadError || saveError ? (
              // Stan błędu biblioteki zamiast kafli: jedna ikona + etykieta,
              // ten sam wariant `danger`/`text-status` co `StartErrorNotice`. Nie zmienia
              // rozmiaru kapsuły (blok zajmuje `flex-1` po taśmie). `saveError` = backend
              // odrzucił zapis — komunikat backendu ląduje w tooltipie.
              <div
                role="status"
                onMouseEnter={(e) => handleTip(saveError ?? t("dock.libraryErrorTitle"), e.currentTarget)}
                onMouseLeave={() => handleTip(null)}
                className={
                  "flex min-h-0 min-w-0 flex-1 select-none items-center justify-center gap-2 text-danger " +
                  (vertical ? "flex-col px-1 text-center" : "px-4")
                }
              >
                <AlertIcon className="h-5 w-5 flex-shrink-0" aria-hidden="true" />
                <span className="text-status leading-tight">{t("dock.libraryError")}</span>
              </div>
            ) : (
              <>
            {/* Przypięte: stałe pozycje POZA taśmą i poza strzałkami (legacy:
                `pinned_vis`) — `p-1` + `gap-2` te same co taśma, więc kafle są
                wyrównane, ale nie wyglądają jak element karuzeli. Grupa jest
                nieruchoma: `dock_scroll` dotyczy wyłącznie taśmy zwykłych gier. */}
            {pinnedShown.length > 0 && (
              <div
                ref={pinsRef}
                className={
                  "flex flex-shrink-0 p-1 " +
                  (vertical ? "flex-col items-center gap-2" : "items-center gap-2")
                }
              >
                {pinnedShown.map((game) => renderTile(game, pinnedMode))}
              </div>
            )}

            {/* Linia podziału pinned ↔ karuzela — tylko gdy obie grupy mają kafle.
                Wygląd z `DOCK_DIVIDER_V/H` (ten sam co separator akcji): 1 px
                w poprzek osi + gradient na końcach. 2 px z poprzedniej wersji
                rasteryzowało się przy skali 72 % jako przerywana kreska. */}
            {pinnedShown.length > 0 && carouselShown.length > 0 && (
              <div
                aria-hidden="true"
                className={(vertical ? "my-2 " + DOCK_DIVIDER_V : "mx-2 " + DOCK_DIVIDER_H) + " self-center"}
              />
            )}

            {/* Taśma zwykłych gier (bez przypiętych) + strzałki; w pionie
                strzałki nad i pod taśmą. Widoczność strzałek zależy od
                `dock_scroll` (`showArrows`): `scroll` — brak, `both` i `arrows` —
                zawsze i zawsze aktywne (jeden `scrollStrip` modulo); różni je
                tylko kółko. Taśma przycina się wzdłuż osi (`dock-strip-clip`:
                `overflow: clip` + 14 px zapasu na hover), więc kafel w ruchu
                nie nachodzi na strzałki ani ikony akcji; na czas animacji
                cięcie jest twarde przy krawędzi (`STRIP_SLIDING`), po
                zatrzymaniu wraca zapas na hover. */}
            {showArrows && (
              <StripArrow
                dir={-1}
                vertical={vertical}
                onClick={() => scrollStrip(-1)}
                onHover={handleTip}
              />
            )}
            <div
              ref={stripRef}
              // Bez maski fade (usunięta 2026-12-12): w ruchu taśma tnie twardo
              // przy krawędzi (`dock-strip-sliding`), w spoczynku `dock-strip-clip`
              // z 14-px zapasem, żeby hover kafla nie był ucinany.
              className={
                "dock-strip-clip flex " +
                (stripSliding ? STRIP_SLIDING + " " + (vertical ? STRIP_FADE_V : STRIP_FADE_H) + " " : "") +
                (vertical
                  ? // `justify-center`: to samo wyrównanie co w poziomie — nadwyżka
                    // taśmy dzieli się po równo na oba końce, więc odstęp górna
                    // strzałka ↔ pierwszy kafel = ostatni kafel ↔ dolna strzałka.
                    // `extraLong` dopełnia taśmę dokładnie, nadmiar zostaje tylko
                    // przy małej bibliotece / limicie 1440.
                    "min-h-0 w-full flex-1 flex-col items-center justify-center gap-2 p-1"
                  : // `justify-center`: nadwyżka taśmy (gdy kapsuła nie może się
                    // skurczyć poniżej bazy) dzieli się po równo na oba końce, więc
                    // odstęp strzałka ↔ pierwszy kafel = ostatni kafel ↔ strzałka.
                    // `clientWidth` taśmy i indeksowe przewijanie (`carRef` transform)
                    // nie zależą od `justify-content`.
                    "min-w-0 flex-1 items-center justify-center gap-2 p-1")
              }
            >
              {/* Karuzela: nieprzypięte kafle przez modulo — szew wynika z indeksu,
                  więc przejście ostatni→pierwszy jest płynne. Offset kroku idzie
                  wprost w `transform` (CSS transition 260 ms — jedno źródło ruchu). */}
              <div
                ref={carRef}
                className={
                  "flex flex-shrink-0 " +
                  (vertical ? "flex-col items-center gap-2" : "items-center gap-2")
                }
              >
                {carouselShown.map((game, j) =>
                  renderTile(
                    game,
                    false,
                    carouselTape ? `slot-${j}` : game.id,
                    carouselTape && (j < CAROUSEL_EXTRA || j >= CAROUSEL_EXTRA + carouselSlots),
                  ),
                )}
              </div>
            </div>
            {showArrows && (
              <StripArrow
                dir={1}
                vertical={vertical}
                onClick={() => scrollStrip(1)}
                onHover={handleTip}
              />
            )}
              </>
            )}

            {/* Szary separator — ten sam wygląd co linia pinned ↔ karuzela
                (`DOCK_DIVIDER_V/H`); różni je tylko margines (rytm 16 px). */}
            <div
              aria-hidden="true"
              className={(vertical ? "my-4 " + DOCK_DIVIDER_V : "mx-4 " + DOCK_DIVIDER_H)}
            />

            {/* Prawa strona docka: szukaj · ustawienia · powrót do pełnej aplikacji
                (w pionie: dolna grupa w kolumnie, kolejność czytania z góry na dół) */}
            <div
              className={"flex flex-shrink-0 items-center " + (vertical ? "flex-col gap-5" : "gap-5")}
              aria-label={t("dock.actionsAria")}
            >
              <button
                type="button"
                onClick={toggleSearch}
                aria-label={t("dock.search")}
                aria-haspopup="dialog"
                aria-expanded={searchOpen}
                onPointerEnter={(e) => handleTip(t("dock.search"), e.currentTarget)}
                onPointerLeave={() => handleTip(null)}
                onFocus={(e) => {
                  if (e.currentTarget.matches(":focus-visible")) handleTip(t("dock.search"), e.currentTarget);
                }}
                onBlur={() => handleTip(null)}
                className="group/act grid h-12 w-12 place-items-center rounded-lg text-muted hover:bg-control hover:text-ink"
              >
                <DockSearchIcon className={"h-9 w-9 " + DOCK_BUTTON_ICON_HOVER} />
              </button>
              <button
                type="button"
                onClick={openDockSettings}
                aria-label={t("dock.settings")}
                aria-haspopup="dialog"
                onPointerEnter={(e) => handleTip(t("dock.settings"), e.currentTarget)}
                onPointerLeave={() => handleTip(null)}
                onFocus={(e) => {
                  if (e.currentTarget.matches(":focus-visible")) handleTip(t("dock.settings"), e.currentTarget);
                }}
                onBlur={() => handleTip(null)}
                className="group/act grid h-12 w-12 place-items-center rounded-lg text-muted hover:bg-control hover:text-ink"
              >
                <GearIcon className={"h-9 w-9 " + DOCK_BUTTON_ICON_HOVER} />
              </button>
              <button
                type="button"
                onClick={goToApp}
                aria-label={t("dock.toApp")}
                onPointerEnter={(e) => handleTip(t("dock.toApp"), e.currentTarget)}
                onPointerLeave={() => handleTip(null)}
                onFocus={(e) => {
                  if (e.currentTarget.matches(":focus-visible")) handleTip(t("dock.toApp"), e.currentTarget);
                }}
                onBlur={() => handleTip(null)}
                className="group/act grid h-12 w-12 place-items-center rounded-lg text-muted hover:bg-control hover:text-ink"
              >
                <GridIcon className={"h-9 w-9 " + DOCK_BUTTON_ICON_HOVER} />
              </button>
            </div>
          </div>
        </nav>
      </div>

      {/* Nazwa gry na hover: osobne okno `dock-tooltip` (DockTooltip.tsx).
          Okno docka jest przy tym niezmienione — zero warstw tooltipa w DOM. */}

      {/* Duch przeciąganego kafla + linia wstawienia. Portal do `body`, więc
          `fixed` liczy się w koordynatach okna — kapsuła ma transform (skala). */}
      {dragView &&
        createPortal(
          <>
            <div
              aria-hidden="true"
              // `v2-sq-sm` (10 px squircle) tylko kształtuje miękki cień (wrapper jest
              // przezroczysty); widoczna powierzchnia ducha jest przycięta do squircle
              // jak kafel w spoczynku.
              className="pointer-events-none fixed z-40 v2-sq-sm opacity-65 shadow-[0_10px_24px_rgb(0_0_0/0.6)]"
              style={{
                left: dragView.x,
                top: dragView.y,
                width: ghostPx,
                height: ghostPx,
                // Kafel jest zawsze w normalnej orientacji (pion to prawdziwy układ
                // kolumny), więc duch nie potrzebuje obrotu.
                transform: "translate(-50%, -50%)",
                transformOrigin: "center",
              }}
            >
              {/* Tło + ramka accent cięte tym samym squircle co `TileSurface`
                  (1-px obrys = accent pod spodem, panel w inset-px) — bez
                  prostokątnego `rounded-[10px] bg-panel border` z dawnym `overflow-hidden`. */}
              <span
                aria-hidden="true"
                className="pointer-events-none absolute inset-0 bg-accent"
                style={SQUIRCLE_CLIP_STYLE}
              >
                <span className="absolute inset-px bg-panel" style={SQUIRCLE_CLIP_STYLE} />
              </span>
              <div className="relative h-full w-full" style={SQUIRCLE_CLIP_STYLE}>
                {dragGame ? <GameIcon game={dragGame} textClassName="text-lg" /> : null}
              </div>
            </div>
            <div
              aria-hidden="true"
              className="pointer-events-none fixed z-40 rounded-full bg-accent"
              style={{
                left: dragView.line.x,
                top: dragView.line.y,
                width: 2,
                height: INSERT_REACH * 2 * k,
                transform: `translate(-50%, -50%) rotate(${dragView.line.angle}deg)`,
              }}
            />
          </>,
          document.body,
        )}

      {/* Menu kontekstowe kafla renderuje osobne okno `dock-menu` (event
          `fl:dock-menu` + `show_dock_menu`) — w kapsule nie ma już portalu. */}
    </div>
  );
}
