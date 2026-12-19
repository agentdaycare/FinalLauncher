/**
 * Wspólny blok błędu odczytu biblioteki (`get_library` nie wrócił) — DESIGN §6.5.
 * Ikona + jedno zdanie + akcje; tu wyjątek od „jednej akcji": ponowienie odczytu
 * oraz ratunkowe „Utwórz nową bibliotekę" z potwierdzeniem inline (bez modala).
 * Komunikat i akcje są identyczne w `GameGrid`, `QuickLaunch` (bez resetu) i `DockSearch`.
 */
import { useEffect, useState, type KeyboardEvent, type Ref } from "react";
import { resetLibrary } from "../lib/api";
import { t } from "../lib/i18n";
import { AlertIcon } from "./icons";
import { Tooltip } from "./Tooltip";

/** Akcja pustego stanu i błędu — jeden styl (DESIGN §6.5, wzorzec `GameGrid`). */
const EMPTY_ACTION_CLASS =
  "rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-default disabled:opacity-60";

/** Potwierdzenie resetu — ten sam kształt akcji, kolor `danger` (bez nowych tokenów). */
const DANGER_ACTION_CLASS =
  "rounded-md border border-danger px-2 py-1 text-hint text-danger transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent disabled:cursor-default disabled:opacity-60";

interface LibraryLoadErrorProps {
  /** Pełny komunikat backendu — trafia w `title` zdania (diagnostyka). */
  message: string;
  /** Ponowienie odczytu biblioteki (`refreshLibrary` → `refetchAllGames`). */
  onRetry: () => void;
  /** Trwa ponowienie — przycisk nieaktywny, stan wraca do domyślnego po zmianie. */
  retrying?: boolean;
  /** Klasy kontenera zewnętrznego: `grid` + wyśrodkowanie są zawsze, reszta od callera. */
  className?: string;
  /** Fokus startowy na „Spróbuj ponownie" (DockSearch: Enter bez Tab). */
  retryButtonRef?: Ref<HTMLButtonElement>;
}

export default function LibraryLoadError({
  message,
  onRetry,
  retrying = false,
  className,
  retryButtonRef,
}: LibraryLoadErrorProps) {
  const [confirming, setConfirming] = useState(false);
  const [pending, setPending] = useState(false);
  const [failed, setFailed] = useState(false);

  // Nowy komunikat albo start ponowienia kasuje potwierdzenie (stan domyślny).
  useEffect(() => {
    setConfirming(false);
    setPending(false);
    setFailed(false);
  }, [message, retrying]);

  const confirmReset = async () => {
    if (pending) return;
    setPending(true);
    setFailed(false);
    const ok = await resetLibrary();
    setPending(false);
    if (ok) {
      setConfirming(false);
      onRetry();
      return;
    }
    setFailed(true);
  };

  // Esc anuluje potwierdzenie i nie zamyka popupu docka (`stopPropagation`).
  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "Escape" || !confirming || pending) return;
    e.preventDefault();
    e.stopPropagation();
    setConfirming(false);
  };

  return (
    <div
      className={`grid place-items-center${className ? ` ${className}` : ""}`}
      onKeyDown={onKeyDown}
    >
      <div className="flex max-w-xs flex-col items-center gap-3 text-center">
        <span aria-hidden="true" className="text-danger">
          <AlertIcon className="h-5 w-5" />
        </span>
        <Tooltip content={message} variant="multiline" describe>
        <p role="alert" className="m-0 text-value text-muted">
          {t("library.loadError")}
        </p>
        </Tooltip>
        {confirming ? (
          <>
            <p className="m-0 text-xs text-muted">{t("library.loadErrorResetQuestion")}</p>
            <div className="flex items-center gap-2">
              <button
                type="button"
                onClick={() => void confirmReset()}
                disabled={pending}
                className={DANGER_ACTION_CLASS}
              >
                {t("library.loadErrorReset")}
              </button>
              <button
                type="button"
                onClick={() => setConfirming(false)}
                disabled={pending}
                className={EMPTY_ACTION_CLASS}
              >
                {t("library.loadErrorResetCancel")}
              </button>
            </div>
            {failed ? (
              <p role="alert" className="m-0 text-hint text-danger">
                {t("library.loadErrorResetFailed")}
              </p>
            ) : null}
          </>
        ) : (
          <div className="flex items-center gap-2">
            <button
              ref={retryButtonRef}
              type="button"
              onClick={onRetry}
              disabled={retrying}
              className={EMPTY_ACTION_CLASS}
            >
              {t("library.loadErrorAction")}
            </button>
            <button
              type="button"
              onClick={() => setConfirming(true)}
              className={EMPTY_ACTION_CLASS}
            >
              {t("library.loadErrorReset")}
            </button>
          </div>
        )}
      </div>
    </div>
  );
}
