import { useEffect, useState } from "react";
import { launcherIconsAll } from "./api";

/**
 * Ikony launcherów (`launcher_icons_all`) w cache modułowym: **jedno** pobranie
 * na sesję, mapa `id launchera → data URL`. `LinkedLaunchers` pobiera mapę sam
 * (swój pierwszy render), więc ten cache nie zmienia jego zachowania.
 *
 * `useLauncherIcon(key)` tłumaczy klucz platformy/źródła („steam", „battlenet"…)
 * na `LauncherStatus.id` z backendu (`Platform::key`). Klucz dla gry wyznacza
 * `resolveSourceKey(platform, source)` — `game.source` jest spłaszczone do
 * „Other" dla platform spoza pięciu sklepów, a `game.platform` niesie prawdziwy
 * klucz (np. „itch", „battlenet").
 */

const SOURCE_TO_ID: Record<string, string> = {
  steam: "steam",
  epic: "epic",
  gog: "gog",
  ea: "ea",
  ubisoft: "ubisoft",
};

const ID_TO_NAME: Record<string, string> = {
  steam: "Steam",
  epic: "Epic Games",
  gog: "GOG",
  ea: "EA",
  ubisoft: "Ubisoft",
  battlenet: "Battle.net",
  xbox: "Xbox",
  amazon: "Amazon Games",
  rockstar: "Rockstar Games",
  itch: "itch.io",
  riot: "Riot Client",
  hoyoplay: "HoYoPlay",
  wargaming: "Wargaming Game Center",
  paradox: "Paradox Launcher",
  minecraft: "Minecraft Launcher",
  roblox: "Roblox",
};

/**
 * Klucz platformy do badge'a/ikony: `game.platform` (normalizowany do małych
 * liter), a gdy brak lub „other" — `game.source` (również małymi literami).
 * Dzięki temu „Steam" → „steam", „itch" → „itch", a „Other" bez platformy
 * zostaje „other" (litera fallbacku).
 */
export function resolveSourceKey(
  platform?: string | null,
  source?: string | null,
): string {
  const platformKey = platform?.trim().toLowerCase();
  if (platformKey && platformKey !== "other") return platformKey;
  return source?.trim().toLowerCase() || "other";
}

let icons: Map<string, string> = new Map();
let started = false;
const listeners = new Set<() => void>();

function ensureLoaded(): void {
  if (started) return;
  started = true;
  void launcherIconsAll().then((map) => {
    icons = new Map(Object.entries(map));
    listeners.forEach((listener) => listener());
  });
}

/** Data URL ikony launchera tej gry i jego nazwa wyświetlana; `src: null` = brak ikony. */
export function useLauncherIcon(source?: string | null): { src: string | null; name: string } {
  const [, bump] = useState(0);

  useEffect(() => {
    ensureLoaded();
    const listener = () => bump((n) => n + 1);
    listeners.add(listener);
    return () => {
      listeners.delete(listener);
    };
  }, []);

  if (!source) return { src: null, name: "" };
  const key = source.trim().toLowerCase();
  const id = SOURCE_TO_ID[key] ?? key;
  return { src: icons.get(id) ?? null, name: ID_TO_NAME[id] ?? source };
}
