import { useEffect, useRef, useState } from "react";
import MainWindowV2 from "./components/MainWindowV2";
import { TooltipProvider } from "./components/Tooltip";
import Dock from "./components/dock/Dock";
import DockMenuWindow from "./components/dock/DockMenuWindow";
import DockPopup from "./components/dock/DockPopup";
import DockTooltip from "./components/dock/DockTooltip";
import { mainReady } from "./lib/api";
import { useSettings, reloadSettings, SETTINGS_CHANGED_KEY } from "./lib/settings";
import { CUSTOM_PALETTE_VAR_NAMES, deriveCustomPalette } from "./lib/customPalette";

type Route = "main" | "dock" | "dock-menu" | "dock-search" | "dock-tooltip";

/** Dłuższe hashe sprawdzane pierwsze — `#/dock` pasuje też do `#/dock-search`,
 *  `#/dock-menu` i `#/dock-tooltip`. */
function currentRoute(): Route {
  if (window.location.hash === "#/dock-search") return "dock-search";
  if (window.location.hash === "#/dock-menu") return "dock-menu";
  if (window.location.hash === "#/dock-tooltip") return "dock-tooltip";
  return window.location.hash.startsWith("#/dock") ? "dock" : "main";
}

// Routing po hashu: `index.html` -> okno główne, `#/dock` -> dock,
// `#/dock-search` -> okno-popup docka (wyszukiwanie albo ustawienia docka), `#/dock-tooltip` -> okno tooltipa
// (osobne webview z configu).
export default function App() {
  const [route, setRoute] = useState<Route>(currentRoute);
  const { settings } = useSettings();

  // Paleta: `data-palette` wybiera preset z `index.css`, a paleta `custom`
  // wstrzykuje inline vars na `<html>` (inline bije reguły `[data-palette]`).
  // Powrót na preset zdejmuje **wszystkie** var-y palety custom, więc CSS
  // odzyskuje pełną kontrolę. Okno docka to ten sam `App`, więc dziedziczy
  // paletę bez zmian w `Dock.tsx`.
  useEffect(() => {
    const root = document.documentElement;
    if (settings.uiPalette === "custom") {
      const vars = deriveCustomPalette(settings.uiPaletteCustom);
      for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);
    } else {
      for (const name of CUSTOM_PALETTE_VAR_NAMES) root.style.removeProperty(name);
    }
    root.dataset.palette = settings.uiPalette;
  }, [settings.uiPalette, settings.uiPaletteCustom]);

  useEffect(() => {
    document.documentElement.dataset.backdrop = settings.uiBackdrop;
  }, [settings.uiBackdrop]);

  // Wzór tła (geometria) jest ortogonalny do intensywności: osobny atrybut
  // `data-backdrop-pattern`, więc CSS łączy oba bez nadpisywania palety.
  useEffect(() => {
    document.documentElement.dataset.backdropPattern = settings.uiBackdropPattern;
  }, [settings.uiBackdropPattern]);

  useEffect(() => {
    const onHash = () => setRoute(currentRoute());
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  // Okno główne utworzone leniwie (tryb dock): zgłoś gotowość po pierwszym
  // commicie. `setTimeout(0)` działa też w ukrytym WebView2, gdzie rAF może
  // nie odpalić; rAF jest tylko dodatkiem, gdy odpali. `send()` pilnuje flagi
  // i stanu in-flight, więc wywołanie padnie raz. Błąd invoke → ponów po
  // 300 ms (max 3 próby), żeby stan „wysłane" nie zawisł bez odpowiedzi.
  const mainReadySent = useRef(false);
  useEffect(() => {
    if (route !== "main" || mainReadySent.current) return;
    let cancelled = false;
    let inFlight = false;
    let attempts = 0;
    let retryTimer: number | undefined;
    let frame = 0;

    const send = () => {
      if (cancelled || mainReadySent.current || inFlight) return;
      inFlight = true;
      attempts += 1;
      mainReady().then(
        () => {
          inFlight = false;
          if (!cancelled) mainReadySent.current = true;
        },
        () => {
          inFlight = false;
          if (cancelled || mainReadySent.current || attempts >= 3) return;
          retryTimer = window.setTimeout(send, 300);
        },
      );
    };

    const startTimer = window.setTimeout(send, 0);
    frame = requestAnimationFrame(send);
    return () => {
      cancelled = true;
      window.clearTimeout(startTimer);
      if (retryTimer !== undefined) window.clearTimeout(retryTimer);
      if (frame) cancelAnimationFrame(frame);
    };
  }, [route]);

  // Zmiana wariantu w oknie głównym musi dojść do okien `dock-tooltip` /
  // `dock-menu` / `dock-search` bez restartu. `storage` to jedyny kanał między
  // webview — `commit()` w `settings.ts` podbija klucz po każdym zapisie.
  // (Dock ma własny nasłuch; duplikacja jest nieszkodliwa.)
  useEffect(() => {
    const onStorage = (e: StorageEvent) => {
      if (e.key !== null && e.key !== SETTINGS_CHANGED_KEY) return;
      void reloadSettings().catch((err) => {
        console.warn("[app] reloadSettings po zmianie ustawień nie powiódł się:", err);
      });
    };
    window.addEventListener("storage", onStorage);
    return () => window.removeEventListener("storage", onStorage);
  }, []);

  return route === "main" ? (
    // TooltipProvider obejmuje okno główne razem z dialogami i menu
    // kontekstowym (portal do `document.body`). Okno docka ma własny
    // `dock-tooltip`, więc zostaje poza providerem.
    <TooltipProvider>
      <MainWindowV2 />
    </TooltipProvider>
  ) : route === "dock-tooltip" ? (
    <DockTooltip />
  ) : route === "dock-menu" ? (
    // Osobny webview nie dziedziczy stanu providera z okna głównego — menu
    // docka w trybie `compact` ma własne dymki (opisy pozycji, ostrzeżenie
    // o restarcie Steam), więc dostaje własną instancję. Okno `dock` zostaje
    // poza providerami: rysuje nazwę gry w osobnym oknie `dock-tooltip`.
    <TooltipProvider>
      <DockMenuWindow />
    </TooltipProvider>
  ) : route === "dock" ? (
    <Dock />
  ) : (
    <DockPopup />
  );
}
