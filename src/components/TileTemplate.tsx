/**
 * Template kafla 208×97 (stan „brak grafiki”): delikatny gradient z koloru
 * wiodącego ikony → ciemny grafit (`TILE_SURFACE`), ikona aplikacji
 * (płytka 40 px, hairline + cień) i nazwa gry jako **jedna kolumna**
 * wyśrodkowana w obu osiach z optycznym podniesieniem. Współdzielony przez
 * `CoverTile` (siatka) i `QuickLaunch` (karta „Ostatnio grane”), więc oba
 * kadry 208×97 wyglądają identycznie.
 *
 * Plakietki źródła (`INNE`) tu nie ma — spec §2 usuwa ją ze środka karty;
 * klucz locale `filter.other` zostaje (korzysta z niego `GridFilterMenu`).
 * Ikona launchera żyje na hoverze w `TileHoverOverlay` (narożnik karty).
 */
import type { Game } from "../data/mock";
import { placeholderGradient, useDominantColor } from "../lib/dominantColor";
import { gameIconColorKey } from "../lib/useGameCover";

export default function TileTemplate({
  game,
  icon,
  tint,
}: {
  game: Game;
  /** Ikona gry (łańcuch `useGameCover`); brak → inicjał tytułu na płytce. */
  icon?: string | null;
  /** Kolor już policzony przez `useGameCover` — fallback, gdy canvas nic nie zwróci (CORS). */
  tint?: string | null;
}) {
  // Kolor wiodący: obraz → `tint` (kolor z danych) → neutralna powierzchnia.
  const tintColor = useDominantColor(icon, tint, gameIconColorKey(game));

  return (
    <span
      className="relative flex h-full w-full flex-col items-center justify-center gap-1.5 pb-[5px] text-center"
      style={{ backgroundImage: placeholderGradient(tintColor) }}
    >
      {/* Ikona aplikacji: płytka 40 px z glifem 28 px, hairline `white/10`
          i ciemna powierzchnia `black/25` (czytelna także na jasnym tincie) —
          cień tylko na nośniku, który faktycznie jest uniesiony. */}
      <span className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-white/10 bg-black/25 shadow-[0_4px_10px_rgb(0_0_0/0.35)]">
        {icon ? (
          <img src={icon} alt="" className="h-7 w-7 object-contain" />
        ) : (
          <span className="text-xl font-bold text-white/35">
            {game.title.slice(0, 1).toUpperCase()}
          </span>
        )}
      </span>

      {/* Nazwa: jedna linia, ellipsis, część tej samej kolumny co ikona —
          bez własnego tła, tylko dyskretny odcień tekstu (najniższy poziom
          hierarchii). */}
      <span className="max-w-full truncate px-2 text-hint font-medium text-white/75">
        {game.title}
      </span>
    </span>
  );
}
