import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  checkForUpdates,
  installUpdate,
  openReleaseUrl,
  RELEASES_FALLBACK_URL,
  UPDATE_PROGRESS_EVENT,
  type UpdateProgress,
} from "../lib/api";
import { hasTauri } from "../lib/tauri";
import { t, useLang, type Lang } from "../lib/i18n";

/** Cichy check aktualizacji — raz na sesję aplikacji, ~6 s po zamontowaniu
 *  głównego widoku. `available:false` i błędy nie pokazują żadnego UI. */
const SILENT_CHECK_DELAY_MS = 6000;
let silentCheckStarted = false;

/** Procent pobrania (0–100) albo `null`, gdy backend nie zna rozmiaru. */
function downloadPercent(progress: UpdateProgress): number | null {
  if (progress.total === null || !Number.isFinite(progress.total) || progress.total <= 0) {
    return null;
  }
  const pct = Math.round((progress.downloaded / progress.total) * 100);
  return Math.max(0, Math.min(100, pct));
}

/** Skrócony tekst postępu w pasku (miejsca w pasku tytułu jest mało). */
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
 * Nieintruzyjny pasek „Dostępna nowa wersja …” — pozycjonowany absolutnie
 * w wolnej środkowej części paska tytułu (nad nim jest tylko pusty obszar drag),
 * więc nie zasłania akcji i nie przesuwa layoutu okna głównego ani docka.
 * Główna akcja instaluje aktualizację (`install_update`) z postępem z eventu
 * `update-progress`; „Otwórz wydanie” zostaje jako mniejszy link.
 */
export default function UpdateBanner() {
  const lang = useLang();
  const [latest, setLatest] = useState<string | null>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [opening, setOpening] = useState(false);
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
          setUrl(result.url);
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

  if (latest === null || dismissed) return null;

  const version = latest.trim() !== "" ? latest : "?";
  const busy = installing || opening;

  const handleInstall = () => {
    if (busy) return;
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

  const handleOpen = () => {
    if (busy) return;
    setOpening(true);
    void openReleaseUrl(url ?? RELEASES_FALLBACK_URL)
      .then((ok) => {
        if (!ok) console.warn("[updates] open_release_url nie powiódł się");
      })
      .finally(() => setOpening(false));
  };

  const statusText = installing
    ? progressText(progress, lang)
    : installFailed
      ? t("updateBanner.installError")
      : t("settings.updates.available", { version });

  return (
    <div
      role="status"
      aria-live="polite"
      className="absolute left-1/2 top-[7px] z-10 flex h-7 -translate-x-1/2 items-center gap-2 whitespace-nowrap rounded-lg border border-edge bg-panel pl-3 pr-0.5 text-xs text-ink"
    >
      <span className={`font-medium${installFailed && !installing ? " text-danger" : ""}`}>
        {statusText}
      </span>
      <button
        type="button"
        onClick={handleInstall}
        disabled={busy}
        className="rounded-md border border-accent bg-panel px-2 py-0.5 text-hint text-ink transition-colors hover:bg-control disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
      >
        {t("settings.updates.install")}
      </button>
      <button
        type="button"
        onClick={handleOpen}
        disabled={busy}
        className="px-1 py-0.5 text-hint text-muted transition-colors hover:text-ink disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
      >
        {t("settings.updates.open")}
      </button>
      <button
        type="button"
        onClick={() => setDismissed(true)}
        disabled={installing}
        aria-label={t("updateBanner.dismiss")}
        className="grid h-7 w-7 place-items-center rounded-md text-muted transition-colors hover:bg-control hover:text-ink disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent"
      >
        <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
          <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </svg>
      </button>
    </div>
  );
}
