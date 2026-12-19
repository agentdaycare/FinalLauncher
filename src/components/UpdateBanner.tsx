import { useEffect, useState } from "react";
import { checkForUpdates, openReleaseUrl, RELEASES_FALLBACK_URL } from "../lib/api";
import { t, useLang } from "../lib/i18n";

/** Cichy check aktualizacji — raz na sesję aplikacji, ~6 s po zamontowaniu
 *  głównego widoku. `available:false` i błędy nie pokazują żadnego UI. */
const SILENT_CHECK_DELAY_MS = 6000;
let silentCheckStarted = false;

/**
 * Nieintruzyjny pasek „Dostępna nowa wersja …” — pozycjonowany absolutnie
 * w wolnej środkowej części paska tytułu (nad nim jest tylko pusty obszar drag),
 * więc nie zasłania akcji i nie przesuwa layoutu okna głównego ani docka.
 */
export default function UpdateBanner() {
  useLang();
  const [latest, setLatest] = useState<string | null>(null);
  const [url, setUrl] = useState<string | null>(null);
  const [dismissed, setDismissed] = useState(false);
  const [opening, setOpening] = useState(false);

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

  if (latest === null || dismissed) return null;

  const version = latest.trim() !== "" ? latest : "?";

  const handleOpen = () => {
    if (opening) return;
    setOpening(true);
    void openReleaseUrl(url ?? RELEASES_FALLBACK_URL)
      .then((ok) => {
        if (!ok) console.warn("[updates] open_release_url nie powiódł się");
      })
      .finally(() => setOpening(false));
  };

  return (
    <div
      role="status"
      aria-live="polite"
      className="absolute left-1/2 top-[7px] z-10 flex h-7 -translate-x-1/2 items-center gap-2 whitespace-nowrap rounded-lg border border-edge bg-panel pl-3 pr-0.5 text-xs text-ink"
    >
      <span className="font-medium">{t("settings.updates.available", { version })}</span>
      <button
        type="button"
        onClick={handleOpen}
        disabled={opening}
        className="rounded-md border border-line-strong px-2 py-0.5 text-hint text-ink transition-colors hover:border-accent hover:text-accent disabled:pointer-events-none disabled:opacity-60 focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent"
      >
        {t("settings.updates.open")}
      </button>
      <button
        type="button"
        onClick={() => setDismissed(true)}
        aria-label={t("updateBanner.dismiss")}
        className="grid h-7 w-7 place-items-center rounded-md text-muted transition-colors hover:bg-control hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-accent"
      >
        <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
          <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
        </svg>
      </button>
    </div>
  );
}
