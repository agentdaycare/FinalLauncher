import { useEffect, useRef, useState, type DragEvent } from "react";
import type { SteamAccount } from "../data/mock";
import { t } from "../lib/i18n";
import { MAX_PINNED_STEAM_ACCOUNTS, useSettings } from "../lib/settings";
import SteamAvatar from "./SteamAvatar";

interface Props {
  /** Konta z `loginusers.vdf` (ta sama lista co w karcie). */
  accounts: SteamAccount[];
  onClose: () => void;
}

/** Modal kont Steam: przypięte w kolejności (limit 6) + pełna lista do przypięcia.
 *  Kolejność: wyłącznie przeciągnięcie wiersza (uchwyt kropek) na inne miejsce —
 *  przeciągnięty wiersz blednie, cel dostaje `border-accent`; upuszczenie na siebie
 *  nic nie zmienia, a na puste miejsce / koniec listy przenosi na koniec.
 *  Zapisy przez `setPinnedSteamAccounts`. Samo przełączanie konta zostaje na liście karty. */
export default function SteamAccountsDialog({ accounts, onClose }: Props) {
  const { settings, setPinnedSteamAccounts, togglePinnedSteamAccount } = useSettings();
  const pinnedIds = settings.pinnedSteamAccounts;
  // Id przeciąganego wiersza i indeks celu (wyróżnienie miejsca upuszczenia).
  const [dragId, setDragId] = useState<string | null>(null);
  const [overIndex, setOverIndex] = useState<number | null>(null);
  const panelRef = useRef<HTMLDivElement | null>(null);

  const limitReached = pinnedIds.length >= MAX_PINNED_STEAM_ACCOUNTS;
  const byId = new Map(accounts.map((a) => [a.id, a]));
  const pinned = pinnedIds
    .map((id) => byId.get(id))
    .filter((a): a is SteamAccount => a !== undefined)
    .slice(0, MAX_PINNED_STEAM_ACCOUNTS);

  // Esc zamyka modal; Tab krąży wewnątrz panelu, po zamknięciu fokus wraca do zębatki karty.
  useEffect(() => {
    const panel = panelRef.current;
    const previous = document.activeElement as HTMLElement | null;
    panel?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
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

  /** Przeciągnięcie: wyjęcie `fromId` i wstawienie pod indeks `toIndex` (po usunięciu). */
  const moveTo = (fromId: string, toIndex: number) => {
    const from = pinnedIds.indexOf(fromId);
    if (from < 0 || from === toIndex) return;
    const next = [...pinnedIds];
    next.splice(from, 1);
    next.splice(Math.min(toIndex, next.length), 0, fromId);
    setPinnedSteamAccounts(next);
  };

  const startDrag = (e: DragEvent<HTMLElement>, id: string) => {
    e.dataTransfer.setData("text/plain", id);
    e.dataTransfer.effectAllowed = "move";
    setDragId(id);
  };

  /** Cel upuszczenia: `index` wiersza/miejsca; brak `index` = tło listy (koniec kolejności). */
  const dropTarget = (e: DragEvent<HTMLElement>, index?: number) => {
    e.preventDefault();
    e.stopPropagation();
    const fromId = dragId ?? e.dataTransfer.getData("text/plain");
    moveTo(fromId, index === undefined ? pinnedIds.length - 1 : index);
    setDragId(null);
    setOverIndex(null);
  };

  const dragOverTarget = (e: DragEvent<HTMLElement>, index?: number) => {
    if (!dragId) return;
    e.preventDefault();
    e.stopPropagation();
    e.dataTransfer.dropEffect = "move";
    setOverIndex(index === undefined ? null : index);
  };

  const clearDrag = () => {
    setDragId(null);
    setOverIndex(null);
  };

  const textBtnCls =
    "flex-shrink-0 rounded-md px-1.5 py-1 text-hint text-muted hover:bg-control hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-1 focus-visible:outline-accent disabled:cursor-not-allowed disabled:opacity-40";

  /** Wiersz tożsamości konta (awatar + nazwa + persona) — wspólny dla obu sekcji. */
  const identity = (acc: SteamAccount) => {
    const persona = acc.persona && acc.persona !== acc.name ? acc.persona : null;
    return (
      <>
        <SteamAvatar id={acc.id} name={acc.name} />
        <span className="flex min-w-0 flex-1 flex-col leading-[1.2]">
          <span className="truncate text-value font-semibold text-ink">{acc.name}</span>
          {persona && <span className="truncate text-hint text-muted">{persona}</span>}
        </span>
      </>
    );
  };

  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/60"
      onClick={onClose}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={t("steam.accountsTitle")}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        className={
          "max-h-[86vh] w-[min(420px,calc(100%-16px))] overflow-y-auto scroll-thin bg-panel p-4 shadow-[0_18px_38px_rgb(0_0_0/0.55)] outline-none v2-sq-md border border-white/10"
        }
      >
        {/* Nagłówek */}
        <div className="flex items-center justify-between pl-0.5">
          <h2 className="m-0 truncate text-base font-semibold text-ink">
            {t("steam.accountsTitle")}
          </h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("artDialog.close")}
            className="grid h-7 w-7 shrink-0 place-items-center rounded-md text-muted hover:bg-control hover:text-ink"
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        {/* Sekcja: przypięte — stałe 6 miejsc, kolejność = kolejność wierszy karty.
            Przeciąganie wiersza; tło listy (`ul`) = upuszczenie na koniec. */}
        <section className="mt-4 flex flex-col gap-1">
          <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("steam.pinned")}
          </h3>
          <ul
            className="m-0 flex list-none flex-col gap-1 p-0"
            onDragOver={(e) => dragOverTarget(e)}
            onDrop={(e) => dropTarget(e)}
          >
            {Array.from({ length: MAX_PINNED_STEAM_ACCOUNTS }, (_, i) => {
              const acc = pinned[i];
              if (!acc) {
                return (
                  <li
                    key={`empty-${i}`}
                    aria-hidden="true"
                    onDragOver={(e) => {
                      if (!dragId) return;
                      e.preventDefault();
                      e.stopPropagation();
                      e.dataTransfer.dropEffect = "move";
                      setOverIndex(i);
                    }}
                    onDrop={(e) => dropTarget(e, i)}
                    className={
                      "h-8 rounded-md border border-dashed " +
                      (overIndex === i && dragId
                        ? "border-accent bg-control opacity-100"
                        : "border-line opacity-60")
                    }
                  />
                );
              }
              const isTarget = overIndex === i && dragId !== null && dragId !== acc.id;
              return (
                <li
                  key={acc.id}
                  draggable
                  onDragStart={(e) => startDrag(e, acc.id)}
                  onDragOver={(e) => dragOverTarget(e, i)}
                  onDragLeave={() => setOverIndex((cur) => (cur === i ? null : cur))}
                  onDrop={(e) => dropTarget(e, i)}
                  onDragEnd={clearDrag}
                  className={
                      // Wiersz min. 32 px (`min-h-8`), padding 8 px, odstęp 8 px — ten sam rytm
                      // co lista kont w karcie B (`SteamSwitcher`) i wiersz „wszystkie konta".
                      "flex min-h-8 min-w-0 items-center gap-2 rounded-md border px-2 transition-colors " +
                    (isTarget
                      ? "border-accent bg-control"
                      : "border-transparent hover:border-line-strong") +
                    (dragId === acc.id ? " opacity-50" : "")
                  }
                >
                  {/* Uchwyt przeciągania: cały wiersz jest `draggable`, kropki tylko sygnalizują */}
                  <svg
                    viewBox="0 0 6 12"
                    className="h-3 w-[6px] flex-shrink-0 cursor-grab text-muted active:cursor-grabbing"
                    aria-hidden="true"
                  >
                    <g fill="currentColor">
                      <circle cx="1.5" cy="2" r="1" />
                      <circle cx="4.5" cy="2" r="1" />
                      <circle cx="1.5" cy="6" r="1" />
                      <circle cx="4.5" cy="6" r="1" />
                      <circle cx="1.5" cy="10" r="1" />
                      <circle cx="4.5" cy="10" r="1" />
                    </g>
                  </svg>
                  {identity(acc)}
                  <button
                    type="button"
                    onClick={() => togglePinnedSteamAccount(acc.id)}
                    className={textBtnCls}
                  >
                    {t("steam.unpin")}
                  </button>
                </li>
              );
            })}
          </ul>
        </section>

        {/* Sekcja: wszystkie konta z `loginusers.vdf` */}
        <section className="mt-4 flex flex-col gap-1">
          <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("steam.allAccounts")}
          </h3>
          <ul className="m-0 flex list-none flex-col gap-1 p-0">
            {accounts.map((acc) => {
              const isPinned = pinnedIds.includes(acc.id);
              return (
                <li key={acc.id} className="flex min-h-8 min-w-0 items-center gap-2 rounded-md px-2">
                  {identity(acc)}
                  <button
                    type="button"
                    onClick={() => togglePinnedSteamAccount(acc.id)}
                    disabled={!isPinned && limitReached}
                    aria-pressed={isPinned}
                    className={
                      textBtnCls + (isPinned ? " text-accent hover:text-accent" : "")
                    }
                  >
                    {isPinned ? t("steam.unpin") : t("steam.pin")}
                  </button>
                </li>
              );
            })}
          </ul>
          {limitReached && (
            <p className="m-0 pl-0.5 text-hint leading-[1.4] text-muted">{t("steam.pinLimit")}</p>
          )}
        </section>
      </div>
    </div>
  );
}
