import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  checkForUpdates,
  installUpdate,
  UPDATE_PROGRESS_EVENT,
  type UpdateProgress,
} from "../lib/api";
import { hasTauri } from "../lib/tauri";
import { t, useLang, type Lang } from "../lib/i18n";
import { UpdateIcon } from "./icons";
import { Tooltip } from "./Tooltip";

/** Cichy check aktualizacji — raz na sesję aplikacji, ~6 s po zamontowaniu
 *  głównego widoku. `available:false` i błędy nie pokazują żadnego UI. */
const SILENT_CHECK_DELAY_MS = 6000;
let silentCheckStarted = false;

/** Ten sam styl co `TOPBAR_BUTTON_IDLE` w `TitleBar.tsx` (wklejony — stała nie jest eksportowana);
 *  akcent tylko na ikonie, żeby przycisk nie wydawał się większy od sąsiadów. */
const UPDATE_BUTTON =
  "ml-1 flex h-7 flex-shrink-0 items-center gap-1.5 whitespace-nowrap rounded-lg border border-edge bg-panel px-2 text-xs font-medium text-muted transition-colors hover:bg-control hover:text-ink active:bg-control disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";

/** Procent pobrania (0–100) albo `null`, gdy backend nie zna rozmiaru. */
function downloadPercent(progress: UpdateProgress): number | null {
  if (progress.total === null || !Number.isFinite(progress.total) || progress.total <= 0) {
    return null;
  }
  const pct = Math.round((progress.downloaded / progress.total) * 100);
  return Math.max(0, Math.min(100, pct));
}

/** Skrócony tekst postępu w przycisku (miejsca w topbarze jest mało). */
function progressText(progress: UpdateProgress | null, lang: Lang): string {
  if (progress === null) return t("updateBanner.progressDownloading");
  if (progress.stage === "installing") return t("updateBanner.progressInstalling");
  if (progress.stage === "restarting") return t("updateBanner.progressRestarting");
  const pct = downloadPercent(progress);
  if (pct !== null) return t("updateBanner.progressDownloadingPct", { pct });
  const mb = new Intl.NumberFormat(lang === "pl" ? "pl-PL" : "en-US", {
    maximumFractionDigits: 1,
  }).format(Math.max(0, progress.downloaded) / (1024 * 1024));
  return t("updateBanner.progressDownloadingMb", { mb });
}

/**
 * Kompaktowy przycisk aktualizacji w lewej grupie topbara (po „Ustawienia”).
 * Widoczny wyłącznie, gdy cichy check znajdzie nowszą wersję (`available:true`);
 * jedno kliknięcie woła `installUpdate()` z postępem z eventu `update-progress`.
 * Po błędzie instalacji etykieta zmienia się na „Błąd aktualizacji” (`text-danger`),
 * a pełny opis błędu niesie tooltip — bez × i bez duplikowania affordancji.
 */
export default function UpdateBanner() {
  const lang = useLang();
  const [latest, setLatest] = useState<string | null>(null);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [installFailed, setInstallFailed] = useState(false);

  useEffect(() => {
    if (silentCheckStarted) return;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      silentCheckStarted = true;
      void checkForUpdates()
        .then((result) => {
          if (cancelled) return;
          if (result.error || !result.available) return;
          setLatest(result.latest ?? "");
        })
        .catch(() => {
          /* cichy check: błąd ignorowany całkowicie */
        });
    }, SILENT_CHECK_DELAY_MS);
    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
  }, []);

  // Nasłuch postępu auto-instalacji — tylko gdy komponent zamontowany.
  useEffect(() => {
    if (!hasTauri()) return;
    let cancelled = false;
    let unlisten: UnlistenFn | null = null;
    void listen<UpdateProgress>(UPDATE_PROGRESS_EVENT, (event) => {
      if (cancelled) return;
      setProgress(event.payload);
    })
      .then((off) => {
        if (cancelled) off();
        else unlisten = off;
      })
      .catch((err) => {
        console.warn("[updates] nasłuch update-progress nie powiódł się:", err);
      });
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, []);

  if (latest === null) return null;

  const version = latest.trim() !== "" ? latest : "?";

  const handleInstall = () => {
    if (installing) return;
    setInstallFailed(false);
    setProgress(null);
    setInstalling(true);
    void installUpdate()
      .then(() => {
        // Sukces zwykle kończy proces restartem, zanim promise się rozwiąże.
        setInstalling(false);
        setProgress(null);
      })
      .catch(() => {
        setInstalling(false);
        setProgress(null);
        setInstallFailed(true);
      });
  };

  const tooltipText = installing
    ? progressText(progress, lang)
    : installFailed
      ? t("updateBanner.installError")
      : t("updateBanner.tooltip", { version });

  const label = installing
    ? progressText(progress, lang)
    : installFailed
      ? t("updateBanner.installErrorShort")
      : t("updateBanner.label", { version });

  return (
    <Tooltip content={tooltipText} variant="multiline">
      <button
        type="button"
        onClick={handleInstall}
        disabled={installing}
        aria-label={tooltipText}
        className={UPDATE_BUTTON}
      >
        <UpdateIcon className="h-4 w-4 flex-shrink-0 text-accent" />
        <span
          aria-live="polite"
          className={installFailed && !installing ? "text-danger" : undefined}
        >
          {label}
        </span>
      </button>
    </Tooltip>
  );
}
