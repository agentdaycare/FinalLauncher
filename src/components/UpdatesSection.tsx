import { useEffect, useState } from "react";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import {
  checkForUpdates,
  installUpdate,
  openReleaseUrl,
  RELEASES_FALLBACK_URL,
  UPDATE_PROGRESS_EVENT,
  type UpdateCheckResult,
  type UpdateProgress,
} from "../lib/api";
import { hasTauri } from "../lib/tauri";
import { t, useLang, type Lang } from "../lib/i18n";

/** Wiersz/section „Aktualizacje” w Ustawieniach → Ogólne. Ręczne sprawdzanie
 *  pokazuje wynik (aktualna / dostępna / błąd); błąd sieci z backendu jest
 *  mapowany na krótki komunikat bez surowych treści technicznych. Gdy wersja
 *  jest dostępna, główna akcja uruchamia auto-instalację (`install_update`)
 *  i pokazuje postęp z eventu `update-progress`. */
type CheckState = { phase: "idle" } | { phase: "checking" } | { phase: "done"; result: UpdateCheckResult };

/** Ten sam styl co przyciski akcji w wierszach Ustawień (diagnostyka, profil). */
const ACTION_BUTTON =
  "mt-0.5 whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60";

/** Główna akcja (ten sam wariant primary co dialogi: `border-accent bg-panel`). */
const PRIMARY_BUTTON =
  "whitespace-nowrap rounded-md border border-accent bg-panel px-2 py-1 text-hint text-ink transition-colors hover:bg-control disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";

/** Drugorzędna akcja obok głównej (istniejący styl „Otwórz wydanie”). */
const SECONDARY_BUTTON =
  "whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-ink transition-colors hover:border-accent hover:text-accent disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";

function errorResult(err: unknown): UpdateCheckResult {
  return {
    current: "",
    latest: null,
    available: false,
    notes: null,
    url: null,
    error: err instanceof Error ? err.message : String(err),
  };
}

/** Procent pobrania (0–100) albo `null`, gdy backend nie zna rozmiaru. */
function downloadPercent(progress: UpdateProgress): number | null {
  if (progress.total === null || !Number.isFinite(progress.total) || progress.total <= 0) {
    return null;
  }
  const pct = Math.round((progress.downloaded / progress.total) * 100);
  return Math.max(0, Math.min(100, pct));
}

/** Tekst postępu instalacji wg etapu z eventu `update-progress`. */
function progressText(progress: UpdateProgress | null, lang: Lang): string {
  if (progress === null) return t("settings.updates.progressDownloading");
  if (progress.stage === "installing") return t("settings.updates.progressInstalling");
  if (progress.stage === "restarting") return t("settings.updates.progressRestarting");
  const pct = downloadPercent(progress);
  if (pct !== null) return t("settings.updates.progressDownloadingPct", { pct });
  const mb = new Intl.NumberFormat(lang === "pl" ? "pl-PL" : "en-US", {
    maximumFractionDigits: 1,
  }).format(Math.max(0, progress.downloaded) / (1024 * 1024));
  return t("settings.updates.progressDownloadingMb", { mb });
}

export default function UpdatesSection() {
  const lang = useLang();
  const [state, setState] = useState<CheckState>({ phase: "idle" });
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState(false);
  const [installing, setInstalling] = useState(false);
  const [progress, setProgress] = useState<UpdateProgress | null>(null);
  const [installFailed, setInstallFailed] = useState(false);

  // Nasłuch postępu auto-instalacji — tylko gdy komponent zamontowany.
  // `listen` zwraca Promise; po odmontowaniu od razu wyrejestrowujemy listener.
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

  const checking = state.phase === "checking";
  const result = state.phase === "done" ? state.result : null;
  const failed = result !== null && result.error !== null && result.error !== "";
  const available = result !== null && !failed && result.available;
  const upToDate = result !== null && !failed && !result.available;
  const version = result ? (available ? result.latest : result.current) : null;
  const shownVersion = version !== null && version.trim() !== "" ? version : "?";
  const busy = installing || opening;

  const runCheck = () => {
    if (checking || installing) return;
    setOpenError(false);
    setInstallFailed(false);
    setState({ phase: "checking" });
    void checkForUpdates()
      .then((next) => setState({ phase: "done", result: next }))
      // `checkForUpdates` nie odrzuca, ale gdyby coś się zmieniło — błąd bez UI technicznego.
      .catch((err: unknown) => setState({ phase: "done", result: errorResult(err) }));
  };

  const openRelease = () => {
    if (opening || installing) return;
    setOpenError(false);
    setOpening(true);
    void openReleaseUrl(result?.url ?? RELEASES_FALLBACK_URL)
      .then((ok) => {
        if (!ok) setOpenError(true);
      })
      .catch(() => setOpenError(true))
      .finally(() => setOpening(false));
  };

  const runInstall = () => {
    if (installing || opening || checking) return;
    setInstallFailed(false);
    setOpenError(false);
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

  return (
    <section className="flex flex-col gap-1">
      <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
        {t("settings.updates.section")}
      </h3>
      <div className="flex items-start gap-2 pl-0.5">
        <span className="min-w-0 flex-1 text-xs leading-[1.4] text-muted">
          {t("settings.updates.hint")}
        </span>
        <button
          type="button"
          onClick={runCheck}
          disabled={checking || installing}
          className={ACTION_BUTTON}
        >
          {checking ? t("settings.updates.checking") : t("settings.updates.button")}
        </button>
      </div>
      <div aria-live="polite" className="flex flex-col gap-1 pl-0.5">
        {failed && (
          <span role="alert" className="text-xs leading-[1.4] text-danger">
            {t("settings.updates.error")}
          </span>
        )}
        {upToDate && (
          <span className="text-xs leading-[1.4] text-muted">
            {t("settings.updates.upToDate", { version: shownVersion })}
          </span>
        )}
        {available && (
          <div className="flex items-center gap-2">
            <span className="min-w-0 flex-1 text-xs font-medium leading-[1.4] text-ink">
              {installing
                ? progressText(progress, lang)
                : t("settings.updates.available", { version: shownVersion })}
            </span>
            <button
              type="button"
              onClick={runInstall}
              disabled={busy || checking}
              className={PRIMARY_BUTTON}
            >
              {t("settings.updates.install")}
            </button>
            <button
              type="button"
              onClick={openRelease}
              disabled={busy || checking}
              className={SECONDARY_BUTTON}
            >
              {t("settings.updates.open")}
            </button>
          </div>
        )}
        {installFailed && (
          <span role="alert" className="text-xs leading-[1.4] text-danger">
            {t("settings.updates.installError")}
          </span>
        )}
        {openError && (
          <span role="alert" className="text-xs leading-[1.4] text-danger">
            {t("settings.updates.openError")}
          </span>
        )}
      </div>
    </section>
  );
}
