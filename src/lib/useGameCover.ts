/**
 * Fallback kafla (`CoverTile`, `QuickLaunch`) — wyłącznie po stronie frontu.
 * 1. `game.cover` (okładka własna z mapy `Library.covers`),
 * 2. template: ikona .exe (`gameIconUrl`) + kolor wiodący ikony (`dominantColor`).
 *
 * Grafiki bazowej (16:9) nie rozwiąże ten hook — robi to `useGameArt`, a backend
 * ma tylko jeden system okładek (`artwork.rs`, `DOCUMENTATION.md` ART-15).
 * Hook nie woła więc żadnego `invoke` i nie dubluje pobierania z CDN.
 */
import { useEffect, useState } from "react";
import type { Game } from "../data/mock";
import { gameIconUrl } from "./api";
import { resolveDominantColor } from "./dominantColor";

/** Stabilny, lekki klucz koloru ikony `.exe` (ścieżka pliku zamiast base64;
 *  fallback platforma+id, gdy gra nie ma ścieżki). Wspólny dla hooka
 *  `useDominantColor` i inwalidacji po usunięciu/naprawie gry. */
export function gameIconColorKey(game: {
  id: string;
  platform?: string;
  exePath?: string;
}): string {
  return game.exePath ?? `${game.platform ?? ""}:${game.id}`;
}

export interface GameCover {
  /** Własna okładka z `library.json` — gotowa dla `<img>`; `null` gdy brak. */
  cover: string | null;
  /** Ikona .exe jako data URL (tylko w stanie template). */
  icon: string | null;
  /** Kolor wiodący ikony jako `rgb(...)` (tylko w stanie template). */
  tint: string | null;
}

export function useGameCover(game: Game | undefined): GameCover {
  const [icon, setIcon] = useState<string | null>(null);
  const [tint, setTint] = useState<string | null>(null);

  const image = game?.cover ?? null;
  const needsTemplate = !image;

  // Ikona + kolor wiodący — tylko dla template'u.
  useEffect(() => {
    if (!game) return;
    let alive = true;
    setIcon(null);
    setTint(null);
    if (needsTemplate && game.exePath) {
      const colorKey = gameIconColorKey(game);
      void gameIconUrl(game.exePath, undefined, game.title, game.platform).then(async (url) => {
        if (!alive || !url) return;
        setIcon(url);
        const color = await resolveDominantColor(url, colorKey);
        if (alive && color) setTint(color);
      });
    }
    return () => {
      alive = false;
    };
  }, [needsTemplate, game?.exePath]);

  return { cover: image, icon, tint };
}
