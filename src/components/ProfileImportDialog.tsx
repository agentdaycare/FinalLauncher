/**
 * Dialog trybu importu profilu `.flprofile` — otwierany z `SettingsDialog`
 * (sekcja SYSTEM) po wybraniu pliku natywnym `open`.
 *
 * Wzorzec modala skopiowany z `AddGameDialog`/`RemoveGameDialog` (brak współdzielonego
 * `Modal`): overlay `fixed inset-0 z-50 bg-black/60`, `role="dialog"` + `aria-modal`,
 * Esc / klik w tło zamykają, Tab krąży w panelu, fokus startowy na „Anuluj".
 *
 * Radio trybu to lokalna kopia wiersza z `SettingsDialog` (`ModeChoice` niżej) —
 * ten sam wygląd co w sekcjach ustawień, ale bez importu z `SettingsDialog`
 * (import z rodzica tworzył cykl); geometria kropki wspólna przez `RadioDot`.
 * Przy „Zastąp" dochodzi linia ostrzeżenia
 * (`text-accent` — token ostrzeżenia w tym UI) i przycisk potwierdzenia w wariancie
 * niszczącym (`border-danger text-danger`, jak „Usuń" w `RemoveGameDialog`).
 *
 * Import wykonuje rodzic (`SettingsDialog.runImportProfile`): backend, odświeżenie
 * biblioteki i raport do wiersza. Błąd backendu **zostaje w dialogu** (`role="alert"`,
 * `text-danger`), dialog się nie zamyka.
 */
import { useEffect, useRef, useState } from "react";
import type { ProfileImportMode } from "../lib/api";
import { t } from "../lib/i18n";
import RadioDot from "./RadioDot";
import { Tooltip } from "./Tooltip";

/** Wiersz wyboru trybu — kopia markupu `ModeOption` z `SettingsDialog`. */
function ModeChoice({
  name,
  value,
  label,
  hint,
  checked,
  onSelect,
}: {
  name: string;
  value: string;
  label: string;
  hint?: string;
  checked: boolean;
  onSelect: () => void;
}) {
  return (
    <label
      className={
        "flex cursor-pointer gap-3 rounded-lg border p-3 transition-colors " +
        (checked
          ? "border-accent bg-panel-deep"
          : "border-line-strong hover:border-line-strong hover:bg-panel-deep")
      }
    >
      <input
        type="radio"
        name={name}
        value={value}
        checked={checked}
        onChange={onSelect}
        aria-label={label}
        className="peer sr-only"
      />
      <RadioDot checked={checked} />
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex items-center gap-1.5 text-sm font-medium text-ink">{label}</span>
        {hint && <span className="text-xs leading-[1.4] text-muted">{hint}</span>}
      </span>
    </label>
  );
}

interface ProfileImportDialogProps {
  /** Ścieżka wybrana natywnym `open` (`*.flprofile`). */
  path: string;
  /** Zamknięcie bez importu (Anuluj / Esc / tło / ×). */
  onClose: () => void;
  /** Import wg wybranego trybu — robi go `SettingsDialog` (backend + odświeżenie
   *  biblioteki); odrzucony `Promise` zostaje w tym dialogu jako błąd. */
  onSubmit: (mode: ProfileImportMode) => Promise<void>;
}

type Stage = "idle" | "submitting" | "error";

export default function ProfileImportDialog({ path, onClose, onSubmit }: ProfileImportDialogProps) {
  const [mode, setMode] = useState<ProfileImportMode>("merge");
  const [stage, setStage] = useState<Stage>("idle");
  const [error, setError] = useState<string | null>(null);
  const panelRef = useRef<HTMLDivElement | null>(null);
  const cancelRef = useRef<HTMLButtonElement | null>(null);
  const submitting = stage === "submitting";
  // Lustro `submitting` dla listenera Esc (bez re-subskrypcji, która odbierałaby fokus).
  const submittingRef = useRef(submitting);
  submittingRef.current = submitting;

  const requestClose = () => {
    if (!submitting) onClose();
  };

  // Esc zamyka; Tab krąży wewnątrz panelu; po zamknięciu fokus wraca tam, gdzie był.
  useEffect(() => {
    const panel = panelRef.current;
    const previous = document.activeElement as HTMLElement | null;
    cancelRef.current?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        if (!submittingRef.current) onClose();
        return;
      }
      if (e.key !== "Tab" || !panel) return;
      const focusable = panel.querySelectorAll<HTMLElement>(
        'button:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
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

  const submit = async () => {
    if (submitting) return;
    setStage("submitting");
    setError(null);
    try {
      // Import, odświeżenie biblioteki i raport robi rodzic; tu tylko UI i zamknięcie.
      await onSubmit(mode);
      onClose();
    } catch (err) {
      console.warn("[settings] import_profile failed:", err);
      setError(err instanceof Error ? err.message : String(err));
      setStage("error");
    }
  };

  const fileName = path.split(/[\\/]/).pop() ?? path;
  const btnCls =
    "h-8 rounded-md border border-line-strong bg-panel px-2.5 text-value text-ink transition-colors " +
    "hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";
  const confirmCls =
    mode === "replace"
      ? "h-8 rounded-md border border-danger bg-panel px-2.5 text-value text-danger transition-colors " +
        "hover:bg-danger/15 disabled:cursor-not-allowed disabled:opacity-50"
      : "h-8 rounded-md border border-accent bg-panel px-2.5 text-value text-ink transition-colors " +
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
        aria-label={t("settings.system.profileImportTitle")}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        className={
          "w-[min(440px,calc(100%-16px))] bg-panel p-4 shadow-[0_18px_38px_rgb(0_0_0/0.55)] outline-none v2-sq-md border border-white/10"
        }
      >
        <h2 className="m-0 truncate text-base font-semibold text-ink">
          {t("settings.system.profileImportTitle")}
        </h2>
        {/* Wybrany plik — sama nazwa, pełna ścieżka w `title`. */}
        <Tooltip content={path} variant="multiline" describe>
          <p className="mt-1 truncate text-hint leading-[1.4] text-muted">
            {fileName}
          </p>
        </Tooltip>

        <div className="mt-4 flex flex-col gap-2">
          <ModeChoice
            name="profile-import-mode"
            value="merge"
            label={t("settings.system.profileImportMerge")}
            hint={t("settings.system.profileImportMergeHint")}
            checked={mode === "merge"}
            onSelect={() => setMode("merge")}
          />
          <ModeChoice
            name="profile-import-mode"
            value="replace"
            label={t("settings.system.profileImportReplace")}
            hint={t("settings.system.profileImportReplaceHint")}
            checked={mode === "replace"}
            onSelect={() => setMode("replace")}
          />
        </div>

        {mode === "replace" && (
          <p className="mt-3 text-hint leading-[1.4] text-accent">
            {t("settings.system.profileImportWarning")}
          </p>
        )}

        {error && (
          <p role="alert" className="m-0 mt-3 text-status leading-[1.4] text-danger">
            {t("settings.system.profileImportError")}
            <span className="sr-only">
              {error}
            </span>
          </p>
        )}

        <div className="mt-5 flex justify-end gap-2">
          <button
            ref={cancelRef}
            type="button"
            onClick={requestClose}
            disabled={submitting}
            className={btnCls}
          >
            {t("settings.system.profileImportCancel")}
          </button>
          <button type="button" onClick={() => void submit()} disabled={submitting} className={confirmCls}>
            {submitting
              ? t("settings.system.profileImportBusy")
              : t("settings.system.profileImportConfirm")}
          </button>
        </div>
      </div>
    </div>
  );
}
