/** Współdzielone flagi UI przekazywane między oknami przez `localStorage`. */

/** Każe oknu głównemu otworzyć ustawienia po powrocie fokusu. Od etapu UI 13
 *  zębatka docka otwiera ustawienia w popupie docka (`DOCK_POPUP_MODE_FLAG`),
 *  więc flaga nie ma już producenta — mechanizm zostaje dla ścieżek „wróć do main". */
export const OPEN_SETTINGS_FLAG = "fl_open_settings";

/** Stan popupu `dock-search` (`"1"` = otwarty). Dock trzyma go w `localStorage`,
 *  bo `open_dock_search` nie emituje eventu, a popup zamyka się sam (Esc, wybór gry)
 *  z drugiego webview — lupa musi wiedzieć, czy następny klik otwiera, czy zamyka. */
export const DOCK_SEARCH_OPEN_FLAG = "fl_dock_search_open";

/** Treść okna-popupu docka (`#/dock-search`): wyszukiwanie (lupa) albo ustawienia
 *  docka (zębatka). Jedno okno = jedna pozycja Rust (`place_search_popup`), więc
 *  obie treści dzielą geometrię; tryb wybiera ten, kto popup otwiera. */
export type DockPopupMode = "search" | "settings";

/** Klucz trybu popupu — czytany przez webview popupu (event `storage`). */
export const DOCK_POPUP_MODE_FLAG = "fl_dock_popup_mode";

/** Event Tauri z popupu `dock-search` do okna `dock`: fraza wyszukiwania się
 *  zmieniła. Dock zeruje wtedy karuzelę taśmy (legacy: `_on_search_text`
 *  ustawiało `scroll_index = 0`). Popup nie zna stanu taśmy, więc tylko sygnalizuje. */
export const DOCK_SEARCH_QUERY_EVENT = "fl:dock-search-query";

/** Ustawia treść popupu docka. Domyślnie wyszukiwanie (brak klucza = `"search"`). */
export function setDockPopupMode(mode: DockPopupMode): void {
  try {
    localStorage.setItem(DOCK_POPUP_MODE_FLAG, mode);
  } catch (err) {
    console.warn("[uiFlags] nie udało się zapisać trybu popupu docka:", err);
  }
}

/** Odczyt trybu popupu docka — `"search"`, gdy flaga jest nieosiągalna. */
export function getDockPopupMode(): DockPopupMode {
  try {
    return localStorage.getItem(DOCK_POPUP_MODE_FLAG) === "settings" ? "settings" : "search";
  } catch {
    return "search";
  }
}

/** Zapisuje stan popupu szukania; brak `localStorage` (tryb prywatny) nie wywraca UI. */
export function setDockSearchOpen(open: boolean): void {
  try {
    localStorage.setItem(DOCK_SEARCH_OPEN_FLAG, open ? "1" : "0");
  } catch (err) {
    console.warn("[uiFlags] nie udało się zapisać stanu szukania:", err);
  }
}

/** Odczyt stanu popupu szukania — `false`, gdy flaga jest nieosiągalna. */
export function isDockSearchOpen(): boolean {
  try {
    return localStorage.getItem(DOCK_SEARCH_OPEN_FLAG) === "1";
  } catch {
    return false;
  }
}
