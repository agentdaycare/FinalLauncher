/**
 * Postęp automatycznego pobierania grafik (SteamGridDB) — nasłuch eventu
 * `fl:autofetch-progress` z backendu (`src-tauri/src/remote_art.rs`).
 * Payload: `{done, total, found, skipped, failed}` (liczby gier).
 * Backend emituje event po każdej grze; `done >= total` oznacza koniec przebiegu.
 * Hook trzyma wynik ~6 s, potem wraca do `idle` (linia w UI zostaje pusta).
 */
import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { hasTauri } from "./tauri";

/** Payload eventu `fl:autofetch-progress`. */
export interface AutofetchProgress {
  done: number;
  total: number;
  found: number;
  skipped: number;
  failed: number;
}

export interface AutofetchStatus {
  phase: "idle" | "running" | "done";
  progress: AutofetchProgress | null;
}

const EVENT = "fl:autofetch-progress";
/** Jak długo widać podsumowanie po zakończeniu przebiegu. */
const DONE_TTL_MS = 6000;

const IDLE: AutofetchStatus = { phase: "idle", progress: null };

/**
 * Nasłuchuje postępu auto-pobierania grafik, gdy `enabled` (check-box w
 * Ustawieniach). Poza Tauri i przy wyłączonym check-boxie nic nie robi.
 */
export function useAutofetchProgress(enabled: boolean): AutofetchStatus {
  const [status, setStatus] = useState<AutofetchStatus>(IDLE);

  useEffect(() => {
    if (!enabled || !hasTauri()) {
      setStatus(IDLE);
      return;
    }

    let disposed = false;
    let unlisten: (() => void) | null = null;
    let hideTimer: ReturnType<typeof setTimeout> | null = null;

    const clearHide = () => {
      if (hideTimer !== null) {
        clearTimeout(hideTimer);
        hideTimer = null;
      }
    };

    void listen<AutofetchProgress>(EVENT, ({ payload }) => {
      if (disposed || !payload) return;
      const { done, total } = payload;
      if (!(total > 0)) return; // brak gier → nic nie pokazujemy
      clearHide();
      if (done >= total) {
        setStatus({ phase: "done", progress: payload });
        hideTimer = setTimeout(() => {
          hideTimer = null;
          if (!disposed) setStatus(IDLE);
        }, DONE_TTL_MS);
      } else {
        setStatus({ phase: "running", progress: payload });
      }
    })
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch((err) => {
        console.warn("[useAutofetchProgress] nasłuch postępu nie powiódł się:", err);
      });

    return () => {
      disposed = true;
      clearHide();
      unlisten?.();
    };
  }, [enabled]);

  return status;
}
