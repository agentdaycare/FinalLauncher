/**
 * Statyczny podgląd kapsuły docka w ustawieniach (zakładka „Dock").
 * Rysuje schemat w jednostkach kapsuły (`viewBox`), więc skaluje się bez pomiaru
 * DOM: długość rośnie z `slots` tym samym krokiem kafla, co `extraLong` w docku,
 * a podpis pokazuje rozmiar renderowany (jednostki × skala **efektywna** z
 * `dock_preview_scale`, a bez backendu `dockScale/160`).
 * Rysunek jest zawsze poziomy i niski (etap 14): przy krawędzi lewej/prawej
 * podpis dalej podaje `wys × szer`, ale schemat nie obraca się do 360-px pionu,
 * żeby opcje pod podglądem zostały widoczne bez przewijania.
 */
import { GAP_PX, STRIP_PAD_PX, TILE_STEP_PX, countSlots } from "../lib/dockCarousel";
import type { DockEdge } from "../lib/settings";
import { useEffect, useState } from "react";
import { t, useLang } from "../lib/i18n";
import { dockPreviewScale } from "../lib/api";
import { hasTauri } from "../lib/tauri";

/** Baza kapsuły poziomej — te same wartości co `DOCK_BASE_W/H` w `Dock.tsx`. */
const BASE_LONG = 924;
const THICK = 116;
/** Chrom kapsuły bez taśmy (padding 32 + uchwyt 66 + strzałki 88 + separator 33 + akcje 184),
 *  po zmianie targetów 24 px w S5a. Pilnowane adnotacją w `docs/DESIGN.md`. */
const CHROME_PX = 371;
/** Ile kafli mieści baza — dalej kapsuła rośnie całymi krokami kafla. */
const BASE_SLOTS = countSlots(BASE_LONG - CHROME_PX - STRIP_PAD_PX * 2);

/** Długi bok kapsuły dla `slots` (sufit `extraLong`, bez skrócenia biblioteki). */
export function capsuleLongForSlots(slots: number): number {
  return BASE_LONG + Math.max(0, slots - BASE_SLOTS) * TILE_STEP_PX;
}

const PAD = 16;
const GRIP_W = 58;
const GRIP_GAP = 8;
const ARROW_W = 32;
const ARROW_GAP = 8;
const SEP_GAP = 16;
const ACTION_W = 48;
const ACTION_GAP = 20;
const TILE = 86;

export default function DockCapsulePreview({
  slots,
  dockScale,
  edge,
  dockVertical,
}: {
  slots: number;
  dockScale: number;
  edge: DockEdge;
  /** Zapisane `dock_vertical` (backend) — autorytatywne tylko przy `floating`. */
  dockVertical?: boolean;
}) {
  useLang();
  const long = capsuleLongForSlots(slots);
  const kConfigured = dockScale / 160;
  const [effective, setEffective] = useState<number | null>(null);
  // Ta sama reguła co `Dock.tsx` (`settingsVertical`) i Rust po S5b: przyklejone
  // boki są pionowe z definicji, `floating` bierze zapisane `dock_vertical`,
  // a bez niego — kształt okna (stara instalacja bez klucza).
  const [windowVertical, setWindowVertical] = useState(
    () => window.innerHeight > window.innerWidth,
  );
  useEffect(() => {
    const measure = () => setWindowVertical(window.innerHeight > window.innerWidth);
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  }, []);
  const vertical =
    edge === "floating"
      ? (dockVertical ?? windowVertical)
      : edge === "left" || edge === "right";

  // Skala efektywna z backendu (clamp do obszaru roboczego monitora docka) —
  // jedno źródło prawdy w Rustcie. Debounce, żeby ciągnięcie suwaka nie zalewało
  // invoke; błąd/brak Tauri zostawia `kConfigured` (podgląd działa jak wcześniej).
  useEffect(() => {
    if (!hasTauri()) {
      setEffective(null);
      return;
    }
    let cancelled = false;
    const timer = setTimeout(() => {
      dockPreviewScale(dockScale, long, edge, vertical)
        .then((value) => {
          if (!cancelled) setEffective(value);
        })
        .catch(() => {
          if (!cancelled) setEffective(null);
        });
    }, 120);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [dockScale, long, edge, vertical]);

  const k = effective ?? kConfigured;
  const clamped = effective !== null && effective < kConfigured - 0.002;
  const renderedW = Math.round(long * k);
  const renderedH = Math.round(THICK * k);

  const stripW = slots * TILE_STEP_PX - GAP_PX;
  const stripBox =
    long -
    PAD * 2 -
    GRIP_W -
    GRIP_GAP -
    (ARROW_W + ARROW_GAP * 2) -
    (ARROW_W + ARROW_GAP) -
    (SEP_GAP * 2 + 1) -
    (ACTION_W * 3 + ACTION_GAP * 2);
  const firstTileX = PAD + GRIP_W + GRIP_GAP + ARROW_W + ARROW_GAP + (stripBox - stripW) / 2;
  const actionsX = long - PAD - (ACTION_W * 3 + ACTION_GAP * 2);
  const tileY = (THICK - TILE) / 2;
  const dots = Array.from({ length: 6 }, (_, i) => 43 + i * 6);

  return (
    <div className="flex flex-col gap-1.5">
      <div className="flex items-baseline justify-between gap-2 pl-0.5">
        <span className="text-sm font-medium text-ink">
          {/* Schemat poglądowy — etykieta mówi wprost, że to podgląd, nie stan. */}
          {t("settings.dock.preview")}
        </span>
        <span className="text-xs tabular-nums text-muted">
          {/* Pion: `wys × szer` (długi bok to wysokość) — metryka bez zmian,
              sam rysunek jest zawsze poziomy (etap 14). */}
          {vertical ? `${renderedH} × ${renderedW} px` : `${renderedW} × ${renderedH} px`}
          {/* Clamp monitora obniżył skalę — podpis mówi, jaka jest efektywna
              (pct = skala × 160, jak `dock_scale` w configu). */}
          {clamped
            ? ` · ${t("settings.dock.previewEffective", { pct: Math.round(effective * 160) })}`
            : null}
        </span>
      </div>
      {/* Zawsze poziomo i nisko: `w-full` zamiast 360-px pionu, więc opcje pod
          podglądem (Krawędź / Przewijanie / Auto-pin) mieszczą się bez przewijania. */}
      <div className="w-full rounded-lg border border-line bg-panel-deep p-2">
        <svg
          viewBox={`0 0 ${long} ${THICK}`}
          className="block h-auto max-h-[140px] w-full"
          aria-hidden="true"
        >
          <g>
          <rect
            x={0.5}
            y={0.5}
            width={long - 1}
            height={THICK - 1}
            rx={32}
            fill="var(--color-panel)"
            stroke="var(--color-line-strong)"
            vectorEffect="non-scaling-stroke"
          />
          {/* Uchwyt: 2 × 6 kropek jak `GripDots` (korpus, nie kontrolka). */}
          {[26, 34].map((cx) =>
            dots.map((cy) => (
              <circle key={`${cx}-${cy}`} cx={cx} cy={cy} r={2.5} fill="var(--color-line-strong)" />
            )),
          )}
          {/* Strzałki przewijania — ten sam trójkąt co w docku, w swoim boksie. */}
          {[0, 1].map((i) => {
            const boxX =
              i === 0
                ? PAD + GRIP_W + GRIP_GAP + ARROW_GAP
                : firstTileX + stripW + ARROW_GAP;
            const cx = boxX + ARROW_W / 2;
            const d =
              i === 0
                ? `M${cx + 4.5} ${THICK / 2 - 7}l-9 7 9 7z`
                : `M${cx - 4.5} ${THICK / 2 - 7}l9 7-9 7z`;
            return <path key={i} d={d} fill="var(--color-muted)" />;
          })}
          {/* Taśma: `slots` kafli — długość kapsuły wynika z ich liczby. */}
          {Array.from({ length: slots }, (_, i) => (
            <rect
              key={i}
              x={firstTileX + i * TILE_STEP_PX}
              y={tileY}
              width={TILE}
              height={TILE}
              rx={10}
              fill="var(--color-panel-deep)"
              stroke="var(--color-line)"
              vectorEffect="non-scaling-stroke"
            />
          ))}
          {/* Separator akcji (84 px w osi prostopadłej). */}
          <rect
            x={long - PAD - ACTION_W * 3 - ACTION_GAP * 2 - SEP_GAP - 0.5}
            y={(THICK - 84) / 2}
            width={1}
            height={84}
            fill="var(--color-line-strong)"
          />
          {/* Grupa akcji: lupa / zębatka / siatka jako trzy targety 48 px. */}
          {[0, 1, 2].map((i) => (
            <rect
              key={i}
              x={actionsX + i * (ACTION_W + ACTION_GAP)}
              y={(THICK - ACTION_W) / 2}
              width={ACTION_W}
              height={ACTION_W}
              rx={8}
              fill="var(--color-control)"
            />
          ))}
          </g>
        </svg>
      </div>
    </div>
  );
}
