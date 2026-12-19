/**
 * Karta B wariantu v2 — „Przełącznik kont Steam" (DESIGN §10, Etap 2b).
 *
 * Logika jest wspólna z classic (`useSteamAccounts`): pobranie kont, przypięcia,
 * przełączanie z blokadą. Ten plik odpowiada wyłącznie za wygląd: nagłówek karty
 * z ołówkiem (wejście do `SteamAccountsDialog` — te same propsy co classic),
 * siatka **2 kolumny**, widoczne **2 rzędy** po 62 px (resztę przewija
 * `scroll-quiet`), kafelek = awatar 34 px + login + persona. Aktywne konto znaczy
 * wiersz `border-white/30 bg-white/12` i kropka `bg-success` 8 px na awatarze —
 * bez żółtego pierścienia i bez `CheckIcon` (chrom v2 jest neutralny,
 * `white/10`–`white/30`).
 *
 * Wolne miejsca (do limitu 6 przypięć) zostają pustymi ramkami, jak w classic —
 * dodawanie kont żyje w modalu pod ołówkiem.
 */
import { t, useLang } from "../../lib/i18n";
import { MAX_PINNED_STEAM_ACCOUNTS } from "../../lib/settings";
import { useSteamAccounts } from "../../lib/useSteamAccounts";
import { PencilIcon } from "../icons";
import SteamAccountsDialog from "../SteamAccountsDialog";
import SteamAvatar from "../SteamAvatar";
import { Tooltip } from "../Tooltip";

interface SteamSwitcherV2Props {
  /** Modal przypinania kont otwarty (stan trzyma `MainWindowV2`, jak classic). */
  accountsDialogOpen: boolean;
  /** Ołówek w nagłówku karty — wejście do modala. */
  onManageAccounts: () => void;
  onCloseAccountsDialog: () => void;
}

export default function SteamSwitcherV2({
  accountsDialogOpen,
  onManageAccounts,
  onCloseAccountsDialog,
}: SteamSwitcherV2Props) {
  useLang();
  const { accounts, pinned, selectedId, switching, select, noAccounts } = useSteamAccounts();

  return (
    <article className="flex h-[190px] min-w-0 flex-col overflow-hidden v2-sq-md border border-edge bg-panel">
      <header className="flex shrink-0 items-center justify-between gap-2 px-4 pb-2.5 pt-3">
        <h2 className="m-0 text-sm font-semibold leading-[1.2] text-ink">
          {t("main.steamSwitcherTitle")}
        </h2>
        <Tooltip content={t("steam.manageAccounts")}>
          <button
            type="button"
            onClick={onManageAccounts}
            aria-haspopup="dialog"
            aria-label={t("steam.manageAccounts")}
            className="-m-1 grid shrink-0 place-items-center v2-sq-xs p-1 text-muted transition-colors hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white/60"
          >
            <PencilIcon className="h-4 w-4" />
          </button>
        </Tooltip>
      </header>

      {noAccounts ? (
        <div className="mx-4 mb-3 flex min-h-0 flex-1 items-center justify-center v2-sq-sm bg-panel-deep px-3 text-center text-xs text-muted">
          {t("steam.noAccounts")}
        </div>
      ) : (
        <div className="scroll-quiet mx-4 mb-3 min-h-0 flex-1 overflow-y-auto">
          {pinned.length === 0 ? (
            <div className="flex h-full items-center justify-center px-3 text-center text-hint leading-[1.4] text-muted">
              {t("steam.noPinned")}
            </div>
          ) : (
            /* 2 kolumny × 2 widoczne rzędy. Wysokość rzędu dyktuje `auto-rows-[62px]`
               (nie `1fr`): `ul` jest blokowym dzieckiem kontenera scrolla → `height:auto`,
               więc `1fr` liczyłoby się z treści, nie z 137 px wnętrza karty.
               2×62 + 8 `gap-2` = 132 ≤ 137 — trzeci rząd startuje pod krawędzią
               (bez przyciętej połówki) i przewija się w pionie. */
            <ul className="m-0 grid list-none auto-rows-[62px] grid-cols-2 gap-2 p-0">
              {pinned.map((acc) => {
                const active = acc.id === selectedId;
                const persona = acc.persona && acc.persona !== acc.name ? acc.persona : null;
                return (
                  <li key={acc.id} className="min-w-0">
                    <Tooltip content={acc.name} describe>
                      <button
                        type="button"
                        disabled={switching}
                        onClick={() => select(acc.id)}
                        aria-pressed={active}
                        className={
                          "flex h-full min-h-0 w-full min-w-0 items-center gap-3 v2-sq-sm border px-2.5 py-1.5 text-left transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white/60 disabled:opacity-60 " +
                          (active
                            ? "border-white/30 bg-white/12 enabled:hover:bg-white/15"
                            : "border-white/10 bg-white/5 enabled:hover:border-white/20 enabled:hover:bg-white/10")
                        }
                      >
                        <span className="relative shrink-0">
                          <SteamAvatar id={acc.id} name={acc.name} size={34} className="v2-sq-xs" />
                          {/* Znacznik aktywnego konta: kropka 8 px na narożniku awatara
                              z 2 px obwódką w kolorze karty (czysta kropka, bez pierścienia
                              wokół kafla). */}
                          {active && (
                            <span
                              aria-hidden="true"
                              className="absolute -bottom-0.5 -right-0.5 h-2 w-2 rounded-full bg-success ring-2 ring-panel"
                            />
                          )}
                        </span>
                        <span className="flex min-w-0 flex-1 flex-col leading-[1.25]">
                          <span className="truncate text-sm font-semibold text-ink">
                            {acc.name}
                          </span>
                          <span className="truncate text-xs text-muted">
                            {persona ?? (active ? t("steam.statusLoggedIn") : t("steam.statusRelogin"))}
                          </span>
                        </span>
                      </button>
                    </Tooltip>
                  </li>
                );
              })}
              {/* Dopełnienie do 6 miejsc: puste ramki, nie akcje (`aria-hidden`). */}
              {Array.from(
                { length: Math.max(0, MAX_PINNED_STEAM_ACCOUNTS - pinned.length) },
                (_, i) => (
                  <li key={`empty-${i}`} aria-hidden="true" className="min-w-0">
                    <div className="h-full v2-sq-sm border border-white/5 bg-panel-deep" />
                  </li>
                ),
              )}
            </ul>
          )}
        </div>
      )}

      {accountsDialogOpen && !noAccounts && (
        <SteamAccountsDialog accounts={accounts} onClose={onCloseAccountsDialog} />
      )}
    </article>
  );
}
