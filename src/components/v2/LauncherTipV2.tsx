/**
 * Ciemny tooltip kafli launcherów v2 (2026-12-12) — zastępuje natywny `title`,
 * który w Windows rysuje biały systemowy dymek. Wizualnie pigułka v2:
 * `bg-panel-deep/95`, `border-white/12`, `v2-sq-xs`, `text-xs`, cień.
 *
 * Zachowanie: pokazuje się po 250 ms nad kotwicą (hover/focus kafla), a gdy nad
 * nią brak miejsca — pod nią. Render przez `createPortal` do `document.body`,
 * bo karta ma `overflow-hidden`; pozycja `fixed`, poziomo wyśrodkowana
 * i przycinana do okna (`max-w-[240px]`, margines 8 px). `pointer-events-none`,
 * `role="tooltip"`; chowa się natychmiast po `mouseleave`/`blur`/unmount
 * (rodzic zeruje `anchor`).
 */
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

export interface LauncherTipV2Props {
  /** Treść dymka; `null`/pusty = nie renderuje nic. */
  text: string | null;
  /** Element-kołek (wiersz `li`/kafel), do którego dymek się dokuje. */
  anchor: HTMLElement | null;
}

interface TipPosition {
  left: number;
  top: number;
  /** `top` = nad kotwicą (`translateY(-100%)`), `bottom` = pod nią. */
  placement: "top" | "bottom";
}

const SHOW_DELAY_MS = 250;
const GAP_PX = 6;
const EDGE_PX = 8;

export default function LauncherTipV2({ text, anchor }: LauncherTipV2Props) {
  const [visible, setVisible] = useState(false);
  const [pos, setPos] = useState<TipPosition | null>(null);
  const tipRef = useRef<HTMLDivElement>(null);

  // Nowa kotwica/tekst = chowamy stary dymek i odliczamy 250 ms od nowa.
  useEffect(() => {
    setVisible(false);
    if (!text || !anchor) return;
    const timer = window.setTimeout(() => setVisible(true), SHOW_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [text, anchor]);

  // Pozycja liczona po pierwszym renderze dymka (znamy jego szerokość/wysokość).
  useLayoutEffect(() => {
    if (!visible || !anchor) return;
    const update = () => {
      const el = tipRef.current;
      const rect = anchor.getBoundingClientRect();
      const width = el?.offsetWidth ?? 0;
      const height = el?.offsetHeight ?? 0;
      const half = width / 2;
      // Poziomo: środek kotwicy, ale cała pigułka zostaje w oknie (8 px marginesu).
      const left = Math.min(
        Math.max(rect.left + rect.width / 2, half + EDGE_PX),
        window.innerWidth - half - EDGE_PX,
      );
      const placement: TipPosition["placement"] =
        rect.top - GAP_PX - height >= EDGE_PX ? "top" : "bottom";
      const top = placement === "top" ? rect.top - GAP_PX : rect.bottom + GAP_PX;
      setPos({ left, top, placement });
    };
    update();
    window.addEventListener("resize", update);
    window.addEventListener("scroll", update, true);
    return () => {
      window.removeEventListener("resize", update);
      window.removeEventListener("scroll", update, true);
    };
  }, [visible, anchor, text]);

  if (!visible || !text || !anchor || !pos) return null;

  return createPortal(
    <div
      ref={tipRef}
      role="tooltip"
      className="pointer-events-none fixed z-40 w-max max-w-[240px] v2-sq-xs border border-white/12 bg-panel-deep/95 px-2 py-1 text-center text-xs leading-[1.35] text-ink shadow-[0_6px_14px_rgb(0_0_0/0.55)]"
      style={{
        left: pos.left,
        top: pos.top,
        transform:
          pos.placement === "top" ? "translate(-50%, -100%)" : "translate(-50%, 0)",
      }}
    >
      {text}
    </div>,
    document.body,
  );
}
