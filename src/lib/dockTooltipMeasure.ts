/**
 * Pomiar szerokości pigułki tooltipa docka (T1, 2026-12-11).
 *
 * Okno `dock-tooltip` ma rozmiar ustawiany przez backend, więc dock musi podać
 * szerokość **przed** `show_dock_tooltip` — inaczej pigułka stoi wyśrodkowana
 * w stałym 280 px i odjeżdża od docka.
 *
 * Klasy muszą być 1:1 z pigułką w `DockTooltip.tsx` (`text-xs`, `px-3`, `py-1.5`,
 * `border`, `rounded-full`, `whitespace-nowrap`) — inaczej pomiar kłamie. Mierzymy
 * w dokumencie okna docka, więc dziedziczona jest ta sama rodzina fontu co
 * w oknie tooltipa (oba webview ładują ten sam `index.css`).
 */

/** Zgodne z clampem w Rust (`TOOLTIP_MIN_W` / `TOOLTIP_MAX_W`, dock.rs). */
export const TOOLTIP_MIN_W = 56;
export const TOOLTIP_MAX_W = 260;

/**
 * Klasy pigułki — **jedno źródło** dla pomiaru i `DockTooltip.tsx` (tam dochodzi
 * `w-full max-w-full truncate text-ink`).
 */
export function tooltipPillClasses(): string {
  return "rounded-full border border-line-edge bg-control text-ink px-3 py-1.5 text-xs whitespace-nowrap";
}

/**
 * Wspólna powierzchnia dymka — tło, obwódka i kolor tekstu
 * (Etap 1 tooltipów, `docs/plan/2026-12-13_dymki-hover.md` §5). Nie dokłada
 * metryk, więc `tooltipPillClasses` zostaje 1:1 dla `measureTooltipWidth()`.
 */
export function tooltipSurfaceClasses(): string {
  return "border border-line-edge bg-control text-ink";
}

/**
 * Dymek wielolinijkowy: zawija do 360 px, ten sam cień co pigułka w
 * `Tooltip.tsx` (odcina dymek od kart okna głównego). Promień: `v2-sq-sm` (10 px).
 */
export function tooltipMultilineClasses(): string {
  return (
    tooltipSurfaceClasses() +
    " px-3 py-2 text-xs leading-[1.4] whitespace-normal break-words text-left max-w-[360px] shadow-[0_6px_14px_rgb(0_0_0/0.55)] v2-sq-sm"
  );
}

/** Sonda pomiarowa — klasa ustawiana raz, nie przy każdym pomiarze. */
let probe: HTMLSpanElement | null = null;

function getProbe(): HTMLSpanElement {
  if (!probe) {
    probe = document.createElement("span");
    probe.className = tooltipPillClasses();
    probe.setAttribute("aria-hidden", "true");
    probe.style.cssText =
      "position:absolute;left:-9999px;top:0;visibility:hidden;pointer-events:none;";
  }
  if (probe.parentNode === null) document.body.appendChild(probe);
  return probe;
}

/** Szerokość pigułki dla `text` w logicznych px, zaokrąglona w górę i przycięta. */
export function measureTooltipWidth(text: string): number {
  if (!text) return TOOLTIP_MIN_W;
  const el = getProbe();
  el.textContent = text;
  const width = el.getBoundingClientRect().width;
  return Math.min(TOOLTIP_MAX_W, Math.max(TOOLTIP_MIN_W, Math.ceil(width)));
}
