/**
 * Wspólny tooltip okna głównego (Etap 1, `docs/plan/2026-12-13_dymki-hover.md`
 * §2/§4/§5). Zastępuje natywne `title=` (biały dymek WebView2/Windows).
 *
 * Jeden `TooltipProvider` w `App.tsx` trzyma stan „najwyżej jednego dymka".
 * Dymek jest portalem do `document.body` (a nie do kontenera widoku), więc
 * omija `overflow-hidden` i containing block od `filter: blur(6px)` na
 * `.app-surface` w v2. Pozycjonowanie: `position: fixed`, gap 8 px, margines
 * viewportu 8 px, flip nad/pod kotwicą, clamp poziomy i pionowy (8 px) — dymek
 * nigdy nie wychodzi poza viewport, także w małym oknie `dock-menu` (~200×240),
 * gdzie dodatkowo szerokość ogranicza `calc(100vw - 16px)`.
 *
 * Klasy powierzchni przychodzą z `src/lib/dockTooltipMeasure.ts` — te same
 * tokeny co pigułka okna `dock-tooltip`, zero nowych kolorów.
 */
import {
  cloneElement,
  createContext,
  useCallback,
  useContext,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  useMemo,
  type FocusEvent,
  type MouseEvent as ReactMouseEvent,
  type ReactElement,
  type ReactNode,
} from "react";
import { createPortal } from "react-dom";
import { tooltipMultilineClasses, tooltipPillClasses } from "../lib/dockTooltipMeasure";

export type TooltipVariant = "pill" | "multiline";
export type TooltipPlacement = "top" | "bottom";

export interface TooltipProps {
  /** Treść dymka; `undefined` / pusty string wyłącza tooltip. */
  content: string | undefined | null;
  /** `pill` = 1 linia max 260 px (domyślny); `multiline` = zawijanie do 360 px. */
  variant?: TooltipVariant;
  /** Preferowana strona względem kotwicy (domyślnie `"top"`, auto-flip). */
  placement?: TooltipPlacement;
  /** Wstrzykuje `aria-describedby` + ukryty węzeł z pełnym tekstem. */
  describe?: boolean;
  /** Pojedynczy element React — handlery doklejane przez `cloneElement`. */
  children: ReactElement;
}

/** Zgodne z `TIP_DELAY` w `Dock.tsx` i `SHOW_DELAY_MS` w `LauncherTipV2.tsx`. */
const DELAY_MS = 250;
const FADE_IN_MS = 120;
const FADE_OUT_MS = 140;
/** `TOOLTIP_GAP_PX` z `src-tauri/src/dock.rs`. */
const GAP_PX = 8;
/** `EDGE_PX` z `LauncherTipV2.tsx`. */
const EDGE_PX = 8;

function prefersReducedMotion(): boolean {
  return (
    typeof window !== "undefined" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches
  );
}

interface TooltipRequest {
  anchor: HTMLElement;
  content: string;
  variant: TooltipVariant;
  placement: TooltipPlacement;
}

interface ActiveTooltip extends TooltipRequest {
  id: string;
}

interface TooltipContextValue {
  requestShow: (id: string, request: TooltipRequest) => void;
  requestHide: (id: string) => void;
}

const TooltipContext = createContext<TooltipContextValue | null>(null);

/** Podzbiór propsów dziecka, które `Tooltip` musi przechwycić i oddać z powrotem. */
interface TipChildProps {
  disabled?: boolean;
  className?: string;
  "aria-describedby"?: string;
  onMouseEnter?: React.MouseEventHandler<HTMLElement>;
  onMouseLeave?: React.MouseEventHandler<HTMLElement>;
  onFocus?: React.FocusEventHandler<HTMLElement>;
  onBlur?: React.FocusEventHandler<HTMLElement>;
}

export function TooltipProvider({ children }: { children: ReactNode }) {
  const [tip, setTip] = useState<ActiveTooltip | null>(null);
  const [closing, setClosing] = useState(false);
  const tipRef = useRef<ActiveTooltip | null>(null);
  const closeTimer = useRef<ReturnType<typeof setTimeout> | null>(null);

  const cancelClose = () => {
    if (closeTimer.current !== null) {
      clearTimeout(closeTimer.current);
      closeTimer.current = null;
    }
  };

  const hideActive = useCallback(() => {
    if (tipRef.current === null) return;
    cancelClose();
    setClosing(true);
    closeTimer.current = setTimeout(
      () => {
        closeTimer.current = null;
        tipRef.current = null;
        setTip(null);
        setClosing(false);
      },
      prefersReducedMotion() ? 0 : FADE_OUT_MS,
    );
  }, []);

  const requestShow = useCallback((id: string, request: TooltipRequest) => {
    cancelClose();
    const next: ActiveTooltip = { id, ...request };
    tipRef.current = next;
    setClosing(false);
    setTip(next);
  }, []);

  const requestHide = useCallback(
    (id: string) => {
      if (tipRef.current === null || tipRef.current.id !== id) return;
      hideActive();
    },
    [hideActive],
  );

  // Globalne chowanie: klik, scroll (także w overflow-y-auto), blur okna,
  // Escape, resize, odmontowanie providera.
  useEffect(() => {
    if (tip === null) return;
    const onPointerDown = () => hideActive();
    const onScroll = () => hideActive();
    const onWindowBlur = () => hideActive();
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") hideActive();
    };
    const onResize = () => hideActive();
    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("mousedown", onPointerDown, true);
    window.addEventListener("scroll", onScroll, true);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("resize", onResize);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("mousedown", onPointerDown, true);
      window.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("blur", onWindowBlur);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("resize", onResize);
    };
  }, [tip, hideActive]);

  useEffect(() => cancelClose, []);

  // Stabilna tożsamość kontekstu: provider re-renderuje się przy `setTip`, a gdyby
  // wartość była nowym obiektem, efekt czyszczący każdego `Tooltip` (deps `[ctx]`)
  // wołałby `requestHide` i gasił dymek w tej samej klatce, w której się pokazał.
  const contextValue = useMemo(
    () => ({ requestShow, requestHide }),
    [requestShow, requestHide],
  );

  return (
    <TooltipContext.Provider value={contextValue}>
      {children}
      {tip !== null && typeof document !== "undefined"
        ? createPortal(
            <TooltipBubble key={tip.id} tip={tip} closing={closing} />,
            document.body,
          )
        : null}
    </TooltipContext.Provider>
  );
}

/**
 * Wizualny dymek (portal). `pointer-events-none`, `z-[60]` — ponad modalami
 * i `GameContextMenu` (`z-50`). Pozycja liczona po pierwszym layoutcie, żeby
 * znać realną szerokość/wysokość zawiniętego tekstu.
 */
function TooltipBubble({ tip, closing }: { tip: ActiveTooltip; closing: boolean }) {
  const ref = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);
  const [entered, setEntered] = useState(false);

  useLayoutEffect(() => {
    const el = ref.current;
    if (el === null) return;
    const rect = el.getBoundingClientRect();
    const anchor = tip.anchor.getBoundingClientRect();
    const above = anchor.top - GAP_PX - rect.height;
    const below = anchor.bottom + GAP_PX;
    let top = tip.placement === "top" ? above : below;
    if (top < EDGE_PX && below + rect.height <= window.innerHeight - EDGE_PX) {
      top = below;
    } else if (
      top + rect.height > window.innerHeight - EDGE_PX &&
      above >= EDGE_PX
    ) {
      top = above;
    }
    // Pionowy clamp po flipie: w małym oknie `dock-menu` (~200×240) dymek
    // wyższy od okna i tak nie ma gdzie się zmieścić — zostaje przycięty do
    // krawędzi, ale nigdy nie wychodzi poza viewport.
    const maxTop = Math.max(EDGE_PX, window.innerHeight - rect.height - EDGE_PX);
    top = Math.min(Math.max(top, EDGE_PX), maxTop);
    const centered = anchor.left + anchor.width / 2 - rect.width / 2;
    const maxLeft = Math.max(EDGE_PX, window.innerWidth - rect.width - EDGE_PX);
    const left = Math.min(Math.max(centered, EDGE_PX), maxLeft);
    setPos({ left, top });
  }, [tip]);

  const reduced = prefersReducedMotion();

  useEffect(() => {
    if (pos === null) return;
    if (reduced) {
      setEntered(true);
      return;
    }
    const raf = requestAnimationFrame(() => setEntered(true));
    return () => cancelAnimationFrame(raf);
  }, [pos, reduced]);

  const surface =
    tip.variant === "multiline"
      ? tooltipMultilineClasses()
      : tooltipPillClasses() +
        " max-w-[260px] truncate shadow-[0_6px_14px_rgb(0_0_0/0.55)] text-ink";
  const fadeMs = reduced ? 0 : closing ? FADE_OUT_MS : FADE_IN_MS;
  const visible = !closing && pos !== null && entered;

  return (
    <div
      ref={ref}
      aria-hidden="true"
      className={"pointer-events-none fixed z-[60] select-none " + surface}
      style={{
        left: pos?.left ?? 0,
        top: pos?.top ?? 0,
        // W oknie `dock-menu` (ściśle dopasowanym do menu) dymek nie może być
        // szerszy niż okno — clamp viewportu jest jednocześnie clampem okna.
        maxWidth: "calc(100vw - 16px)",
        opacity: visible ? 1 : 0,
        transition: `opacity ${fadeMs}ms ease-out`,
        visibility: pos === null ? "hidden" : "visible",
      }}
    >
      {tip.content}
    </div>
  );
}

export function Tooltip({
  content,
  variant = "pill",
  placement = "top",
  describe = false,
  children,
}: TooltipProps) {
  const ctx = useContext(TooltipContext);
  const tipId = useId();
  const showTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const text = typeof content === "string" ? content.trim() : "";
  const active = text.length > 0;
  const descId = active && describe ? `tip-${tipId.replace(/:/g, "")}` : null;

  const cancelShow = () => {
    if (showTimer.current !== null) {
      clearTimeout(showTimer.current);
      showTimer.current = null;
    }
  };

  const hide = () => {
    cancelShow();
    ctx?.requestHide(tipId);
  };

  const schedule = (anchor: HTMLElement) => {
    if (!ctx || !active) return;
    cancelShow();
    showTimer.current = setTimeout(() => {
      showTimer.current = null;
      ctx.requestShow(tipId, { anchor, content: text, variant, placement });
    }, DELAY_MS);
  };

  // Zmiana treści/wariantu albo odmontowanie kotwicy chowa dymek i czyści timer.
  useEffect(() => {
    return () => {
      cancelShow();
      ctx?.requestHide(tipId);
    };
  }, [ctx, tipId, text, variant, placement]);

  if (!ctx || !active) return <>{children}</>;

  const props = children.props as TipChildProps;
  const disabled = props.disabled === true;
  const wide = props.className?.includes("w-full") ?? false;

  const handleEnter = (e: ReactMouseEvent<HTMLElement>) => {
    props.onMouseEnter?.(e);
    schedule(e.currentTarget);
  };
  const handleLeave = (e: ReactMouseEvent<HTMLElement>) => {
    props.onMouseLeave?.(e);
    hide();
  };
  const handleFocus = (e: FocusEvent<HTMLElement>) => {
    props.onFocus?.(e);
    // Dymek fokusowy tylko z klawiatury — klik myszą nie może go odpalać.
    if (!e.currentTarget.matches(":focus-visible")) return;
    schedule(e.currentTarget);
  };
  const handleBlur = (e: FocusEvent<HTMLElement>) => {
    props.onBlur?.(e);
    hide();
  };

  const describedBy =
    descId === null
      ? undefined
      : props["aria-describedby"]
        ? `${props["aria-describedby"]} ${descId}`
        : descId;

  const child = cloneElement(
    children as ReactElement<TipChildProps>,
    disabled
      ? { "aria-describedby": describedBy }
      : {
          "aria-describedby": describedBy,
          onMouseEnter: handleEnter,
          onMouseLeave: handleLeave,
          onFocus: handleFocus,
          onBlur: handleBlur,
        },
  );

  return (
    <>
      {disabled ? (
        // Chromium nie emituje `mouseenter` na `disabled` — wrapper przejmuje
        // wyłącznie zdarzenia kursora, dziecko zostaje bez dodatkowej powłoki.
        <span
          className={"inline-flex " + (wide ? "w-full" : "")}
          onMouseEnter={handleEnter}
          onMouseLeave={handleLeave}
        >
          {child}
        </span>
      ) : (
        child
      )}
      {descId !== null ? (
        <span id={descId} className="sr-only">
          {text}
        </span>
      ) : null}
    </>
  );
}
