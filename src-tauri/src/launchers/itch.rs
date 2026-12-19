//! Skaner gier itch.io (`%APPDATA%\itch\apps\<folder>\`).

use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use serde::Deserialize;

use crate::models::{Game, Platform};

/// Limit rozpakowanej treści `receipt.json.gz`.
const MAX_RECEIPT_BYTES: usize = 2 * 1024 * 1024;

/// Katalog aplikacji itch: `%APPDATA%\itch\apps`. `None`, gdy nie istnieje.
pub fn detect_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let dir = PathBuf::from(appdata).join("itch").join("apps");
    dir.is_dir().then_some(dir)
}

#[derive(Debug, Deserialize)]
struct Receipt {
    #[serde(default)]
    game: Option<ReceiptGame>,
    #[serde(default)]
    upload: Option<ReceiptUpload>,
}

#[derive(Debug, Deserialize)]
struct ReceiptGame {
    #[serde(default)]
    id: Option<serde_json::Value>,
    #[serde(default)]
    title: Option<String>,
}

impl ReceiptGame {
    fn numeric_id(&self) -> Option<u64> {
        match self.id.as_ref()? {
            serde_json::Value::Number(n) => n.as_u64(),
            serde_json::Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct ReceiptUpload {
    #[serde(default, rename = "launchTargets")]
    launch_targets: Vec<LaunchTarget>,
}

#[derive(Debug, Deserialize)]
struct LaunchTarget {
    #[serde(default)]
    path: String,
    #[serde(default)]
    flavor: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    arch: Option<String>,
}

/// Odczytuje i parsuje `.itch\receipt.json.gz` z katalogu gry.
fn read_receipt(dir: &Path) -> Option<Receipt> {
    let path = dir.join(".itch").join("receipt.json.gz");
    let file = fs::File::open(path).ok()?;
    let decoder = GzDecoder::new(file);
    let mut limited = decoder.take(MAX_RECEIPT_BYTES as u64);
    let mut buf = Vec::new();
    limited.read_to_end(&mut buf).ok()?;
    serde_json::from_slice(&buf).ok()
}

/// Waliduje ścieżkę launchTarget względem katalogu gry (jak w Epic):
/// odrzuca `..`, normalizuje `/`, canonicalize i wymaga pliku w katalogu gry.
fn resolve_target(dir: &Path, target: &str) -> Option<PathBuf> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    let rel_str = trimmed.replace('/', "\\");
    let rel_path = Path::new(&rel_str);
    if rel_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return None;
    }
    let dir_canon = fs::canonicalize(dir).ok()?;
    let candidate = if rel_path.is_absolute() {
        rel_path.to_path_buf()
    } else {
        dir.join(rel_path)
    };
    let resolved = fs::canonicalize(&candidate).ok()?;
    if !resolved.is_file() || !resolved.starts_with(&dir_canon) {
        return None;
    }
    Some(candidate)
}

fn pick_receipt_target(dir: &Path, receipt: &Receipt) -> Option<PathBuf> {
    let targets = receipt
        .upload
        .as_ref()
        .map(|u| u.launch_targets.as_slice())
        .unwrap_or(&[]);
    let mut first_valid: Option<PathBuf> = None;
    for target in targets {
        let Some(path) = resolve_target(dir, &target.path) else {
            continue;
        };
        let is_windows = target
            .flavor
            .as_deref()
            .map(|f| f.eq_ignore_ascii_case("windows"))
            .unwrap_or(false);
        if is_windows {
            return Some(path);
        }
        if first_valid.is_none() {
            first_valid = Some(path);
        }
    }
    first_valid
}

fn scan_game_dir(dir: &Path) -> Option<Game> {
    let folder = dir
        .file_name()
        .map(|n| n.to_string_lossy().trim().to_string())
        .unwrap_or_default();
    let receipt = read_receipt(dir);
    let numeric_id = receipt
        .as_ref()
        .and_then(|r| r.game.as_ref())
        .and_then(|g| g.numeric_id());
    let title = receipt
        .as_ref()
        .and_then(|r| r.game.as_ref())
        .and_then(|g| g.title.as_deref())
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_string);

    let (exe_path, name) = if let Some(exe) =
        receipt.as_ref().and_then(|r| pick_receipt_target(dir, r))
    {
        let stem = exe
            .file_stem()
            .map(|s| s.to_string_lossy().trim().to_string())
            .unwrap_or_default();
        let name = title
            .or_else(|| (!folder.is_empty()).then(|| folder.clone()))
            .or_else(|| (!stem.is_empty()).then_some(stem))?;
        (exe, name)
    } else {
        let exe_str = super::find_main_exe(dir)?;
        let name = if !folder.is_empty() {
            folder.clone()
        } else {
            Path::new(&exe_str)
                .file_stem()
                .map(|s| s.to_string_lossy().trim().to_string())
                .filter(|s| !s.is_empty())?
        };
        (PathBuf::from(exe_str), name)
    };

    let exe_string = exe_path.to_string_lossy().into_owned();
    let id = match numeric_id {
        Some(id) => format!("itch:{id}"),
        None => format!(
            "itch:{}",
            if folder.is_empty() { &name } else { &folder }
        ),
    };
    Some(Game {
        id,
        name,
        platform: Platform::Itch,
        install_dir: Some(dir.to_string_lossy().into_owned()),
        launch_target: exe_string.clone(),
        last_owner: None,
        exe_path: Some(exe_string),
        cover: None,
    })
}

/// Skanuje katalog `root` (`...\itch\apps`) i zwraca listę gier.
/// Brak katalogu = pusta lista. Pomija katalog `downloads`.
pub fn scan_games(root: &Path) -> Vec<Game> {
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut dirs: Vec<PathBuf> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let folder = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if folder.eq_ignore_ascii_case("downloads") {
            continue;
        }
        dirs.push(path);
    }
    dirs.sort();
    dirs.iter().filter_map(|dir| scan_game_dir(dir)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "fl_itch_test_{tag}_{}_{unique}",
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

    fn write_receipt(dir: &Path, json: &str) {
        let itch = dir.join(".itch");
        fs::create_dir_all(&itch).unwrap();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(json.as_bytes()).unwrap();
        let bytes = encoder.finish().unwrap();
        fs::write(itch.join("receipt.json.gz"), bytes).unwrap();
    }

    #[test]
    fn wykrywa_gre_z_receipt_gz() {
        let tmp = TempDir::new("receipt");
        let game_dir = tmp.0.join("minato");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("Minato.exe"), b"stub").unwrap();
        write_receipt(
            &game_dir,
            r#"{"game":{"id":2854008,"title":"Minato"},"upload":{"launchTargets":[{"path":"Minato.exe","flavor":"windows","arch":"amd64"}]}}"#,
        );

        let games = scan_games(&tmp.0);
        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, "itch:2854008");
        assert_eq!(game.name, "Minato");
        assert_eq!(game.platform, Platform::Itch);
        let exe = game.exe_path.clone().unwrap();
        assert!(exe.ends_with("Minato.exe"));
        assert_eq!(game.launch_target, exe);
    }

    #[test]
    fn odrzuca_launch_target_poza_katalogiem_gry() {
        let tmp = TempDir::new("traversal");
        let game_dir = tmp.0.join("gra");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(tmp.0.join("evil.exe"), b"stub").unwrap();
        fs::write(game_dir.join("Gra.exe"), b"stub").unwrap();
        write_receipt(
            &game_dir,
            r#"{"game":{"id":1,"title":"Gra"},"upload":{"launchTargets":[{"path":"..\\evil.exe","flavor":"windows"}]}}"#,
        );

        let games = scan_games(&tmp.0);
        assert_eq!(games.len(), 1);
        let exe = games[0].exe_path.clone().unwrap();
        assert!(exe.ends_with("Gra.exe"), "wybrano: {exe}");
        assert!(!exe.ends_with("evil.exe"));
    }

    #[test]
    fn fallback_find_main_exe_bez_receipt() {
        let tmp = TempDir::new("fallback");
        let game_dir = tmp.0.join("MojaGra");
        fs::create_dir_all(&game_dir).unwrap();
        fs::write(game_dir.join("MojaGra.exe"), b"stub").unwrap();

        let games = scan_games(&tmp.0);
        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.name, "MojaGra");
        assert_eq!(game.id, "itch:MojaGra");
        let exe = game.exe_path.clone().unwrap();
        assert!(exe.ends_with("MojaGra.exe"));
        assert_eq!(game.launch_target, exe);
    }

    #[test]
    fn brak_katalogu_daje_pusta_liste() {
        let tmp = TempDir::new("brak");
        let missing = tmp.0.join("nie-istnieje");
        assert!(scan_games(&missing).is_empty());
    }
}
