//! Skaner gier GOG (rejestr Windows).

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use winreg::enums::*;
use winreg::RegKey;

use crate::models::{Game, Platform};

/// Ścieżki rejestru HKLM, w których GOG zapisuje zainstalowane gry.
const GOG_PATHS: &[&str] = &[
    r"SOFTWARE\WOW6432Node\GOG.com\Games",
    r"SOFTWARE\GOG.com\Games",
];

/// Jak długo migawka rejestru jest ważna. Jeden skan (detekcja ścieżki + gry)
/// mieści się w tym oknie, więc klucz `Games` jest otwierany tylko raz;
/// kolejny skan po instalacji gry czyta już świeże dane.
const SNAPSHOT_TTL: Duration = Duration::from_secs(3);

/// Wszystkie wartości, których potrzebują detekcja ścieżki i skan gier.
#[derive(Clone)]
struct GogRecord {
    subkey_name: String,
    game_id: Option<String>,
    game_name: String,
    path: String,
    exe: String,
    depends_on: String,
}

/// Ostatni odczyt rejestru wraz ze znacznikiem czasu.
static SNAPSHOT: Mutex<Option<(Instant, Vec<GogRecord>)>> = Mutex::new(None);

/// Wykrywa katalog z grami GOG: pierwsza istniejąca wartość `path` z podkluczy
/// rejestru (GOG zapisuje ścieżki per gra, nie w kluczu `Games`), a potem
/// fallback `%ProgramFiles(x86)%\GOG Galaxy`. `None`, gdy brak GOG.
pub fn detect_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = registry_records()
        .into_iter()
        .filter_map(|record| {
            let trimmed = record.path.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(PathBuf::from(trimmed))
            }
        })
        .collect();

    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(pf86).join("GOG Galaxy"));
    }

    candidates.into_iter().find(|p| p.is_dir())
}

/// Skanuje rejestr GOG, gdy katalog `root` istnieje, i zwraca listę
/// zainstalowanych gier. Brak katalogu lub klucza rejestru = pusta lista.
pub fn scan_games(root: &Path) -> Vec<Game> {
    if !root.is_dir() {
        return Vec::new();
    }
    registry_records()
        .iter()
        .filter_map(parse_game)
        .collect()
}

/// Wpisy rejestru GOG ze współdzielonej migawki. Brak klucza = pusta lista,
/// błędy pojedynczych podkluczy są pomijane.
fn registry_records() -> Vec<GogRecord> {
    if let Ok(mut slot) = SNAPSHOT.lock() {
        if let Some((stamp, records)) = slot.as_ref() {
            if stamp.elapsed() < SNAPSHOT_TTL {
                return records.clone();
            }
        }
        let records = read_records();
        *slot = Some((Instant::now(), records.clone()));
        return records;
    }
    // Zatruty mutex nie może blokować skanu — czytamy bez migawki.
    read_records()
}

/// Jeden przebieg po kluczach `GOG_PATHS`: wszystkie potrzebne wartości
/// (ścieżka instalacji, nazwa, ID, exe, zależność DLC) są odczytywane raz.
fn read_records() -> Vec<GogRecord> {
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    let mut records = Vec::new();

    for path in GOG_PATHS {
        let Ok(games_key) = hklm.open_subkey(path) else {
            continue;
        };
        for subkey_name in games_key.enum_keys().flatten() {
            let Ok(key) = games_key.open_subkey(&subkey_name) else {
                continue;
            };
            records.push(GogRecord {
                game_id: get_string(&key, "gameID"),
                game_name: get_string(&key, "gameName").unwrap_or_default(),
                path: get_string(&key, "path").unwrap_or_default(),
                exe: get_string(&key, "exe").unwrap_or_default(),
                depends_on: get_string(&key, "dependsOn").unwrap_or_default(),
                subkey_name,
            });
        }
    }

    records
}

/// Buduje grę z wcześniej odczytanego wpisu rejestru.
fn parse_game(record: &GogRecord) -> Option<Game> {
    // DLC mają niepustą wartość `dependsOn` (appid gry bazowej) — pomijamy.
    if !record.depends_on.trim().is_empty() {
        return None;
    }
    if record.game_name.is_empty() {
        return None;
    }
    let game_id = record
        .game_id
        .as_ref()
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| record.subkey_name.clone());
    let path = record.path.as_str();
    let exe = record.exe.as_str();

    let exe_path = if path.is_empty() || exe.is_empty() {
        None
    } else {
        Some(join_path(path, exe))
    };

    Some(Game {
        id: format!("gog:{game_id}"),
        name: record.game_name.clone(),
        platform: Platform::Gog,
        install_dir: if path.is_empty() {
            None
        } else {
            Some(path.to_string())
        },
        launch_target: join_path(path, exe),
        last_owner: None,
        exe_path,
        cover: None,
    })
}

/// Odczytuje wartość tekstową z klucza rejestru.
fn get_string(key: &RegKey, name: &str) -> Option<String> {
    key.get_value::<String, _>(name).ok()
}

/// Łączy katalog i plik wykonywalny, dodając `\` gdy trzeba.
fn join_path(path: &str, exe: &str) -> String {
    if path.is_empty() {
        return exe.to_string();
    }
    if exe.is_empty() {
        return path.to_string();
    }
    // Rejestr GOG czasem trzyma w `exe` pełną ścieżkę (np. E:\GOG\Gra\launcher.exe).
    // Sklejenie z `path` dałoby śmieciowy podwójny prefiks — zwracamy ją bez zmian.
    if std::path::Path::new(exe).is_absolute() {
        return exe.trim().to_string();
    }
    let base = path.trim_end_matches('\\').to_string();
    let exe = exe.trim_start_matches('\\');
    format!("{base}\\{exe}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(subkey: &str, name: &str, path: &str, exe: &str) -> GogRecord {
        GogRecord {
            subkey_name: subkey.to_string(),
            game_id: None,
            game_name: name.to_string(),
            path: path.to_string(),
            exe: exe.to_string(),
            depends_on: String::new(),
        }
    }

    #[test]
    fn parse_game_sklada_id_i_sciezki() {
        let game = parse_game(&record("1207658924", "Wiedźmin 3", r"C:\GOG\Witcher3", "bin\\x64\\game.exe"))
            .expect("gra powinna zostać sparsowana");

        assert_eq!(game.id, "gog:1207658924");
        assert_eq!(game.name, "Wiedźmin 3");
        assert_eq!(game.install_dir.as_deref(), Some(r"C:\GOG\Witcher3"));
        assert_eq!(game.launch_target, r"C:\GOG\Witcher3\bin\x64\game.exe");
        assert_eq!(game.exe_path.as_deref(), Some(r"C:\GOG\Witcher3\bin\x64\game.exe"));
    }

    #[test]
    fn parse_game_uzywa_game_id_gdy_jest() {
        let mut rec = record("123", "Gra", r"C:\GOG\Gra", "gra.exe");
        rec.game_id = Some("999".to_string());
        let game = parse_game(&rec).expect("gra powinna zostać sparsowana");
        assert_eq!(game.id, "gog:999");
    }

    #[test]
    fn parse_game_pomija_dlc() {
        let mut rec = record("555", "Dodatek", r"C:\GOG\Gra", "gra.exe");
        rec.depends_on = "123".to_string();
        assert!(parse_game(&rec).is_none());
    }

    #[test]
    fn parse_game_pomija_wpis_bez_nazwy() {
        assert!(parse_game(&record("777", "", r"C:\GOG\Gra", "gra.exe")).is_none());
    }

    #[test]
    fn parse_game_bez_exe_nie_ustawia_exe_path() {
        let game = parse_game(&record("888", "Gra", r"C:\GOG\Gra", ""))
            .expect("gra powinna zostać sparsowana");
        assert!(game.exe_path.is_none());
        assert_eq!(game.launch_target, r"C:\GOG\Gra");
    }

    #[test]
    fn parse_game_absolutny_exe_nie_dubluje_prefixu() {
        let exe = r"E:\GOG\Cyberpunk 2077\REDprelauncher.exe";
        let game = parse_game(&record("1423049311", "Cyberpunk 2077", r"E:\GOG\Cyberpunk 2077", exe))
            .expect("gra powinna zostać sparsowana");

        assert_eq!(game.exe_path.as_deref(), Some(exe));
        assert_eq!(game.launch_target, exe);
    }
}
