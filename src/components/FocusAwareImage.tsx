/**
 * `FocusAwareImage` — obraz okładki, którego animowany GIF odtwarza się
 * wyłącznie, gdy: okno launchera ma fokus ORAZ element jest w viewportcie
 * (z 64 px marginesem) ORAZ rodzic pozwala (`animate`, domyślnie `false` —
 * np. hover na kaflu/hero) ORAZ instancja jest właścicielem animacji URL-a.
 * W spoczynku (bez `animate`) fokus na FL nie dekoduje żadnych klatek GIF.
 *
 * Poza tymi warunkami `<img>` dostaje statyczną pierwszą klatkę wyciętą raz
 * przez canvas (`data:image/png`) i współdzieloną w cache LRU wg URL —
 * podmiana `src` usuwa animowany GIF z DOM, więc WebView przestaje dekodować
 * kolejne klatki.
 *
 * Dla jednego URL-a animuje się tylko jedna instancja (owner): najwyższy
 * `animatePriority` spośród instancji kwalifikujących się (`eligible =
 * focused && inViewport && animate`), a przy remisie najwcześniej
 * zarejestrowana. Instancja niekwalifikująca się nie blokuje URL-a (np. hero
 * poza viewportem → widoczny kafel może animować na hover). Zmiana
 * `focused`/`inViewport`/`animate`/`animatePriority` aktualizuje wpis
 * w rejestrze i powiadamia subskrybentów (`useSyncExternalStore`).
 *
 * Gdy instancja nie ma animować, a statyczna pierwsza klatka jeszcze się liczy
 * (pending), komponent pokazuje przezroczysty placeholder 1×1 (nigdy
 * oryginalnego animowanego GIF-a — bez podwójnej animacji). Gdy ekstrakcja
 * trwale się nie uda (`null`), dopiero wtedy jest fallback do oryginalnego
 * `<img src={src}>` — okładka nigdy nie znika (i nigdy nie ma pustki).
 *
 * Nie-GIF (PNG/JPG/WebP/SVG, data URL-e) renderuje się bez zmian (bez
 * rejestru i bez IntersectionObservera).
 */
import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  useSyncExternalStore,
  type ImgHTMLAttributes,
} from "react";

/* --- Fokus okna: wspólny store, jeden zestaw listenerów dla wszystkich kafli --- */

function readFocus(): boolean {
  return typeof document !== "undefined" && document.hasFocus() && !document.hidden;
}

let windowFocused = readFocus();
const focusListeners = new Set<() => void>();

function setWindowFocused(next: boolean): void {
  if (next === windowFocused) return;
  windowFocused = next;
  focusListeners.forEach((listener) => listener());
}

function onWindowFocus(): void {
  if (!document.hidden) setWindowFocused(true);
}

function onWindowBlur(): void {
  setWindowFocused(false);
}

function onVisibilityChange(): void {
  setWindowFocused(document.hidden ? false : document.hasFocus());
}

function subscribeFocus(listener: () => void): () => void {
  focusListeners.add(listener);
  if (focusListeners.size === 1) {
    window.addEventListener("focus", onWindowFocus);
    window.addEventListener("blur", onWindowBlur);
    document.addEventListener("visibilitychange", onVisibilityChange);
    // Stan mógł się zmienić, zanim pojawił się pierwszy subskrybent.
    windowFocused = readFocus();
  }
  return () => {
    focusListeners.delete(listener);
    if (focusListeners.size === 0) {
      window.removeEventListener("focus", onWindowFocus);
      window.removeEventListener("blur", onWindowBlur);
      document.removeEventListener("visibilitychange", onVisibilityChange);
    }
  };
}

function getWindowFocus(): boolean {
  return windowFocused;
}

/** `true` gdy okno ma fokus i nie jest ukryte (visibilitychange/focus/blur). */
export function useWindowFocus(): boolean {
  return useSyncExternalStore(subscribeFocus, getWindowFocus, getWindowFocus);
}

/* --- Rejestr animacji GIF: jedna animowana instancja na URL --- */

/**
 * Owner = kwalifikująca się (`eligible`) instancja o najwyższym `priority`,
 * a przy remisie najwcześniej zarejestrowana (`order` rośnie monotonicznie
 * przy pierwszej rejestracji i nie zmienia się przy aktualizacjach wpisu).
 */
type AnimationInstance = {
  id: string;
  priority: number;
  eligible: boolean;
  order: number;
};

const instancesBySrc = new Map<string, Map<string, AnimationInstance>>();
const ownerListeners = new Map<string, Set<() => void>>();
let nextRegistrationOrder = 0;

function findOwner(src: string): string | null {
  const instances = instancesBySrc.get(src);
  if (!instances || instances.size === 0) return null;
  let best: AnimationInstance | null = null;
  for (const instance of instances.values()) {
    if (!instance.eligible) continue;
    if (
      !best ||
      instance.priority > best.priority ||
      (instance.priority === best.priority && instance.order < best.order)
    ) {
      best = instance;
    }
  }
  return best ? best.id : null;
}

function notifyOwner(src: string): void {
  const listeners = ownerListeners.get(src);
  if (!listeners) return;
  listeners.forEach((listener) => listener());
}

/** Rejestruje instancję i zwraca funkcję wyrejestrowania (idempotentną). */
function registerAnimationInstance(
  src: string,
  id: string,
  priority: number,
  eligible: boolean,
): () => void {
  const ownerBefore = findOwner(src);
  let instances = instancesBySrc.get(src);
  if (!instances) {
    instances = new Map();
    instancesBySrc.set(src, instances);
  }
  const existing = instances.get(id);
  instances.set(id, {
    id,
    priority,
    eligible,
    order: existing ? existing.order : ++nextRegistrationOrder,
  });
  if (findOwner(src) !== ownerBefore) notifyOwner(src);

  let disposed = false;
  return () => {
    if (disposed) return;
    disposed = true;
    const current = instancesBySrc.get(src);
    const before = findOwner(src);
    current?.delete(id);
    if (current && current.size === 0) instancesBySrc.delete(src);
    if (findOwner(src) !== before) notifyOwner(src);
  };
}

/** Aktualizuje priorytet/kwalifikację istniejącego wpisu (z zachowaniem `order`). */
function updateAnimationInstance(
  src: string,
  id: string,
  priority: number,
  eligible: boolean,
): void {
  const instances = instancesBySrc.get(src);
  const existing = instances?.get(id);
  if (!instances || !existing) return;
  if (existing.priority === priority && existing.eligible === eligible) return;
  const ownerBefore = findOwner(src);
  existing.priority = priority;
  existing.eligible = eligible;
  if (findOwner(src) !== ownerBefore) notifyOwner(src);
}

function subscribeOwner(src: string, listener: () => void): () => void {
  let listeners = ownerListeners.get(src);
  if (!listeners) {
    listeners = new Set();
    ownerListeners.set(src, listeners);
  }
  listeners.add(listener);
  return () => {
    const current = ownerListeners.get(src);
    if (!current) return;
    current.delete(listener);
    if (current.size === 0) ownerListeners.delete(src);
  };
}

function getOwner(src: string): string | null {
  return findOwner(src);
}

/* --- Statyczna pierwsza klatka GIF-a (cache LRU współdzielony wg URL) --- */

/** Wpis `null` = ekstrakcja dla tego URL-a nieudana (render zostaje oryginalny GIF). */
type FrameEntry = string | null;

const MAX_STATIC_FRAMES = 32;
const staticFrames = new Map<string, FrameEntry>();
const pendingFrames = new Map<string, Promise<string | null>>();

/** Odczyt z odświeżeniem kolejności LRU; `undefined` = brak wpisu. */
function getCachedFrame(url: string): FrameEntry | undefined {
  if (!staticFrames.has(url)) return undefined;
  const value = staticFrames.get(url) as FrameEntry;
  staticFrames.delete(url);
  staticFrames.set(url, value);
  return value;
}

/** Zapis z twardym limitem wpisów — najstarsze (najmniej ostatnio użyte) wypadają. */
function setCachedFrame(url: string, value: FrameEntry): void {
  staticFrames.delete(url);
  staticFrames.set(url, value);
  while (staticFrames.size > MAX_STATIC_FRAMES) {
    const oldest = staticFrames.keys().next().value;
    if (oldest === undefined) break;
    staticFrames.delete(oldest);
  }
}

/** Tylko `.gif` (rozszerzenie ścieżki URL, z pominięciem `?query`/`#hash`). */
export function isGifSource(src: string): boolean {
  return src.split(/[?#]/, 1)[0].toLowerCase().endsWith(".gif");
}

/** Wyciąga pierwszą klatkę GIF-a do `data:image/png`; wynik (także porażka) w cache LRU. */
function extractFirstFrame(url: string): Promise<string | null> {
  const cached = getCachedFrame(url);
  if (cached !== undefined) return Promise.resolve(cached);
  const inFlight = pendingFrames.get(url);
  if (inFlight) return inFlight;

  const promise = new Promise<string | null>((resolve) => {
    const finish = (value: string | null) => {
      pendingFrames.delete(url);
      setCachedFrame(url, value);
      resolve(value);
    };
    const img = new Image();
    // Asset protocol Tauri odsyła `Access-Control-Allow-Origin` = origin okna,
    // więc canvas zostaje czysty i `toDataURL` nie rzuci SecurityError.
    img.crossOrigin = "anonymous";
    img.decoding = "async";
    img.onload = () => {
      try {
        const width = img.naturalWidth;
        const height = img.naturalHeight;
        if (!width || !height) {
          finish(null);
          return;
        }
        const canvas = document.createElement("canvas");
        canvas.width = width;
        canvas.height = height;
        const ctx = canvas.getContext("2d");
        if (!ctx) {
          finish(null);
          return;
        }
        ctx.drawImage(img, 0, 0, width, height);
        const dataUrl = canvas.toDataURL("image/png");
        finish(dataUrl);
      } catch (err) {
        console.warn("[FocusAwareImage] nie udało się wyciąć pierwszej klatki GIF-a:", err);
        finish(null);
      }
    };
    img.onerror = () => finish(null);
    img.src = url;
  });
  pendingFrames.set(url, promise);
  return promise;
}

/** Przezroczysty piksel 1×1 — placeholder, gdy statyczna klatka jeszcze się liczy. */
const TRANSPARENT_PIXEL =
  "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

type FocusAwareImageProps = Omit<ImgHTMLAttributes<HTMLImageElement>, "src"> & {
  src: string;
  /** Wyższy = ważniejszy dla animacji tego URL-a (remis → wcześniej zarejestrowana). */
  animatePriority?: number;
  /** Pozwolenie rodzica na animację (np. hover na kaflu/hero); domyślnie `false`. */
  animate?: boolean;
};

export default function FocusAwareImage({
  src,
  animatePriority = 0,
  animate = false,
  ...rest
}: FocusAwareImageProps) {
  const focused = useWindowFocus();
  const gif = isGifSource(src);
  const instanceId = useId();
  const imgRef = useRef<HTMLImageElement>(null);

  // Widoczność w viewportcie (z 64 px marginesem) — animacja tylko dla GIF-a.
  // Start `false`, reset przy zmianie `src`; brak IntersectionObservera →
  // przyjmujemy widoczny, żeby nie zepsuć animacji na hover.
  const [viewportState, setViewportState] = useState<{ src: string; visible: boolean }>({
    src,
    visible: false,
  });
  useEffect(() => {
    if (!gif) return;
    const el = imgRef.current;
    if (!el || typeof IntersectionObserver === "undefined") {
      setViewportState({ src, visible: true });
      return;
    }
    const observer = new IntersectionObserver(
      (entries) => {
        const entry = entries[entries.length - 1];
        if (entry) setViewportState({ src, visible: entry.isIntersecting });
      },
      { root: null, rootMargin: "64px" },
    );
    observer.observe(el);
    return () => observer.disconnect();
  }, [gif, src]);
  const inViewport = gif && viewportState.src === src && viewportState.visible;

  const eligible = gif && focused && inViewport && animate;

  const subscribe = useCallback(
    (listener: () => void) => (gif ? subscribeOwner(src, listener) : () => {}),
    [gif, src],
  );
  const getSnapshot = useCallback(
    () => (gif ? getOwner(src) : null),
    [gif, src],
  );
  const ownerId = useSyncExternalStore(subscribe, getSnapshot, getSnapshot);
  const isOwner = gif && ownerId === instanceId;

  // Rejestracja po montażu: przez pierwszą klatkę (brak ownera) obraz jest
  // statyczny, a owner przełącza się na animację po zapisaniu w rejestrze.
  useEffect(() => {
    if (!gif) return;
    return registerAnimationInstance(src, instanceId, animatePriority, eligible);
    // eslint-disable-next-line react-hooks/exhaustive-deps -- aktualizacje niżej
  }, [gif, src, instanceId]);

  // Zmiana fokusu/widoczności/`animate`/priorytetu aktualizuje wpis w rejestrze.
  useEffect(() => {
    if (!gif) return;
    updateAnimationInstance(src, instanceId, animatePriority, eligible);
  }, [gif, src, instanceId, animatePriority, eligible]);

  const [frameState, setFrameState] = useState<{ url: string; frame: FrameEntry } | null>(() => {
    if (!gif) return null;
    const cached = staticFrames.get(src);
    return cached !== undefined ? { url: src, frame: cached } : null;
  });

  useEffect(() => {
    if (!gif) return;
    const cached = getCachedFrame(src);
    if (cached !== undefined) {
      setFrameState({ url: src, frame: cached });
      return;
    }
    let alive = true;
    // Prefetch także przy fokusie — statyk jest gotowy, zanim ktoś najedzie.
    void extractFirstFrame(src).then((frame) => {
      if (alive) setFrameState({ url: src, frame });
    });
    return () => {
      alive = false;
    };
  }, [gif, src]);

  // Żywy `<img src={src}>` tylko dla ownera spełniającego wszystkie warunki.
  const animated = gif && isOwner && eligible;

  const frameEntry: FrameEntry | undefined =
    frameState?.url === src ? frameState.frame : staticFrames.get(src);

  let resolvedSrc: string;
  if (!gif || animated) {
    resolvedSrc = src;
  } else if (typeof frameEntry === "string") {
    resolvedSrc = frameEntry;
  } else if (frameEntry === null) {
    // Trwała porażka ekstrakcji: oryginał (okładka nigdy nie znika).
    resolvedSrc = src;
  } else {
    // Pending: przezroczysty placeholder zamiast oryginalnego animowanego GIF-a.
    resolvedSrc = TRANSPARENT_PIXEL;
  }

  return <img ref={imgRef} src={resolvedSrc} {...rest} />;
}
