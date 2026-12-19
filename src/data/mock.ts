/**
 * Dane tymczasowe (Etap 1) — później podmieniane na backend Tauri.
 * Źródło kształtu danych: widget_config.json (3 konta Steam); gry przychodzą z backendu.
 * Okładki: `cover` zostaje undefined — fallback to placeholder z inicjałami.
 */
import type { Platform } from "../lib/api";

export interface Game {
  id: string;
  title: string;
  /** Ścieżka do okładki (2:3). Undefined => placeholder z inicjałami. */
  cover?: string;
  installed: boolean;
  source: "Steam" | "Epic" | "GOG" | "EA" | "Ubisoft" | "Other";
  /** Ścieżka do głównego .exe — źródło ikony, gdy brak okładki. */
  exePath?: string;
  /** Zdalne okładki 2:3 w kolejności prób (np. CDN Steam) — pierwsza, która się wczyta, wygrywa. */
  coverUrls?: string[];
  /** Platforma źródłowa (do zapytań o okładkę w backendzie). */
  platform?: Platform;
  /** Cel uruchomienia z backendu (`launch_target`) — wymagany do `launch_game`. */
  launchTarget?: string;
  /**
   * Gra własna z `needs_repair` w `library.json` (import profilu z innego PC):
   * `exePath` nie istnieje na tej maszynie. Kafel działa, ale zamiast startu
   * otwiera wybór pliku (`pickAndRepairCustomGame`); po zapisie flaga znika.
   */
  needsRepair?: boolean;
}

export interface SteamAccount {
  id: string;
  name: string;
  /** Nazwa wyświetlana (persona) z `loginusers.vdf`; pokazywana tylko gdy różni się od `name`. */
  persona?: string;
  autoLogin: boolean;
  active: boolean;
}

export interface Launcher {
  id: string;
  name: string;
  /** `true` = launcher wykryty przez backend (`LauncherStatus.installed`). */
  installed: boolean;
}

export const steamAccounts: SteamAccount[] = [
  { id: "acc-1", name: "username", autoLogin: true, active: true },
  { id: "acc-2", name: "username2", autoLogin: true, active: false },
  { id: "acc-3", name: "username3", autoLogin: true, active: false },
];

export const activeSteamAccount: SteamAccount | undefined = steamAccounts.find(
  (a) => a.active,
);

/** Placeholder panelu „Status połączonych launcherów" — pierwszy render okna,
 *  zanim przyjdzie odpowiedź `list_launchers` (backend nadpisuje pełną listą
 *  16 launcherów w stałej kolejności). Poza Tauri (vite dev) zostaje na ekranie. */
export const launchers: Launcher[] = [
  { id: "steam", name: "Steam", installed: true },
  { id: "epic", name: "Epic Games", installed: true },
  { id: "rockstar", name: "Rockstar", installed: false },
  { id: "gog", name: "GOG", installed: true },
  { id: "ea", name: "EA", installed: false },
  { id: "ubisoft", name: "Ubisoft", installed: true },
];

/** Inicjały do placeholdera okładki: maks. 2 znaki. */
export function initials(title: string): string {
  const words = title.replace(/[^\p{L}\p{N}\s]/gu, "").trim().split(/\s+/);
  const letters = words.filter(Boolean).map((w) => w[0]!.toUpperCase());
  return (letters.slice(0, 2).join("") || "?").slice(0, 2);
}
