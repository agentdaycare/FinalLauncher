/**
 * Kanał okna `dock` → `dock-menu`: PPM na kaflu wysyła grę w `payload`
 * komendy `show_dock_menu`, a Rust emituje `fl:dock-menu` do okna menu po
 * zgłoszeniu gotowości (`dock_popup_ready`). Osobne okno renderuje to samo
 * `GameContextMenu` (wariant `compact`). Payload niesie pełny snapshot gry
 * (menu rysuje się z niego po odczycie biblioteki w nowym webview) oraz
 * `gameId` — zapasowa ścieżka, gdy snapshotu zabraknie.
 */
import type { Game } from "../data/mock";

export const DOCK_MENU_EVENT = "fl:dock-menu";

/** Startowy rozmiar treści menu (px logiczne); realny rozmiar zgłasza `resize_dock_menu`. */
export const DOCK_MENU_INITIAL_SIZE = { width: 200, height: 240 };

export interface DockMenuPayload {
  gameId: string;
  /** Snapshot gry z okna docka; brak = okno menu dociągnie grę po `gameId`. */
  game?: Game;
}
