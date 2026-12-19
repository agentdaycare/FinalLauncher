//! Skaner gier Ubisoft (rejestr Windows).

use std::path::{Path, PathBuf};

use winreg::enums::*;
use winreg::RegKey;

use crate::models::{Game, Platform};

/// Ścieżka rejestru HKLM z instalacjami Ubisoft.
const UBISOFT_INSTALLS: &str = r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs";

/// Klucz rejestru HKLM z katalogiem klienta Ubisoft Connect.
const UBISOFT_LAUNCHER_KEY: &str = r"SOFTWARE\WOW6432Node\Ubisoft\Launcher";

/// Wykrywa katalog klienta Ubisoft: `InstallDir` z rejestru, a potem fallback
/// `%ProgramFiles(x86)%\Ubisoft\Ubisoft Game Launcher`. `None`, gdy brak Ubisoft.
pub fn detect_path() -> Option<PathBuf> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut candidates: Vec<PathBuf> = Vec::new();

    match hklm.open_subkey(UBISOFT_LAUNCHER_KEY) {
        Ok(key) => {
            if let Some(dir) = get_string(&key, "InstallDir") {
                let trimmed = dir.trim();
                if !trimmed.is_empty() {
                    candidates.push(PathBuf::from(trimmed));
                }
            }
        }
        // Brak klucza = brak klienta Ubisoft: normalny przypadek, nie logujemy.
        Err(e) if is_missing(&e) => {}
        Err(e) => log::error!(
            "[ubisoft] nie udało się otworzyć klucza {UBISOFT_LAUNCHER_KEY}: {e} — próbuję ścieżki domyślnej"
        ),
    }

    match std::env::var("ProgramFiles(x86)") {
        Ok(pf86) => candidates.push(
            PathBuf::from(pf86)
                .join("Ubisoft")
                .join("Ubisoft Game Launcher"),
        ),
        // Zmienna nieustawiona = normalne środowisko; inne błędy (np. nie-Unicode) logujemy.
        Err(std::env::VarError::NotPresent) => {}
        Err(e) => log::error!("[ubisoft] nie udało się odczytać zmiennej ProgramFiles(x86): {e}"),
    }

    candidates.into_iter().find(|p| p.is_dir())
}

/// Skanuje rejestr Ubisoft, gdy katalog `root` istnieje, i zwraca listę
/// zainstalowanych gier. Brak katalogu lub klucza rejestru = pusta lista.
pub fn scan_games(root: &std::path::Path) -> Vec<Game> {
    if !root.is_dir() {
        return Vec::new();
    }
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let installs = match hklm.open_subkey(UBISOFT_INSTALLS) {
        Ok(key) => key,
        // Brak klucza = brak gier Ubisoft na tej maszynie.
        Err(e) if is_missing(&e) => return Vec::new(),
        Err(e) => {
            log::error!("[ubisoft] nie udało się otworzyć klucza {UBISOFT_INSTALLS}: {e}");
            return Vec::new();
        }
    };

    let mut games = Vec::new();
    for id in installs.enum_keys() {
        let id = match id {
            Ok(id) => id,
            Err(e) => {
                log::error!("[ubisoft] pominięto podklucz — nie udało się odczytać jego nazwy: {e}");
                continue;
            }
        };
        if let Some(game) = parse_game(&installs, &id) {
            games.push(game);
        }
    }
    games
}

/// Odczytuje jedną grę z podklucza rejestru Ubisoft.
fn parse_game(installs: &RegKey, id: &str) -> Option<Game> {
    // ID z rejestru trafia do URI `uplay://launch/{id}/0`, więc dopuszczamy
    // wyłącznie bezpieczny zestaw znaków (bez `&`, `%`, `"`, spacji itp.).
    if !valid_game_id(id) {
        log::warn!("[ubisoft] pominięto wpis o nieprawidłowym ID: {id:?}");
        return None;
    }
    let key = match installs.open_subkey(id) {
        Ok(key) => key,
        Err(e) if is_missing(&e) => return None,
        Err(e) => {
            log::error!("[ubisoft] pominięto grę {id}: nie udało się otworzyć jej podklucza: {e}");
            return None;
        }
    };
    let install_dir = get_string(&key, "InstallDir").unwrap_or_default();
    if install_dir.is_empty() {
        return None;
    }

    // Nazwa: `DisplayName` → nazwa katalogu z `InstallDir` → id.
    let name = get_string(&key, "DisplayName")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            Path::new(&install_dir)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| id.to_string());

    Some(Game {
        id: format!("ubisoft:{id}"),
        name,
        platform: Platform::Ubisoft,
        install_dir: Some(install_dir.clone()),
        launch_target: format!("uplay://launch/{id}/0"),
        last_owner: None,
        exe_path: super::find_main_exe(Path::new(&install_dir)),
        cover: None,
    })
}

/// ID gry bezpieczne dla URI: 1–64 znaków `[0-9A-Za-z_-]`.
fn valid_game_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Czy błąd rejestru oznacza po prostu brak klucza/wartości (normalny przypadek,
/// nie warto go logować)? `winreg` zwraca tu `ERROR_FILE_NOT_FOUND` (2).
fn is_missing(err: &std::io::Error) -> bool {
    err.kind() == std::io::ErrorKind::NotFound
}

/// Odczytuje wartość tekstową z klucza rejestru. Brak wartości to `None` bez
/// szumu w logach; każdy inny błąd (uprawnienia, zły typ) jest logowany.
fn get_string(key: &RegKey, name: &str) -> Option<String> {
    match key.get_value::<String, _>(name) {
        Ok(value) => Some(value),
        Err(e) if is_missing(&e) => None,
        Err(e) => {
            log::error!("[ubisoft] nie udało się odczytać wartości {name:?} z rejestru: {e}");
            None
        }
    }
}
