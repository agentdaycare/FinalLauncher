/**
 * Jeden wspólny sygnał nieudanego startu gry dla okien docka (`dock`,
 * `dock-search`, `dock-menu`). Dock jest mały i przezroczysty, więc komunikat
 * nie może być nowym oknem ani zmieniać rozmiaru/pozycji istniejących okien:
 * `useStartError` trzyma **id gry**, a `StartErrorNotice` rysuje czerwony napis
 * wewnątrz istniejącego kontenera kafla/wiersza i gaśnie po ~4 s.
 *
 * `reportStartError` dodatkowo rozsyła event — menu kontekstowe (`dock-menu`)
 * startuje grę i zamyka się od razu, więc błąd ląduje na kaflu w oknie docka.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { emit, listen } from "@tauri-apps/api/event";
import { hasTauri } from "./tauri";

/** Kanał `dock-menu` → `dock`: start gry nie powiódł się (`{ gameId }`). */
export const START_ERROR_EVENT = "fl:start-error";

/** Czas życia komunikatu (ms) — krótko, bo dock jest zawsze na wierzchu. */
export const START_ERROR_TTL_MS = 4000;

export interface StartErrorPayload {
  gameId: string;
}

/** Minimum, jakiego potrzebuje log i sygnał: id kafla + nazwa gry w treści błędu. */
export interface StartErrorGame {
  id: string;
  title: string;
}

/** `console.error` z kontekstem: nazwa gry + surowy błąd backendu. */
export function logStartError(game: StartErrorGame, error: unknown, source: string): void {
  console.error(`[${source}] Nie udało się uruchomić gry „${game.title}”:`, error);
}

/** Log + event do okna docka (dla akcji w osobnym webview, które zaraz się zamyka). */
export function reportStartError(game: StartErrorGame, error: unknown, source: string): void {
  logStartError(game, error, source);
  if (!hasTauri()) return;
  void emit(START_ERROR_EVENT, { gameId: game.id } satisfies StartErrorPayload).catch((err) => {
    console.warn(`[${source}] emisja ${START_ERROR_EVENT} nie powiodła się:`, err);
  });
}

/**
 * Stan komunikatu błędu startu + samoczynne gaszenie po `START_ERROR_TTL_MS`.
 * `remote: true` (okno docka) nasłuchuje też eventu z `dock-menu`.
 */
export function useStartError(options: { remote?: boolean } = {}) {
  const { remote = false } = options;
  const [failedId, setFailedId] = useState<string | null>(null);
  const timer = useRef<number | null>(null);

  const show = useCallback((gameId: string) => {
    if (timer.current !== null) window.clearTimeout(timer.current);
    setFailedId(gameId);
    timer.current = window.setTimeout(() => {
      timer.current = null;
      setFailedId(null);
    }, START_ERROR_TTL_MS);
  }, []);

  /** Kasuje sygnał natychmiast (udany start, zmiana widoku) — bez czekania na TTL. */
  const clear = useCallback(() => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current);
      timer.current = null;
    }
    setFailedId(null);
  }, []);

  /** Nieudany start w tym oknie: log z kontekstem + czerwony sygnał na kaflu/wierszu. */
  const fail = useCallback(
    (game: StartErrorGame, error: unknown, source: string) => {
      logStartError(game, error, source);
      show(game.id);
    },
    [show],
  );

  useEffect(
    () => () => {
      if (timer.current !== null) window.clearTimeout(timer.current);
    },
    [],
  );

  useEffect(() => {
    if (!remote || !hasTauri()) return;
    let off: (() => void) | null = null;
    let disposed = false;
    void listen<StartErrorPayload>(START_ERROR_EVENT, ({ payload }) => {
      if (!disposed && payload?.gameId) show(payload.gameId);
    })
      .then((un) => {
        if (disposed) un();
        else off = un;
      })
      .catch((err) => {
        console.warn(`[dock] nasłuch ${START_ERROR_EVENT} nie powiódł się:`, err);
      });
    return () => {
      disposed = true;
      off?.();
    };
  }, [remote, show]);

  return { failedId, fail, clear };
}
