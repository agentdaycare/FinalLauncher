/**
 * Jedno miejsce rozwiązywania ikony gry dla docka (kafle taśmy, aktywna gra,
 * duch przeciągania) i listy wyników wyszukiwania docka.
 *
 * Ścieżka grafiki idzie przez ten sam hook/cache co kafle (`useGameArt`, rodzaj
 * `icon` — wspólna deduplikacja `ensure_game_art` i rewizje po zapisie grafiki).
 * Fallback: własna okładka `game.cover` (już URL assetu) o ile nie jest
 * placeholderem backendu. Brak obu → `src = null`; inicjał rysuje `GameIcon`,
 * więc w liście nigdy nie zostaje pusty `<img>`.
 */
import type { Game } from "../data/mock";
import { isPlaceholderArt, useGameArt, type GameArt } from "./useGameArt";

export function useGameIcon(game: Game | undefined): GameArt {
  const art = useGameArt(game, "icon", undefined, true);
  const cover = game?.cover && !isPlaceholderArt(game.cover) ? game.cover : null;
  return { ...art, src: art.src ?? cover };
}
