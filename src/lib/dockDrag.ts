/**
 * Własne przeciąganie okna docka sterowane z frontendu.
 *
 * Natywne `data-tauri-drag-region` przegrywało z programową zmianą rozmiaru przy
 * obrocie pion↔poziom (dock skakał i ucinał treść), więc przeciąganie idzie przez
 * komendy `dock_drag_delta` / `dock_drag_end` (`src-tauri/src/dock.rs`). Ten moduł
 * zbiera delty kursorowe i wysyła je najwyżej raz na ramkę, żeby nie zalewać
 * `invoke` na każdy `pointermove`.
 */
import { invoke } from "@tauri-apps/api/core";
import type { DockEdge } from "./settings";
import { hasTauri } from "./tauri";

export type DockOrientation = "horizontal" | "vertical";

/** Zwrotka `dock_drag_delta` (`DockDragState` w Rust). `x`/`y`/`width`/`height`
 *  są w pikselach **fizycznych** — layout docka liczymy wyłącznie z
 *  `edge`/`orientation`. */
export interface DockDragState {
  edge: DockEdge;
  orientation: DockOrientation;
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface DockDragController {
  /** Dokłada deltę **logiczną** (px CSS, delta kursora od poprzedniego wywołania). */
  move(dx: number, dy: number): void;
  /** Wysyła zaległą deltę i kończy sesję w backendzie (`dock_drag_end`).
   *  `onDone` wołane po odpowiedzi backendu (geometria okna jest już domknięta). */
  end(onDone?: () => void): void;
}

/** Delta zerowa nic nie przesuwa — pomijamy ją, żeby nie wołać `invoke` bez ruchu. */
function hasDelta(dx: number, dy: number): boolean {
  return dx !== 0 || dy !== 0;
}

/**
 * Startuje sesję przeciągania. `onState` jest wołane po każdej zwrotce (także tej
 * doczepionej w `end`), więc Dock może ustawić rozmiar bryły w tym samym ticku co
 * odpowiedź `invoke`, bez czekania na kolejny render.
 *
 * Poza Tauri (dev w przeglądarce) zwraca kontroler-no-op.
 */
export function startDockDrag(
  onState: (state: DockDragState) => void,
): DockDragController {
  if (!hasTauri()) {
    return { move: () => undefined, end: (onDone) => onDone?.() };
  }

  let pendingX = 0;
  let pendingY = 0;
  let frame = 0;
  let inFlight: Promise<void> | null = null;
  let ended = false;

  /** Jedna delta do backendu. Wywołania są szeregowane `inFlight`, więc kolejność
   *  delt (i `dock_drag_end` na końcu) jest zachowana. */
  function send(dx: number, dy: number): Promise<void> {
    const work = invoke<DockDragState>("dock_drag_delta", { dx, dy })
      .then((state) => {
        onState(state);
      })
      .catch((err) => {
        console.warn("[dock] dock_drag_delta nie powiódł się:", err);
      });
    inFlight = work;
    void work.then(() => {
      if (inFlight === work) inFlight = null;
    });
    return work;
  }

  function schedule(): void {
    if (frame !== 0 || ended) return;
    frame = requestAnimationFrame(pump);
  }

  /** Najwyżej jedna delta na ramkę i jedna w locie — reszta czeka w `pending`. */
  function pump(): void {
    frame = 0;
    if (ended || inFlight) return;
    const dx = pendingX;
    const dy = pendingY;
    pendingX = 0;
    pendingY = 0;
    if (!hasDelta(dx, dy)) return;
    void send(dx, dy).then(() => {
      if (!ended && hasDelta(pendingX, pendingY)) schedule();
    });
  }

  return {
    move(dx: number, dy: number): void {
      if (ended) return;
      pendingX += dx;
      pendingY += dy;
      schedule();
    },
    end(onDone?: () => void): void {
      if (ended) {
        onDone?.();
        return;
      }
      ended = true;
      if (frame !== 0) {
        cancelAnimationFrame(frame);
        frame = 0;
      }
      const dx = pendingX;
      const dy = pendingY;
      pendingX = 0;
      pendingY = 0;
      const finish = inFlight ?? Promise.resolve();
      void finish
        .then(() => (hasDelta(dx, dy) ? send(dx, dy) : undefined))
        .then(() => invoke<null>("dock_drag_end", {}))
        .then(() => onDone?.())
        .catch((err) => {
          console.warn("[dock] dock_drag_end nie powiódł się:", err);
          onDone?.();
        });
    },
  };
}
