/**
 * Dialog potwierdzenia „Usuń grę" (tylko wpisy własne, `custom:`) — otwierany
 * z `GameContextMenu`.
 *
 * Wzorzec modala skopiowany z `AddGameDialog`/`ArtworkDialog` (brak współdzielonego
 * `Modal`): overlay `fixed inset-0 z-50 bg-black/60`, `role="dialog"` + `aria-modal`,
 * Esc / klik w tło zamykają, Tab krąży w panelu, fokus startowy na „Anuluj"
 * (destrukcyjne potwierdzenie nie dostaje fokusu, więc Enter nie usuwa przez pomyłkę).
 *
 * Renderowany jako overlay wewnątrz menu (`keepOpen`) — menu zostaje zamontowane pod
 * modalem; Esc obsługuje ten dialog, a menu ma wtedy własne zamykanie zablokowane.
 *
 * Usuwany jest wyłącznie wpis z `library.json` (`remove_custom_game`) — gra nie jest
 * odinstalowywana. Błąd backendu **zostaje w dialogu** (`role="alert"`, `text-danger`),
 * dialog się nie zamyka; sukces odświeża bibliotekę/listę gier i zamyka menu.
 */
import { useEffect, useRef, useState } from "react";
import { removeCustomGame } from "../lib/api";
import { clearDominantColor } from "../lib/dominantColor";
import { refetchAllGames, refreshLibrary } from "../lib/library";
import { t } from "../lib/i18n";
import { forgetGameArt } from "../lib/useGameArt";
import { gameIconColorKey } from "../lib/useGameCover";

interface RemoveGameDialogProps {
  game: { id: string; name: string; platform?: string; exePath?: string };
  /** Zamknięcie dialogu (Anuluj / Esc / tło / ×). Menu zostaje otwarte. */
  onClose: () => void;
  /** Po udanym usunięciu — menu kontekstowe zamyka się razem z dialogiem. */
  onRemoved?: () => void;
}

type Stage = "idle" | "submitting" | "error";

export default function RemoveGameDialog({ game, onClose, onRemoved }: RemoveGameDialogProps) {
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
    const result = await removeCustomGame(game.id);
    if (!result.ok) {
      setError(result.error?.trim() || t("removeDialog.error"));
      setStage("error");
      return;
    }
    // Sprzątamy modułowe cache grafiki i koloru ikony usuniętej gry
    // (zarówno klucz ścieżki `.exe`, jak i fallback platforma:id).
    forgetGameArt(game.platform, game.id);
    clearDominantColor(gameIconColorKey(game));
    await refreshLibrary();
    void refetchAllGames();
    onRemoved?.();
    onClose();
  };

  const btnCls =
    "h-8 rounded-md border border-line-strong bg-panel px-2.5 text-value text-ink transition-colors " +
    "hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";
  const dangerCls =
    "h-8 rounded-md border border-danger bg-panel px-2.5 text-value text-danger transition-colors " +
    "hover:bg-danger/15 disabled:cursor-not-allowed disabled:opacity-50";

  // `z-[60]`, nie `z-50`: dialog jest dzieckiem menu kontekstowego, które też ma
  // `z-50` — przy równej wartości menu zostawało nad przyciemnieniem.
  return (
    <div
      className="fixed inset-0 z-[60] grid place-items-center bg-black/60"
      onClick={requestClose}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={t("removeDialog.title")}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        className="w-[min(440px,calc(100%-16px))] rounded-xl border border-line bg-panel p-4 shadow-[0_18px_38px_rgb(0_0_0/0.55)] outline-none"
      >
        <h2 className="m-0 text-base font-semibold text-ink">{t("removeDialog.title")}</h2>

        <p className="mt-4 text-sm leading-[1.5] text-ink">
          {t("removeDialog.question", { name: game.name })}
        </p>
        <p className="mt-1.5 text-hint leading-[1.4] text-muted">{t("removeDialog.note")}</p>

        {error && (
          <p role="alert" className="m-0 mt-3 text-status leading-[1.4] text-danger">
            {error}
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
            {t("removeDialog.cancel")}
          </button>
          <button type="button" onClick={() => void submit()} disabled={submitting} className={dangerCls}>
            {t("removeDialog.confirm")}
          </button>
        </div>
      </div>
    </div>
  );
}
