//! Wykrywanie launcherów i celu ich uruchomienia (`list_launchers`).
//!
//! Dla każdego klienta istnieje lista kandydatów: discovery (wpis `Uninstall`
//! → `App Paths` → skrót Menu Start, patrz [`discovery`]) → wpis z rejestru →
//! zmienne środowiskowe (`ProgramFiles`, `LOCALAPPDATA`, `ProgramData`) →
//! katalogi AppX w `%LOCALAPPDATA%\Packages`. Kandydaci są sprawdzani po kolei
//! i brany jest pierwszy istniejący plik, więc nie zakładamy z góry, na którym
//! dysku ktoś trzyma klienta. Ten moduł nie skanuje gier — tylko same launchery.

use std::path::{Path, PathBuf};

use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use winreg::RegKey;

use crate::launchers::discovery::{self, InstallEntry};
use crate::models::LauncherStatus;

/// Cel uruchomienia launchera.
pub enum LauncherTarget {
    /// Zwykły plik `.exe` (ścieżka bezwzględna).
    Exe(PathBuf),
    /// Aplikacja AppX/MSIX: brak zwykłej ścieżki, uruchamiana przez
    /// `explorer.exe shell:AppsFolder\<AUMID>`.
    Appx(String),
}

impl LauncherTarget {
    /// Ciąg celu zapisywany w `LauncherStatus::exe`: ścieżka pliku albo
    /// `shell:AppsFolder\` + AUMID (np. `Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.XboxApp`).
    pub fn target_string(&self) -> String {
        match self {
            LauncherTarget::Exe(path) => path.to_string_lossy().into_owned(),
            LauncherTarget::Appx(aumid) => format!("shell:AppsFolder\\{aumid}"),
        }
    }
}

/// Identyfikator pakietu Xbox PC App (rodzina pakietów AppX).
const XBOX_PACKAGE: &str = "Microsoft.GamingApp_8wekyb3d8bbwe";
/// AUMID aplikacji Xbox (do `shell:AppsFolder\…`).
const XBOX_AUMID: &str = "Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.XboxApp";
/// Identyfikator pakietu Minecraft Launcher (wersja ze Sklepu Microsoft).
const MINECRAFT_PACKAGE: &str = "Microsoft.4297127D64EC6_8wekyb3d8bbwe";
/// AUMID aplikacji Minecraft Launcher (wersja ze Sklepu Microsoft).
/// `!Minecraft` to `Application Id` z `appxmanifest.xml` pakietu 2.6.2.0
/// (wcześniejsze `!App` było zgadywane i nie uruchamiało nowego launchera).
const MINECRAFT_AUMID: &str = "Microsoft.4297127D64EC6_8wekyb3d8bbwe!Minecraft";

/// Launchery w stałej kolejności widocznej w UI: `(klucz platformy, nazwa)`.
pub const LAUNCHERS: [(&str, &str); 16] = [
    ("steam", "Steam"),
    ("epic", "Epic Games"),
    ("gog", "GOG Galaxy"),
    ("ea", "EA App"),
    ("ubisoft", "Ubisoft Connect"),
    ("battlenet", "Battle.net"),
    ("xbox", "Xbox"),
    ("amazon", "Amazon Games"),
    ("rockstar", "Rockstar Games"),
    ("itch", "itch.io"),
    ("riot", "Riot Client"),
    ("hoyoplay", "HoYoPlay"),
    ("wargaming", "Wargaming Game Center"),
    ("paradox", "Paradox Launcher"),
    ("minecraft", "Minecraft Launcher"),
    ("roblox", "Roblox"),
];

// ── Pomocnicze ───────────────────────────────────────────────────────────────

/// Wartość zmiennej środowiskowej jako ścieżka (pusta → `None`).
fn env_path(var: &str) -> Option<PathBuf> {
    let value = std::env::var_os(var)?;
    let path = PathBuf::from(value);
    (!path.as_os_str().is_empty()).then_some(path)
}

fn program_files() -> Option<PathBuf> {
    env_path("ProgramFiles")
}

fn program_files_x86() -> Option<PathBuf> {
    env_path("ProgramFiles(x86)")
}

fn local_app_data() -> Option<PathBuf> {
    env_path("LOCALAPPDATA")
}

fn program_data() -> Option<PathBuf> {
    env_path("ProgramData")
}

/// Dysk systemowy (`SystemDrive`, domyślnie `C:`) — dla klientów, które
/// instalują się w katalogu głównym dysku (np. `C:\Riot Games`).
fn system_drive() -> PathBuf {
    env_path("SystemDrive").unwrap_or_else(|| PathBuf::from("C:"))
}

/// Pierwszy istniejący plik z listy kandydatów.
fn first_file<I>(candidates: I) -> Option<LauncherTarget>
where
    I: IntoIterator<Item = PathBuf>,
{
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(LauncherTarget::Exe)
}

/// Katalog rozpakowanego pakietu AppX (`%LOCALAPPDATA%\Packages\<pakiet>`).
fn appx_package_dir(package: &str) -> Option<PathBuf> {
    let dir = local_app_data()?.join("Packages").join(package);
    dir.is_dir().then_some(dir)
}

/// `Program Files` i `Program Files (x86)` (w tej kolejności, jeśli istnieją).
fn program_dirs() -> Vec<PathBuf> {
    // 64-bitowe klienty częściej lądują w Program Files, więc ta ścieżka
    // sprawdzana jest pierwsza; dla 32-bitowych klientów i tak sprawdzamy obie.
    let mut out = Vec::new();
    if let Some(pf) = program_files() {
        out.push(pf);
    }
    if let Some(pf86) = program_files_x86() {
        out.push(pf86);
    }
    out
}

// ── Discovery: rejestr/App Paths/skróty ──────────────────────────────────────

/// Reguły discovery per launcher: `(klucz, tokeny DisplayName, tokeny
/// Publisher, nazwa exe)`. Dopasowanie po podciągu bez wielkości liter —
/// katalog bez oczekiwanego `.exe` przegrywa z kolejnym kandydatem.
const DISCOVERY_RULES: &[(&str, &[&str], &[&str], &str)] = &[
    ("steam", &["steam"], &["valve"], "steam.exe"),
    (
        "epic",
        &["epic games"],
        &["epic games"],
        "EpicGamesLauncher.exe",
    ),
    (
        "gog",
        &["gog galaxy", "gog.com"],
        &["gog", "cd projekt"],
        "GalaxyClient.exe",
    ),
    (
        "ea",
        &["ea app", "ea desktop", "origin"],
        &["electronic arts"],
        "EADesktop.exe",
    ),
    (
        "ubisoft",
        &["ubisoft connect", "uplay"],
        &["ubisoft"],
        "UbisoftConnect.exe",
    ),
    (
        "battlenet",
        &["battle.net", "blizzard"],
        &["blizzard"],
        "Battle.net.exe",
    ),
    (
        "amazon",
        &["amazon games"],
        &["amazon"],
        "Amazon Games.exe",
    ),
    (
        "rockstar",
        &["rockstar games launcher", "rockstar"],
        &["rockstar"],
        "Launcher.exe",
    ),
    ("itch", &["itch"], &["itch"], "itch.exe"),
    (
        "hoyoplay",
        &["hoyoplay", "hoyoverse"],
        &["cognosphere", "hoyoverse"],
        "HoYoPlay.exe",
    ),
    (
        "wargaming",
        &["wargaming game center", "wargaming.net"],
        &["wargaming"],
        "wgc.exe",
    ),
    (
        "paradox",
        &["paradox launcher", "paradox interactive"],
        &["paradox interactive"],
        "bootstrapper-v2.exe",
    ),
    (
        "minecraft",
        &["minecraft launcher"],
        &["mojang"],
        "MinecraftLauncher.exe",
    ),
    (
        "riot",
        &["riot client", "riot games"],
        &["riot games"],
        "RiotClientServices.exe",
    ),
];

/// Czy wpis pasuje do tokenów nazwy albo wydawcy (podciąg, bez wielkości liter)?
///
/// Pola wpisu normalizujemy raz, a token reguły też sprowadzamy do małych liter
/// przy porównaniu — token zapisany jako `["EA App"]` musi trafiać.
fn entry_matches(entry: &InstallEntry, names: &[&str], publishers: &[&str]) -> bool {
    let name = entry.display_name.to_lowercase();
    let publisher = entry.publisher.to_lowercase();
    names
        .iter()
        .any(|token| name.contains(&token.to_lowercase()))
        || publishers
            .iter()
            .any(|token| publisher.contains(&token.to_lowercase()))
}

/// Kandydat z discovery dla klucza launchera: katalog instalacji wpisu
/// (z weryfikacją `.exe`), a gdy wpis nie ma katalogu — `DisplayIcon`,
/// `App Paths` i skróty Menu Start (wyłącznie z wpisów pasujących do reguły).
fn discovered(key: &str) -> Option<PathBuf> {
    let (_, names, publishers, exe_name) = *DISCOVERY_RULES
        .iter()
        .find(|(id, _, _, _)| *id == key)?;
    if let Some(path) =
        discovery::find_exe_in_install_dir(|entry| entry_matches(entry, names, publishers), exe_name)
    {
        return Some(path);
    }
    // Dla generycznych nazw (Rockstar `Launcher.exe`) fallback mógłby zwrócić
    // cudzy plik, a te launchery mają własne źródła (rejestr `InstallFolder`,
    // stałe ścieżki), więc go pomijamy.
    if exe_name.eq_ignore_ascii_case("Launcher.exe") {
        return None;
    }
    discovery::find_exe_named(|entry| entry_matches(entry, names, publishers), exe_name)
}

// ── Launchery: pojedyncze detektory ──────────────────────────────────────────

/// Steam: discovery (`Steam`/`Valve`), potem rejestr (`HKCU\Software\Valve\Steam`
/// → `SteamPath`) — ponownie użyta detekcja katalogu ze skanera Steam, więc
/// lista źródeł jest identyczna jak przy grach.
fn steam() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("steam") {
        candidates.push(path);
    }
    if let Some(dir) = crate::launchers::steam::detect_steam_path() {
        candidates.push(dir.join("steam.exe"));
    }
    first_file(candidates)
}

/// Katalog instalacji Epic wyciągnięty z wartości `ModSdkCommand`
/// (`…\Epic Games\Launcher\Engine\Binaries\Win64\EpicGamesLauncher.exe …` albo
/// `…\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe`). Rozpoznaje linię
/// poleceń w cudzysłowach, z argumentami i bez nich.
fn epic_install_dir_from_command(command: &str) -> Option<PathBuf> {
    let trimmed = command.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Sama ścieżka `.exe`: w cudzysłowach albo do pierwszego `.exe`.
    let raw_path = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let end = lower.find(".exe")? + ".exe".len();
        &trimmed[..end]
    };
    // Zdejmujemy końcówkę `…\{Portal|Engine}\Binaries\{Win32|Win64}\<plik>.exe`.
    let mut dir = std::path::Path::new(raw_path).parent()?.to_path_buf();
    let mut stripped = false;
    while let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "binaries" | "win32" | "win64" | "portal" | "engine"
        ) {
            dir = dir.parent()?.to_path_buf();
            stripped = true;
        } else {
            break;
        }
    }
    (stripped && dir.file_name().is_some()).then_some(dir)
}

/// Katalog instalacji Epic z rejestru `HKCU\Software\Epic Games\EOS` → `ModSdkCommand`.
/// HKLM (`WOW6432Node`) trzyma tylko `AppDataPath`, więc nie jest tu używany.
fn epic_registry_dir() -> Option<PathBuf> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(r"Software\Epic Games\EOS").ok()?;
    let command: String = key.get_value("ModSdkCommand").ok()?;
    epic_install_dir_from_command(&command)
}

/// Kandydaci `EpicGamesLauncher.exe` dla listy katalogów instalacji Epic:
/// dla każdego katalogu najpierw `Portal\Binaries\Win64`, potem
/// `Portal\Binaries\Win32`. Kolejność jest deterministyczna, a ścieżki
/// zduplikowane (np. rejestr pokazuje ten sam katalog co fallback) są
/// pomijane — wynik idzie wprost do [`first_file`].
fn epic_launcher_candidates<I>(roots: I) -> Vec<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut out: Vec<PathBuf> = Vec::new();
    for root in roots {
        for arch in ["Win64", "Win32"] {
            let path = root
                .join("Portal")
                .join("Binaries")
                .join(arch)
                .join("EpicGamesLauncher.exe");
            let duplicate = out.iter().any(|existing| {
                existing
                    .to_string_lossy()
                    .eq_ignore_ascii_case(&path.to_string_lossy())
            });
            if !duplicate {
                out.push(path);
            }
        }
    }
    out
}

/// Epic: discovery (`Epic Games`), potem rejestr (`ModSdkCommand`), potem
/// standardowe katalogi instalatora poza Program Files (`C:\EpicGames\…`),
/// na końcu Program Files.
fn epic() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("epic") {
        candidates.push(path);
    }
    let mut roots = Vec::new();
    if let Some(dir) = epic_registry_dir() {
        roots.push(dir);
    }
    // Instalator Epic domyślnie proponuje `C:\EpicGames`, a użytkownik może
    // dołożyć jeszcze folder `Epic Games` — sprawdzamy oba warianty.
    roots.push(PathBuf::from(r"C:\EpicGames\Epic Games\Launcher"));
    roots.push(PathBuf::from(r"C:\EpicGames\Launcher"));
    roots.extend(
        program_dirs()
            .into_iter()
            .map(|base| base.join("Epic Games").join("Launcher")),
    );

    candidates.extend(epic_launcher_candidates(roots));
    first_file(candidates)
}

fn gog() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("gog") {
        candidates.push(path);
    }
    candidates.extend(
        program_dirs()
            .into_iter()
            .map(|base| base.join("GOG Galaxy").join("GalaxyClient.exe")),
    );
    first_file(candidates)
}

fn ea() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("ea") {
        candidates.push(path);
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Electronic Arts")
                .join("EA Desktop")
                .join("EA Desktop")
                .join("EADesktop.exe"),
        );
        // Klient legacy (Origin) — część instalacji go jeszcze ma.
        candidates.push(base.join("Origin").join("Origin.exe"));
    }
    first_file(candidates)
}

fn ubisoft() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("ubisoft") {
        candidates.push(path);
    }
    candidates.extend(program_dirs().into_iter().map(|base| {
        base.join("Ubisoft")
            .join("Ubisoft Game Launcher")
            .join("UbisoftConnect.exe")
    }));
    first_file(candidates)
}

fn battlenet() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("battlenet") {
        candidates.push(path);
    }
    for base in program_dirs() {
        let dir = base.join("Battle.net");
        candidates.push(dir.join("Battle.net.exe"));
        candidates.push(dir.join("Battle.net Launcher.exe"));
    }
    first_file(candidates)
}

/// Xbox PC App: brak zwykłego `.exe` — sprawdzamy katalog pakietu AppX
/// i zwracamy AUMID do `shell:AppsFolder\…`.
fn xbox() -> Option<LauncherTarget> {
    appx_package_dir(XBOX_PACKAGE).map(|_| LauncherTarget::Appx(XBOX_AUMID.to_string()))
}

fn amazon() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("amazon") {
        candidates.push(path);
    }
    if let Some(base) = local_app_data() {
        candidates.push(
            base.join("Amazon Games")
                .join("App")
                .join("Amazon Games.exe"),
        );
    }
    first_file(candidates)
}

/// Rockstar: discovery, potem rejestr `HKLM\SOFTWARE\WOW6432Node\Rockstar
/// Games\Launcher` → `InstallFolder`, plik `Launcher.exe`.
fn rockstar() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("rockstar") {
        candidates.push(path);
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for subkey in [
        r"SOFTWARE\WOW6432Node\Rockstar Games\Launcher",
        r"SOFTWARE\Rockstar Games\Launcher",
    ] {
        let Ok(key) = hklm.open_subkey(subkey) else {
            continue;
        };
        let Ok(value) = key.get_value::<String, _>("InstallFolder") else {
            continue;
        };
        let dir = value.trim().trim_end_matches(['\\', '/']);
        if !dir.is_empty() {
            candidates.push(PathBuf::from(dir).join("Launcher.exe"));
        }
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Rockstar Games")
                .join("Launcher")
                .join("Launcher.exe"),
        );
    }
    first_file(candidates)
}

/// Najnowszy (po czasie modyfikacji katalogu) plik `<dir>\<prefix>*\<exe_name>`
/// — układ instalacji Squirrel (itch.io, Discord, Slack).
fn newest_versioned_exe(dir: &Path, prefix: &str, exe_name: &str) -> Option<PathBuf> {
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with(prefix) {
            continue;
        }
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let exe = path.join(exe_name);
        if !exe.is_file() {
            continue;
        }
        let modified = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
            best = Some((modified, exe));
        }
    }
    best.map(|(_, exe)| exe)
}

fn itch() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("itch") {
        candidates.push(path);
    }
    if let Some(mut base) = local_app_data() {
        // Squirrel: `%LOCALAPPDATA%\itch\app-<wersja>\itch.exe`
        if let Some(exe) = newest_versioned_exe(&base.join("itch"), "app-", "itch.exe") {
            candidates.push(exe);
        }
        candidates.push(base.join("itch").join("itch.exe"));
        base.push("Programs");
        base.push("itch");
        base.push("itch.exe");
        candidates.push(base);
    }
    for base in program_dirs() {
        candidates.push(base.join("itch").join("itch.exe"));
    }
    first_file(candidates)
}

fn riot() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("riot") {
        candidates.push(path);
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Riot Games")
                .join("Riot Client")
                .join("RiotClientServices.exe"),
        );
    }
    candidates.push(
        system_drive()
            .join("Riot Games")
            .join("Riot Client")
            .join("RiotClientServices.exe"),
    );
    first_file(candidates)
}

fn hoyoplay() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("hoyoplay") {
        candidates.push(path);
    }
    for base in program_dirs() {
        let dir = base.join("HoYoPlay");
        candidates.push(dir.join("HoYoPlay.exe"));
        candidates.push(dir.join("launcher.exe"));
    }
    first_file(candidates)
}

fn wargaming() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("wargaming") {
        candidates.push(path);
    }
    if let Some(pd) = program_data() {
        candidates.push(pd.join("Wargaming.net").join("GameCenter").join("wgc.exe"));
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Wargaming.net")
                .join("GameCenter")
                .join("wgc.exe"),
        );
    }
    first_file(candidates)
}

fn paradox() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("paradox") {
        candidates.push(path);
    }
    if let Some(mut base) = local_app_data() {
        base.push("Programs");
        base.push("Paradox Interactive");
        base.push("launcher");
        base.push("bootstrapper-v2.exe");
        candidates.push(base);
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Paradox Interactive")
                .join("launcher")
                .join("bootstrapper-v2.exe"),
        );
    }
    first_file(candidates)
}

/// Wybór celu dla Minecrafta: najpierw AppX (nowy launcher ze Sklepu),
/// dopiero bez pakietu Store — klasyczny `.exe` z listy kandydatów.
/// Stary instalator MSI (`MinecraftLauncher.exe`) bywa obecny obok nowego
/// pakietu i wtedy nie otwiera już okna, więc AppX ma priorytet.
fn pick_minecraft_with<F>(appx_available: bool, candidates: Vec<PathBuf>, exists: F) -> Option<LauncherTarget>
where
    F: Fn(&Path) -> bool,
{
    if appx_available {
        return Some(LauncherTarget::Appx(MINECRAFT_AUMID.to_string()));
    }
    candidates
        .into_iter()
        .find(|p| exists(p))
        .map(LauncherTarget::Exe)
}

/// Minecraft Launcher: najpierw AppX (Sklep), potem discovery i klasyczny instalator.
fn minecraft() -> Option<LauncherTarget> {
    let mut candidates = Vec::new();
    if let Some(path) = discovered("minecraft") {
        candidates.push(path);
    }
    for base in program_dirs() {
        candidates.push(
            base.join("Minecraft Launcher")
                .join("MinecraftLauncher.exe"),
        );
    }
    let appx = appx_package_dir(MINECRAFT_PACKAGE).is_some();
    pick_minecraft_with(appx, candidates, |p| p.is_file())
}

/// Roblox: najnowszy katalog `%LOCALAPPDATA%\Roblox\Versions\version-*\`
/// zawierający `RobloxPlayerLauncher.exe` (kolejność po czasie modyfikacji).
fn roblox() -> Option<LauncherTarget> {
    let versions = local_app_data()?.join("Roblox").join("Versions");
    let entries = std::fs::read_dir(versions).ok()?;
    let mut best: Option<(std::time::SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with("version-") {
            continue;
        }
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        let exe = dir.join("RobloxPlayerLauncher.exe");
        if !exe.is_file() {
            continue;
        }
        let modified = std::fs::metadata(&dir)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH);
        if best.as_ref().map(|(t, _)| modified > *t).unwrap_or(true) {
            best = Some((modified, exe));
        }
    }
    best.map(|(_, path)| LauncherTarget::Exe(path))
}

// ── API ──────────────────────────────────────────────────────────────────────

/// Cel uruchomienia launchera po kluczu platformy (`"steam"`, `"battlenet"`…)
/// z uwzględnieniem aliasów z `canonical_platform` (`"battle.net"`, `"epic games"`…).
/// `None` = launcher nieznany lub niezainstalowany.
pub fn detect_launcher(key: &str) -> Option<LauncherTarget> {
    match crate::launchers::canonical_platform(key).as_str() {
        "steam" => steam(),
        "epic" => epic(),
        "gog" => gog(),
        "ea" => ea(),
        "ubisoft" => ubisoft(),
        "battlenet" => battlenet(),
        "xbox" => xbox(),
        "amazon" => amazon(),
        "rockstar" => rockstar(),
        "itch" => itch(),
        "riot" => riot(),
        "hoyoplay" => hoyoplay(),
        "wargaming" => wargaming(),
        "paradox" => paradox(),
        "minecraft" => minecraft(),
        "roblox" => roblox(),
        _ => None,
    }
}

/// Ścieżka pliku `.exe` launchera. Dla aplikacji AppX/MSIX (Xbox, awaryjnie
/// Minecraft) zwraca `None` — ich cel uruchomienia to AUMID, dostępny przez
/// `detect_launcher(...).target_string()`.
pub fn detect_launcher_exe(key: &str) -> Option<PathBuf> {
    match detect_launcher(key)? {
        LauncherTarget::Exe(path) => Some(path),
        LauncherTarget::Appx(_) => None,
    }
}

/// Status wszystkich 16 launcherów w stałej kolejności `LAUNCHERS`.
pub fn list_launchers() -> Vec<LauncherStatus> {
    LAUNCHERS
        .iter()
        .map(|(id, name)| {
            let exe = detect_launcher(id).map(|t| t.target_string());
            LauncherStatus {
                id: (*id).to_string(),
                name: (*name).to_string(),
                installed: exe.is_some(),
                exe,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Platform;

    /// Każdy wpis listy musi mieć unikalny klucz znany `Platform::from_key`
    /// (inaczej frontend dostanie `id`, którego nie rozpozna).
    #[test]
    fn launcher_list_is_complete_and_consistent() {
        assert_eq!(LAUNCHERS.len(), 16);
        let mut ids: Vec<&str> = LAUNCHERS.iter().map(|(id, _)| *id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 16, "zduplikowany klucz na liście launcherów");

        for (id, name) in LAUNCHERS {
            assert!(!name.is_empty(), "brak nazwy dla {id}");
            let platform = Platform::from_key(id)
                .unwrap_or_else(|| panic!("klucz {id} nieznany w Platform::from_key"));
            assert_eq!(platform.key(), id, "round-trip klucza {id}");
            assert_eq!(format!("{platform:?}").to_lowercase(), id);
        }
    }

    /// Kolejność na liście jest kontraktem UI — pilnujemy skrajnych pozycji.
    #[test]
    fn launcher_order_is_stable() {
        assert_eq!(LAUNCHERS[0].0, "steam");
        assert_eq!(LAUNCHERS[15].0, "roblox");
    }

    #[test]
    fn target_string_for_appx_uses_shell_prefix() {
        let target = LauncherTarget::Appx(XBOX_AUMID.to_string());
        assert_eq!(
            target.target_string(),
            "shell:AppsFolder\\Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.XboxApp"
        );
        let exe = LauncherTarget::Exe(PathBuf::from(r"C:\Steam\steam.exe"));
        assert_eq!(exe.target_string(), r"C:\Steam\steam.exe");
    }

    /// `ModSdkCommand` z HKCU wskazuje plik `.exe` w `Engine\Binaries\…` —
    /// katalog instalacji to fragment przed `\Engine\`.
    #[test]
    fn epic_install_dir_parses_mod_sdk_command() {
        let cmd = r"C:\EpicGames\Epic Games\Launcher\Engine\Binaries\Win64\EpicGamesLauncher.exe -openlinkingprotocol";
        assert_eq!(
            epic_install_dir_from_command(cmd),
            Some(PathBuf::from(r"C:\EpicGames\Epic Games\Launcher"))
        );
        let quoted =
            r#""D:/Gry/Epic Games/Launcher/Engine/Binaries/Win64/EpicGamesLauncher.exe" -silent"#;
        assert_eq!(
            epic_install_dir_from_command(quoted),
            Some(PathBuf::from("D:/Gry/Epic Games/Launcher"))
        );
        // Rzeczywista wartość z tej maszyny: Portal zamiast Engine, ukośniki w przód.
        assert_eq!(
            epic_install_dir_from_command(
                "C:/EpicGames/Epic Games/Launcher/Portal/Binaries/Win64/EpicGamesLauncher.exe"
            ),
            Some(PathBuf::from("C:/EpicGames/Epic Games/Launcher"))
        );
        assert_eq!(
            epic_install_dir_from_command(
                r"C:\EpicGames\Epic Games\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe"
            ),
            Some(PathBuf::from(r"C:\EpicGames\Epic Games\Launcher"))
        );
        assert_eq!(
            epic_install_dir_from_command(r"C:\Windows\notepad.exe"),
            None
        );
        assert_eq!(epic_install_dir_from_command(""), None);
    }

    /// Win64 jest sprawdzany przed Win32 (nowsze instalacje), a powtórzony
    /// katalog nie tworzy duplikatów kandydatów.
    #[test]
    fn epic_launcher_candidates_prefer_win64() {
        let roots = vec![
            PathBuf::from(r"C:\EpicGames\Epic Games\Launcher"),
            PathBuf::from(r"c:\epicgames\epic games\launcher"),
            PathBuf::from(r"D:\Gry\Launcher"),
        ];
        let got = epic_launcher_candidates(roots);
        assert_eq!(
            got,
            vec![
                PathBuf::from(r"C:\EpicGames\Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"),
                PathBuf::from(r"C:\EpicGames\Epic Games\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe"),
                PathBuf::from(r"D:\Gry\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"),
                PathBuf::from(r"D:\Gry\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe"),
            ]
        );
    }

    /// Predykat discovery dopasowuje tokeny nazwy i wydawcy bez wielkości
    /// liter. Dane są wstrzykiwane — test nie dotyka prawdziwego rejestru.
    #[test]
    fn discovery_predicate_matches_name_and_publisher() {
        fn entry(name: &str, publisher: &str) -> InstallEntry {
            InstallEntry {
                display_name: name.to_string(),
                publisher: publisher.to_string(),
                install_location: None,
                display_icon: None,
            }
        }

        let (_, names, publishers, _) = *DISCOVERY_RULES
            .iter()
            .find(|(id, _, _, _)| *id == "ea")
            .expect("brak reguły discovery dla ea");
        assert!(entry_matches(&entry("EA app", ""), names, publishers));
        assert!(entry_matches(&entry("", "Electronic Arts"), names, publishers));
        assert!(!entry_matches(
            &entry("Discord", "Discord Inc."),
            names,
            publishers
        ));
    }

    /// Token reguły zapisany wielkimi literami musi trafiać tak samo jak mały —
    /// inaczej reguła cicho przestaje działać po zmianie pisowni w tabeli.
    #[test]
    fn discovery_predicate_lowercases_rule_tokens() {
        fn entry(name: &str, publisher: &str) -> InstallEntry {
            InstallEntry {
                display_name: name.to_string(),
                publisher: publisher.to_string(),
                install_location: None,
                display_icon: None,
            }
        }

        assert!(entry_matches(
            &entry("ea app", ""),
            &["EA App"],
            &["Electronic Arts"]
        ));
        assert!(entry_matches(&entry("", "Ubisoft"), &[], &["UBISOFT"]));
        assert!(!entry_matches(&entry("EA app", ""), &[], &["Electronic Arts"]));
    }

    /// Każdy launcher z discovery ma niepustą nazwę `.exe`, a klucz reguły
    /// istnieje na liście `LAUNCHERS` (inaczej discovery nigdy się nie uruchomi).
    #[test]
    fn discovery_rules_match_launcher_list() {
        for (id, _, _, exe) in DISCOVERY_RULES {
            assert!(
                LAUNCHERS.iter().any(|(key, _)| key == id),
                "reguła discovery dla nieznanego launchera {id}"
            );
            assert!(
                exe.to_lowercase().ends_with(".exe"),
                "reguła {id} nie wskazuje pliku .exe"
            );
        }
        for key in [
            "steam",
            "epic",
            "gog",
            "ea",
            "ubisoft",
            "battlenet",
            "amazon",
            "rockstar",
            "itch",
            "hoyoplay",
            "wargaming",
            "paradox",
            "minecraft",
            "riot",
        ] {
            assert!(
                DISCOVERY_RULES.iter().any(|(id, _, _, _)| *id == key),
                "brak reguły discovery dla {key}"
            );
        }
    }

    /// Nieznany klucz nie może udawać wykrytego launchera (test nie zależy od
    /// tego, co jest zainstalowane na maszynie).
    #[test]
    fn unknown_key_returns_none() {
        assert!(detect_launcher("nie-ma-takiego-launchera").is_none());
        assert!(detect_launcher_exe("nie-ma-takiego-launchera").is_none());
        assert!(detect_launcher("").is_none());
    }

    /// Stała AUMID wskazuje aplikację z manifestu pakietu Store (`!Minecraft`).
    #[test]
    fn minecraft_aumid_matches_manifest() {
        assert_eq!(
            MINECRAFT_AUMID,
            "Microsoft.4297127D64EC6_8wekyb3d8bbwe!Minecraft"
        );
    }

    /// Nowy launcher ze Sklepu ma priorytet nad starym `MinecraftLauncher.exe`.
    #[test]
    fn minecraft_prefers_appx_over_legacy_exe() {
        let legacy = PathBuf::from(r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe");
        let picked = pick_minecraft_with(true, vec![legacy], |_| true);
        match picked {
            Some(LauncherTarget::Appx(aumid)) => assert_eq!(aumid, MINECRAFT_AUMID),
            _ => panic!("oczekiwano Appx"),
        }
    }

    /// Bez pakietu Store wybierany jest pierwszy istniejący klasyczny `.exe`.
    #[test]
    fn minecraft_falls_back_to_legacy_exe() {
        let missing = PathBuf::from(r"C:\nie\ma\MinecraftLauncher.exe");
        let legacy = PathBuf::from(r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe");
        let picked = pick_minecraft_with(
            false,
            vec![missing.clone(), legacy.clone()],
            |p| p == legacy.as_path(),
        );
        match picked {
            Some(LauncherTarget::Exe(path)) => assert_eq!(path, legacy),
            _ => panic!("oczekiwano Exe"),
        }
    }

    /// Bez AppX i bez pliku `.exe` launcher nie jest wykryty.
    #[test]
    fn minecraft_none_without_appx_and_exe() {
        let missing = PathBuf::from(r"C:\nie\ma\MinecraftLauncher.exe");
        assert!(pick_minecraft_with(false, vec![missing], |_| false).is_none());
        assert!(pick_minecraft_with(false, Vec::new(), |_| false).is_none());
    }
}
