import { AlertIcon, PlayIcon } from "./icons";
import { Tooltip } from "./Tooltip";

/**
 * Nakładka hovera kafla — jedno źródło dla siatki (`CoverTile`, kafel 208×97)
 * i „Ostatnio grane" (`QuickLaunch`, kadr ~279×130). Nie zna konkretnego kafla:
 * wchodzi jako dziecko owijki z klasą `group` (`absolute inset-0`), a wywołuje
 * ten sam callback co klik w kafelek (`onPlay`).
 *
 * Reguły (DESIGN §1, §3, §5):
 * - ciemna półprzezroczysta warstwa + subtelny `backdrop-blur-[2px]`,
 * - wyśrodkowany przycisk `▶ Graj` (jasny tekst na ciemnym, hairline border) —
 *   zawsze w osi X i Y kafla, niezależnie od pozostałej zawartości nakładki,
 * - wariant `repair` (gra własna bez pliku): ten sam przycisk z ikoną ostrzeżenia
 *   (`AlertIcon`, `text-accent` = token warning §1.2) i etykietą z propa; klik
 *   otwiera wybór `.exe` zamiast startu — reszta kafla bez zmian,
 * - ikona launchera w narożniku — tylko na hoverze/fokusie: badge z tłem
 *   (`bg-black/45`) i hairline `border-edge`; rozmiar z propa `size`
 *   (`md` = 24 px / glif 18 px, `lg` = 32 px / glif 24 px). Glif wypełnia kwadrat
 *   badge'a (`p-[3px]` / `p-1`), więc odstęp od każdej krawędzi jest równy,
 * - widoczność: `group-hover` + `group-focus-visible` (dostępność z klawiatury),
 * - warstwa tła `pointer-events-none` (klik poza przyciskiem należy do kafla).
 *
 * Propy wariantowe (wszystkie domyślne = dotychczasowy wygląd classic, więc
 * `CoverTile` i `QuickLaunch` nie zmieniają się ani o piksel):
 * - `blur` (default `true`): `false` zdejmuje `backdrop-blur-[2px]` i ściemnia
 *   warstwę do `bg-black/30` — v2 nie używa `backdrop-filter`,
 * - `showLauncherBadge` (default `true`): `false` nie renderuje badge'a w prawym
 *   dolnym rogu (v2 ma własną odznakę w prawym górnym),
 * - `ctaTone` (default `classic`): `v2` przełącza przycisk na stonowaną
 *   powierzchnię panelu (`bg-panel/90`, jasny tekst); wygląd ramki, rozmiar
 *   i ikony bez zmian.
 *
 * `visible`: `true` wymusza pokazanie (podgląd/weryfikacja), `false` nie renderuje
 * nic, `undefined` = sterowanie hoverem/fokusem.
 */
export interface TileHoverOverlayProps {
  playLabel: string;
  launcherIconSrc?: string | null;
  launcherName?: string;
  /** Rozmiar badge'a ikony: `md` (kafel siatki 208×97), `lg` (duży kadr „Ostatnio grane"). */
  size?: "md" | "lg";
  /** Treść akcji: `play` = `▶ Graj` (domyślnie), `repair` = ostrzeżenie + `playLabel`. */
  variant?: "play" | "repair";
  onPlay: () => void;
  visible?: boolean;
  /** `false` = bez rozmycia tła i ciemniejsza warstwa (`bg-black/30`). Default `true`. */
  blur?: boolean;
  /** `false` = brak badge'a ikony launchera w prawym dolnym rogu. Default `true`. */
  showLauncherBadge?: boolean;
  /** Ton przycisku CTA: `classic` (panel/ciemny) lub `v2` (stonowany panel). Default `classic`. */
  ctaTone?: "classic" | "v2";
}

const OVERLAY_BASE =
  "pointer-events-none absolute inset-0 z-10 flex items-center justify-center overflow-hidden rounded-lg transition-opacity";

/** Czas wejścia nakładki: classic bez zmian (150 ms), v2 łagodniej (240 ms). */
const OVERLAY_TIMING = {
  classic: "duration-150 ease-out",
  v2: "duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)]",
} as const;

/** Wariant tła: classic = `bg-black/50` + blur, bez blur = `bg-black/30` (v2 — subtelniej). */
const OVERLAY_TONE = {
  blur: "bg-black/50 backdrop-blur-[2px]",
  flat: "bg-black/30",
} as const;

const CTA_BASE =
  "pointer-events-auto inline-flex items-center gap-2 rounded-lg border px-4 py-2 text-sm font-semibold transition-colors focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2";

/** Przycisk CTA: classic bez zmian, v2 = stonowany panel z jasnym tekstem. */
const CTA_TONE = {
  classic:
    "border-line-strong bg-panel text-ink shadow-[0_2px_8px_rgb(0_0_0/0.45)] hover:border-ink/40 hover:bg-control focus-visible:outline-accent",
  v2: "border-white/15 bg-panel/90 text-ink shadow-[0_2px_8px_rgb(0_0_0/0.35)] hover:border-white/25 hover:bg-control focus-visible:outline-white/60",
} as const;

/** Badge + padding glifu: `md` 24 px (glif 18), `lg` 32 px (glif 24). */
const BADGE: Record<"md" | "lg", { badge: string; glyph: string }> = {
  md: { badge: "h-6 w-6", glyph: "p-[3px]" },
  lg: { badge: "h-8 w-8", glyph: "p-1" },
};

export default function TileHoverOverlay({
  playLabel,
  launcherIconSrc,
  launcherName,
  size = "md",
  variant = "play",
  onPlay,
  visible,
  blur = true,
  showLauncherBadge = true,
  ctaTone = "classic",
}: TileHoverOverlayProps) {
  if (visible === false) return null;

  const visibility =
    visible === true
      ? "opacity-100"
      : // `group-has-[:focus-visible]` zamiast `group-focus-visible`: grupą jest dziś `<div>`
        // (korzeń kafla siatki, `QuickLaunch`), a nie fokusowalny `<button>` — bez tego
        // fokus klawiatury na kaflu nie pokazywał nakładki.
        "opacity-0 group-hover:opacity-100 group-has-[:focus-visible]:opacity-100 group-focus-visible:opacity-100 focus-within:opacity-100";

  return (
    <div
      className={`${OVERLAY_BASE} ${OVERLAY_TIMING[ctaTone]} ${blur ? OVERLAY_TONE.blur : OVERLAY_TONE.flat} ${visibility}`}
    >
      {/* Jedna kolumna bez kompensacji paddingu: `▶ Graj` siedzi w osi kafla zawsze —
          nakładka nie ma drugiej treści, która mogłaby go wypchnąć. */}
      <div className="flex max-w-full flex-col items-center gap-2 px-2">
        <button
          type="button"
          onClick={(e) => {
            e.stopPropagation();
            onPlay();
          }}
          // Dwuklik w przycisk nie może odpalić akcji dwukliku kafla.
          onDoubleClick={(e) => e.stopPropagation()}
          aria-label={playLabel}
          // Fokus klawiatury niesie przycisk całej powierzchni kafla (Enter = start);
          // CTA to skrót dla myszy, nie dodatkowy przystanek Tab.
          tabIndex={-1}
          className={`${CTA_BASE} ${CTA_TONE[ctaTone]}`}
        >
          {variant === "repair" ? (
            // Token warning (DESIGN §1.2): `accent` na glifie, przycisk bez zmian.
            <AlertIcon className="h-4 w-4 shrink-0 text-accent" />
          ) : (
            <PlayIcon className="h-4 w-4" />
          )}
          {playLabel}
        </button>
      </div>

      {showLauncherBadge && launcherIconSrc && (
        // Badge: ikona musi być czytelna na pierwszy rzut oka i nie zlewać się
        // z okładką — stąd własna powierzchnia + hairline krawędź. `size` skaluje
        // badge i padding glifu razem, więc glif zostaje w środku kwadratu.
        <Tooltip content={launcherName}>
          <span
            aria-hidden="true"
            className={
              "absolute bottom-2 right-2 flex items-center justify-center rounded-md border border-edge bg-black/45 " +
              BADGE[size].badge
            }
          >
            <img
              src={launcherIconSrc}
              alt=""
              className={"h-full w-full object-contain " + BADGE[size].glyph}
            />
          </span>
        </Tooltip>
      )}
    </div>
  );
}
