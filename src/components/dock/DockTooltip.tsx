import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { DOCK_TOOLTIP_HIDE_EVENT, dockPopupReady, hideDockTooltip } from "../../lib/api";
import { tooltipPillClasses } from "../../lib/dockTooltipMeasure";
import { hasTauri } from "../../lib/tauri";

/** Czas wejścia/wyjścia treści (ms) — okno przezroczyste, więc animujemy tylko
 *  opacity pigułki; rozmiar okna po stronie Rusta się nie zmienia. */
const FADE_IN_MS = 120;
const FADE_OUT_MS = 140;

/**
 * Zawartość okna `dock-tooltip` (wysokość 40 px; **szerokość przychodzi z frontu**:
 * dock mierzy pigułkę i podaje ją w `show_dock_tooltip`, Rust ustawia nią okno).
 * Backend stawia okno 10 px od docka i wysyła event `fl:dock-tooltip` z nazwą
 * gry/przycisku — tutaj tylko renderujemy pigułkę i animujemy jej pojawienie/zanik.
 *
 * Fade-out jest sterowany eventem `fl:dock-tooltip-hide` z okna docka: treść
 * gaśnie ~140 ms, dopiero potem okno jest naprawdę chowane (`hide_dock_tooltip`).
 * Nowy tooltip w trakcie zanikania anuluje opóźnienie i wraca do pełnej opacity.
 */
export default function DockTooltip() {
  const [title, setTitle] = useState("");
  const [shown, setShown] = useState(false);
  const hideTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const visibleRef = useRef(false);

  const cancelHide = () => {
    if (hideTimer.current !== null) {
      clearTimeout(hideTimer.current);
      hideTimer.current = null;
    }
  };

  useEffect(() => {
    if (!hasTauri()) return;
    let disposed = false;
    const offs: Array<() => void> = [];
    let cancelled = false;
    const track = (off: () => void) => {
      if (cancelled) off();
      else offs.push(off);
    };

    const listenTooltip = listen<{ title: string }>("fl:dock-tooltip", ({ payload }) => {
      if (disposed) return;
      const next = payload?.title ?? "";
      if (!next) return;
      cancelHide(); // nowy tooltip unieważnia trwający fade-out
      setTitle(next);
      if (visibleRef.current) {
        setShown(true);
        return;
      }
      // Pierwsze pojawienie: montujemy treść przy opacity 0 i dopiero w następnej
      // ramce przechodzimy do 1, żeby transition miał punkt startowy.
      setShown(false);
      requestAnimationFrame(() => {
        if (disposed) return;
        visibleRef.current = true;
        setShown(true);
      });
    })
      .then((off) => {
        track(off);
        return true;
      })
      .catch((err) => {
        console.warn("[dock-tooltip] nasłuch fl:dock-tooltip nie powiódł się:", err);
        return false;
      });

    const listenHide = listen(DOCK_TOOLTIP_HIDE_EVENT, () => {
      if (disposed) return;
      cancelHide();
      setShown(false);
      hideTimer.current = setTimeout(() => {
        hideTimer.current = null;
        if (disposed) return;
        visibleRef.current = false;
        setTitle("");
        void hideDockTooltip();
      }, FADE_OUT_MS);
    })
      .then((off) => {
        track(off);
        return true;
      })
      .catch((err) => {
        console.warn("[dock-tooltip] nasłuch fl:dock-tooltip-hide nie powiódł się:", err);
        return false;
      });

    // Gotowość okna zgłaszamy dopiero po rejestracji obu listenerów (leniwy popup).
    void Promise.all([listenTooltip, listenHide]).then(([a, b]) => {
      if (!disposed && a && b) void dockPopupReady("dock-tooltip");
    });

    return () => {
      cancelled = true;
      disposed = true;
      offs.forEach((off) => off());
      cancelHide();
    };
  }, []);

  // Okno schowane po stronie Rusta (np. przy starcie) — czyścimy nazwę, żeby przy
  // kolejnym pokazaniu nie mignęła poprzednia gra, zanim przyjdzie event.
  useEffect(() => {
    const onVisibility = () => {
      if (document.visibilityState !== "hidden") return;
      cancelHide();
      visibleRef.current = false;
      setShown(false);
      setTitle("");
    };
    document.addEventListener("visibilitychange", onVisibility);
    return () => document.removeEventListener("visibilitychange", onVisibility);
  }, []);

  if (!title) return null;

  return (
    <div className="pointer-events-none flex h-full w-full items-center p-0">
      <div
        style={{
          opacity: shown ? 1 : 0,
          transition: `opacity ${shown ? FADE_IN_MS : FADE_OUT_MS}ms ease-out`,
        }}
        className={
          "w-full max-w-full truncate text-ink " + tooltipPillClasses()
        }
      >
        {title}
      </div>
    </div>
  );
}
