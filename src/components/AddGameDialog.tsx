/**
 * Dialog „Dodaj grę" (własna gra spoza launcherów) — otwierany z `TabBar`.
 *
 * Wzorzec modala skopiowany z `ArtworkDialog` (brak współdzielonego `Modal`):
 * overlay `fixed inset-0 z-50 bg-black/60`, `role="dialog"` + `aria-modal`,
 * Esc / klik w tło / `×` zamykają, Tab krąży w panelu, fokus wraca na przycisk.
 *
 * Walidacja: twarda jest w backendzie (`add_custom_game` — nazwa, istniejący
 * plik `.exe`, znana platforma) i jej komunikat ląduje **pod formularzem**
 * (`role="alert"`), nie w alercie systemowym. UI dokłada tylko podpowiedź
 * (pustość pól), nigdy nie udaje walidacji ścieżki.
 *
 * Po sukcesie: zamknięcie + `refreshLibrary()` i `refetchAllGames()` — wpis
 * z `library.json` pojawia się w siatce i docku bez restartu i bez nowego skanu
 * (`syncCustomGames` podbija rewizję listy).
 */
import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { addCustomGame, type Platform } from "../lib/api";
import { refetchAllGames, refreshLibrary } from "../lib/library";
import { t } from "../lib/i18n";
import { ChevronIcon } from "./icons";

/** Platformy, które mają już etykiety w słowniku (`settings.library.platform.*`) —
 *  nie wymyślamy nowego słownika nazw. `other` („Inne") jest domyślna. */
const PICKER_PLATFORMS = [
  "other",
  "steam",
  "epic",
  "gog",
  "ea",
  "ubisoft",
  "battlenet",
] as const satisfies readonly Platform[];

type PickerPlatform = (typeof PICKER_PLATFORMS)[number];

/** Stany formularza: `error` = backend odrzucił dane (komunikat zostaje pod przyciskami). */
type Stage = "idle" | "submitting" | "error";

interface AddGameDialogProps {
  onClose: () => void;
}

export default function AddGameDialog({ onClose }: AddGameDialogProps) {
  const [name, setName] = useState("");
  const [exePath, setExePath] = useState("");
  const [platform, setPlatform] = useState<PickerPlatform>("other");
  const [stage, setStage] = useState<Stage>("idle");
  const [error, setError] = useState<string | null>(null);
  const [browsing, setBrowsing] = useState(false);

  const panelRef = useRef<HTMLDivElement | null>(null);
  const nameRef = useRef<HTMLInputElement | null>(null);
  const submitting = stage === "submitting";
  // Lustro `submitting` dla listenera Esc (bez re-subskrypcji, która odbierałaby fokus).
  const submittingRef = useRef(submitting);
  submittingRef.current = submitting;

  /** Zamknięcie zablokowane w trakcie zapisu — okno nie znika w połowie komendy. */
  const requestClose = () => {
    if (!submitting) onClose();
  };

  // Esc zamyka; Tab krąży wewnątrz panelu; po zamknięciu fokus wraca tam, gdzie był.
  // Fokus startowy: pierwsze pole (nazwa), nie sam panel.
  useEffect(() => {
    const panel = panelRef.current;
    const previous = document.activeElement as HTMLElement | null;
    nameRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (!submittingRef.current) onClose();
        return;
      }
      if (e.key !== "Tab" || !panel) return;
      const focusable = panel.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
      );
      if (focusable.length === 0) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      previous?.focus?.();
    };
  }, [onClose]);

  /** Przeglądaj…: systemowy wybór pliku, filtr `.exe` (wzorzec `LibrarySection`). */
  const browse = async () => {
    if (browsing || submitting) return;
    setBrowsing(true);
    try {
      const picked = await open({
        multiple: false,
        directory: false,
        filters: [{ name: "Programy (.exe)", extensions: ["exe"] }],
      });
      if (typeof picked === "string" && picked.trim()) setExePath(picked);
    } catch {
      setError(t("addGame.browseError"));
      setStage("error");
    } finally {
      setBrowsing(false);
    }
  };

  const submit = async () => {
    if (submitting) return;
    const trimmedName = name.trim();
    const trimmedPath = exePath.trim();
    if (!trimmedName || !trimmedPath) return; // przycisk jest wtedy wyłączony

    setStage("submitting");
    setError(null);
    const result = await addCustomGame(trimmedName, trimmedPath, platform);
    if (!result.ok) {
      setError(result.error);
      setStage("error");
      return;
    }
    onClose();
    // Backend zmienił `library.json`, nie stan frontendu. `loadLibrary()` jest no-op
    // po pierwszym ładowaniu, więc odczyt z dysku robi `refreshLibrary()`; oba
    // odświeżenia razem domykają siatkę i dock bez restartu i bez nowego skanu.
    await refreshLibrary();
    void refetchAllGames();
  };

  const missingName = name.trim() === "";
  const missingPath = exePath.trim() === "";
  const hint =
    missingName && missingPath
      ? t("addGame.hintBoth")
      : missingName
        ? t("addGame.hintName")
        : missingPath
          ? t("addGame.hintPath")
          : null;

  const fieldCls =
    "h-8 w-full min-w-0 rounded-md border border-line-strong bg-panel px-2.5 text-value text-ink " +
    "outline-none transition-colors placeholder:text-muted focus:border-accent " +
    "disabled:cursor-not-allowed disabled:opacity-50";
  const btnCls =
    "h-8 rounded-md border border-line-strong bg-panel px-2.5 text-value text-ink transition-colors " +
    "hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";
  const submitCls =
    "h-8 rounded-md border border-accent bg-panel px-2.5 text-value text-ink transition-colors " +
    "hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";

  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/60"
      onClick={requestClose}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={t("addGame.title")}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        className="w-[min(440px,calc(100%-16px))] rounded-xl border border-line bg-panel p-4 shadow-[0_18px_38px_rgb(0_0_0/0.55)] outline-none"
      >
        {/* Nagłówek: tytuł + zamknięcie */}
        <div className="flex items-center justify-between pl-0.5">
          <h2 className="m-0 truncate text-base font-semibold text-ink">{t("addGame.title")}</h2>
          <button
            type="button"
            onClick={requestClose}
            disabled={submitting}
            aria-label={t("addGame.close")}
            className="grid h-7 w-7 shrink-0 place-items-center rounded-md text-muted transition-colors hover:bg-control hover:text-ink disabled:cursor-not-allowed disabled:opacity-50"
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        <form
          className="mt-4 flex flex-col gap-4"
          onSubmit={(e) => {
            e.preventDefault();
            void submit();
          }}
        >
          {/* Nazwa */}
          <label className="flex flex-col gap-1">
            <span className="text-sm font-medium text-ink">{t("addGame.name")}</span>
            <input
              ref={nameRef}
              type="text"
              value={name}
              maxLength={120}
              onChange={(e) => setName(e.target.value)}
              placeholder={t("addGame.namePlaceholder")}
              className={fieldCls}
            />
          </label>

          {/* Ścieżka .exe + Przeglądaj… (pole edytowalne — ścieżkę można wkleić) */}
          <div className="flex flex-col gap-1">
            <span id="add-game-path-label" className="text-sm font-medium text-ink">
              {t("addGame.path")}
            </span>
            <div className="flex items-center gap-2">
              <input
                type="text"
                aria-labelledby="add-game-path-label"
                value={exePath}
                onChange={(e) => setExePath(e.target.value)}
                placeholder={t("addGame.pathPlaceholder")}
                className={fieldCls}
              />
              <button
                type="button"
                onClick={() => void browse()}
                disabled={browsing || submitting}
                className={`${btnCls} shrink-0`}
              >
                {t("settings.library.browse")}
              </button>
            </div>
          </div>

          {/* Platforma — domyślnie „Inne" */}
          <label className="flex flex-col gap-1">
            <span className="text-sm font-medium text-ink">{t("addGame.platform")}</span>
            <div className="relative">
              <select
                value={platform}
                onChange={(e) => setPlatform(e.target.value as PickerPlatform)}
                disabled={submitting}
                className={`${fieldCls} appearance-none pr-7`}
              >
                {PICKER_PLATFORMS.map((p) => (
                  <option key={p} value={p}>
                    {t(`settings.library.platform.${p}`)}
                  </option>
                ))}
              </select>
              <ChevronIcon className="pointer-events-none absolute right-[11px] top-1/2 h-3 w-3 -translate-y-1/2 rotate-90 text-muted" />
            </div>
          </label>

          {/* Podpowiedź (nie walidacja): puste pola. Twarda walidacja = backend. */}
          {hint && (
            <p aria-live="polite" className="m-0 text-hint leading-[1.4] text-muted">
              {hint}
            </p>
          )}

          <div className="flex justify-end gap-2">
            <button type="button" onClick={requestClose} disabled={submitting} className={btnCls}>
              {t("addGame.cancel")}
            </button>
            <button
              type="submit"
              disabled={submitting || missingName || missingPath}
              className={submitCls}
            >
              {submitting ? t("addGame.submitting") : t("addGame.submit")}
            </button>
          </div>

          {/* Błąd backendu (po polsku) — pod formularzem, nigdy w alercie. */}
          {error && (
            <p role="alert" className="m-0 text-status leading-[1.4] text-danger">
              {error}
            </p>
          )}
        </form>
      </div>
    </div>
  );
}
