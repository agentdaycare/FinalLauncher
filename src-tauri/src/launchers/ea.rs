//! Skaner gier EA (EA app + legacy Origin).
//!
//! EA app (nowy format) zapisuje zainstalowane gry jako wpisy deinstalatora w
//! `HKLM\SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall`
//! (`Publisher = Electronic Arts`, `UninstallString` z `EAInstaller\...\Cleanup.exe
//! uninstall_game`). Metadane gry są w `<InstallLocation>\__Installer\installerdata.xml`:
//! `contentID` (stabilne ID, np. Skate `1184493`), `gameTitle` i `filePath`
//! launchera (np. `EAAnticheat.GameServiceLauncher.exe`). `InstallLocation` i
//! `DisplayIcon` wskazują katalog i exe gry. `%ProgramData%\EA Desktop\InstallData`
//! to tylko mapy sum kontrolnych (`map.eacrc`) i zostają po odinstalowaniu, więc
//! nie są źródłem prawdy o zainstalowanych grach.
//!
//! Stary format Origin (klucze `Electronic Arts` / `EA Games` w rejestrze) nadal
//! jest skanowany jako uzupełnienie (tylko gdy znany jest katalog `root`) i łączony
//! z nowym bez duplikatów.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use winreg::enums::*;
use winreg::RegKey;

use crate::models::{Game, Platform};

/// Ścieżki rejestru HKLM, w których stary Origin/EA zapisywał gry.
/// Pierwsza zawiera gry zagnieżdżone (np. `EA Games\<gra>`), druga — gry EA App.
const EA_PATHS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\Electronic Arts",
    r"SOFTWARE\Electronic Arts\EA Core\Installed Games",
];

/// Klucze rejestru z katalogami instalacji EA (starszy Origin i EA App).
const EA_INSTALL_KEYS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\EA Games",
    r"SOFTWARE\WOW6432Node\Electronic Arts\EA Games",
];

/// Klucze rejestru z katalogiem klienta EA app (fallback detekcji, gdy nie ma
/// jeszcze żadnej gry w katalogu `EA Games`).
const EA_DESKTOP_KEYS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\Electronic Arts\EA Desktop",
    r"SOFTWARE\Electronic Arts\EA Desktop",
];

/// Klucze rejestru z wpisami deinstalatora (32- i 64-bitowe).
const UNINSTALL_KEYS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
];

/// Maksymalna głębokość rekurencji pod `Electronic Arts` (0 = `EA Games`, 1 = gra…).
const MAX_DEPTH: u32 = 2;

/// Maksymalny rozmiar `installerdata.xml`, jaki czytamy (ochrona przed śmieciem).
const MAX_INSTALLERDATA_BYTES: u64 = 4 * 1024 * 1024;

/// Słowa w nazwie/tytule, które wskazują dodatek/DLC, a nie pełną grę.
const ADDON_WORDS: &[&str] = &[
    "dlc",
    "addon",
    "addons",
    "expansion",
    "upgrade",
    "booster",
    "dodatek",
    "dodatki",
    "dodatku",
    "rozszerzenie",
];

/// Frazy typowe dla dodatków/DLC (po tokenizacji `-`/spacje mogą zniknąć).
const ADDON_PHRASES: &[&str] = &[
    "add-on",
    "add on",
    "season pass",
    "bonus content",
    "bonus pack",
    "content pack",
    "starter pack",
    "welcome pack",
    "expansion pack",
    "deluxe content",
    "deluxe upgrade",
];

/// Prefiksy nazw plików `.exe`, których `DisplayIcon` nie może wskazywać jako
/// gry (deinstalatory, instalery, helpery EA, redistributable).
const HELPER_EXE_PREFIXES: &[&str] = &[
    "unins",
    "setup",
    "cleanup",
    "touchup",
    "redist",
    "vcredist",
    "vc_redist",
    "dxsetup",
    "dxwebsetup",
    "ue4prereq",
    "ue5prereq",
    "eauninstall",
    "eadesktop",
    "ealauncher",
    "eabackgroundservice",
    "eaconnect",
    "eaerrorreporter",
    "eacrashreporter",
    "originlegacycli",
    "gameinput",
    "eainstaller",
    "eaanticheat.installer",
];

/// Wykrywa katalog instalacji EA: `downloadinplacedir` z `machine.ini`,
/// `Install Dir` z podkluczy rejestru, klient EA app, a potem fallback
/// `%ProgramFiles%\EA Games`. `None`, gdy brak EA.
pub fn detect_path() -> Option<PathBuf> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut candidates: Vec<PathBuf> = Vec::new();

    if let Some(dir) = download_inplace_dir() {
        candidates.push(dir);
    }

    for key_path in EA_INSTALL_KEYS {
        let key = match hklm.open_subkey(key_path) {
            Ok(key) => key,
            Err(e) if is_missing(&e) => continue,
            Err(e) => {
                log::error!("[ea] nie udało się otworzyć klucza {key_path}: {e}");
                continue;
            }
        };
        for subkey_name in key.enum_keys() {
            let subkey_name = match subkey_name {
                Ok(name) => name,
                Err(e) => {
                    log::error!("[ea] nie udało się odczytać nazwy podklucza {key_path}: {e}");
                    continue;
                }
            };
            let Ok(sub) = key.open_subkey(&subkey_name) else {
                continue;
            };
            if let Some(dir) = get_string(&sub, "Install Dir") {
                let trimmed = dir.trim();
                if !trimmed.is_empty() {
                    candidates.push(PathBuf::from(trimmed));
                }
            }
        }
    }

    for key_path in EA_DESKTOP_KEYS {
        let key = match hklm.open_subkey(key_path) {
            Ok(key) => key,
            Err(e) if is_missing(&e) => continue,
            Err(e) => {
                log::error!("[ea] nie udało się otworzyć klucza {key_path}: {e}");
                continue;
            }
        };
        if let Some(dir) = get_string(&key, "InstallLocation") {
            let trimmed = dir.trim();
            if !trimmed.is_empty() {
                candidates.push(PathBuf::from(trimmed));
            }
        }
        // Klient EA app: `InstallLocation` bywa puste w starszych wersjach,
        // wtedy katalog bierzemy z `DesktopAppPath` (`...\EADesktop.exe`).
        if let Some(app) = get_string(&key, "DesktopAppPath") {
            if let Some(parent) = Path::new(app.trim()).parent() {
                if !parent.as_os_str().is_empty() {
                    candidates.push(parent.to_path_buf());
                }
            }
        }
    }

    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(pf).join("EA Games"));
    }

    candidates.into_iter().find(|p| p.is_dir())
}

/// Odczytuje `machine.downloadinplacedir` z `%ProgramData%\EA Desktop\machine.ini`.
/// Nieistnienie pliku to normalny przypadek (brak EA app) — `None` bez logowania.
fn download_inplace_dir() -> Option<PathBuf> {
    let program_data = std::env::var_os("ProgramData")?;
    let path = PathBuf::from(program_data)
        .join("EA Desktop")
        .join("machine.ini");
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!(
                "[ea] nie udało się odczytać {}: {e}",
                path.display()
            );
            return None;
        }
    };
    parse_machine_ini_value(&content, "machine.downloadinplacedir").map(PathBuf::from)
}

/// Wartość `klucz=wartosc` z pliku ini (z przyciętymi końcowymi separatorami).
fn parse_machine_ini_value(content: &str, key: &str) -> Option<String> {
    for line in content.lines() {
        let line = line.trim();
        let Some((name, value)) = line.split_once('=') else {
            continue;
        };
        if name.trim() == key {
            let value = value.trim().trim_end_matches(['\\', '/']);
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// Skanuje EA app (wpisy Uninstall + `installerdata.xml`) oraz stary rejestr
/// Origin, gdy katalog `root` istnieje. Brak katalogu `root` nie blokuje skanu
/// EA app — wpisy Uninstall są czytane zawsze.
pub fn scan_games(root: &std::path::Path) -> Vec<Game> {
    scan_games_any(Some(root))
}

/// Skanuje gry EA bez wymaganego wykrytego katalogu klienta (`root = None`).
///
/// Część EA app (Uninstall + `installerdata.xml`) działa niezależnie od `root`;
/// bramka `root.is_dir()` dotyczy wyłącznie legacy rejestru Origin.
pub fn scan_games_any(root: Option<&std::path::Path>) -> Vec<Game> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut entries = Vec::new();
    for path in UNINSTALL_KEYS {
        collect_uninstall_entries(&hklm, path, &mut entries);
    }
    scan_with_sources(root, entries, |games, seen| {
        for path in EA_PATHS {
            match hklm.open_subkey(path) {
                Ok(key) => collect_games(&key, 0, games, seen),
                Err(e) if is_missing(&e) => {}
                Err(e) => log::error!("[ea] nie udało się otworzyć klucza {path}: {e}"),
            }
        }
    })
}

/// Wspólny przebieg skanu z wstrzykiwalnymi źródłami (testy bez rejestru).
fn scan_with_sources<F>(
    root: Option<&Path>,
    entries: Vec<UninstallEntry>,
    legacy: F,
) -> Vec<Game>
where
    F: FnOnce(&mut Vec<Game>, &mut SeenGames),
{
    let mut games = Vec::new();
    let mut seen = SeenGames::default();
    add_uninstall_games(entries, &mut games, &mut seen);
    if root.is_some_and(|path| path.is_dir()) {
        legacy(&mut games, &mut seen);
    }
    games
}

/// Surowy wpis z gałęzi `Uninstall` — wydzielony, żeby parsowanie i filtry
/// dało się testować bez dotykania prawdziwego rejestru.
#[derive(Debug, Clone, Default)]
struct UninstallEntry {
    key_name: String,
    display_name: String,
    display_icon: String,
    install_location: String,
    uninstall_string: String,
    publisher: String,
}

/// Zbiera wpisy deinstalatora z danego klucza `Uninstall` (bez rekurencji).
fn collect_uninstall_entries(hklm: &RegKey, path: &str, out: &mut Vec<UninstallEntry>) {
    let key = match hklm.open_subkey(path) {
        Ok(key) => key,
        Err(e) if is_missing(&e) => return,
        Err(e) => {
            log::error!("[ea] nie udało się otworzyć klucza {path}: {e}");
            return;
        }
    };
    for subkey_name in key.enum_keys() {
        let subkey_name = match subkey_name {
            Ok(name) => name,
            Err(e) => {
                log::error!("[ea] nie udało się odczytać nazwy podklucza {path}: {e}");
                continue;
            }
        };
        let sub = match key.open_subkey(&subkey_name) {
            Ok(sub) => sub,
            Err(e) if is_missing(&e) => continue,
            Err(e) => {
                log::error!(
                    "[ea] nie udało się otworzyć podklucza {path}\\{subkey_name}: {e}"
                );
                continue;
            }
        };
        let uninstall_string = get_string(&sub, "UninstallString").unwrap_or_default();
        if !has_ea_game_marker(&uninstall_string) {
            continue;
        }
        out.push(UninstallEntry {
            key_name: subkey_name,
            display_name: get_string(&sub, "DisplayName").unwrap_or_default(),
            display_icon: get_string(&sub, "DisplayIcon").unwrap_or_default(),
            install_location: get_string(&sub, "InstallLocation").unwrap_or_default(),
            uninstall_string,
            publisher: get_string(&sub, "Publisher").unwrap_or_default(),
        });
    }
}

/// Czy `UninstallString` wskazuje grę instalowaną przez EAInstaller?
/// EA app sam używa `EAUninstall.exe /uninstall` (bez `uninstall_game`).
fn has_ea_game_marker(uninstall_string: &str) -> bool {
    uninstall_string
        .to_lowercase()
        .contains("uninstall_game")
}

/// Czy wpis z Uninstall to gra EA (a nie klient EA app, inny program)?
/// Wymaga wydawcy Electronic Arts/EA oraz markera `uninstall_game`/EAInstaller.
fn is_ea_game_entry(entry: &UninstallEntry) -> bool {
    let uninstall = entry.uninstall_string.to_lowercase();
    if uninstall.contains("eauninstall.exe") || uninstall.contains("ea desktop") {
        return false;
    }
    let display_lower = entry.display_name.trim().to_lowercase();
    if display_lower == "ea app" || display_lower == "ea desktop" {
        return false;
    }
    let publisher = entry.publisher.trim().to_lowercase();
    let publisher_ok = publisher.contains("electronic arts")
        || publisher == "ea"
        || publisher.starts_with("ea ");
    if !publisher_ok {
        return false;
    }
    let marker = uninstall.contains("uninstall_game");
    let ea_installer = uninstall.contains("eainstaller") || uninstall.contains("cleanup.exe");
    marker || ea_installer
}

/// Czy nazwa/tytuł wygląda na dodatek/DLC zamiast pełnej gry?
fn looks_like_addon(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    if lower.is_empty() {
        return false;
    }
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| ADDON_WORDS.contains(w)) {
        return true;
    }
    let padded = format!(" {} ", lower);
    ADDON_PHRASES.iter().any(|phrase| padded.contains(phrase))
}

/// Konwertuje wpisy Uninstall na gry posortowane deterministycznie (ranking
/// niezależny od kolejności `enum_keys` rejestru) z deduplikacją.
fn add_uninstall_games(
    entries: impl IntoIterator<Item = UninstallEntry>,
    games: &mut Vec<Game>,
    seen: &mut SeenGames,
) {
    let mut candidates: Vec<(i32, String, Game)> = Vec::new();
    for entry in entries {
        if let Some((score, game)) = uninstall_entry_candidate(&entry) {
            let tie = format!(
                "{}|{}|{}",
                entry.key_name.trim().to_lowercase(),
                game.name.to_lowercase(),
                game.id.to_lowercase()
            );
            candidates.push((score, tie, game));
        }
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    for (_, _, game) in candidates {
        seen.push(games, game);
    }
}

/// Zamienia wpis Uninstall w [`Game`] z oceną „czy to baza gry”: pomija klienta
/// EA app, dodatki/DLC, wpisy bez istniejącego katalogu i bez potwierdzenia gry.
fn uninstall_entry_candidate(entry: &UninstallEntry) -> Option<(i32, Game)> {
    if !is_ea_game_entry(entry) {
        return None;
    }
    let display_name = entry.display_name.trim();
    if looks_like_addon(display_name) {
        log::warn!("[ea] pominięto wpis {display_name:?}: wygląda na dodatek/DLC");
        return None;
    }
    let install_dir = normalize_dir_string(&entry.install_location);
    if install_dir.is_empty() {
        log::warn!("[ea] pominięto wpis {display_name:?}: brak InstallLocation");
        return None;
    }
    let install_path = Path::new(&install_dir);
    if !install_path.is_dir() {
        log::warn!(
            "[ea] pominięto grę {display_name:?}: katalog instalacji nie istnieje ({install_dir})"
        );
        return None;
    }

    let meta = read_installer_meta(install_path);
    if let Some(title) = meta.as_ref().and_then(|m| m.title.as_deref()) {
        if looks_like_addon(title) {
            log::warn!(
                "[ea] pominięto wpis {display_name:?}: tytuł dodatku/DLC ({title:?})"
            );
            return None;
        }
    }
    if !is_confirmed_game(display_name, install_path, meta.as_ref(), &entry.display_icon) {
        log::warn!(
            "[ea] pominięto wpis {display_name:?}: brak potwierdzenia gry (manifest lub zgodność nazwy)"
        );
        return None;
    }

    let id_fallback = if is_guid_key(&entry.key_name) {
        entry.key_name.as_str()
    } else {
        ""
    };
    let score = uninstall_score(entry, meta.as_ref(), display_name);
    let game = build_game_with_meta(
        display_name,
        &install_dir,
        entry.display_icon.trim(),
        id_fallback,
        meta.as_ref(),
    )?;
    Some((score, game))
}

/// Potwierdzenie, że wpis to gra: manifest z `contentID` (lub `gameTitle`
/// zgodny z DisplayName) albo bez manifestu — zgodność DisplayName z nazwą
/// katalogu instalacji / prawidłowy `.exe` gry w katalogu.
fn is_confirmed_game(
    display_name: &str,
    install_path: &Path,
    meta: Option<&InstallerMeta>,
    display_icon: &str,
) -> bool {
    if let Some(meta) = meta {
        if meta
            .content_id
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            return true;
        }
        if let Some(title) = meta.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            if display_name.is_empty() || titles_match(display_name, title) {
                return true;
            }
        }
    }
    let dir_name = install_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if !display_name.is_empty() && titles_match(display_name, dir_name) {
        return true;
    }
    icon_exe_in_dir(install_path, display_icon).is_some()
}

/// Ranking wpisu Uninstall: preferuje bazę gry (manifest z contentID, zgodny
/// `gameTitle`), a nie wpis-DLC wskazujący ten sam katalog.
fn uninstall_score(entry: &UninstallEntry, meta: Option<&InstallerMeta>, display_name: &str) -> i32 {
    let mut score = 0;
    if let Some(meta) = meta {
        if meta
            .content_id
            .as_deref()
            .is_some_and(|v| !v.trim().is_empty())
        {
            score += 100;
        }
        if let Some(title) = meta.title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
            score += 50;
            if titles_match(display_name, title) {
                score += 100;
            }
        }
    }
    let install_dir = normalize_dir_string(&entry.install_location);
    if icon_exe_in_dir(Path::new(&install_dir), &entry.display_icon).is_some() {
        score += 20;
    }
    if entry.uninstall_string.to_lowercase().contains("uninstall_game") {
        score += 10;
    }
    score
}

/// Buduje [`Game`] z nazwy, katalogu instalacji, `DisplayIcon` i opcjonalnego
/// stabilnego ID (np. GUID klucza Uninstall). Metadane z `__Installer\installerdata.xml`
/// dają `contentID` (ID gry), tytuł i exe launchera.
fn build_game(
    display_name: &str,
    install_dir: &str,
    display_icon: &str,
    id_fallback: &str,
) -> Option<Game> {
    let install_dir = normalize_dir_string(install_dir);
    if install_dir.is_empty() {
        return None;
    }
    let install_path = Path::new(&install_dir);
    if !install_path.is_dir() {
        return None;
    }
    let meta = read_installer_meta(install_path);
    build_game_with_meta(
        display_name,
        &install_dir,
        display_icon,
        id_fallback,
        meta.as_ref(),
    )
}

fn build_game_with_meta(
    display_name: &str,
    install_dir: &str,
    display_icon: &str,
    id_fallback: &str,
    meta: Option<&InstallerMeta>,
) -> Option<Game> {
    let install_dir = normalize_dir_string(install_dir);
    if install_dir.is_empty() {
        return None;
    }
    let install_path = Path::new(&install_dir);
    if !install_path.is_dir() {
        return None;
    }

    let name = if !display_name.is_empty() {
        display_name.to_string()
    } else {
        meta.and_then(|m| m.title.clone())
            .filter(|t| !t.trim().is_empty())
            .or_else(|| {
                install_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|s| s.to_string())
            })
            .unwrap_or_default()
    };
    if name.is_empty() {
        return None;
    }

    let stable_id = meta
        .and_then(|m| m.content_id.clone())
        .filter(|v| !v.trim().is_empty())
        .or_else(|| {
            let fallback = id_fallback.trim();
            if !fallback.is_empty() {
                Some(fallback.to_string())
            } else {
                None
            }
        });
    let id = match stable_id {
        Some(value) => format!("ea:{value}"),
        // Zgodność ze starym wpisem rejestru bez manifestu: `ea:{DisplayName}`.
        None => format!("ea:{name}"),
    };

    let exe_path = resolve_game_exe(install_path, meta, display_icon);
    let launch_target = exe_path.clone().unwrap_or_else(|| install_dir.clone());

    Some(Game {
        id,
        name,
        platform: Platform::Ea,
        install_dir: Some(install_dir),
        launch_target,
        last_owner: None,
        exe_path,
        cover: None,
    })
}

/// Wybiera plik `.exe` gry: launcher z `installerdata.xml` (dla Skate
/// `EAAnticheat.GameServiceLauncher.exe`), potem `DisplayIcon` (tylko `.exe`
/// wewnątrz katalogu gry i nie-helper), potem heurystyka [`super::find_main_exe`].
fn resolve_game_exe(
    install_dir: &Path,
    meta: Option<&InstallerMeta>,
    display_icon: &str,
) -> Option<String> {
    if let Some(exe) = meta.and_then(|m| m.launcher_exe.as_deref()) {
        if let Some(path) = resolve_relative_file(install_dir, exe) {
            let is_helper = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(is_helper_exe);
            if !is_helper {
                return Some(path.to_string_lossy().into_owned());
            }
        }
    }
    if let Some(path) = icon_exe_in_dir(install_dir, display_icon) {
        return Some(path.to_string_lossy().into_owned());
    }
    super::find_main_exe(install_dir)
}

/// `DisplayIcon` jako `.exe`: istniejący plik **wewnątrz** `install_dir`,
/// nie będący znanym helperem/deinstalatorem.
fn icon_exe_in_dir(install_dir: &Path, display_icon: &str) -> Option<PathBuf> {
    let icon = parse_display_icon(display_icon)?;
    let path = Path::new(&icon);
    let is_exe = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe || !path.is_file() {
        return None;
    }
    if !path_within_dir(install_dir, path) {
        return None;
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if is_helper_exe(name) {
            return None;
        }
    }
    Some(path.to_path_buf())
}

/// Czy `file` leży wewnątrz katalogu `dir` (po kanonizacji ścieżek)?
fn path_within_dir(dir: &Path, file: &Path) -> bool {
    let (Ok(dir), Ok(file)) = (fs::canonicalize(dir), fs::canonicalize(file)) else {
        return false;
    };
    file.starts_with(&dir)
}

/// Czy nazwa pliku to znany instalator/deinstalator/helper (nie gra)?
fn is_helper_exe(name: &str) -> bool {
    let lower = name.trim().to_lowercase();
    HELPER_EXE_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

/// Metadane z `__Installer\installerdata.xml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct InstallerMeta {
    content_id: Option<String>,
    title: Option<String>,
    launcher_exe: Option<String>,
}

/// Czyta i parsuje `__Installer\installerdata.xml` z katalogu gry.
fn read_installer_meta(install_dir: &Path) -> Option<InstallerMeta> {
    let path = install_dir
        .join("__Installer")
        .join("installerdata.xml");
    let meta = match fs::metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => {
            log::warn!("[ea] nie udało się sprawdzić {}: {e}", path.display());
            return None;
        }
    };
    if meta.len() > MAX_INSTALLERDATA_BYTES {
        log::warn!(
            "[ea] pominięto zbyt duży manifest {} ({} B)",
            path.display(),
            meta.len()
        );
        return None;
    }
    let bytes = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) => {
            log::warn!("[ea] nie udało się odczytać {}: {e}", path.display());
            return None;
        }
    };
    let text = String::from_utf8_lossy(&bytes);
    Some(parse_installerdata(&text))
}

/// Parsuje `installerdata.xml` (DiPManifest) bez zewnętrznego parsera XML.
fn parse_installerdata(xml: &str) -> InstallerMeta {
    InstallerMeta {
        content_id: extract_xml_tag(xml, "contentID")
            .map(|s| decode_xml_entities(&s))
            .filter(|s| !s.is_empty()),
        title: extract_en_us_title(xml).map(|s| decode_xml_entities(&s)),
        launcher_exe: extract_runtime_launcher_exe(xml),
    }
}

/// Zawartość pierwszej sekcji `<tag>...</tag>` (dokładnie, bez atrybutów).
fn extract_xml_section<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let close = format!("</{tag}>");
    let end = xml[start..].find(&close)? + start;
    Some(&xml[start..end])
}

/// Zawartość pierwszego dokładnie `<tag>...</tag>` (pomija samozamykające `<tag />`).
fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

/// Szuka otwierającego `<tag ...>` z granicą nazwy (nie łapie np. `<gameTitles>`
/// przy szukaniu `<gameTitle`). Zwraca `(start, koniec_tagu_za_'>', reszta_po_tagu)`.
fn find_open_tag<'a>(xml: &'a str, tag: &str) -> Option<(usize, usize, &'a str)> {
    let needle = format!("<{tag}");
    let mut offset = 0;
    while let Some(rel) = xml[offset..].find(&needle) {
        let start = offset + rel;
        let after_name = &xml[start + needle.len()..];
        let boundary = after_name
            .chars()
            .next()
            .map(|c| c == '>' || c == '/' || c.is_whitespace())
            .unwrap_or(false);
        if boundary {
            let gt_rel = xml[start..].find('>')?;
            let end = start + gt_rel + 1;
            return Some((start, end, &xml[end..]));
        }
        offset = start + needle.len();
    }
    None
}

/// Tytuł gry z sekcji `<gameTitles>`: najpierw `locale="en_US"`, potem pierwszy
/// napotkany `<gameTitle ...>` (z granicą nazwy taga).
fn extract_en_us_title(xml: &str) -> Option<String> {
    let scope = extract_xml_section(xml, "gameTitles").unwrap_or(xml);
    let mut fallback: Option<String> = None;
    let mut rest = scope;
    while let Some((open_start, open_end, after_open)) = find_open_tag(rest, "gameTitle") {
        let close_rel = match after_open.find("</gameTitle>") {
            Some(rel) => rel,
            None => break,
        };
        let open_tag = &rest[open_start..open_end];
        let text = decode_xml_entities(after_open[..close_rel].trim());
        if !text.is_empty() {
            let open_lower = open_tag.to_lowercase();
            if open_lower.contains("locale=\"en_us\"") || open_lower.contains("locale='en_us'") {
                return Some(text);
            }
            if fallback.is_none() {
                fallback = Some(text);
            }
        }
        rest = &after_open[close_rel + "</gameTitle>".len()..];
    }
    fallback
}

/// `filePath` launchera wyłącznie z sekcji `<runtime>` → pierwszego
/// `<launcher>...</launcher>` z niepustym `<filePath>` (nie z innych sekcji XML).
fn extract_runtime_launcher_exe(xml: &str) -> Option<String> {
    let runtime = extract_xml_section(xml, "runtime")?;
    let mut rest = runtime;
    while let Some((_start, _open_end, after_open)) = find_open_tag(rest, "launcher") {
        let close_rel = after_open.find("</launcher>")?;
        let block = &after_open[..close_rel];
        if let Some(raw) = extract_xml_tag(block, "filePath") {
            let rel = launcher_relative_path(&raw);
            if !rel.is_empty() {
                return Some(rel);
            }
        }
        rest = &after_open[close_rel + "</launcher>".len()..];
    }
    None
}

/// `filePath` z manifestu to np.
/// `[HKEY_LOCAL_MACHINE\SOFTWARE\Full Circle\Skate\Install Dir]EAAnticheat.GameServiceLauncher.exe`
/// — bierzemy ścieżkę względną po ostatnim `]`.
fn launcher_relative_path(raw: &str) -> String {
    let raw = raw.trim();
    let rel = match raw.rsplit_once(']') {
        Some((_, rest)) => rest.trim(),
        None => raw,
    };
    rel.trim_matches('"').trim().to_string()
}

/// Proste odzyskanie znaków XML w tytułach (`&amp;` itd.).
fn decode_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// `DisplayIcon` z rejestru: `"C:\...\Gra.exe"`, `C:\...\Gra.exe,0` lub goła ścieżka.
fn parse_display_icon(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path = if let Some(rest) = raw.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => &rest[..end],
            None => rest,
        }
    } else if let Some((path, suffix)) = raw.rsplit_once(',') {
        let suffix = suffix.trim();
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            path.trim()
        } else {
            raw
        }
    } else {
        raw
    };
    let path = path.trim().trim_matches('"').trim();
    if path.is_empty() {
        None
    } else {
        Some(path.to_string())
    }
}

/// Rozwiązuje względną ścieżkę pliku względem katalogu gry; dla nazwy w katalogu
/// głównym dopasowuje bez wielkości liter (Windows), zwracając rzeczywistą nazwę.
fn resolve_relative_file(dir: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.trim().trim_matches('"');
    if relative.is_empty() {
        return None;
    }
    let rel_path = Path::new(relative);
    if rel_path.is_absolute()
        || rel_path
            .components()
            .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    if rel_path.components().count() == 1 {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                if entry
                    .file_name()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(relative)
                    && entry.path().is_file()
                {
                    return Some(entry.path());
                }
            }
        }
    }
    let direct = dir.join(rel_path);
    if direct.is_file() {
        Some(direct)
    } else {
        None
    }
}

/// Zbiera gry z klucza starego rejestru EA i jego podkluczy (ograniczona rekurencja).
fn collect_games(key: &RegKey, depth: u32, games: &mut Vec<Game>, seen: &mut SeenGames) {
    if depth > MAX_DEPTH {
        return;
    }
    for subkey_name in key.enum_keys() {
        let subkey_name = match subkey_name {
            Ok(name) => name,
            Err(e) => {
                log::error!("[ea] nie udało się odczytać nazwy podklucza rejestru: {e}");
                continue;
            }
        };
        let sub = match key.open_subkey(&subkey_name) {
            Ok(sub) => sub,
            Err(e) if is_missing(&e) => continue,
            Err(e) => {
                log::error!("[ea] nie udało się otworzyć podklucza {subkey_name}: {e}");
                continue;
            }
        };
        let display_name = get_string(&sub, "DisplayName").unwrap_or_default();
        if display_name.trim().is_empty() {
            // To raczej kategoria (EA Games, EA Sports…) — wejdź głębiej.
            collect_games(&sub, depth + 1, games, seen);
            continue;
        }

        let install_dir = normalize_dir_string(&get_string(&sub, "Install Dir").unwrap_or_default());
        if install_dir.is_empty() {
            log::warn!(
                "[ea] pominięto grę {display_name:?} z rejestru: brak Install Dir"
            );
            continue;
        }
        if !Path::new(&install_dir).is_dir() {
            log::warn!(
                "[ea] pominięto grę {display_name:?}: katalog instalacji nie istnieje ({install_dir})"
            );
            continue;
        }
        let Some(game) = build_game(display_name.trim(), &install_dir, "", "") else {
            continue;
        };
        seen.push(games, game);
    }
}

/// Deduplikacja w obrębie skanera: po `id` i po znormalizowanym `install_dir`.
#[derive(Debug, Default)]
struct SeenGames {
    ids: HashSet<String>,
    dirs: HashSet<String>,
}

impl SeenGames {
    /// Dodaje grę, jeśli nie ma już wpisu o tym samym `id` ani katalogu.
    /// Zwraca `true`, gdy gra została dodana.
    fn push(&mut self, games: &mut Vec<Game>, game: Game) -> bool {
        let id_key = game.id.trim().to_lowercase();
        if !id_key.is_empty() && !self.ids.insert(id_key) {
            return false;
        }
        if let Some(dir) = game.install_dir.as_deref() {
            let dir_key = dir
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_lowercase();
            if !dir_key.is_empty() && !self.dirs.insert(dir_key) {
                return false;
            }
        }
        games.push(game);
        true
    }
}

/// Normalizuje nazwę do porównań: same znaki alfanumeryczne małymi literami.
fn normalize_title(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Czy dwie nazwy/tytuły są zgodne po normalizacji (np. `skate.` = `SKATE`)?
fn titles_match(a: &str, b: &str) -> bool {
    let na = normalize_title(a);
    let nb = normalize_title(b);
    !na.is_empty() && na == nb
}

/// Przycina cudzysłowy i końcowe separatory katalogu (`C:\Gra\` → `C:\Gra`).
fn normalize_dir_string(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim();
    let trimmed = trimmed.trim_end_matches(['\\', '/']);
    // Sam katalog główny dysku (`C:`) zostaw bez zmian.
    if trimmed.is_empty() && !raw.trim().is_empty() {
        return raw.trim().trim_matches('"').to_string();
    }
    trimmed.to_string()
}

/// Czy nazwa podklucza Uninstall wygląda na GUID produktu (`{...}`)?
fn is_guid_key(name: &str) -> bool {
    let name = name.trim();
    let inner = name
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(name);
    inner.len() == 36 && inner.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

/// Czy błąd rejestru oznacza po prostu brak klucza/wartości? `winreg` zwraca tu
/// `ERROR_FILE_NOT_FOUND` (2).
fn is_missing(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::NotFound
}

/// Odczytuje wartość tekstową z klucza rejestru. Brak wartości to `None` bez
/// szumu w logach; każdy inny błąd jest logowany po polsku.
fn get_string(key: &RegKey, name: &str) -> Option<String> {
    match key.get_value::<String, _>(name) {
        Ok(value) => Some(value),
        Err(e) if is_missing(&e) => None,
        Err(e) => {
            log::error!("[ea] nie udało się odczytać wartości {name:?} z rejestru: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SKATE_INSTALLERDATA: &str = r#"<?xml version='1.0' encoding='utf-8'?>
<DiPManifest version="4.0">
  <!--Manifest generated by the EAInstaller-5.08.03.00-->
  <buildMetaData>
    <featureFlags allowMultipleInstances="0" autoUpdateEnabled="1" />
    <gameVersion version="1.0.33.1" />
  </buildMetaData>
  <contentIDs>
    <contentID>1184493</contentID>
  </contentIDs>
  <gameTitles>
    <gameTitle locale="en_US">skate.</gameTitle>
    <gameTitle locale="de_DE">skate.</gameTitle>
  </gameTitles>
  <uninstall>
    <path>[HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\{7B682C4F-7110-4D96-A61B-393A497F7006}\UninstallString]</path>
  </uninstall>
  <runtime>
    <launcher uid="1-1">
      <name locale="en_US">skate.</name>
      <filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\Full Circle\Skate\Install Dir]EAAnticheat.GameServiceLauncher.exe</filePath>
      <parameters />
      <requires64BitOS>1</requires64BitOS>
      <trial>0</trial>
      <requiresMetal>0</requiresMetal>
      <hidden>0</hidden>
      <contentID />
    </launcher>
  </runtime>
</DiPManifest>
"#;

    fn temp_base(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "fl_ea_{tag}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&base).unwrap();
        base
    }

    fn skate_fixture(base: &Path) -> PathBuf {
        let install = base.join("EA Games").join("Skate");
        fs::create_dir_all(install.join("__Installer")).unwrap();
        fs::write(install.join("Skate.exe"), b"fake").unwrap();
        // Na dysku Windows rzeczywista wielkość liter różni się od filePath
        // w manifeście (`EAAnticheat...` vs `EAAntiCheat...`).
        fs::write(install.join("EAAntiCheat.GameServiceLauncher.exe"), b"fake").unwrap();
        fs::write(
            install.join("__Installer").join("installerdata.xml"),
            SKATE_INSTALLERDATA,
        )
        .unwrap();
        install
    }

    fn skate_uninstall_entry(install: &Path) -> UninstallEntry {
        UninstallEntry {
            key_name: "{7B682C4F-7110-4D96-A61B-393A497F7006}".to_string(),
            display_name: "skate.".to_string(),
            display_icon: format!("\"{}\\Skate.exe\"", install.display()),
            install_location: format!("{}\\", install.display()),
            uninstall_string: format!(
                "\"C:\\Program Files\\Common Files\\EAInstaller\\Skate\\Cleanup.exe\" uninstall_game -autologging"
            ),
            publisher: "Electronic Arts".to_string(),
        }
    }

    #[test]
    fn parses_real_skate_installerdata() {
        let meta = parse_installerdata(SKATE_INSTALLERDATA);
        assert_eq!(meta.content_id.as_deref(), Some("1184493"));
        assert_eq!(meta.title.as_deref(), Some("skate."));
        assert_eq!(
            meta.launcher_exe.as_deref(),
            Some("EAAnticheat.GameServiceLauncher.exe")
        );
    }

    #[test]
    fn parses_display_icon_variants() {
        assert_eq!(
            parse_display_icon("\"C:\\Program Files\\EA Games\\Skate\\Skate.exe\"").as_deref(),
            Some("C:\\Program Files\\EA Games\\Skate\\Skate.exe")
        );
        assert_eq!(
            parse_display_icon("C:\\Games\\Skate\\Skate.exe,0").as_deref(),
            Some("C:\\Games\\Skate\\Skate.exe")
        );
        assert_eq!(parse_display_icon("  "), None);
    }

    #[test]
    fn scans_skate_uninstall_entry_with_stable_id_and_launcher() {
        let base = temp_base("skate");
        let install = skate_fixture(&base);
        let entry = skate_uninstall_entry(&install);

        let mut games = Vec::new();
        let mut seen = SeenGames::default();
        add_uninstall_games(vec![entry], &mut games, &mut seen);

        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, "ea:1184493");
        assert_eq!(game.name, "skate.");
        assert_eq!(game.platform, Platform::Ea);
        assert_eq!(game.install_dir.as_deref(), Some(install.to_str().unwrap()));
        let exe = game.exe_path.as_deref().unwrap();
        assert!(exe.ends_with("EAAntiCheat.GameServiceLauncher.exe"), "{exe}");
        assert_eq!(game.launch_target, exe);
        assert!(Path::new(exe).is_file());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn skips_ea_app_itself_and_missing_install_dir() {
        let base = temp_base("skip");
        let ea_app = UninstallEntry {
            key_name: "{46d8ea80-a181-4ae8-a608-05c6e9786515}".to_string(),
            display_name: "EA app".to_string(),
            display_icon: String::new(),
            install_location: base.to_string_lossy().into_owned(),
            uninstall_string:
                "\"C:\\Program Files\\Electronic Arts\\EA Desktop\\EA Desktop\\EAUninstall.exe\" /uninstall"
                    .to_string(),
            publisher: "Electronic Arts".to_string(),
        };
        assert!(uninstall_entry_candidate(&ea_app).is_none());

        let mut missing = skate_uninstall_entry(&base.join("Skate"));
        missing.install_location = base.join("nie_ma_gry").to_string_lossy().into_owned();
        assert!(uninstall_entry_candidate(&missing).is_none());

        let mut games = Vec::new();
        let mut seen = SeenGames::default();
        add_uninstall_games(vec![ea_app, missing], &mut games, &mut seen);
        assert!(games.is_empty());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn deduplicates_same_install_dir_and_prefers_uninstall_metadata() {
        let base = temp_base("dedupe");
        let install = skate_fixture(&base);
        let entry = skate_uninstall_entry(&install);

        let mut games = Vec::new();
        let mut seen = SeenGames::default();
        add_uninstall_games(vec![entry.clone(), entry], &mut games, &mut seen);
        // Stary wpis rejestru wskazujący ten sam katalog nie może zdublować gry.
        let legacy = build_game("Skate", install.to_str().unwrap(), "", "");
        if let Some(legacy) = legacy {
            assert!(!seen.push(&mut games, legacy));
        }

        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "ea:1184493");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn falls_back_to_guid_and_display_icon_without_manifest() {
        let base = temp_base("fallback");
        let install = base.join("EA Games").join("Stara Gra");
        fs::create_dir_all(&install).unwrap();
        let exe = install.join("StaraGra.exe");
        fs::write(&exe, b"fake").unwrap();

        let entry = UninstallEntry {
            key_name: "{11111111-2222-3333-4444-555555555555}".to_string(),
            display_name: "Stara Gra".to_string(),
            display_icon: format!("{},0", exe.display()),
            install_location: install.to_string_lossy().into_owned(),
            uninstall_string:
                "\"C:\\Program Files\\Common Files\\EAInstaller\\Stara Gra\\Cleanup.exe\" uninstall_game -autologging"
                    .to_string(),
            publisher: "Electronic Arts".to_string(),
        };

        let (_, game) = uninstall_entry_candidate(&entry).unwrap();
        assert_eq!(game.id, "ea:{11111111-2222-3333-4444-555555555555}");
        assert_eq!(game.name, "Stara Gra");
        assert_eq!(game.exe_path.as_deref(), Some(exe.to_str().unwrap()));
        assert_eq!(game.launch_target, game.exe_path.clone().unwrap());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn dlc_entry_cannot_win_or_show_separately() {
        let base = temp_base("dlc");
        let install = skate_fixture(&base);
        let game_entry = skate_uninstall_entry(&install);

        // DLC z jawnym markerem w nazwie — odrzucony nawet sam.
        let mut marked = skate_uninstall_entry(&install);
        marked.key_name = "{BBBBBBBB-2222-3333-4444-555555555555}".to_string();
        marked.display_name = "skate. Season Pass".to_string();
        assert!(uninstall_entry_candidate(&marked).is_none());

        // DLC bez markera, wskazujący ten sam katalog gry (wspólny
        // installerdata.xml). Nie może wygrać z bazą niezależnie od kolejności.
        let mut unmarked = skate_uninstall_entry(&install);
        unmarked.key_name = "{CCCCCCCC-2222-3333-4444-555555555555}".to_string();
        unmarked.display_name = "skate. Extra Stuff".to_string();

        for entries in [
            vec![unmarked.clone(), game_entry.clone()],
            vec![game_entry.clone(), unmarked],
        ] {
            let mut games = Vec::new();
            let mut seen = SeenGames::default();
            add_uninstall_games(entries, &mut games, &mut seen);
            assert_eq!(games.len(), 1);
            assert_eq!(games[0].id, "ea:1184493");
            assert_eq!(games[0].name, "skate.");
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn scans_uninstall_without_ea_client_dir() {
        let base = temp_base("rootless");
        let install = skate_fixture(&base);
        let entry = skate_uninstall_entry(&install);

        let games = scan_with_sources(None, vec![entry.clone()], |_, _| {
            panic!("legacy Origin nie może być skanowany bez root")
        });
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "ea:1184493");

        let missing_root = base.join("brak_katalogu_ea");
        let games = scan_with_sources(Some(&missing_root), vec![entry], |_, _| {
            panic!("legacy Origin nie może być skanowany bez istniejącego root")
        });
        assert_eq!(games.len(), 1);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_display_icon_outside_install_dir_and_helpers() {
        let base = temp_base("icon");
        let install = base.join("EA Games").join("Gra");
        let installer = install.join("__Installer");
        fs::create_dir_all(&installer).unwrap();
        let main_exe = install.join("Gra.exe");
        fs::write(&main_exe, b"fake").unwrap();
        let helper = installer.join("Cleanup.exe");
        fs::write(&helper, b"helper").unwrap();
        let outside = base.join("obcy.exe");
        fs::write(&outside, b"outside").unwrap();

        // Wpis bez manifestu: nazwa zgodna z katalogiem, więc przechodzi potwierdzenie.
        let mut entry = UninstallEntry {
            key_name: "{EEEEEEEE-2222-3333-4444-555555555555}".to_string(),
            display_name: "Gra".to_string(),
            display_icon: format!("\"{}\"", outside.display()),
            install_location: install.to_string_lossy().into_owned(),
            uninstall_string:
                "\"C:\\Program Files\\Common Files\\EAInstaller\\Gra\\Cleanup.exe\" uninstall_game"
                    .to_string(),
            publisher: "Electronic Arts".to_string(),
        };
        let (_, game) = uninstall_entry_candidate(&entry).unwrap();
        assert_eq!(game.exe_path.as_deref(), Some(main_exe.to_str().unwrap()));
        assert!(!game
            .exe_path
            .as_deref()
            .unwrap_or("")
            .ends_with("obcy.exe"));

        // DisplayIcon wskazujący helper w __Installer jest odrzucony; fallback
        // wybiera prawdziwy Gra.exe z katalogu gry.
        entry.display_icon = format!("\"{}\"", helper.display());
        let (_, game) = uninstall_entry_candidate(&entry).unwrap();
        assert!(
            game.exe_path
                .as_deref()
                .unwrap_or("")
                .ends_with("Gra.exe"),
            "{:?}",
            game.exe_path
        );
        assert!(is_helper_exe("Cleanup.exe"));
        assert!(is_helper_exe("EAUninstall.exe"));
        assert!(is_helper_exe("vc_redist.x64.exe"));
        assert!(!is_helper_exe("Skate.exe"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rejects_foreign_publisher_and_unconfirmed_entry() {
        let base = temp_base("confirm");
        let install = base.join("EA Games").join("Nieznana");
        fs::create_dir_all(&install).unwrap();
        // Brak manifestu, DisplayName niezgodny z katalogiem, brak ikony w katalogu gry.
        let mut entry = UninstallEntry {
            key_name: "{DDDDDDDD-2222-3333-4444-555555555555}".to_string(),
            display_name: "Coś Innego".to_string(),
            display_icon: String::new(),
            install_location: install.to_string_lossy().into_owned(),
            uninstall_string:
                "\"C:\\Program Files\\Common Files\\EAInstaller\\Gra\\Cleanup.exe\" uninstall_game"
                    .to_string(),
            publisher: "Electronic Arts".to_string(),
        };
        assert!(uninstall_entry_candidate(&entry).is_none());

        entry.display_name = "Nieznana".to_string();
        entry.publisher = "Ubisoft".to_string();
        assert!(uninstall_entry_candidate(&entry).is_none());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn parses_file_path_only_from_runtime_launcher() {
        let xml = r#"<DiPManifest>
      <buildMetaData><filePath>Wrong.exe</filePath></buildMetaData>
      <contentIDs><contentID>42</contentID></contentIDs>
      <runtime>
        <launcher uid="1-1">
          <filePath>[HKEY_LOCAL_MACHINE\SOFTWARE\X\Install Dir]LauncherOne.exe</filePath>
        </launcher>
      </runtime>
      <installMetaData>
        <filePath>Inne.exe</filePath>
        <chunk><include>/Gra.exe</include></chunk>
      </installMetaData>
    </DiPManifest>"#;
        let meta = parse_installerdata(xml);
        assert_eq!(meta.launcher_exe.as_deref(), Some("LauncherOne.exe"));
        assert_eq!(meta.content_id.as_deref(), Some("42"));
    }

    #[test]
    fn title_matches_game_title_tag_boundary() {
        let xml = r#"<DiPManifest>
      <gameTitles>
        <gameTitle locale="pl_PL">Gra Lokalna</gameTitle>
        <gameTitle locale="en_US">Local Game</gameTitle>
      </gameTitles>
    </DiPManifest>"#;
        let meta = parse_installerdata(xml);
        assert_eq!(meta.title.as_deref(), Some("Local Game"));

        let no_en = r#"<DiPManifest><gameTitles><gameTitle locale="pl_PL">Gra Lokalna</gameTitle></gameTitles></DiPManifest>"#;
        assert_eq!(
            parse_installerdata(no_en).title.as_deref(),
            Some("Gra Lokalna")
        );
    }

    #[test]
    fn parses_machine_ini_download_dir() {
        let ini = "machine.updatebucket=74\r\nmachine.downloadinplacedir=C:\\Program Files\\EA Games\\\r\n";
        assert_eq!(
            parse_machine_ini_value(ini, "machine.downloadinplacedir").as_deref(),
            Some("C:\\Program Files\\EA Games")
        );
        assert_eq!(parse_machine_ini_value(ini, "brak"), None);
    }
}
