/**
 * Okno-popup docka (`#/dock-search`) — jedna powierzchnia, dwie treści:
 * wyszukiwanie (lupa) i **ustawienia docka** (zębatka, zakładka „Dock").
 *
 * Dlaczego wspólne okno: okno docka ma 66–132 px wysokości (zależy od
 * `dock_scale`), więc panel ustawień nie mieści się w nim bez ucięcia kontrolek.
 * Popup jest już przyklejany do docka przez Rust (`place_search_popup`) i ma
 * 520×470 (od 2026-12-11; wcześniej 340) — od tej wysokości kategoria „Dock"
 * mieści się bez scrolla, a kapsuła docka zostaje widoczna i nieruchoma.
 * Tryb wybiera ten, kto popup otwiera (`uiFlags.ts`).
 */
import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { closeDockSearch, dockPopupReady } from "../../lib/api";
import {
  DOCK_POPUP_MODE_FLAG,
  getDockPopupMode,
  type DockPopupMode,
} from "../../lib/uiFlags";
import SettingsDialog from "../SettingsDialog";
import DockSearch from "./DockSearch";

export default function DockPopup() {
  const [mode, setMode] = useState<DockPopupMode>(getDockPopupMode);
  // Okno po zamknięciu jest tylko ukrywane (`hide()`), ale webview żyje.
  // Gdy niewidoczne, odmontowujemy treść (listę wyników/ikony/ciężki panel),
  // zostawiając sam lekki shell — ponowne pokazanie montuje ją od nowa szybko.
  const [visible, setVisible] = useState(
    () => typeof document === "undefined" || document.visibilityState !== "hidden",
  );

  // Okno `dock-search` montuje się leniwie po stronie Rusta — zgłoś gotowość
  // zaraz po mount (popup nie nasłuchuje tu żadnego eventu).
  useEffect(() => {
    void dockPopupReady("dock-search");
  }, []);

  // Tryb zmienia dock w swoim webview → `storage` jest jedynym nośnikiem.
  // Widoczność: `hide()` chowa okno Tauri bez `visibilitychange`, więc stan
  // synchroniczny z faktycznym `isVisible()` (polling + po mount) jest źródłem
  // prawdy; `focus`/`visibilitychange` tylko przyspieszają reakcję.
  useEffect(() => {
    let disposed = false;
    let requestSeq = 0;
    let inFlight = false;

    const applyVisible = (next: boolean) => {
      if (!disposed) setVisible(next);
    };

    const queryVisible = () => {
      if (disposed || inFlight) return;
      inFlight = true;
      const seq = ++requestSeq;
      let win;
      try {
        win = getCurrentWindow();
      } catch {
        inFlight = false;
        return;
      }
      void win
        .isVisible()
        .then((shown) => {
          // Starszy wynik nie może nadpisać nowszego.
          if (disposed || seq !== requestSeq) return;
          applyVisible(shown);
        })
        .catch(() => {
          /* brak API Tauri w dev-przeglądarce / odrzucone uprawnienie — ignoruj */
        })
        .finally(() => {
          inFlight = false;
        });
    };

    const syncMode = () => setMode(getDockPopupMode());
    const syncVisible = () => {
      if (document.visibilityState === "hidden") {
        requestSeq += 1;
        applyVisible(false);
        return;
      }
      queryVisible();
    };
    const sync = () => {
      syncMode();
      syncVisible();
    };
    const onStorage = (e: StorageEvent) => {
      if (e.key === null || e.key === DOCK_POPUP_MODE_FLAG) syncMode();
    };

    syncVisible();
    const timer = window.setInterval(queryVisible, 250);
    window.addEventListener("storage", onStorage);
    window.addEventListener("focus", sync);
    document.addEventListener("visibilitychange", sync);
    return () => {
      disposed = true;
      requestSeq += 1;
      window.clearInterval(timer);
      window.removeEventListener("storage", onStorage);
      window.removeEventListener("focus", sync);
      document.removeEventListener("visibilitychange", sync);
    };
  }, []);

  if (!visible) return null;

  if (mode === "settings") {
    // `embedded`: panel bez backdropu, wypełnia okno, `p-2` marginesu jak w wyszukiwaniu.
    return (
      <div className="h-full w-full p-2">
        <SettingsDialog scope="dock" embedded onClose={() => void closeDockSearch()} />
      </div>
    );
  }

  return <DockSearch />;
}
