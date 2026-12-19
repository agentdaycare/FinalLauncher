/**
 * „Ostatnio grane" — wspólna logika karty A dla `QuickLaunch` (classic) i
 * `QuickLaunchV2` (wariant v2). Wydzielone 1:1 z `QuickLaunch.tsx`, żeby oba
 * warianty miały jedno źródło wyboru gry, startu, naprawy ścieżki i błędu
 * odczytu biblioteki. Komponenty odpowiadają wyłącznie za wygląd.
 */
import { useEffect, useRef, useState } from "react";
import type { Game } from "../data/mock";
import { launchGameSafe } from "./api";
import { getAllGames, refetchAllGames, refreshLibrary, sortGames, useGamesRev, useLibrary } from "./library";
import { pickAndRepairCustomGame } from "./repairGame";
import { resolveSourceKey, useLauncherIcon } from "./launcherIcons";
import { useStartError } from "./startError";
import { useGameCover } from "./useGameCover";
import { useGameArt } from "./useGameArt";

export interface RecentGame {
  /** Ostatnio uruchomiona gra (`library.last_played`), a gdy brak historii — pierwsza wg sortowania. */
  game: Game | undefined;
  /** Błąd odczytu `get_library` — karta pokazuje komunikat z akcją „Ponów". */
  loadError: string | null;
  /** Okładka gotowa dla `<img>` (backend `get_game_art` → `game.cover` → `null`). */
  cover: string | null;
  /** Ikona .exe i kolor wiodący — fallback `TileTemplate`. */
  icon: string | null;
  tint: string | null;
  /** Ikona launchera źródłowego (narożnik/CTA). */
  launcher: { src: string | null; name: string };
  /** Gra, której start właśnie zawiódł (`useStartError`, TTL 4 s). */
  failedId: string | null;
  /** Start gry z blokadą „w locie" i naprawą ścieżki dla `needsRepair`. */
  launch: () => Promise<void>;
  /** Trwa ponowne wczytanie biblioteki po błędzie. */
  retrying: boolean;
  /** „Spróbuj ponownie" po błędzie odczytu biblioteki. */
  retryLibrary: () => Promise<void>;
}

export function useRecentGame(): RecentGame {
  const { library, loadError } = useLibrary();
  const gamesRev = useGamesRev();
  const [games, setGames] = useState<Game[]>([]);
  const [retrying, setRetrying] = useState(false);
  // Nieudany start: ten sam sygnał i notice co kafel siatki/docka (`variant="tile"`, TTL 4 s).
  const { failedId, fail, clear } = useStartError();

  // `gamesRev` rośnie m.in. po zapisie grafiki (`notifyArtChanged`) — karta
  // odświeża się bez remountu, tak jak dock (`Dock.tsx`).
  useEffect(() => {
    let cancelled = false;
    void getAllGames().then((list) => {
      if (!cancelled) setGames(list);
    });
    return () => {
      cancelled = true;
    };
  }, [gamesRev]);

  const ordered = sortGames(games, "last_played", library.last_played);
  const game = ordered[0];

  // Okładka/ikona tej samej logiki co kafelki siatki (hook wydzielony z CoverTile).
  const { cover: fallbackCover, icon, tint } = useGameCover(game);
  const art = useGameArt(game, "grid", undefined, true);
  const cover = art.src ?? fallbackCover;
  // Ikona launchera źródłowego — cache modułowy. Klucz z platformy (prawdziwy
  // dla battlenet/itch/xbox…), z fallbackiem do `source`; bez gry = brak ikony.
  const launcher = useLauncherIcon(
    game ? resolveSourceKey(game.platform, game.source) : undefined,
  );

  /** Start tej samej gry w locie jest pomijany (wzorzec `GameGrid.launch`, `launching` ref):
   *  drugi klik/Enter nie wysyła drugiego `launch_game`. `clear()` tylko po sukcesie —
   *  porażka ma zostawić notice, a nie zgasić go przed `fail()`. */
  const launching = useRef<Set<string>>(new Set());

  const launch = async () => {
    if (!game || launching.current.has(game.id)) return;
    launching.current.add(game.id);
    try {
      // Ten sam guard co siatka: gra własna bez pliku → wybór `.exe` zamiast startu.
      // Sukces odświeża listę w helperze; anulowanie i zapis nie są błędem.
      if (game.needsRepair) {
        const error = await pickAndRepairCustomGame(game);
        if (error && error !== "cancel") fail(game, error, "QuickLaunch");
        return;
      }
      const result = await launchGameSafe(game.id, game.launchTarget ?? "", game.exePath);
      if (result.ok) {
        clear();
        await refreshLibrary();
      } else {
        fail(game, result.error, "QuickLaunch");
      }
    } finally {
      launching.current.delete(game.id);
    }
  };

  /** „Spróbuj ponownie” po błędzie odczytu biblioteki: ten sam przebieg co `GameGrid.retryLibrary`.
   *  Guard `retrying` blokuje podwójne kliknięcie — przycisk zostaje, tylko `disabled` na czas przebiegu. */
  const retryLibrary = async () => {
    if (retrying) return;
    setRetrying(true);
    try {
      await refreshLibrary();
      void refetchAllGames();
    } finally {
      setRetrying(false);
    }
  };

  return { game, loadError, cover, icon, tint, launcher, failedId, launch, retrying, retryLibrary };
}
