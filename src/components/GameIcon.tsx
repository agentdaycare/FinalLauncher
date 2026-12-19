/**
 * Ikona gry: obraz z resolvera docka (`useGameIcon`) albo inicjał nazwy.
 * Tło i promień dostarcza konsument (kafel taśmy/aktywna gra: `bg-panel` +
 * `rounded-[10px]`, slot listy wyszukiwania: `bg-panel-deep` + `rounded-md`),
 * więc komponent nie dokłada własnych kolorów ani tokenów.
 */
import { useState } from "react";
import type { Game } from "../data/mock";
import { initials } from "../data/mock";
import { useGameIcon } from "../lib/gameIcon";

export default function GameIcon({
  game,
  textClassName = "text-base",
}: {
  game: Game;
  /** Rozmiar inicjału — token z §2 DESIGN.md (kafel base, lista 12 px). */
  textClassName?: string;
}) {
  const { src } = useGameIcon(game);
  // Błąd wczytania obrazu (uszkodzona/niedostępna ikona) → inicjały zamiast
  // złamanego obrazka; nowy `src` (inna gra/odświeżenie) znów próbuje obraz.
  const [failedSrc, setFailedSrc] = useState<string | null>(null);
  if (src && src !== failedSrc) {
    return (
      <img
        src={src}
        alt=""
        draggable={false}
        className="h-full w-full object-cover"
        onError={() => setFailedSrc(src)}
      />
    );
  }
  return (
    <span
      aria-hidden="true"
      className={
        "flex h-full w-full select-none items-center justify-center font-bold text-muted " +
        textClassName
      }
    >
      {initials(game.title)}
    </span>
  );
}
