/**
 * Jedyny punkt dostępu do backendu Tauri (Etap 2).
 * Wszystkie wrappery są strzeżone `hasTauri()` i NIGDY nie rzucają:
 * poza Tauri (dev w przeglądarce) zwracają `null` / `[]`.
 * Adaptery mapują typy backendu (`src-tauri/src/models.rs`) na typy widoku z `data/mock.ts`.
 */
import { invoke, convertFileSrc } from "@tauri-apps/api/core";
import { emit } from "@tauri-apps/api/event";
import { hasTauri } from "./tauri";
import type { DockEdge } from "./settings";
import type { DockMenuPayload } from "./dockMenu";
import type { Game as ViewGame, SteamAccount as ViewSteamAccount } from "../data/mock";

/* --- Typy backendu (dokładnie jak w src-tauri/src/models.rs) --- */

/** Platforma launchera — dokładnie `Platform` z `src-tauri/src/models.rs`
 *  (`#[serde(rename_all = "lowercase")]`). */
export type Platform =
  | "steam"
  | "epic"
  | "gog"
  | "ea"
  | "ubisoft"
  | "battlenet"
  | "xbox"
  | "amazon"
  | "rockstar"
  | "itch"
  | "riot"
  | "hoyoplay"
  | "wargaming"
  | "paradox"
  | "minecraft"
  | "roblox"
  | "other";

export interface BackendGame {
  id: string;
  name: string;
  platform: Platform;
  install_dir: string | null;
  launch_target: string;
  last_owner: string | null;
  exe_path: string | null;
  /** Własna okładka z `library.json` (mapa `covers`) — absolutna ścieżka FS lub null. */
  cover?: string | null;
}

export interface BackendSteamAccount {
  steam_id64: string;
  account_name: string;
  persona_name: string;
  most_recent: boolean;
}

/* --- Adaptery backend → widok --- */

/** Mapa platforma → źródło kafla. Badge źródła (`TileTemplate`/`SourceBadgeIcon`)
 *  ma ikony tylko dla pięciu sklepów; pozostałe platformy (Battle.net, Xbox,
 *  Amazon, itch, Riot, HoYoPlay, Wargaming, Paradox, Minecraft, Roblox) idą
 *  jako `Other` — podpis tekstowy zamiast nieistniejącej ikony. */
const SOURCE_MAP: Record<Platform, ViewGame["source"]> = {
  steam: "Steam",
  epic: "Epic",
  gog: "GOG",
  ea: "EA",
  ubisoft: "Ubisoft",
  battlenet: "Other",
  xbox: "Other",
  amazon: "Other",
  rockstar: "Other",
  itch: "Other",
  riot: "Other",
  hoyoplay: "Other",
  wargaming: "Other",
  paradox: "Other",
  minecraft: "Other",
  roblox: "Other",
  other: "Other",
};

/** Klucze `SOURCE_MAP` = wyczerpujący zbiór `Platform` (wymusza to `Record<Platform, …>`),
 *  więc strażnik nie potrzebuje drugiej listy wartości, która mogłaby się rozjechać. */
const KNOWN_PLATFORMS: ReadonlySet<string> = new Set(Object.keys(SOURCE_MAP));

/** Strażnik dla `platform` z `library.json`, gdzie pole jest luzem `string`
 *  (mogło pochodzić ze starszej wersji schematu). `null` z JSON-a też odpada. */
export function isPlatform(value: string | undefined | null): value is Platform {
  return typeof value === "string" && KNOWN_PLATFORMS.has(value);
}

/** Platforma → źródło kafla (`Game.source`). Nieznana/pusta wartość → `"Other"`,
 *  czyli dotychczasowe zachowanie badge'a tekstowego. */
export function platformToSource(platform: string | undefined | null): ViewGame["source"] {
  return isPlatform(platform) ? SOURCE_MAP[platform] : "Other";
}

const STEAM_CDN = "https://cdn.cloudflare.steamstatic.com/steam/apps";

/** Okładki Steam w kolejności prób: biblioteczna 2:3, kapsuła, header (kadrowany przez `object-cover`). */
export function steamCoverUrls(appId: string): string[] {
  return [
    `${STEAM_CDN}/${appId}/library_600x900.jpg`,
    `${STEAM_CDN}/${appId}/library_600x900_2x.jpg`,
    `${STEAM_CDN}/${appId}/capsule_616x353.jpg`,
    `${STEAM_CDN}/${appId}/header.jpg`,
  ];
}

/** Backend → typ widoku. Skaner zwraca wyłącznie zainstalowane gry; okładki dojdą z cache. */
export function toViewGame(g: BackendGame): ViewGame {
  return {
    id: g.id,
    title: g.name,
    installed: true,
    source: SOURCE_MAP[g.platform],
    // Okładka z biblioteki (ścieżka FS) → URL czytelny dla `<img>` (protokół asset).
    cover: g.cover ? (fileSrc(g.cover) ?? undefined) : undefined,
    exePath: g.exe_path ?? undefined,
    coverUrls: g.platform === "steam" ? steamCoverUrls(g.id) : undefined,
    platform: g.platform,
    launchTarget: g.launch_target,
  };
}

/** Backend → typ widoku. Aktywny = konto `most_recent` z `loginusers.vdf`. */
export function toViewAccount(a: BackendSteamAccount): ViewSteamAccount {
  return {
    id: a.steam_id64,
    name: a.account_name,
    persona: a.persona_name,
    autoLogin: true,
    active: a.most_recent,
  };
}

/* --- Bezpieczne wołanie invoke --- */

async function safeInvoke<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  if (!hasTauri()) return null;
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    console.warn(`[api] invoke(${cmd}) failed:`, err);
    return null;
  }
}

/** Wynik jawnego wołania: `null` z `safeInvoke` nie odróżnia „pusto” od „błąd”.
 *  Używany tam, gdzie UI musi pokazać błąd i dać ponowić (skan biblioteki). */
export type InvokeResult<T> =
  | { ok: true; value: T }
  | { ok: false; error: string };

async function safeInvokeResult<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<InvokeResult<T>> {
  try {
    return { ok: true, value: await invoke<T>(cmd, args) };
  } catch (err) {
    console.warn(`[api] invoke(${cmd}) failed:`, err);
    return { ok: false, error: err instanceof Error ? err.message : String(err) };
  }
}

/** Wersja stricte: rzuca `Error` z komunikatem backendu zamiast zwracać `null`.
 *  Dla komend interaktywnych (dialogi) — UI pokazuje komunikat zamiast milczeć.
 *  Poza Tauri rzuca `Error("Brak środowiska Tauri")` (dev w przeglądarce). */
async function invokeStrict<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!hasTauri()) throw new Error("Brak środowiska Tauri");
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    console.warn(`[api] invoke(${cmd}) failed:`, err);
    // Backend Tauri odrzuca zwykle stringiem, nie `Error` — normalizujemy.
    throw err instanceof Error ? err : new Error(String(err));
  }
}

/* --- Skaner gier --- */

/** Skan biblioteki z jawnym wynikiem: `ok: false` = backend odrzucił komendę
 *  (UI pokazuje błąd + „Ponów”); `ok: true` z pustą listą = normalna pusta biblioteka. */
export type ScanGamesResult =
  | { ok: true; games: ViewGame[] }
  | { ok: false; error: string };

export async function scanAllGames(): Promise<ScanGamesResult> {
  // Poza Tauri (vite dev) skanu nie ma — pusta lista to stan normalny, nie błąd.
  if (!hasTauri()) return { ok: true, games: [] };
  const result = await safeInvokeResult<BackendGame[]>("scan_all_games");
  if (!result.ok) return result;
  return { ok: true, games: result.value.map(toViewGame) };
}

/* --- Konta Steam --- */

export async function listSteamAccounts(): Promise<ViewSteamAccount[]> {
  const list = await safeInvoke<BackendSteamAccount[]>("list_steam_accounts");
  return list?.map(toViewAccount) ?? [];
}

export async function switchSteamAccount(steamId64: string, restart: boolean): Promise<void> {
  await safeInvoke<null>("switch_steam_account", { steamId64, restart });
}

/** Zdarzenie na `window` po próbie przełączenia konta Steam — słuchacze (GameGrid)
 *  odczytują ponownie listę kont, by hint „restart Steam" nie został nieaktualny. */
export const STEAM_ACCOUNTS_CHANGED = "fl:steam-accounts-changed";

/** Awatar konta Steam z `steam/config/avatarcache/<SteamID64>.png|jpg` jako data URL
 *  (`data:image/png;base64,…`). `null` = brak pliku albo brak Tauri — wtedy UI trzyma
 *  inicjał. Cichy `catch`: brak awatara to normalny stan, nie błąd do raportowania. */
export async function steamAvatar(steamId64: string): Promise<string | null> {
  if (!hasTauri()) return null;
  try {
    return await invoke<string | null>("steam_avatar", { steamId64 });
  } catch {
    return null;
  }
}

/* --- Launchery (panel „Status połączonych launcherów") --- */

/** Stan wykrytego launchera — wynik `list_launchers` (`models::LauncherStatus`).
 *  Backend zwraca 16 pozycji w stałej kolejności: steam, epic, gog, ea, ubisoft,
 *  battlenet, xbox, amazon, rockstar, itch, riot, hoyoplay, wargaming, paradox,
 *  minecraft, roblox. */
export interface LauncherStatus {
  id: string;
  name: string;
  installed: boolean;
  /** Cel uruchomienia: ścieżka `.exe` albo `shell:AppsFolder\…` (AppX) — `null` gdy brak. */
  exe: string | null;
}

/** Lista launcherów. Poza Tauri → `[]` (dev w przeglądarce: panel trzyma
 *  placeholder); błąd backendu rzuca `Error` — panel pokazuje stan błędu. */
export async function listLaunchers(): Promise<LauncherStatus[]> {
  if (!hasTauri()) return [];
  return invokeStrict<LauncherStatus[]>("list_launchers");
}

/** Uruchamia launcher po `id` (= `LauncherStatus.id`). Zwraca powodzenie —
 *  to akcja użytkownika, panel pokazuje krótki komunikat zamiast rzucać. */
export async function launchLauncher(id: string): Promise<boolean> {
  if (!hasTauri()) return false;
  try {
    await invoke<null>("launch_launcher", { id });
    return true;
  } catch (err) {
    console.warn(`[api] launch_launcher(${id}) nie powiódł się:`, err);
    return false;
  }
}

/** Ikona launchera wyciągnięta z pliku `.exe` (32×32) jako data URL PNG.
 *  `null` = brak ikony (AppX: `xbox`, `minecraft`, poza Tauri) albo błąd backendu
 *  (nieznane `id`) — dla UI to zawsze tylko brak grafiki, nigdy wyjątek. */
export function launcherIcon(id: string): Promise<string | null> {
  return safeInvoke<string>("launcher_icon", { id });
}

/** Ikony **wszystkich** launcherów w jednym wywołaniu: mapa `id` → data URL PNG
 *  (`launcher_icons_all`). Launchery bez ikony (AppX, brak `.exe`) po prostu nie
 *  mają wpisu — panel używa wtedy SVG/litery. Poza Tauri albo przy błędzie
 *  backendu → `{}` (brak grafik, nigdy wyjątek). */
export async function launcherIconsAll(): Promise<Record<string, string>> {
  const map = await safeInvoke<Record<string, string>>("launcher_icons_all");
  return map ?? {};
}

/* --- Ikony okładek --- */

/** Ścieżka pliku z backendu → URL czytelny dla `<img>` (protokół asset). */
export function fileSrc(path: string): string | null {
  if (!hasTauri()) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

/** PNG z cache ikon jako data URL (`data:image/png;base64,...`); `size` w px.
 *  `name`/`platform` służą jako fallback w `cache_icons/`, gdy `.exe` nie ma ikony. */
export function getGameIcon(
  exePath: string,
  size?: number,
  name?: string,
  platform?: string,
): Promise<string | null> {
  return safeInvoke<string>("get_game_icon", { exePath, size, name, platform });
}

/** Ikona gry gotowa dla `<img>`: backend zwraca data URL PNG (nie ścieżkę). */
export async function gameIconUrl(
  exePath: string,
  size?: number,
  name?: string,
  platform?: string,
): Promise<string | null> {
  return getGameIcon(exePath, size, name, platform);
}

/* --- Grafiki gier (Etap B4F: grid/hero/logo/header/icon) --- */

/** Rodzaj grafiki gry — zgodnie z `ArtKind` w `src-tauri/src/artwork.rs`. */
export type ArtKind = "grid" | "hero" | "logo" | "header" | "icon";

/** Propozycja grafiki ze SteamGridDB (dokładnie jak w artwork.rs). */
export interface SgdbCandidate {
  id: number;
  url: string;
  thumb: string;
  width: number;
  height: number;
  mime: string;
  /** Ścieżka trafienia (diagnostyka): appid Steam albo autocomplete po nazwie.
   *  Brak pola = starszy backend lub propozycja z innego wywołania. */
  source?: "appid" | "name";
}

/** Wynik `sgdb_candidates`: lista propozycji + przyczyna pustej listy
 *  (`no_results` = SGDB nic nie zwrócił, `name_mismatch` = trafienie po nazwie
 *  nie pasuje do tytułu gry; `null` = wynik niepusty lub brak diagnozy). */
export interface SgdbCandidatesResult {
  candidates: SgdbCandidate[];
  reason: "no_results" | "name_mismatch" | null;
}

/** Absolutna ścieżka FS grafiki danego rodzaju (lokalny cache → SteamGridDB →
 *  placeholdery); `null` = nic nie znaleziono / poza Tauri / błąd backendu.
 *  `thumb = true` prosi backend o pochodną miniaturę (gdy się da wygenerować;
 *  inaczej zwraca oryginał — bez nowych błędów). Front sam przelicza ścieżkę
 *  przez `convertFileSrc` (patrz `fileSrc`). */
export function getGameArt(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
  accent?: string,
  thumb?: boolean,
): Promise<string | null> {
  if (!platform) return Promise.resolve(null);
  return safeInvoke<string>("get_game_art", {
    platform,
    id,
    name,
    kind,
    accent: accent ?? null,
    thumb: thumb === true,
  });
}

/** Propozycje grafik z SteamGridDB (max 9); rzuca `Error` z komunikatem backendu
 *  (brak klucza, HTTP 401/403, błędy wyszukiwania). Pusta `candidates` +
 *  `reason` = brak wyników; `reason` mówi, czy SGDB nic nie zna, czy trafienie
 *  po nazwie nie pasuje do tytułu. */
export async function sgdbCandidates(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
): Promise<SgdbCandidatesResult> {
  if (!platform) return { candidates: [], reason: null };
  return invokeStrict<SgdbCandidatesResult>("sgdb_candidates", { platform, id, name, kind });
}

/** Pobiera wskazany URL (tylko steamgriddb.com i subdomeny) i zapisuje jako
 *  `{kind}.{ext}`; zwraca ścieżkę pliku — `null` przy błędzie / poza Tauri. */
export function downloadArtUrl(
  platform: string,
  id: string,
  url: string,
  kind: ArtKind,
): Promise<string | null> {
  if (!platform) return Promise.resolve(null);
  return safeInvoke<string>("download_art_url", { platform, id, url, kind });
}

/** Propozycja grafiki ze źródła sieciowego (etap 4, `steam_store`).
 *  `thumb` to gotowy URL miniatury z `*.steamstatic.com` (dopuszczony w CSP
 *  `img-src`); `null` tylko gdy host obrazu nie jest renderowalny w oknie —
 *  wtedy podgląd idzie przez backend (`stageWebArt` → `previewArtFile`). */
export interface WebArtCandidate {
  url: string;
  thumb: string | null;
  width: number;
  height: number;
  source: "steam_store";
}

/** Kandydaci z sieci (max 9). Wymaga `art_web_sources === true` w
 *  `widget_config.json`; przy wyłączonej fladze backend zwraca błąd **bez**
 *  żadnego żądania HTTP. `icon` nie ma źródła w sklepie (pusta lista). */
export function webArtCandidates(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
): Promise<WebArtCandidate[]> {
  return invokeStrict<WebArtCandidate[]>("web_art_candidates", { platform, id, name, kind });
}

/** Wynik etapowania kandydata z sieci: plik w `covers/{platform}/{id}/web_stage/`
 *  + wynik walidacji (te same `errors`/`warnings` co `ArtInspection`). Plik po
 *  nieudanej walidacji jest usuwany przez backend. Zapis robi `setGameArt`. */
export interface StagedWebArt {
  path: string;
  inspection: ArtInspection;
}

/** Pobiera i waliduje kandydata z sieci; rzuca komunikaty inspekcji przy
 *  odrzuceniu (plik nie zostaje w cache). */
export function stageWebArt(
  platform: string,
  id: string,
  url: string,
  kind: ArtKind,
): Promise<StagedWebArt> {
  return invokeStrict<StagedWebArt>("stage_web_art", { platform, id, url, kind });
}

/** Ustawia (`null` usuwa) własną grafikę gry w `library.json` (mapa `art`,
 *  klucz `"{platform}:{id}"`). `null` = zapisano; string = komunikat błędu
 *  z backendu (poza Tauri też). `Ok(())` serializuje się do `null`, więc
 *  `invokeStrict` w `try/catch` jest jedynym pewnym testem powodzenia. */
export async function setGameArt(
  platform: string,
  id: string,
  kind: ArtKind,
  path: string | null,
): Promise<string | null> {
  try {
    await invokeStrict<null>("set_game_art", { platform, id, kind, path });
    return null;
  } catch (err) {
    return err instanceof Error ? err.message : String(err);
  }
}

/** Rodzaj sprawdzanego pliku grafiki — `cover` (2:3) / `icon` (1:1).
 *  Uwaga: `set_game_art` używa `grid`/`icon`; mapowanie robi dialog. */
export type ArtInspectKind = "cover" | "icon";

/** Wynik walidacji pliku przed zapisem (`inspect_art_file`): `errors` niepuste =
 *  zapis zabroniony, `warnings` = tylko ostrzeżenie (zapis dozwolony). Limit
 *  rozmiaru ustala backend (config `art_max_bytes`) — UI go nie powiela. */
export interface ArtInspection {
  path: string;
  width: number;
  height: number;
  bytes: number;
  ratioOk: boolean;
  warnings: string[];
  errors: string[];
}

/** Sprawdza plik grafiki przed zapisem; rzuca `Error` z komunikatem backendu
 *  (nieistniejący plik, nieznany rodzaj, brak Tauri). */
export async function inspectArtFile(
  path: string,
  kind: ArtInspectKind,
): Promise<ArtInspection> {
  return invokeStrict<ArtInspection>("inspect_art_file", { path, kind });
}

/** Podgląd wybranego pliku grafiki jako data URL (PNG, najdłuższy bok ≤640 px).
 *  Rzuca komunikat backendu przy błędzie — dialog pokazuje wtedy własny fallback. */
export function previewArtFile(path: string, kind: ArtInspectKind): Promise<string> {
  return invokeStrict<string>("preview_art_file", { path, kind });
}

/** Źródło lokalnego wariantu grafiki — zgodnie z `source` w `artwork.rs`.
 *  `default` = cache'owana grafika domyślna, gdy istnieje nadpisanie użytkownika. */
export type LocalArtSource = "current" | "default" | "steam" | "folder" | "exe";

/** Jedna lokalna propozycja grafiki z dysku (`local_art_variants`). */
export interface LocalArtVariant {
  path: string;
  width: number;
  height: number;
  bytes: number;
  source: LocalArtSource;
}

/** Lokalne warianty grafiki gry: obecna grafika/cache (`current`), domyślna
 *  cache'owana przy nadpisaniu użytkownika (`default`), Steam librarycache
 *  (`steam`), pliki w folderze gry (`folder`), ikona `.exe` (`exe`).
 *  Backend sortuje (rangi: `current` 0, `default` 1, `steam` 2, `exe` 3,
 *  `folder` 4) i zwraca max 60 pozycji; `kind` = `cover`/`icon` (jak
 *  `inspect_art_file`, nie `grid`/`icon` z `set_game_art`). Skan dysku może
 *  trwać kilka sekund — wołać leniwie, nie przy każdym otwarciu dialogu.
 *  Rzuca `Error` z komunikatem backendu (m.in. nieprawidłowy `kind`). */
export function localArtVariants(
  platform: string,
  id: string,
  kind: ArtInspectKind,
): Promise<LocalArtVariant[]> {
  if (!platform) return Promise.resolve([]);
  return invokeStrict<LocalArtVariant[]>("local_art_variants", { platform, id, kind });
}

/** Upewnia się, że grafika istnieje: lokalny cache → Steam CDN → SteamGridDB
 *  (jeśli użytkownik ma klucz). Zwraca ścieżkę pliku; `""` = nic nie znaleziono,
 *  błąd backendu lub brak Tauri — nie rzuca, żeby kafelki mogły wołać bez obsługi. */
export async function ensureGameArt(
  platform: string,
  id: string,
  name: string,
  kind: ArtKind,
): Promise<string> {
  try {
    const result = await invokeStrict<string>("ensure_game_art", {
      platform,
      id,
      name,
      kind,
    });
    return typeof result === "string" ? result : "";
  } catch {
    return "";
  }
}

/* --- Auto-pobieranie grafik (cała biblioteka) --- */

/** Natychmiastowa odpowiedź `autofetch_missing_art` — przebieg idzie w tle,
 *  wynik i postęp przychodzą eventem `fl:autofetch-progress`. */
export interface AutofetchStartReport {
  /** Czy uruchomiono nowy przebieg. */
  started: boolean;
  /** Liczba gier znana w chwili startu (0 — skan gier jeszcze trwa). */
  total: number;
  /** Powód nieuruchomienia: `disabled` | `no_api_key` | `already_running`. */
  reason: string | null;
}

/** Uruchamia w tle uzupełnianie brakujących ikon i banerów dla całej
 *  biblioteki. Poza Tauri rzuca `Error` — UI pokazuje komunikat w linii
 *  statusu, nie w toaście. */
export function autofetchMissingArt(): Promise<AutofetchStartReport> {
  return invokeStrict<AutofetchStartReport>("autofetch_missing_art");
}

/* --- Cache grafik (`covers`) --- */

/** Stan cache grafik — dokładnie `ArtCacheInfo` z `src-tauri/src/artwork.rs`. */
export interface ArtCacheInfo {
  /** Katalog główny cache (`covers`). */
  path: string;
  /** Liczba plików w cache (rekurencyjnie). */
  files: number;
  /** Łączny rozmiar w bajtach. */
  bytes: number;
}

/** Wynik czyszczenia cache (`ArtCacheClear`): liczba usuniętych plików i bajtów. */
export interface ArtCacheClearResult {
  files: number;
  bytes: number;
}

/** Stan cache grafik; `null` poza Tauri / przy błędzie (bez rzucania). */
export function artCacheInfo(): Promise<ArtCacheInfo | null> {
  return safeInvoke<ArtCacheInfo>("art_cache_info");
}

/** Czyści cache grafik; `null` poza Tauri / przy błędzie. */
export function artCacheClear(): Promise<ArtCacheClearResult | null> {
  return safeInvoke<ArtCacheClearResult>("art_cache_clear");
}

/* --- Diagnostyka --- */

/** Raport zebranej diagnostyki — dokładnie `DiagnosticsReport` z `src-tauri/src/diagnostics.rs`. */
export interface DiagnosticsReport {
  /** Ścieżka gotowego ZIP-a w `<data_dir>/diagnostics/`. */
  path: string;
  /** Liczba plików w archiwum. */
  files: number;
  /** Łączny rozmiar archiwum w bajtach. */
  bytes: number;
}

/** Zbiera ZIP z logami, konfiguracją (bez kluczy) i podsumowaniem biblioteki.
 *  Rzuca `Error` z komunikatem backendu — UI pokazuje go w linii błędu. */
export function collectDiagnostics(): Promise<DiagnosticsReport> {
  return invokeStrict<DiagnosticsReport>("collect_diagnostics");
}

/** Skala faktycznie użyta do rozmiaru okna docka po clampie (`dock_effective_scale`):
 *  gotowa **proporcja** (np. 0.45), ta sama jednostka co `dock_preview_scale` —
 *  NIE procent `dock_scale`. `null` poza Tauri / przy błędzie. */
export function dockEffectiveScale(): Promise<number | null> {
  return safeInvoke<number>("dock_effective_scale");
}

/** Skala **efektywna** dla podglądu kapsuły w ustawieniach (`dock_preview_scale`):
 *  clamp `scalePercent` do obszaru roboczego monitora docka (margines 24 px fiz.).
 *  Jedno źródło prawdy w Rustcie — front nie powtarza formuły. `null` poza Tauri /
 *  przy błędzie (wtedy podgląd zostaje przy skali z configu). */
export function dockPreviewScale(
  scalePercent: number,
  long: number,
  edge: DockEdge,
  vertical: boolean,
): Promise<number | null> {
  return safeInvoke<number>("dock_preview_scale", { scalePercent, long, edge, vertical });
}

/* --- Profil (.flprofile) --- */

/** Tryb importu profilu — dokładnie `ImportMode` z `src-tauri/src/profile.rs`. */
export type ProfileImportMode = "merge" | "replace";

/** Raport eksportu — dokładnie `ProfileExportReport` z `src-tauri/src/profile.rs`. */
export interface ProfileExportReport {
  /** Ścieżka zapisanego pliku `.flprofile`. */
  path: string;
  /** Liczba wpisów w archiwum. */
  files: number;
  /** Rozmiar pliku w bajtach. */
  bytes: number;
}

/** Raport importu — dokładnie `ProfileImportReport` z `src-tauri/src/profile.rs`. */
export interface ProfileImportReport {
  /** Nowe wpisy dopisane do biblioteki. */
  added: number;
  /** Wpisy nadpisane przez importowane. */
  replaced: number;
  /** Wpisy pominięte (np. brak pliku obrazka). */
  skipped: number;
  /** Gry własne z nieistniejącym `exe_path` (wymagają wskazania pliku). */
  needs_repair: number;
  /** Przywrócone pliki grafik. */
  assets_restored: number;
}

/** Eksportuje profil do `destPath`; rzuca `Error` z komunikatem backendu. */
export function exportProfile(destPath: string): Promise<ProfileExportReport> {
  return invokeStrict<ProfileExportReport>("export_profile", { destPath });
}

/** Importuje profil z `srcPath` w trybie `merge` (domyślnie) lub `replace`;
 *  rzuca `Error` z komunikatem backendu. Zero zapisów przy błędzie walidacji. */
export function importProfile(
  srcPath: string,
  mode: ProfileImportMode = "merge",
): Promise<ProfileImportReport> {
  return invokeStrict<ProfileImportReport>("import_profile", { srcPath, mode });
}

/* --- Dock --- */

/** Przelicza rozmiar/pozycję okna docka z configu (edge/x/y/dock_scale), bez pokazywania.
 *  `extraLong` to dodatkowe piksele **logiczne** dłuższego boku; backend przycina do 0..400.
 *  Dock woła zawsze `0` — szukanie jest osobnym oknem (`openDockSearch`). */
export async function layoutDock(extraLong: number): Promise<void> {
  await safeInvoke<null>("layout_dock", { extraLong });
}

/** Skrócenie długiego boku kapsuły docka (`trim`, piksele **logiczne**, ≤ 0).
 *  Liczy je frontend z pomiaru taśmy (`Dock.tsx`) — backend nie zna przypiętych
 *  kafli ani orientacji, więc tylko stosuje wartość. Zwraca przycięte `trim`
 *  (ta sama liczba, której dock używa w CSS). Poza Tauri / przy błędzie — `null`. */
export function dockSetTrim(trim: number): Promise<number | null> {
  return safeInvoke<number>("dock_set_trim", { trim });
}

/** Pokazuje osobne okno wyszukiwania przyklejone do docka (pozycja i 8 px odstępu
 *  liczone w Rust). Dock nie zmienia przez to rozmiaru. Poza Tauri / przy błędzie — no-op. */
export async function openDockSearch(): Promise<void> {
  await safeInvoke<null>("open_dock_search");
}

/** Chowa okno wyszukiwania docka (Escape, wybór gry). Dock zostaje bez zmian. */
export async function closeDockSearch(): Promise<void> {
  await safeInvoke<null>("close_dock_search");
}

/** Prostokąt kotwicy tooltipa/menu w **logicznych** px okna docka
 *  (`getBoundingClientRect` kafla albo przycisku: lupa, zębatka, powrót). */
export interface DockAnchorRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Pokazuje osobne okno tooltipa (`dock-tooltip`) z nazwą gry/przycisku.
 *  `anchor` = prostokąt najechanego elementu w CSS px okna docka (logiczne
 *  piksele — backend skaluje je przez DPI i stawia okno przy zewnętrznej
 *  krawędzi docka); brak = wyśrodkowanie względem docka.
 *  `width` = zmierzona szerokość pigułki (logiczne px) — backend stawia okno
 *  tooltipa o tej szerokości 10 px od docka; brak = domyślna szerokość okna.
 *  Tauri v2 mapuje camelCase na snake_case parametrów komendy. */
export async function showDockTooltip(
  title: string,
  anchor?: DockAnchorRect,
  width?: number,
): Promise<void> {
  await safeInvoke<null>("show_dock_tooltip", {
    title,
    anchorX: null,
    anchorY: null,
    anchor: anchor ?? null,
    width: width ?? null,
  });
}

/** Chowa okno tooltipa docka (opuszczenie taśmy/kapsuły, scroll, unmount). */
export async function hideDockTooltip(): Promise<void> {
  await safeInvoke<null>("hide_dock_tooltip");
}

/** Event okna dock → tooltip: zanim okno zniknie, treść ma się wygasić.
 *  Dock nie woła `hide_dock_tooltip` bezpośrednio, żeby fade-out zdążył się
 *  odegrać (okno jest przezroczyste i nie zmienia rozmiaru). */
export const DOCK_TOOLTIP_HIDE_EVENT = "fl:dock-tooltip-hide";

/** Prosi okno tooltipa o fade-out; ono po animacji woła `hide_dock_tooltip`. */
export function requestHideDockTooltip(): void {
  if (!hasTauri()) return;
  void emit(DOCK_TOOLTIP_HIDE_EVENT).catch((err) => {
    console.warn("[api] emisja fl:dock-tooltip-hide nie powiodła się:", err);
  });
}

/* --- Menu kontekstowe kafla docka (osobne okno `dock-menu`) ---------------- */

/** Prostokąt kotwicy (kafel/przycisk) w **logicznych** px okna docka. */
export interface DockMenuAnchor {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Pokazuje okno `dock-menu` obok docka; `size` = przybliżony rozmiar treści (px logiczne).
 *  `payload` (gra) trafia do Rusta, który emituje `fl:dock-menu` do okna menu po
 *  jego gotowości (`dock_popup_ready`) — dock nie emituje już tego eventu sam. */
export async function showDockMenu(
  anchor: DockMenuAnchor,
  size: { width: number; height: number },
  payload: DockMenuPayload,
): Promise<void> {
  await safeInvoke<null>("show_dock_menu", {
    anchorX: anchor.x,
    anchorY: anchor.y,
    anchorW: anchor.width,
    anchorH: anchor.height,
    width: size.width,
    height: size.height,
    payload,
  });
}

/** Zgłasza realny rozmiar treści menu (po mount i po rozwinięciu podmenu Steam). */
export async function resizeDockMenu(width: number, height: number): Promise<void> {
  await safeInvoke<null>("resize_dock_menu", { width, height });
}

/** Ukrywa okno `dock-menu` (akcja pozycji menu, `Esc`, klik poza menu). */
export async function hideDockMenu(): Promise<void> {
  await safeInvoke<null>("hide_dock_menu");
}

/* --- Gotowość okien-popupów docka (leniwe tworzenie webview) ---------------- */

/** Etykiety popupów docka, które zgłaszają gotowość po zarejestrowaniu listenerów. */
export type DockPopupLabel = "dock-menu" | "dock-tooltip" | "dock-search";

/** Informuje backend, że popup docka zamontował listenery i może odbierać eventy
 *  (np. `fl:dock-menu`); Rust buforuje żądania do czasu gotowości okna. */
export async function dockPopupReady(label: DockPopupLabel): Promise<void> {
  await safeInvoke<null>("dock_popup_ready", { label });
}

/* --- Gotowość okna głównego (leniwe tworzenie w trybie dock) --------------- */

/** Informuje backend, że okno główne jest wyrenderowane i można je pokazać
 *  (gdy `main` jest tworzone leniwie po stronie Rusta). Poza Tauri / błąd —
 *  no-op z `console.warn` z `safeInvoke`, nie rzuca. */
export async function mainReady(): Promise<void> {
  await safeInvoke<null>("main_ready");
}

/* --- Tryb startu (pełna aplikacja / dock) --- */

export type StartMode = "app" | "dock";

/** Zapisany tryb startu; poza Tauri → `"app"`. */
export async function getStartMode(): Promise<StartMode> {
  return (await safeInvoke<StartMode>("get_start_mode")) ?? "app";
}

/** Przełącza tryb natychmiast (backend przełącza okna) i zapisuje na dysk.
 *  Poza Tauri — no-op; przy błędzie backendu rzuca, żeby UI mógł cofnąć wybór. */
export async function setStartMode(mode: StartMode): Promise<void> {
  if (!hasTauri()) return;
  try {
    await invoke<null>("set_start_mode", { mode });
  } catch (err) {
    console.warn(`[api] invoke(set_start_mode) failed:`, err);
    throw err;
  }
}

/* --- Autostart --- */

/** Stan autostartu Windows; poza Tauri / przy błędzie → `false`. */
export async function getAutostart(): Promise<boolean> {
  return (await safeInvoke<boolean>("get_autostart")) ?? false;
}

/** Włącza/wyłącza autostart; zwraca wynik z komunikatem backendu — UI cofa wybór
 *  i pokazuje powód przy `ok: false` (np. build dev, który nie może ustawiać wpisu).
 *  Komenda zwraca `()`, więc Tauri daje `null` także przy sukcesie — stąd `InvokeResult`,
 *  a nie test `!== null`. */
export async function setAutostart(enabled: boolean): Promise<InvokeResult<null>> {
  return safeInvokeResult<null>("set_autostart", { enabled });
}

/* --- Config (widget_config.json) --- */

/** Cały config jako dokument JSON; poza Tauri / przy błędzie → `{}`. */
export async function getConfig(): Promise<Record<string, unknown>> {
  return (await safeInvoke<Record<string, unknown>>("get_config")) ?? {};
}

/** Deep-merge patch do configu; poza Tauri → `false` (bez rzucania), błąd → `false`. */
export async function setConfig(patch: Record<string, unknown>): Promise<boolean> {
  if (!hasTauri()) return false;
  try {
    await invoke<null>("set_config", { patch });
    return true;
  } catch (err) {
    console.warn(`[api] invoke(set_config) failed:`, err);
    return false;
  }
}

/** Ratunkowy reset uszkodzonej biblioteki (`library.json` → `library.json.corrupt`,
 *  świeża pusta biblioteka). Backend odrzuca reset zdrowego pliku; poza Tauri / błąd → `false`. */
export async function resetLibrary(): Promise<boolean> {
  if (!hasTauri()) return false;
  try {
    await invokeStrict<null>("reset_library");
    return true;
  } catch {
    // `invokeStrict` już loguje `console.warn` z treścią błędu backendu.
    return false;
  }
}

/* --- Ścieżki platform (config `platform_paths`) --- */

/** Platformy z edytowalną ścieżką w ustawieniach (kolejność listy w UI). */
export type PlatformPathKey =
  | "steam"
  | "epic"
  | "gog"
  | "ea"
  | "ubisoft"
  | "battlenet"
  | "other";

export const PLATFORM_PATH_KEYS: readonly PlatformPathKey[] = [
  "steam",
  "epic",
  "gog",
  "ea",
  "ubisoft",
  "battlenet",
  "other",
];

/** Mapa platforma → ręczna ścieżka (nieobecny klucz = brak wpisu). */
export type PlatformPaths = Partial<Record<PlatformPathKey, string>>;

/** Odczyt sekcji `platform_paths` z configu; poza Tauri / przy błędzie → `{}`. */
export async function getPlatformPaths(): Promise<PlatformPaths> {
  const raw = (await getConfig())["platform_paths"];
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return {};
  const out: PlatformPaths = {};
  for (const key of PLATFORM_PATH_KEYS) {
    const value = (raw as Record<string, unknown>)[key];
    if (typeof value === "string" && value.trim()) out[key] = value.trim();
  }
  return out;
}

/** Auto-detekcja katalogu platformy (najpierw ręczny wpis, potem standardowe
 *  lokalizacje); `null` = nie znaleziono / poza Tauri / błąd. */
export function detectPlatformPath(platform: PlatformPathKey): Promise<string | null> {
  return safeInvoke<string>("detect_platform_path", { platform });
}

/** Sprawdza, czy katalog nadaje się na ścieżkę platformy; błąd → `false`. */
export function testPlatformPath(platform: PlatformPathKey, path: string): Promise<boolean> {
  return safeInvoke<boolean>("test_platform_path", { platform, path }).then((v) => v === true);
}

/** Zapisuje (`null` usuwa wpis) ręczny katalog platformy w configu.
 *  Rzuca przy błędzie — wywołujący obsługuje `.catch` i pokazuje komunikat w UI. */
export async function setPlatformPath(
  platform: PlatformPathKey,
  path: string | null,
): Promise<void> {
  if (!hasTauri()) return; // dev w przeglądarce — no-op
  try {
    await invoke<null>("set_platform_path", { platform, path });
  } catch (err) {
    console.warn(`[api] invoke(set_platform_path) failed:`, err);
    throw err;
  }
}

/* --- Biblioteka (Etap 3) --- */

/** Kształt biblioteki — dokładnie jak w backendzie (`Library` w models.rs),
 *  pola snake_case bez mapowania, żeby nie mnożyć adapterów. */
export interface LibraryData {
  /** Wersja schematu `library.json` (backend migruje i zawsze zapisuje bieżącą). */
  schema_version?: number;
  favorites: string[];
  hidden: string[];
  pinned: string[];
  custom_games: {
    id: string;
    name: string;
    exe_path: string;
    platform: string;
    icon: string | null;
    banner: string | null;
    color: string | null;
    added_at: number;
    /** Import profilu z inną ścieżką: `true` = `.exe` nie istnieje na tej maszynie
     *  (kafel pokazuje wariant naprawy — `pickAndRepairCustomGame`; po zapisie
     *  `set_custom_game_path` czyści flagę, więc stan wraca bez restartu). */
    needs_repair?: boolean;
  }[];
  last_played: Record<string, number>; // id gry → ms epoch
  /** Przypisane konto Steam: id gry → `account_name`. Brak klucza = „auto"
   *  (`LastOwner` z ACF, czyli dotychczasowe zachowanie startu). */
  accounts: Record<string, string>;
  sort_mode: "name_asc" | "name_desc" | "last_played" | "platform" | "date_added";
  /** Własne okładki: klucz `"{platform}:{id}"` → absolutna ścieżka pliku. */
  covers?: Record<string, string>;
  /** Własne grafiki per rodzaj (`"grid"`, `"icon"`, …): klucz `"{platform}:{id}"` → ścieżki. */
  art?: Record<string, Record<string, string>>;
}

/** Cała biblioteka; poza Tauri / przy błędzie → `null` (wywołujący daje domyślne). */
export function getLibrary(): Promise<LibraryData | null> {
  return safeInvoke<LibraryData>("get_library");
}

/** Zapisuje bibliotekę; poza Tauri — no-op.
 *  Domyślnie `force: false` = backend odrzuci zapis pustej biblioteki nad plikiem
 *  z danymi (`Err("odmowa nadpisania pustą biblioteką")`).
 *  `opts.allowClear === true` wysyła `force: true` — wyłącznie celowe wyczyszczenie
 *  biblioteki przez użytkownika (`hasUserData` w `library.ts` sprawdza, że przed
 *  mutacją były dane, a po niej biblioteka jest pusta).
 *  Rzuca `Error` z komunikatem backendu (konwencja `setPlatformPath`/`invokeStrict`) —
 *  wołający decyduje, czy pokazać błąd, czy tylko zalogować. */
export async function saveLibrary(
  lib: LibraryData,
  opts?: { allowClear?: boolean },
): Promise<void> {
  if (!hasTauri()) return; // dev w przeglądarce — no-op
  await invokeStrict<null>("set_library", {
    library: lib,
    force: opts?.allowClear === true,
  });
}

/* --- Gry własne (dodawanie/usuwanie wpisu w `library.json`) --- */

/** Wpis własnej gry — dokładnie `CustomGame` z `config.rs` (snake_case jak w `library.json`). */
export type CustomGameEntry = LibraryData["custom_games"][number];

/** Dodaje własną grę spoza launcherów. Twarda walidacja (nazwa, istniejący `.exe`,
 *  znana platforma) jest w backendzie — `ok: false` niesie jego komunikat po polsku
 *  i jest przeznaczony do pokazania wprost w formularzu. */
export async function addCustomGame(
  name: string,
  exePath: string,
  platform?: Platform,
): Promise<InvokeResult<CustomGameEntry>> {
  if (!hasTauri()) return { ok: false, error: "Brak środowiska Tauri." };
  const args: Record<string, unknown> = { name, exePath };
  // Brak platformy = `None` w backendzie (→ `"other"`); nie wysyłamy `undefined`.
  if (platform) args.platform = platform;
  return safeInvokeResult<CustomGameEntry>("add_custom_game", args);
}

/** Wskazuje nowy plik `.exe` dla istniejącej własnej gry (naprawa po imporcie profilu
 *  z innego PC). Backend waliduje, że plik istnieje, zapisuje ścieżkę i czyści
 *  `needs_repair`; `ok: false` niesie jego komunikat po polsku do pokazania wprost. */
export async function setCustomGamePath(
  id: string,
  exePath: string,
): Promise<InvokeResult<CustomGameEntry>> {
  if (!hasTauri()) return { ok: false, error: "Brak środowiska Tauri." };
  return safeInvokeResult<CustomGameEntry>("set_custom_game_path", { id, exePath });
}

/** Usuwa wpis własnej gry (razem z jej katalogiem grafiki — best-effort w backendzie).
 *  Brak wpisu o danym `id` to `ok: false`, więc UI wie, że nic nie usunięto. */
export async function removeCustomGame(id: string): Promise<InvokeResult<null>> {
  if (!hasTauri()) return { ok: false, error: "Brak środowiska Tauri." };
  return safeInvokeResult<null>("remove_custom_game", { id });
}

/** Wynik startu gry — `ok: false` niesie surowy błąd backendu do UI. */
export type LaunchOutcome = { ok: true } | { ok: false; error: unknown };

/** Uruchamia grę BEZ połykania błędu — dla miejsc, które pokazują komunikat
 *  (dock: kafel, wyszukiwanie, menu kontekstowe). */
export async function launchGameSafe(
  id: string,
  launchTarget: string,
  exePath?: string,
): Promise<LaunchOutcome> {
  if (!hasTauri()) return { ok: false, error: "brak środowiska Tauri" };
  try {
    // Tauri mapuje camelCase → snake_case automatycznie (launchTarget → launch_target).
    await invoke<null>("launch_game", { id, launchTarget, exePath: exePath ?? null });
    return { ok: true };
  } catch (error) {
    return { ok: false, error };
  }
}

/** Uruchamia grę (backend sam dopisuje `last_played`). Zwraca powodzenie —
 *  to akcja użytkownika, UI pokazuje komunikat zamiast wysypywać aplikację. */
export async function launchGame(
  id: string,
  launchTarget: string,
  exePath?: string,
): Promise<boolean> {
  const result = await launchGameSafe(id, launchTarget, exePath);
  if (!result.ok) console.warn(`[api] launch_game(${id}) nie powiódł się:`, result.error);
  return result.ok;
}

/* --- Aktualizacje --- */

/** Wynik `check_for_updates`. Komenda backendu nigdy nie rzuca — błąd sieci
 *  trafia do `error`; wrapper i tak łapie odrzucony `invoke` defensywnie. */
export interface UpdateCheckResult {
  current: string;
  latest: string | null;
  available: boolean;
  notes: string | null;
  url: string | null;
  error: string | null;
}

/** Etap auto-instalacji aktualizacji (`install_update`). */
export type UpdateStage = "downloading" | "installing" | "restarting";

/** Payload eventu Tauri `update-progress` w trakcie `install_update`. */
export interface UpdateProgress {
  downloaded: number;
  total: number | null;
  stage: UpdateStage;
}

/** Nazwa eventu Tauri z postępem auto-instalacji. */
export const UPDATE_PROGRESS_EVENT = "update-progress";

/** Strona wydań — fallback, gdy backend nie zwrócił `url`. */
export const RELEASES_FALLBACK_URL =
  "https://github.com/agentdaycare/FinalLauncher/releases/latest";

/** Uruchamia auto-instalację (`install_update`): backend pobiera podpisany
 *  pakiet, startuje instalator NSIS w trybie passive i restartuje aplikację
 *  (proces może się zakończyć, zanim promise się rozwiąże). Odrzucenie to
 *  `Error` — UI pokazuje błąd instalacji i pozwala ponowić. */
export function installUpdate(): Promise<void> {
  return invokeStrict<void>("install_update");
}

/** Sprawdza dostępność aktualizacji. NIGDY nie odrzuca: odrzucony `invoke`
 *  (albo brak Tauri) wraca jako wynik z wypełnionym `error`. */
export async function checkForUpdates(): Promise<UpdateCheckResult> {
  if (!hasTauri()) {
    return {
      current: "",
      latest: null,
      available: false,
      notes: null,
      url: null,
      error: "Brak środowiska Tauri.",
    };
  }
  try {
    return await invoke<UpdateCheckResult>("check_for_updates");
  } catch (err) {
    console.warn("[api] invoke(check_for_updates) failed:", err);
    return {
      current: "",
      latest: null,
      available: false,
      notes: null,
      url: null,
      error: err instanceof Error ? err.message : String(err),
    };
  }
}

/** Otwiera stronę wydania w przeglądarce (`open_release_url`). Zwraca `false`
 *  zamiast rzucać — wywołujący decyduje, czy pokazać komunikat. */
export async function openReleaseUrl(url: string | null): Promise<boolean> {
  const target = url && url.trim() !== "" ? url : RELEASES_FALLBACK_URL;
  if (!hasTauri()) return false;
  try {
    await invoke<null>("open_release_url", { url: target });
    return true;
  } catch (err) {
    console.warn("[api] invoke(open_release_url) failed:", err);
    return false;
  }
}
