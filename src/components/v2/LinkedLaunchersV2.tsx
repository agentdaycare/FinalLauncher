/**
 * Karta C wariantu v2 — „Status połączonych launcherów" (DESIGN §10, Etap 2b).
 *
 * Logika wspólna z classic (`useLaunchers`): `list_launchers` + `launcher_icons_all`,
 * placeholder z mocka na pierwszy render, sortowanie, start launchera i błąd.
 * Wygląd v2: kafle 40 px w kwadracie superelipsy (`v2-sq-sm`, 10 px — mały kafel
 * nie jest „okrągły", a inset 16 px w karcie 12 px nie spełnia reguły
 * koncentrycznej), siatka **8 kolumn**
 * (`gap` 5 px), widoczne **3 rzędy** po 42 px (3×42 + 2×5 = 136 px wnętrza) —
 * powyżej 24 pozycji `scroll-quiet` przewija w pionie. Brakujące miejsca
 * dopełniają **puste, nieaktywne sloty** (do 24) — czysto prezentacyjne,
 * bez `button`, bez fokusu i bez kliku. Logotyp marki ma jedną wielkość `h-7 w-7`
 * (bez danych `.exe` też), wyśrodkowany w kaflu.
 * Zainstalowany launcher: pełny kolor marki (`opacity-100`); niezainstalowany:
 * powierzchnia `bg-panel-deep` z hairline `white/5` i ikona `grayscale opacity-40`,
 * ale slot zostaje
 * (żadnej pozycji nie wycinamy). Klik startuje launcher, aria-label jak w classic.
 * Podpowiedź to ciemny `LauncherTipV2` (portal) zamiast natywnego `title`
 * z białym systemowym dymkiem. Logo marek: `lib/launcherBrands.ts`.
 */
import { useState } from "react";
import { t, useLang } from "../../lib/i18n";
import { BRAND_ICONS } from "../../lib/launcherBrands";
import { useLaunchers } from "../../lib/useLaunchers";
import LauncherTipV2 from "./LauncherTipV2";

/** Docelowa liczba slotów siatki: 8 kolumn × 3 widoczne rzędy. */
const TOTAL_SLOTS = 24;

export default function LinkedLaunchersV2() {
  useLang();
  const { items, loading, failure, busyId, icons, launch } = useLaunchers();
  /** Kotwica + treść dymka; `null` = nic nie pokazujemy. */
  const [tip, setTip] = useState<{ anchor: HTMLElement; text: string } | null>(null);

  return (
    <article className="flex h-[190px] min-w-0 flex-col overflow-hidden v2-sq-md border border-edge bg-panel">
      <header className="flex shrink-0 items-center px-4 pb-2.5 pt-3">
        <h2 className="m-0 text-sm font-semibold leading-[1.2] text-ink">
          {t("main.launchersTitle")}
        </h2>
      </header>

      {failure === "load" ? (
        <p
          role="status"
          className="m-0 flex min-h-0 flex-1 items-center justify-center px-4 pb-3 text-center text-status text-danger"
        >
          {t("linked.loadError")}
        </p>
      ) : (
        /* 8 kolumn × 3 widoczne rzędy po 42 px (3×42 + 2×5 `gap` = 136 ≤ 137 px
           wnętrza karty). Kafel 40 px stoi w osi komórki ~42,9 px. Czwarty rząd
           startuje pod krawędzią i przewija się — bez przyciętej połówki kafla. */
        <div className="scroll-quiet mx-4 mb-3 min-h-0 flex-1 overflow-y-auto">
          <ul
            className="m-0 grid list-none auto-rows-[42px] grid-cols-8 gap-[5px] p-0"
            aria-label={t("linked.aria")}
            aria-busy={loading || undefined}
          >
            {items.map((l) => {
              const brandSrc = BRAND_ICONS[l.id];
              const dataUrl = icons[l.id];
              const tone = l.installed ? "opacity-100" : "grayscale opacity-40";
              const status = l.installed ? t("linked.statusInstalled") : t("linked.notInstalled");
              // Dymek rysuje `LauncherTipV2` (portal) — natywny `title` zostaje
              // usunięty, bo Windows malował nim biały systemowy dymek.
              const hint = l.installed
                ? l.name
                : `${l.name} — ${t("linked.notInstalledHint")}`;
              return (
                <li
                  key={l.id}
                  className="flex min-w-0 items-center justify-center"
                  onMouseEnter={(e) => setTip({ anchor: e.currentTarget, text: hint })}
                  onMouseLeave={() => setTip(null)}
                  onFocus={(e) => setTip({ anchor: e.currentTarget, text: hint })}
                  onBlur={() => setTip(null)}
                >
                  <button
                    type="button"
                    disabled={!l.installed || busyId !== null}
                    aria-disabled={!l.installed || undefined}
                    aria-label={`${l.name} — ${status}`}
                    onClick={() => launch(l.id)}
                    className={
                      "relative grid h-10 w-10 place-items-center v2-sq-sm border transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white/60 disabled:pointer-events-none " +
                      (l.installed
                        ? "border-white/10 bg-white/10 enabled:hover:border-white/25 enabled:hover:bg-white/15"
                        : "cursor-default border-white/5 bg-panel-deep")
                    }
                  >
                    {/* Ikona: zainstalowany = pełny kolor marki; niezainstalowany
                        = skala szarości + niska opacity (bez `blur`). */}
                    {brandSrc ? (
                      <img
                        src={brandSrc}
                        alt=""
                        aria-hidden="true"
                        draggable={false}
                        className={"h-7 w-7 object-contain " + tone}
                      />
                    ) : dataUrl ? (
                      <img
                        src={dataUrl}
                        alt=""
                        aria-hidden="true"
                        draggable={false}
                        className={"h-7 w-7 object-contain " + tone}
                      />
                    ) : (
                      <span
                        aria-hidden="true"
                        className={"text-value font-semibold leading-none text-ink " + tone}
                      >
                        {l.name.slice(0, 1).toUpperCase()}
                      </span>
                    )}
                  </button>
                </li>
              );
            })}
            {/* Puste sloty: dopełnienie siatki do 8×3 = 24. Tylko prezentacja —
                `span` zamiast `button`, `aria-hidden`, brak fokusu i kliku. */}
            {Array.from({ length: Math.max(0, TOTAL_SLOTS - items.length) }, (_, i) => (
              <li
                key={`empty-${i}`}
                aria-hidden="true"
                className="flex min-w-0 items-center justify-center"
              >
                <span className="h-10 w-10 v2-sq-sm border border-white/5 bg-panel-deep/60" />
              </li>
            ))}
          </ul>
        </div>
      )}

      {failure === "launch" && (
        <p role="status" aria-live="polite" className="m-0 shrink-0 px-4 pb-2 text-center text-status text-danger">
          {t("linked.launchError")}
        </p>
      )}

      {/* Portal do `body`: karta ma `overflow-hidden`, więc dymek musi żyć poza nią. */}
      <LauncherTipV2 text={tip?.text ?? null} anchor={tip?.anchor ?? null} />
    </article>
  );
}
