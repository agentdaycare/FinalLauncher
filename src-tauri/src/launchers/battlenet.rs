//! Skaner gier Battle.net na podstawie wpisów deinstalacji w rejestrze.
//!
//! Battle.net rejestruje gry w kluczach Uninstall z
//! `UninstallString` zawierającym `Blizzard Uninstaller.exe` i `--uid=<uid>`.
//! Klient Battle.net też ma taki wpis (`--uid=battle.net`) — nie jest grą.

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

use winreg::enums::*;
use winreg::{RegKey, HKEY};

use crate::models::{Game, Platform};

/// Klucze deinstalacji w kolejności priorytetu: 64-bit HKLM, 32-bit HKLM
/// (`WOW6432Node`) i profil użytkownika.
const UNINSTALL_PATHS: &[(HKEY, &str)] = &[
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
    (
        HKEY_CURRENT_USER,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    ),
];

/// Surowy wpis deinstalacji (wstrzykiwalny w testach).
#[derive(Debug, Clone, Default)]
struct RawEntry {
    display_name: String,
    uninstall_string: String,
    display_icon: String,
    install_location: String,
}

/// Czy `UninstallString` pochodzi od instalatora Blizzard?
fn is_blizzard_uninstaller(uninstall_string: &str) -> bool {
    uninstall_string
        .to_lowercase()
        .contains("blizzard uninstaller.exe")
}

/// Wyciąga `--uid=<wartość>` z `UninstallString`. Obsługuje cudzysłowy
/// wokół wartości i wymaga niepustego uid różnego od `battle.net`.
fn parse_uid(uninstall_string: &str) -> Option<String> {
    let lower = uninstall_string.to_lowercase();
    let idx = lower.find("--uid=")?;
    let rest = &uninstall_string[idx + "--uid=".len()..];
    let rest = rest.trim_start();
    let raw = if let Some(after_quote) = rest.strip_prefix('"') {
        match after_quote.find('"') {
            Some(end) => &after_quote[..end],
            None => after_quote,
        }
    } else {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '"')
            .unwrap_or(rest.len());
        &rest[..end]
    };
    let uid = raw.trim();
    if uid.is_empty() || uid.eq_ignore_ascii_case("battle.net") {
        return None;
    }
    Some(uid.to_string())
}

/// Usuwa otaczające cudzysłowy i białe znaki.
fn strip_quotes(raw: &str) -> &str {
    let trimmed = raw.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(trimmed)
        .trim()
}

/// Ścieżka z `DisplayIcon` bez cudzysłowów i indeksu zasobu (`",0"` / `,0`).
fn parse_icon_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let path_part = if let Some(rest) = raw.strip_prefix('"') {
        match rest.find('"') {
            Some(end) => &rest[..end],
            None => rest,
        }
    } else if let Some(comma) = raw.rfind(',') {
        if raw[comma + 1..].trim().parse::<i32>().is_ok() {
            raw[..comma].trim_end()
        } else {
            raw
        }
    } else {
        raw
    };
    let path_part = path_part.trim().trim_end_matches(',');
    if path_part.is_empty() {
        None
    } else {
        Some(PathBuf::from(path_part))
    }
}

/// Waliduje ścieżkę z `DisplayIcon` względem katalogu gry (wzór `resolve_launch_exe`
/// w epic.rs): odrzuca `..`, rozwiązuje względne wobec `dir`, wymaga pliku
/// i po `canonicalize` ścieżka musi leżeć wewnątrz katalogu gry.
fn resolve_icon_exe(dir: &Path, icon_raw: &str) -> Option<PathBuf> {
    let icon = parse_icon_path(icon_raw)?;
    if icon
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let dir_canon = fs::canonicalize(dir).ok()?;
    let candidate = if icon.is_absolute() {
        icon
    } else {
        dir.join(icon)
    };
    let resolved = fs::canonicalize(&candidate).ok()?;
    if !resolved.is_file() || !resolved.starts_with(&dir_canon) {
        return None;
    }
    Some(candidate)
}

/// Buduje gry z listy surowych wpisów (dedupe po uid — pierwszy wygrywa).
fn build_games(entries: &[RawEntry]) -> Vec<Game> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut games = Vec::new();

    for entry in entries {
        if !is_blizzard_uninstaller(&entry.uninstall_string) {
            continue;
        }
        let Some(uid) = parse_uid(&entry.uninstall_string) else {
            continue;
        };
        if !seen.insert(uid.to_lowercase()) {
            continue;
        }

        // Katalog instalacji: InstallLocation, fallback katalog z DisplayIcon.
        let location_raw = strip_quotes(&entry.install_location);
        let mut install_dir = if !location_raw.is_empty() && Path::new(location_raw).is_dir() {
            Some(PathBuf::from(location_raw))
        } else {
            None
        };
        if install_dir.is_none() {
            if let Some(icon_path) = parse_icon_path(&entry.display_icon) {
                if let Some(parent) = icon_path.parent() {
                    if parent.is_dir() {
                        install_dir = Some(parent.to_path_buf());
                    }
                }
            }
        }
        let Some(dir) = install_dir else {
            continue;
        };

        let name = {
            let display = entry.display_name.trim();
            if !display.is_empty() {
                display.to_string()
            } else {
                let folder = dir
                    .file_name()
                    .map(|n| n.to_string_lossy().trim().to_string())
                    .unwrap_or_default();
                if folder.is_empty() {
                    continue;
                }
                folder
            }
        };

        let exe_string = match resolve_icon_exe(&dir, &entry.display_icon) {
            Some(exe) => exe.to_string_lossy().into_owned(),
            None => match super::find_main_exe(&dir) {
                Some(exe) => exe,
                None => continue,
            },
        };

        let dir_string = dir.to_string_lossy().into_owned();
        games.push(Game {
            id: format!("battlenet:{uid}"),
            name,
            platform: Platform::Battlenet,
            install_dir: Some(dir_string),
            launch_target: exe_string.clone(),
            last_owner: None,
            exe_path: Some(exe_string),
            cover: None,
        });
    }

    games
}

/// Odczytuje wpisy deinstalacji z trzech lokalizacji rejestru.
fn read_entries() -> Vec<RawEntry> {
    let mut entries = Vec::new();
    for (hive, path) in UNINSTALL_PATHS {
        let Ok(root) = RegKey::predef(*hive).open_subkey(path) else {
            continue;
        };
        for subkey_name in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&subkey_name) else {
                continue;
            };
            let uninstall_string = key
                .get_value::<String, _>("UninstallString")
                .unwrap_or_default();
            if !is_blizzard_uninstaller(&uninstall_string) {
                continue;
            }
            entries.push(RawEntry {
                display_name: key.get_value::<String, _>("DisplayName").unwrap_or_default(),
                uninstall_string,
                display_icon: key.get_value::<String, _>("DisplayIcon").unwrap_or_default(),
                install_location: key
                    .get_value::<String, _>("InstallLocation")
                    .unwrap_or_default(),
            });
        }
    }
    entries
}

/// Skanuje rejestr i zwraca gry Battle.net. Błędy rejestru = pusta lista.
pub fn scan_installed() -> Vec<Game> {
    build_games(&read_entries())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "fl_battlenet_test_{tag}_{}_{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("katalog tymczasowy");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn entry(
        name: &str,
        uninstall: &str,
        icon: &str,
        location: &str,
    ) -> RawEntry {
        RawEntry {
            display_name: name.to_string(),
            uninstall_string: uninstall.to_string(),
            display_icon: icon.to_string(),
            install_location: location.to_string(),
        }
    }

    #[test]
    fn pelny_wpis_warcraft_rumble() {
        let tmp = TempDir::new("rumble");
        let game_dir = tmp.0.join("Warcraft Rumble");
        fs::create_dir_all(&game_dir).unwrap();
        let exe = game_dir.join("WarcraftRumble.exe");
        fs::write(&exe, b"stub").unwrap();

        let uninstall = format!(
            r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=plPL --uid=gryphon --displayname="Warcraft Rumble""#
        );
        let entries = vec![entry(
            "Warcraft Rumble",
            &uninstall,
            &exe.to_string_lossy(),
            &game_dir.to_string_lossy(),
        )];
        let games = build_games(&entries);
        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, "battlenet:gryphon");
        assert_eq!(game.name, "Warcraft Rumble");
        assert_eq!(game.platform, Platform::Battlenet);
        let exe_path = game.exe_path.clone().unwrap();
        assert!(exe_path.ends_with("WarcraftRumble.exe"), "exe: {exe_path}");
        assert_eq!(game.launch_target, exe_path);
        assert!(game.cover.is_none());
        assert!(game.last_owner.is_none());
    }

    #[test]
    fn pomija_klienta_battlenet_i_inne_uninstallery() {
        let tmp = TempDir::new("skip");
        let dir = tmp.0.join("Gra");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Gra.exe"), b"stub").unwrap();
        let dir_s = dir.to_string_lossy().into_owned();
        let exe_s = dir.join("Gra.exe").to_string_lossy().into_owned();

        let entries = vec![
            entry(
                "Battle.net",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=battle.net"#,
                &exe_s,
                &dir_s,
            ),
            entry(
                "Inna Gra",
                r#""C:\Steam\uninstall.exe" --uid=cos"#,
                &exe_s,
                &dir_s,
            ),
            entry("Pusta", "", &exe_s, &dir_s),
        ];
        assert!(build_games(&entries).is_empty());
    }

    #[test]
    fn fallback_find_main_exe_gdy_brak_lub_zly_icon() {
        let tmp = TempDir::new("fallback");
        let dir = tmp.0.join("Gra");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Gra.exe"), b"stub").unwrap();
        let dir_s = dir.to_string_lossy().into_owned();
        let missing_icon = tmp.0.join("nie-ma.exe").to_string_lossy().into_owned();

        let entries = vec![
            entry(
                "Gra",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=gra1"#,
                &missing_icon,
                &dir_s,
            ),
            entry(
                "Gra2",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=gra2"#,
                "",
                &dir_s,
            ),
        ];
        let games = build_games(&entries);
        assert_eq!(games.len(), 2);
        for game in &games {
            let exe = game.exe_path.clone().unwrap();
            assert!(exe.ends_with("Gra.exe"), "exe: {exe}");
            assert_eq!(game.launch_target, exe);
        }
    }

    #[test]
    fn odrzuca_display_icon_poza_katalogiem_gry() {
        let tmp = TempDir::new("escape");
        let dir = tmp.0.join("Gra");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Gra.exe"), b"stub").unwrap();
        let evil = tmp.0.join("evil.exe");
        fs::write(&evil, b"stub").unwrap();
        let dir_s = dir.to_string_lossy().into_owned();

        let win_icon = r"C:\Windows\System32\notepad.exe";
        let rel_icon = r"..\evil.exe";
        let entries = vec![
            entry(
                "Gra",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=gra1"#,
                win_icon,
                &dir_s,
            ),
            entry(
                "Gra2",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=gra2"#,
                rel_icon,
                &dir_s,
            ),
        ];
        let games = build_games(&entries);
        assert_eq!(games.len(), 2);
        for game in &games {
            let exe = game.exe_path.clone().unwrap();
            assert!(exe.ends_with("Gra.exe"), "wybrano: {exe}");
            assert!(!exe.to_lowercase().contains("evil.exe"));
            assert!(!exe.to_lowercase().contains("notepad.exe"));
        }
    }

    #[test]
    fn dedupe_po_uid() {
        let tmp = TempDir::new("dedupe");
        let dir = tmp.0.join("Gra");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Gra.exe"), b"stub").unwrap();
        let dir_s = dir.to_string_lossy().into_owned();
        let uninstall =
            r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=dup"#;

        let entries = vec![
            entry("Pierwsza", uninstall, "", &dir_s),
            entry("Druga", uninstall, "", &dir_s),
        ];
        let games = build_games(&entries);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "battlenet:dup");
        assert_eq!(games[0].name, "Pierwsza");
    }

    #[test]
    fn pusty_lub_bledny_uninstall_pominiety() {
        let tmp = TempDir::new("bad");
        let dir = tmp.0.join("Gra");
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("Gra.exe"), b"stub").unwrap();
        let dir_s = dir.to_string_lossy().into_owned();

        let entries = vec![
            entry("A", "", "", &dir_s),
            entry(
                "B",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid=""#,
                "",
                &dir_s,
            ),
            entry(
                "C",
                r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --lang=plPL"#,
                "",
                &dir_s,
            ),
        ];
        assert!(build_games(&entries).is_empty());
    }

    #[test]
    fn parsuje_uid_w_cudzyslowach() {
        let s = r#""C:\ProgramData\Battle.net\Agent\Blizzard Uninstaller.exe" --uid="gryphon" --displayname="X""#;
        assert_eq!(parse_uid(s).as_deref(), Some("gryphon"));
        assert!(parse_uid("Blizzard Uninstaller.exe --uid=battle.net").is_none());
    }
}
