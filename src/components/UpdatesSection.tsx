import { useState } from "react";
import {
  checkForUpdates,
  openReleaseUrl,
  RELEASES_FALLBACK_URL,
  type UpdateCheckResult,
} from "../lib/api";
import { t, useLang } from "../lib/i18n";

/** Wiersz/section „Aktualizacje” w Ustawieniach → Ogólne. Ręczne sprawdzanie
 *  pokazuje wynik (aktualna / dostępna / błąd); błąd sieci z backendu jest
 *  mapowany na krótki komunikat bez surowych treści technicznych. */
type CheckState = { phase: "idle" } | { phase: "checking" } | { phase: "done"; result: UpdateCheckResult };

/** Ten sam styl co przyciski akcji w wierszach Ustawień (diagnostyka, profil). */
const ACTION_BUTTON =
  "mt-0.5 whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60";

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

export default function UpdatesSection() {
  useLang();
  const [state, setState] = useState<CheckState>({ phase: "idle" });
  const [opening, setOpening] = useState(false);
  const [openError, setOpenError] = useState(false);

  const checking = state.phase === "checking";
  const result = state.phase === "done" ? state.result : null;
  const failed = result !== null && result.error !== null && result.error !== "";
  const available = result !== null && !failed && result.available;
  const upToDate = result !== null && !failed && !result.available;
  const version = result ? (available ? result.latest : result.current) : null;
  const shownVersion = version !== null && version.trim() !== "" ? version : "?";

  const runCheck = () => {
    if (checking) return;
    setOpenError(false);
    setState({ phase: "checking" });
    void checkForUpdates()
      .then((next) => setState({ phase: "done", result: next }))
      // `checkForUpdates` nie odrzuca, ale gdyby coś się zmieniło — błąd bez UI technicznego.
      .catch((err: unknown) => setState({ phase: "done", result: errorResult(err) }));
  };

  const openRelease = () => {
    if (opening) return;
    setOpenError(false);
    setOpening(true);
    void openReleaseUrl(result?.url ?? RELEASES_FALLBACK_URL)
      .then((ok) => {
        if (!ok) setOpenError(true);
      })
      .catch(() => setOpenError(true))
      .finally(() => setOpening(false));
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
          disabled={checking}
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
              {t("settings.updates.available", { version: shownVersion })}
            </span>
            <button
              type="button"
              onClick={openRelease}
              disabled={opening}
              className="whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-ink transition-colors hover:border-accent hover:text-accent disabled:pointer-events-none disabled:opacity-60"
            >
              {t("settings.updates.open")}
            </button>
          </div>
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
