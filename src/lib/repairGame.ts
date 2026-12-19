/**
 * Naprawa ścieżki własnej gry po imporcie profilu z innego PC (`needs_repair`).
 *
 * Jeden przebieg dla kafla siatki, „Ostatnio grane", docka i menu PPM:
 * systemowy wybór pliku (filtr `.exe`, wzorzec `AddGameDialog.browse`),
 * `set_custom_game_path` (backend waliduje plik i czyści flagę), a po sukcesie
 * odświeżenie biblioteki i listy gier — wzorzec `AddGameDialog.submit` —
 * więc kafel wraca do normalnego stanu bez restartu i bez nowego skanu.
 */
import { open } from "@tauri-apps/plugin-dialog";
import type { Game } from "../data/mock";
import { setCustomGamePath } from "./api";
import { clearDominantColor } from "./dominantColor";
import { t } from "./i18n";
import { refetchAllGames, refreshLibrary } from "./library";
import { invalidateGameArt } from "./useGameArt";
import { gameIconColorKey } from "./useGameCover";

/**
 * Zwraca `""` po zapisie, `"cancel"` po zamknięciu okna bez wyboru pliku,
 * a w każdym innym przypadku komunikat do pokazania (błąd backendu albo
 * nieudane otwarcie natywnego dialogu).
 */
export async function pickAndRepairCustomGame(
  game: Game,
): Promise<"" | "cancel" | string> {
  let picked: string | string[] | null;
  try {
    picked = await open({
      multiple: false,
      directory: false,
      filters: [{ name: "Programy (.exe)", extensions: ["exe"] }],
    });
  } catch {
    return t("grid.repairError");
  }
  if (typeof picked !== "string" || !picked.trim()) return "cancel";

  const result = await setCustomGamePath(game.id, picked.trim());
  if (!result.ok) return result.error;

  // Ikona/glif grafiki tej gry mogły powstać ze starego `.exe` — kasujemy
  // cache `useGameArt` (grid + icon) pod tym samym kluczem, bez drugiego cache'u.
  if (game.platform) invalidateGameArt(game.platform, game.id, "grid");
  // Kolor ikony: stary klucz ścieżki `.exe` (albo fallback id) i nowa ścieżka.
  clearDominantColor(gameIconColorKey(game));
  if (result.value?.exe_path) clearDominantColor(result.value.exe_path);

  await refreshLibrary();
  void refetchAllGames();
  return "";
}
