/**
 * Okno `#/dock-menu` — menu kontekstowe kafla docka w osobnym webview
 * (start 200×240 px logicznych, tło przezroczyste, margines cienia 40 px
 * wokół panelu, rozmiar okna = rozmiar treści + 2×40 px doliczane w Rusta).
 *
 * Menu nie renderuje się już w oknie docka (kapsuła ma `transform`, a okno
 * 132 px ucinało `ArtworkDialog` i podmenu kont). Dock przekazuje grę w
 * `show_dock_menu`, Rust emituje `fl:dock-menu` po gotowości okna
 * (`dock_popup_ready`); to okno rysuje `GameContextMenu` w wariancie docka
 * (`compact`, bez „Zmień grafikę…”) i zgłasza backendowi realny rozmiar treści
 * (bez marginesu cienia).
 * Zamknięcie: `Esc` (dodatkowo), klik poza menu, blur okna (backend, 140 ms)
 * oraz każda akcja pozycji → `hide_dock_menu`.
 */
import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import type { Game } from "../../data/mock";
import { dockPopupReady, hideDockMenu, launchGameSafe, resizeDockMenu } from "../../lib/api";
import { DOCK_MENU_EVENT, type DockMenuPayload } from "../../lib/dockMenu";
import { useLang } from "../../lib/i18n";
import { getAllGames, refreshLibrary } from "../../lib/library";
import { reportStartError } from "../../lib/startError";
import { hasTauri } from "../../lib/tauri";
import GameContextMenu from "../GameContextMenu";

/** Margines wokół panelu menu w oknie (cień `GameContextMenu`);
 *  lustro `MENU_SHADOW_PAD` w `src-tauri/src/dock.rs`. */
const MENU_MARGIN = 40;

export default function DockMenuWindow() {
  useLang();
  const [game, setGame] = useState<Game | null>(null);
  /** Licznik otwarcia — unieważnia spóźnione odczyty biblioteki po zamknięciu. */
  const openSeq = useRef(0);

  /** Ukrywa okno i czyści grę — kolejne otwarcie zawsze dostaje świeży event. */
  const close = useCallback(() => {
    openSeq.current += 1;
    setGame(null);
    void hideDockMenu();
  }, []);

  useEffect(() => {
    if (!hasTauri()) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void listen<DockMenuPayload>(DOCK_MENU_EVENT, ({ payload }) => {
      if (disposed || !payload) return;
      const seq = ++openSeq.current;
      const snapshot = payload.game;
      const gameId = payload.gameId;
      // Odczyt biblioteki przy każdym otwarciu: ten webview nie ładuje jej
      // startowo, a menu musi widzieć świeży stan `pinned`/`hidden`/`favorites`
      // — ten sam co dock i okno główne, także po restarcie. Błąd odczytu
      // nie blokuje menu (mutacje są wtedy wstrzymane przez store).
      void (async () => {
        try {
          await refreshLibrary();
        } catch (err) {
          console.warn("[dock-menu] odczyt biblioteki nie powiódł się:", err);
        }
        if (disposed || seq !== openSeq.current) return;
        // Snapshot z docka rysuje menu; brak snapshotu = dociągnięcie po id
        // (wspólny cache gier tego webview, bez nowej komendy).
        if (snapshot) {
          setGame(snapshot);
          return;
        }
        try {
          const list = await getAllGames();
          if (!disposed && seq === openSeq.current) {
            setGame(list.find((g) => g.id === gameId) ?? null);
          }
        } catch (err) {
          console.warn("[dock-menu] dociągnięcie gry po id nie powiodło się:", err);
        }
      })();
    })
      .then((off) => {
        if (disposed) {
          off();
          return;
        }
        unlisten = off;
        // Rust buforuje `fl:dock-menu` do czasu gotowości okna (leniwy popup).
        void dockPopupReady("dock-menu");
      })
      .catch((err) => {
        console.warn("[dock-menu] nasłuch fl:dock-menu nie powiódł się:", err);
      });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // `Esc` w JS: backend też ukrywa po stronie systemu, ale menu ma działać
  // również wtedy, gdy zdarzenie klawiatury trafi do webview.
  useEffect(() => {
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      close();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [close]);

  /** Backend stawia okno od nowa z tą samą kotwicą kafla po każdym zgłoszeniu;
   *  margines cienia dolicza sam do rozmiaru okna, więc tu idzie sam rozmiar treści. */
  const onContentResize = useCallback((width: number, height: number) => {
    void resizeDockMenu(width, height);
  }, []);

  /** „Uruchom” w docku: ten sam `launch_game` co kafel; okno zamyka się od razu.
   *  Nieudany start nie ma tu gdzie się pokazać (menu znika), więc leci eventem
   *  `fl:start-error` do okna docka — czerwony napis pojawia się na kaflu gry. */
  const onLaunch = useCallback(() => {
    const g = game;
    const target = g?.launchTarget;
    if (!g || !target) return;
    void (async () => {
      const result = await launchGameSafe(g.id, target, g.exePath);
      if (result.ok) await refreshLibrary();
      else reportStartError(g, result.error, "dock-menu");
    })();
    close();
  }, [close, game]);

  if (!game) return null;

  return (
    <div className="h-full w-full overflow-hidden bg-transparent">
      <GameContextMenu
        game={game}
        position={{ x: MENU_MARGIN, y: MENU_MARGIN }}
        onLaunch={onLaunch}
        canLaunch={game.installed && !!game.launchTarget}
        showArtwork={false}
        compact
        fitToContent
        onContentResize={onContentResize}
        onClose={close}
      />
    </div>
  );
}

/** Startowy rozmiar treści (dock wysyła go w `show_dock_menu`). */
