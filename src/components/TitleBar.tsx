import { useEffect, useState } from "react";
import type { MouseEvent as ReactMouseEvent } from "react";
import { createPortal } from "react-dom";
import {
  closeWindow,
  isWindowMaximized,
  minimizeWindow,
  onWindowResized,
  toggleMaximizeWindow,
} from "../lib/tauri";
import { getStartMode, setStartMode } from "../lib/api";
import { t, useLang } from "../lib/i18n";
import { BrandMark, DockModeIcon, GearIcon } from "./icons";
import SettingsDialog from "./SettingsDialog";
import { Tooltip } from "./Tooltip";
import UpdateBanner from "./UpdateBanner";
import { OPEN_SETTINGS_FLAG } from "../lib/uiFlags";

/**
 * Własny pasek tytułu (okno ma decorations: false).
 * Przeciąganie: data-tauri-drag-region na całym pasku poza kontrolkami.
 * Tauri 2.12 (drag.js) czyta atrybut z najbliższego przodka, ale `deep` dopiero
 * włącza całe poddrzewo — dlatego: `deep` na lewej grupie (logo + tytuł),
 * nagi atrybut na <header> (pusty środek) i na prawym kontenerze (tło przed
 * przyciskami). Przyciski (BUTTON) same blokują drag, więc kliknięcia działają.
 */
/** Lustro `isDragRegion` z drag.js Tauri 2.12 (composedPath; „goły”, „deep”, „false”). */
function isDragRegionPath(path: EventTarget[]): boolean {
  for (const node of path) {
    if (!(node instanceof HTMLElement)) continue;
    const attr = node.getAttribute("data-tauri-drag-region");
    if (attr === null) continue;
    if (attr === "false") return false;
    if (attr === "deep") return true;
    if (attr === "" || attr === "true") return node === path[0];
  }
  return false;
}

/** Wspólna baza kontrolek okna: 44×28 px, hover, widoczny fokus z klawiatury. */
const WINDOW_CONTROL =
  "grid h-7 w-11 place-items-center rounded-md text-muted transition-colors hover:bg-white/10 hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent";

/** Przyciski topbara (tryb docku, ustawienia): jeden styl — ikona + napis,
 *  delikatna krawędź `edge`, hover `control`. Stan wybrany = `control` + `line-strong`
 *  (tło, nie akcent — akcent należy do treści okna). */
const TOPBAR_BUTTON =
  "ml-1 flex h-7 flex-shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border px-2 text-xs font-medium transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";
const TOPBAR_BUTTON_IDLE = "border-edge bg-panel text-muted hover:bg-control hover:text-ink active:bg-control";
const TOPBAR_BUTTON_ACTIVE = "border-line-strong bg-control text-ink";

export default function TitleBar() {
  useLang();
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [maximized, setMaximized] = useState(false);
  // Tryb startu zapisany w configu (`dock` = aplikacja wstaje jako dock). Okno główne
  // bywa widoczne także przy `dock` (tray → „Pokaż"), więc przycisk pokazuje stan
  // zamiast udawać, że nic nie jest wybrane. Odczyt powtarzamy przy fokusie okna —
  // powrót z docka ustawia `app` po stronie docka (bez remountu tego paska).
  const [dockMode, setDockMode] = useState(false);

  // Dock ustawia flagę, gdy wracamy z niego klikając gear — otwórz modal od razu.
  // Okno główne w trybie dock jest tylko ukrywane (bez remountu), więc sprawdzamy
  // flagę także przy każdym pokazaniu/aktywowaniu okna (focus/visibilitychange).
  useEffect(() => {
    const checkFlag = () => {
      // Stan trybu docku odświeżany razem z flagą ustawień (focus/visibility/pageshow).
      void getStartMode()
        .then((mode) => setDockMode(mode === "dock"))
        .catch(() => undefined);
      try {
        // Konsumpcja klucza dopiero po zamontowaniu dialogu (efekt poniżej),
        // inaczej reload dev-servera między usunięciem a setState gubi flagę.
        if (localStorage.getItem(OPEN_SETTINGS_FLAG) === "1") {
          setSettingsOpen(true);
        }
      } catch {
        /* brak dostępowi do localStorage — ignorujemy */
      }
    };
    checkFlag();
    window.addEventListener("focus", checkFlag);
    document.addEventListener("visibilitychange", checkFlag);
    window.addEventListener("pageshow", checkFlag);
    return () => {
      window.removeEventListener("focus", checkFlag);
      document.removeEventListener("visibilitychange", checkFlag);
      window.removeEventListener("pageshow", checkFlag);
    };
  }, []);

  // Usuwamy flagę dopiero gdy dialog faktycznie otwarty (key nie zginie przy dev-reload).
  useEffect(() => {
    if (!settingsOpen) return;
    try {
      localStorage.removeItem(OPEN_SETTINGS_FLAG);
    } catch {
      /* ignore */
    }
  }, [settingsOpen]);

  // Maksymalizacja: stan startowy + odświeżanie po resize (max/przywróć, snap, resize krawędzią).
  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;

    const sync = () => {
      void isWindowMaximized()
        .then((value) => {
          if (!disposed) setMaximized(value);
        })
        .catch(() => {
          /* okno bez API Tauri — zostaje false */
        });
    };

    sync();
    void onWindowResized(sync)
      .then((off) => {
        if (disposed) off();
        else unlisten = off;
      })
      .catch(() => {
        /* brak API — bez subskrypcji */
      });

    return () => {
      disposed = true;
      unlisten?.();
    };
  }, []);

  // Dwuklik nagłówka = przełącz maksymalizację. Drag.js Tauri 2.12 sam woła
  // `internal_toggle_maximize` przy dwukliku na regionie drag (mousedown, detail 2),
  // więc robimy to tylko poza takim regionem — inaczej dwa przełączenia się znoszą.
  const handleDoubleClick = (event: ReactMouseEvent<HTMLElement>) => {
    const target = event.target as HTMLElement;
    if (target.closest("button, a, input, select, textarea, [role='dialog']")) return;
    if (isDragRegionPath(event.nativeEvent.composedPath())) return;
    void toggleMaximizeWindow();
  };

  return (
    <header
      data-tauri-drag-region
      onDoubleClick={handleDoubleClick}
      className="titlebar-scrim relative flex h-[42px] flex-shrink-0 items-center justify-between bg-gradient-to-b from-panel-deep/60 to-panel-deep/10 after:pointer-events-none after:absolute after:inset-x-0 after:bottom-0 after:h-px after:bg-gradient-to-r after:from-transparent after:via-edge after:to-transparent after:content-['']"
    >
      <div data-tauri-drag-region="deep" className="flex items-center gap-[10px] pl-6">
        <BrandMark className="h-[19px] w-[19px] text-muted" />
        <span data-tauri-drag-region className="text-base font-semibold tracking-[0.15px] text-ink">
          {t("app.name")}
        </span>
        {/* Przełącznik trybu app/dock (Etap A) — „kompletny przycisk": ikona + napis
            w jednym kontenerze; logika `setStartMode("dock")` bez zmian. */}
        <Tooltip content={t("titleBar.toDock")}>
          <button
            type="button"
            onClick={() => {
              setDockMode(true);
              void setStartMode("dock").catch((err) => {
                console.warn("setStartMode(dock) nie powiódł się:", err);
              });
            }}
            aria-label={t("titleBar.toDock")}
            aria-pressed={dockMode}
            className={`${TOPBAR_BUTTON} ${dockMode ? TOPBAR_BUTTON_ACTIVE : TOPBAR_BUTTON_IDLE}`}
          >
            <DockModeIcon className="h-4 w-4 flex-shrink-0" />
            <span>{t("titleBar.dockModeLabel")}</span>
          </button>
        </Tooltip>
        <Tooltip content={t("settings.open")}>
          <button
            type="button"
            onClick={() => setSettingsOpen(true)}
            aria-label={t("settings.open")}
            className={`${TOPBAR_BUTTON} ${TOPBAR_BUTTON_IDLE}`}
          >
            <GearIcon className="h-4 w-4 flex-shrink-0" />
            <span>{t("titleBar.settingsLabel")}</span>
          </button>
        </Tooltip>
        <UpdateBanner />
      </div>

      <div
        data-tauri-drag-region
        className="flex items-center gap-0"
        aria-label={t("titleBar.controls")}
      >
        <Tooltip content={t("titleBar.minimize")}>
          <button
            type="button"
            onClick={() => void minimizeWindow()}
            aria-label={t("titleBar.minimize")}
            className={WINDOW_CONTROL}
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M1.5 6h9" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </Tooltip>
        <Tooltip content={t(maximized ? "titleBar.restore" : "titleBar.maximize")}>
          <button
            type="button"
            onClick={() => void toggleMaximizeWindow()}
            aria-label={t(maximized ? "titleBar.restore" : "titleBar.maximize")}
            className={WINDOW_CONTROL}
          >
          {maximized ? (
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <rect
                x="1.8"
                y="3.8"
                width="6.4"
                height="6.4"
                rx="1"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.2"
              />
              <path
                d="M3.8 3.8V2.4a.6.6 0 0 1 .6-.6h5.2a.6.6 0 0 1 .6.6v5.2a.6.6 0 0 1-.6.6H8.2"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.2"
                strokeLinecap="round"
              />
            </svg>
          ) : (
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <rect
                x="2.2"
                y="2.2"
                width="7.6"
                height="7.6"
                rx="1"
                fill="none"
                stroke="currentColor"
                strokeWidth="1.2"
              />
            </svg>
          )}
          </button>
        </Tooltip>
        <Tooltip content={t("titleBar.close")}>
          <button
            type="button"
            onClick={() => void closeWindow()}
            aria-label={t("titleBar.close")}
            className={`${WINDOW_CONTROL} hover:bg-danger/90 hover:text-ink`}
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </Tooltip>
      </div>

      {/* Portal do `document.body`: wrapper powłoki v2 dostaje `filter: blur(...)`
          (containing block dla `fixed`), więc modal musi wyjść poza filtrowane
          poddrzewo, żeby jego overlay i karta zostały ostre. */}
      {settingsOpen &&
        createPortal(<SettingsDialog onClose={() => setSettingsOpen(false)} />, document.body)}
    </header>
  );
}
