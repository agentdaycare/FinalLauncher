//! Skaner gier Epic Games (manifesty `.item` oraz `.egstore` + skróty `.url`).

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use flate2::read::ZlibDecoder;
use serde::Deserialize;

use crate::models::{Game, Platform};

/// Nazwa gry widoczna w logu przy odrzuceniu manifestu.
const LOG_TAG: &str = "[epic]";

/// Magia binarnego manifestu Epic (BPS).
const BPS_MAGIC: u32 = 0x44BE_C00C;
/// Minimalny rozmiar nagłówka BPS (bez pól wersji >= 22).
const BPS_HEADER_MIN: usize = 41;
/// Dodatkowe 32 B (secret_guid + encryption_tag) w nagłówku wersji >= 22.
const BPS_EXTRA_V22: usize = 32;
/// Bezpieczny limit rozmiaru rozpakowanego manifestu.
const BPS_MAX_UNCOMPRESSED: usize = 64 * 1024 * 1024;
/// Limit liczby prereq_ids w sekcji ManifestMeta.
const MAX_PREREQ_IDS: u32 = 1024;

/// Fragment manifestu Epic używany do odczytu gry.
#[derive(Debug, Deserialize)]
struct EpicManifest {
    #[serde(rename = "DisplayName")]
    display_name: Option<String>,
    #[serde(rename = "AppName")]
    app_name: Option<String>,
    #[serde(rename = "InstallLocation")]
    install_location: Option<String>,
    #[serde(rename = "LaunchExecutable")]
    launch_executable: Option<String>,
    #[serde(rename = "AppCategories")]
    app_categories: Option<Vec<String>>,
    #[serde(rename = "bIsIncompleteInstall")]
    is_incomplete_install: Option<bool>,
}

/// Czy manifest opisuje ukryty wpis (DLC/dodatek), a nie grę.
///
/// Epic oznacza dodatki kategorią `hidden` (dowolna wielkość liter); wpisy
/// z nieukończoną instalacją też nie są grami. Brak pola = wpis przechodzi.
fn is_hidden_entry(manifest: &EpicManifest) -> bool {
    if manifest.is_incomplete_install == Some(true) {
        return true;
    }
    manifest
        .app_categories
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .any(|category| category.eq_ignore_ascii_case("hidden"))
}

/// Katalog z manifestami Epic: `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests`.
/// `None`, gdy katalog nie istnieje (brak Epic Games Launcher).
pub fn detect_path() -> Option<PathBuf> {
    let program_data = std::env::var("ProgramData").ok()?;
    let dir = PathBuf::from(program_data)
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    dir.is_dir().then_some(dir)
}

/// Waliduje `LaunchExecutable` z manifestu Epic (nieufne dane z pliku `.item`).
///
/// - odrzuca komponent `..` (także ukryty w `.\..\`),
/// - ścieżkę względną rozwiązuje względem katalogu instalacji,
/// - ścieżkę absolutną akceptuje tylko wewnątrz katalogu instalacji,
/// - po `canonicalize` (czyli też po dowiązaniach) wynik musi nadal leżeć
///   w katalogu instalacji.
///
/// Zwraca ścieżkę w oryginalnej postaci (bez prefiksu `\\?\`, żeby ekstrakcja
/// ikon działała bez zmian) albo `Err` z powodem do logu.
fn resolve_launch_exe(
    install_location: &str,
    launch_executable: &str,
) -> Result<PathBuf, &'static str> {
    let rel = launch_executable.replace('/', "\\");
    let rel_path = Path::new(&rel);
    if rel_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("ścieżka zawiera '..'");
    }
    let install = fs::canonicalize(install_location)
        .map_err(|_| "nie można odczytać katalogu instalacji")?;
    let candidate = if rel_path.is_absolute() {
        rel_path.to_path_buf()
    } else {
        Path::new(install_location).join(rel_path)
    };
    let resolved =
        fs::canonicalize(&candidate).map_err(|_| "plik wykonywalny nie istnieje")?;
    if !resolved.starts_with(&install) {
        return Err("ścieżka poza katalogiem instalacji");
    }
    Ok(candidate)
}

/// Skanuje manifesty Epic w katalogu `root` i zwraca listę zainstalowanych gier.
/// Brak katalogu = pusta lista, nie błąd.
pub fn scan_games(root: &std::path::Path) -> Vec<Game> {
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut games = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("item") {
            continue;
        }
        if let Some(game) = parse_manifest(&path) {
            games.push(game);
        }
    }
    games
}

/// Parsuje pojedynczy manifest `.item` w obiekt `Game`.
fn parse_manifest(path: &Path) -> Option<Game> {
    let text = fs::read_to_string(path).ok()?;
    let manifest: EpicManifest = serde_json::from_str(&text).ok()?;

    if is_hidden_entry(&manifest) {
        return None;
    }

    let name = manifest.display_name.as_deref()?.trim();
    if name.is_empty() {
        return None;
    }
    let app_name = manifest.app_name.as_deref().unwrap_or("").trim();
    if app_name.is_empty() {
        return None;
    }
    let install_location = manifest.install_location.as_deref().unwrap_or("").trim();
    let launch_executable = manifest.launch_executable.as_deref().unwrap_or("").trim();

    let exe_path = if install_location.is_empty() || launch_executable.is_empty() {
        None
    } else {
        match resolve_launch_exe(install_location, launch_executable) {
            Ok(path) => Some(path.to_string_lossy().into_owned()),
            Err(reason) => {
                log::warn!(
                    "{LOG_TAG} pominięto \"{name}\" ({app_name}): LaunchExecutable \"{launch_executable}\" — {reason}"
                );
                return None;
            }
        }
    };

    Some(Game {
        id: format!("epic:{app_name}"),
        name: name.to_string(),
        platform: Platform::Epic,
        install_dir: if install_location.is_empty() {
            None
        } else {
            Some(install_location.to_string())
        },
        launch_target: format!(
            "com.epicgames.launcher://apps/{app_name}?action=launch&silent=true"
        ),
        last_owner: None,
        exe_path,
        cover: None,
    })
}

/// Kursor po buforze binarnym z bezpiecznymi odczytami małych pól.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.data.len() {
            return None;
        }
        let slice = &self.data[self.pos..end];
        self.pos = end;
        Some(slice)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(bytes))
    }

    fn i32(&mut self) -> Option<i32> {
        let bytes: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(i32::from_le_bytes(bytes))
    }

    /// FString: `i32` długość; `>0` — ASCII + NUL, `<0` — UTF-16LE (2 B NUL),
    /// `0` — pusty łańcuch.
    fn fstring(&mut self) -> Option<String> {
        let len = self.i32()?;
        if len == 0 {
            return Some(String::new());
        }
        if len > 0 {
            let bytes = self.take(usize::try_from(len).ok()?)?;
            let trimmed = bytes.strip_suffix(&[0]).unwrap_or(bytes);
            Some(String::from_utf8_lossy(trimmed).into_owned())
        } else {
            let units_abs = -(len as i64) as u64;
            let byte_len = usize::try_from(units_abs.checked_mul(2)?).ok()?;
            let bytes = self.take(byte_len)?;
            let mut units: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            while units.last() == Some(&0) {
                units.pop();
            }
            Some(String::from_utf16_lossy(&units))
        }
    }
}

/// Metadane gry z manifestu Epic (`.egstore`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ManifestMeta {
    pub app_name: String,
    pub build_version: String,
    pub launch_exe: String,
    pub launch_command: String,
}

/// Parsuje binarny manifest Epic (BPS) i zwraca sekcję ManifestMeta.
///
/// Format: nagłówek (magic, header_size, size_uncompressed, size_compressed,
/// sha1, stored_as, version [+32 B dla version >= 22]), body od `header_size`
/// (zlib gdy `stored_as & 1`), potem ManifestMeta.
pub(crate) fn parse_binary_manifest_meta(data: &[u8]) -> Option<ManifestMeta> {
    let mut head = Cursor::new(data);
    let magic = head.u32()?;
    if magic != BPS_MAGIC {
        return None;
    }
    let header_size = usize::try_from(head.u32()?).ok()?;
    let size_uncompressed = usize::try_from(head.u32()?).ok()?;
    let size_compressed = usize::try_from(head.u32()?).ok()?;
    let _sha1 = head.take(20)?;
    let stored_as = head.u8()?;
    let version = head.u32()?;

    let body_start = if version >= 22 && header_size < BPS_HEADER_MIN + BPS_EXTRA_V22 {
        header_size.checked_add(BPS_EXTRA_V22)?
    } else {
        header_size
    };
    if body_start < BPS_HEADER_MIN || body_start > data.len() {
        return None;
    }
    if size_uncompressed > BPS_MAX_UNCOMPRESSED || size_compressed > BPS_MAX_UNCOMPRESSED {
        return None;
    }
    let body_end = body_start.checked_add(size_compressed)?;
    if body_end > data.len() {
        return None;
    }
    let body = &data[body_start..body_end];

    let payload: Vec<u8> = if stored_as & 1 != 0 {
        let mut decoder = ZlibDecoder::new(body).take(size_uncompressed as u64);
        let mut out = Vec::with_capacity(size_uncompressed.min(BPS_MAX_UNCOMPRESSED));
        decoder.read_to_end(&mut out).ok()?;
        if out.len() != size_uncompressed {
            return None;
        }
        out
    } else {
        if body.len() > BPS_MAX_UNCOMPRESSED {
            return None;
        }
        body.to_vec()
    };
    if payload.len() > BPS_MAX_UNCOMPRESSED {
        return None;
    }

    let mut cur = Cursor::new(&payload);
    let meta_size = cur.u32()?;
    if meta_size < 4 || usize::try_from(meta_size).ok()? > payload.len() {
        return None;
    }
    let data_version = cur.u8()?;
    let _feature_level = cur.u32()?;
    let _is_file_data = cur.u8()?;
    let _app_id = cur.u32()?;
    let app_name = cur.fstring()?;
    let build_version = cur.fstring()?;
    let launch_exe = cur.fstring()?;
    let launch_command = cur.fstring()?;

    let prereq_count = cur.u32()?;
    if prereq_count > MAX_PREREQ_IDS {
        return None;
    }
    for _ in 0..prereq_count {
        let _ = cur.fstring()?;
    }
    let _prereq_name = cur.fstring()?;
    let _prereq_path = cur.fstring()?;
    let _prereq_args = cur.fstring()?;
    if data_version >= 1 {
        let _build_id = cur.fstring()?;
    }
    if data_version >= 2 {
        let _uninstall_path = cur.fstring()?;
        let _uninstall_args = cur.fstring()?;
    }

    Some(ManifestMeta {
        app_name,
        build_version,
        launch_exe,
        launch_command,
    })
}

/// Starszy manifest JSON (gdy plik nie jest BPS).
#[derive(Debug, Deserialize)]
struct LegacyJsonManifest {
    #[serde(rename = "AppNameString")]
    app_name: Option<String>,
    #[serde(rename = "LaunchExeString")]
    launch_exe: Option<String>,
    #[serde(rename = "BuildVersionString")]
    build_version: Option<String>,
    #[serde(rename = "LaunchCommandString")]
    launch_command: Option<String>,
}

fn parse_json_manifest_meta(data: &[u8]) -> Option<ManifestMeta> {
    let parsed: LegacyJsonManifest = serde_json::from_slice(data).ok()?;
    Some(ManifestMeta {
        app_name: parsed.app_name?,
        build_version: parsed.build_version.unwrap_or_default(),
        launch_exe: parsed.launch_exe.unwrap_or_default(),
        launch_command: parsed.launch_command.unwrap_or_default(),
    })
}

/// Parsuje manifest `.egstore` (binarny BPS albo starszy JSON).
fn parse_manifest_meta(data: &[u8]) -> Option<ManifestMeta> {
    parse_binary_manifest_meta(data).or_else(|| parse_json_manifest_meta(data))
}

/// Lista zainstalowanych aplikacji Epic (`LauncherInstalled.dat`).
#[derive(Debug, Deserialize)]
struct LauncherInstalled {
    #[serde(rename = "InstallationList", default)]
    installation_list: Vec<LauncherInstalledEntry>,
}

#[derive(Debug, Deserialize)]
struct LauncherInstalledEntry {
    #[serde(rename = "InstallLocation")]
    install_location: Option<String>,
}

/// Korzenie bibliotek Epic z `LauncherInstalled.dat`: dla każdej instalacji
/// bierzemy katalog nadrzędny katalogu gry (np. `C:\EpicGames\Fortnite` →
/// `C:\EpicGames`), bo leżą tam też inne gry z `.egstore`.
fn library_roots_from_launcher_installed(data: &[u8]) -> Vec<PathBuf> {
    let Ok(parsed) = serde_json::from_slice::<LauncherInstalled>(data) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    for entry in parsed.installation_list {
        let Some(location) = entry.install_location else {
            continue;
        };
        let location = location.trim();
        if location.is_empty() {
            continue;
        }
        let Some(parent) = Path::new(location).parent() else {
            continue;
        };
        if parent.as_os_str().is_empty() {
            continue;
        }
        out.push(parent.to_path_buf());
    }
    out.sort();
    out.dedup();
    out
}

/// Korzenie bibliotek Epic z katalogami gier `.egstore`.
fn egstore_library_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for var in ["USERPROFILE", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Ok(base) = std::env::var(var) {
            if !base.trim().is_empty() {
                roots.push(PathBuf::from(base).join("Epic Games"));
            }
        }
    }
    // Nowy Epic Games Launcher (2026) nie zapisuje już manifestów `.item`
    // w `ProgramData\Epic\EpicGamesLauncher\Data\Manifests`, a gry z bibliotek
    // użytkownika (np. `C:\EpicGames\Fortnite`) mają tylko `.egstore`.
    // Pełne ścieżki instalacji są w `LauncherInstalled.dat`.
    if let Ok(program_data) = std::env::var("ProgramData") {
        let dat = PathBuf::from(program_data)
            .join("Epic")
            .join("UnrealEngineLauncher")
            .join("LauncherInstalled.dat");
        if let Ok(bytes) = fs::read(&dat) {
            roots.extend(library_roots_from_launcher_installed(&bytes));
        }
    }
    roots.sort();
    roots.dedup();
    roots
}

/// Katalogi ze skrótami `.url` i maksymalna głębokość ich przeszukania.
fn shortcut_roots() -> Vec<(PathBuf, u8)> {
    let mut roots = Vec::new();
    if let Ok(up) = std::env::var("USERPROFILE") {
        roots.push((PathBuf::from(up).join("Desktop"), 0));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        roots.push((PathBuf::from(public).join("Desktop"), 0));
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        roots.push((
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            3,
        ));
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        roots.push((
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
            3,
        ));
    }
    roots
}

/// Skrót `.url` wskazujący na grę Epic.
#[derive(Debug, Clone)]
struct EpicShortcut {
    name: String,
    url: String,
    icon_file: Option<String>,
}

/// Normalizuje ścieżkę do porównania prefiksu (bez rozdziału wielkości liter).
fn normalize_for_prefix(raw: &str) -> String {
    raw.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn collect_url_files(dir: &Path, max_depth: u8, depth: u8, out: &mut Vec<PathBuf>) {
    if depth > max_depth {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if depth < max_depth {
                collect_url_files(&path, max_depth, depth + 1, out);
            }
        } else if ft.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("url"))
                .unwrap_or(false)
        {
            out.push(path);
        }
    }
}

/// Dekoduje treść `.url` (UTF-8 z lossy; obsługa BOM UTF-16LE).
fn decode_shortcut_text(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn read_shortcut(path: &Path) -> Option<EpicShortcut> {
    let bytes = fs::read(path).ok()?;
    let text = decode_shortcut_text(&bytes);
    let mut url: Option<String> = None;
    let mut icon: Option<String> = None;
    for line in text.lines() {
        let line = line.trim().trim_start_matches('\u{feff}');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim().trim_matches('"');
        if key.eq_ignore_ascii_case("URL") && url.is_none() {
            url = Some(value.to_string());
        } else if key.eq_ignore_ascii_case("IconFile") && icon.is_none() {
            icon = Some(value.to_string());
        }
    }
    let url = url?;
    let name = path.file_stem()?.to_string_lossy().trim().to_string();
    if name.is_empty() {
        return None;
    }
    Some(EpicShortcut {
        name,
        url,
        icon_file: icon,
    })
}

fn collect_epic_shortcuts(roots: &[(PathBuf, u8)]) -> Vec<EpicShortcut> {
    let mut out = Vec::new();
    for (root, max_depth) in roots {
        if !root.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_url_files(root, *max_depth, 0, &mut files);
        files.sort();
        for file in files {
            if let Some(shortcut) = read_shortcut(&file) {
                if shortcut
                    .url
                    .to_ascii_lowercase()
                    .starts_with("com.epicgames.launcher://apps/")
                {
                    out.push(shortcut);
                }
            }
        }
    }
    out
}

fn find_epic_shortcut<'a>(
    shortcuts: &'a [EpicShortcut],
    app_name: &str,
    game_dir: &Path,
) -> Option<&'a EpicShortcut> {
    let app_lower = app_name.to_ascii_lowercase();
    let dir_norm = normalize_for_prefix(&game_dir.to_string_lossy());
    let dir_prefix = if dir_norm.is_empty() {
        String::new()
    } else {
        format!("{dir_norm}\\")
    };
    let app_matches = |sc: &EpicShortcut| -> bool {
        !app_lower.is_empty() && sc.url.to_ascii_lowercase().contains(&app_lower)
    };
    let icon_matches = |sc: &EpicShortcut| -> bool {
        if dir_prefix.is_empty() {
            return false;
        }
        sc.icon_file
            .as_deref()
            .map(|icon| normalize_for_prefix(icon).starts_with(&dir_prefix))
            .unwrap_or(false)
    };
    shortcuts
        .iter()
        .find(|sc| app_matches(sc))
        .or_else(|| shortcuts.iter().find(|sc| icon_matches(sc)))
}

/// Czas modyfikacji manifestu (do wyboru najnowszego); błąd → UNIX_EPOCH.
fn manifest_mtime(path: &Path) -> std::time::SystemTime {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(std::time::SystemTime::UNIX_EPOCH)
}

fn parse_egstore_game(dir: &Path, shortcuts: &[EpicShortcut]) -> Option<Game> {
    let egstore = dir.join(".egstore");
    let entries = fs::read_dir(&egstore).ok()?;
    let mut manifests: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("manifest"))
                    .unwrap_or(false)
        })
        .collect();
    // Epic zostawia w `.egstore` starsze manifesty obok bieżącego (Fortnite ma
    // 5: najnowszy wskazuje `FortniteBootstrapper.exe`, a najstarszy — nieaktualny
    // `FortniteLauncher.exe`, którego bezpośredni start nic nie robi). Bierzemy
    // najnowszy manifest z niepustym `launch_exe`, a gdy takiego brak — najnowszy
    // z niepustym `app_name`.
    manifests.sort_by(|a, b| {
        manifest_mtime(b)
            .cmp(&manifest_mtime(a))
            .then_with(|| a.cmp(b))
    });
    let mut parsed: Vec<ManifestMeta> = Vec::new();
    for path in &manifests {
        let Ok(bytes) = fs::read(path) else {
            continue;
        };
        if let Some(meta) = parse_manifest_meta(&bytes) {
            if !meta.app_name.trim().is_empty() {
                parsed.push(meta);
            }
        }
    }
    let launchable = parsed
        .iter()
        .position(|meta| !meta.launch_exe.trim().is_empty());
    let meta = &parsed[launchable.unwrap_or(0)];

    let app_name = meta.app_name.trim();
    if app_name.is_empty() {
        return None;
    }
    let display_dir = dir.to_string_lossy().into_owned();
    let launch_exe = meta.launch_exe.trim();
    let exe_path = if launch_exe.is_empty() {
        None
    } else {
        match resolve_launch_exe(&display_dir, launch_exe) {
            Ok(path) => Some(path.to_string_lossy().into_owned()),
            Err(reason) => {
                log::warn!(
                    "{LOG_TAG} pominięto katalog .egstore {} ({app_name}): launchExe \"{launch_exe}\" — {reason}",
                    dir.display()
                );
                return None;
            }
        }
    };

    let (name, launch_target) = if let Some(shortcut) = find_epic_shortcut(shortcuts, app_name, dir)
    {
        (shortcut.name.clone(), shortcut.url.clone())
    } else {
        let folder = dir
            .file_name()
            .map(|n| n.to_string_lossy().trim().to_string())
            .unwrap_or_default();
        let name = if folder.is_empty() {
            app_name.to_string()
        } else {
            folder
        };
        (
            name,
            format!("com.epicgames.launcher://apps/{app_name}?action=launch&silent=true"),
        )
    };

    Some(Game {
        id: format!("epic:{app_name}"),
        name,
        platform: Platform::Epic,
        install_dir: Some(display_dir),
        launch_target,
        last_owner: None,
        exe_path,
        cover: None,
    })
}

/// Katalogi infrastruktury Epic, które też mają `.egstore` (np. `service.manifest`),
/// ale nie są grami.
fn is_non_game_epic_folder(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "launcher"
            | "epic games launcher"
            | "epic online services"
            | "directxredist"
            | "gameinputredist"
            | "unreal engine"
    )
}

/// Skanuje katalogi bibliotek (`<root>\<gra>\.egstore`) i buduje wpisy `Game`.
pub(crate) fn scan_egstore_dirs(
    library_roots: &[PathBuf],
    shortcut_roots_spec: &[(PathBuf, u8)],
) -> Vec<Game> {
    let shortcuts = collect_epic_shortcuts(shortcut_roots_spec);
    let mut games = Vec::new();
    for root in library_roots {
        if !root.is_dir() {
            continue;
        }
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_dir()
                    && p.join(".egstore").is_dir()
                    && !p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map(is_non_game_epic_folder)
                        .unwrap_or(false)
            })
            .collect();
        dirs.sort();
        for dir in dirs {
            if let Some(game) = parse_egstore_game(&dir, &shortcuts) {
                games.push(game);
            }
        }
    }
    games
}

/// Skanuje gry Epic: manifesty `.item` z `root` (jeśli podany) oraz instalacje
/// w katalogach `.egstore` z typowych bibliotek Epic. Deduplikuje po `id`.
pub fn scan_installed(root: Option<&Path>) -> Vec<Game> {
    let mut games = match root {
        Some(dir) => scan_games(dir),
        None => Vec::new(),
    };
    let library_roots = egstore_library_roots();
    let shortcuts = shortcut_roots();
    games.extend(scan_egstore_dirs(&library_roots, &shortcuts));

    let mut seen: HashSet<String> = HashSet::new();
    games.retain(|g| seen.insert(g.id.clone()));
    games
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(json: &str) -> EpicManifest {
        serde_json::from_str(json).expect("manifest powinien się sparsować")
    }

    #[test]
    fn is_hidden_entry_pomija_kategorie_hidden() {
        let m = manifest(
            r#"{"DisplayName":"Zawartość LEGO Fortnite","AppName":"abc","AppCategories":["hidden"]}"#,
        );
        assert!(is_hidden_entry(&m));
    }

    #[test]
    fn is_hidden_entry_ignoruje_wielkosc_liter() {
        let m = manifest(r#"{"AppCategories":["Games","HIDDEN"]}"#);
        assert!(is_hidden_entry(&m));
    }

    #[test]
    fn is_hidden_entry_pomija_nieukonczona_instalacje() {
        let m = manifest(r#"{"AppCategories":["games"],"bIsIncompleteInstall":true}"#);
        assert!(is_hidden_entry(&m));
    }

    #[test]
    fn is_hidden_entry_przepuszcza_manifest_bez_pola() {
        let m = manifest(r#"{"DisplayName":"Fortnite","AppName":"Fortnite"}"#);
        assert!(!is_hidden_entry(&m));
    }

    #[test]
    fn is_hidden_entry_przepuszcza_zwykla_gre() {
        let m = manifest(
            r#"{"AppCategories":["games","applications"],"bIsIncompleteInstall":false}"#,
        );
        assert!(!is_hidden_entry(&m));
    }

    fn fstring_ascii(s: &str) -> Vec<u8> {
        let mut out = Vec::new();
        if s.is_empty() {
            out.extend_from_slice(&0i32.to_le_bytes());
            return out;
        }
        out.extend_from_slice(&((s.as_bytes().len() + 1) as i32).to_le_bytes());
        out.extend_from_slice(s.as_bytes());
        out.push(0);
        out
    }

    fn fstring_utf16(s: &str) -> Vec<u8> {
        let units: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        let mut out = Vec::new();
        out.extend_from_slice(&(-(units.len() as i32)).to_le_bytes());
        for unit in units {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    }

    fn build_binary_meta(
        app_name: &str,
        utf16_app: bool,
        build_version: &str,
        launch_exe: &str,
        launch_command: &str,
        data_version: u8,
    ) -> Vec<u8> {
        let mut body = Vec::new();
        body.extend_from_slice(&0u32.to_le_bytes()); // meta_size (uzupełnione niżej)
        body.push(data_version);
        body.extend_from_slice(&0u32.to_le_bytes()); // feature_level
        body.push(0); // is_file_data
        body.extend_from_slice(&123u32.to_le_bytes()); // app_id
        if utf16_app {
            body.extend_from_slice(&fstring_utf16(app_name));
        } else {
            body.extend_from_slice(&fstring_ascii(app_name));
        }
        body.extend_from_slice(&fstring_ascii(build_version));
        body.extend_from_slice(&fstring_ascii(launch_exe));
        body.extend_from_slice(&fstring_ascii(launch_command));
        body.extend_from_slice(&0u32.to_le_bytes()); // prereq_count
        body.extend_from_slice(&fstring_ascii("")); // prereqName
        body.extend_from_slice(&fstring_ascii("")); // prereqPath
        body.extend_from_slice(&fstring_ascii("")); // prereqArgs
        if data_version >= 1 {
            body.extend_from_slice(&fstring_ascii("build-id"));
        }
        if data_version >= 2 {
            body.extend_from_slice(&fstring_ascii(""));
            body.extend_from_slice(&fstring_ascii(""));
        }
        let size = body.len() as u32;
        body[0..4].copy_from_slice(&size.to_le_bytes());
        body
    }

    fn build_binary_manifest(meta: &[u8], stored_as: u8, version: u32) -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        let body = if stored_as & 1 != 0 {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(meta).expect("zlib");
            encoder.finish().expect("zlib finish")
        } else {
            meta.to_vec()
        };
        let header_size: u32 = if version >= 22 { 41 + 32 } else { 41 };
        let mut header = Vec::new();
        header.extend_from_slice(&BPS_MAGIC.to_le_bytes());
        header.extend_from_slice(&header_size.to_le_bytes());
        header.extend_from_slice(&(meta.len() as u32).to_le_bytes());
        header.extend_from_slice(&(body.len() as u32).to_le_bytes());
        header.extend_from_slice(&[0u8; 20]); // sha1
        header.push(stored_as);
        header.extend_from_slice(&version.to_le_bytes());
        if version >= 22 {
            header.extend_from_slice(&[0u8; 32]); // secret_guid + encryption_tag
        }
        header.extend_from_slice(&body);
        header
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "fl_epic_test_{tag}_{}_{unique}",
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

    #[test]
    fn binary_manifest_meta_parsuje_zlib_i_utf16() {
        let app = "626a7ac24e3949bd98c9cd01de9c9b17";
        let meta = build_binary_meta(app, true, "20261211094556", "launchpoint.exe", "", 2);
        let data = build_binary_manifest(&meta, 1, 18);
        let parsed = parse_binary_manifest_meta(&data).expect("manifest powinien się sparsować");
        assert_eq!(parsed.app_name, app);
        assert_eq!(parsed.build_version, "20261211094556");
        assert_eq!(parsed.launch_exe, "launchpoint.exe");
        assert_eq!(parsed.launch_command, "");
        assert_eq!(parse_manifest_meta(&data), Some(parsed));
    }

    #[test]
    fn binary_manifest_meta_parsuje_nieskompresowany_i_utf16_pl() {
        let meta = build_binary_meta("Gra Żółw", true, "1", "gra.exe", "-silent", 0);
        let data = build_binary_manifest(&meta, 0, 22);
        let parsed = parse_binary_manifest_meta(&data).expect("manifest powinien się sparsować");
        assert_eq!(parsed.app_name, "Gra Żółw");
        assert_eq!(parsed.build_version, "1");
        assert_eq!(parsed.launch_exe, "gra.exe");
        assert_eq!(parsed.launch_command, "-silent");
    }

    #[test]
    fn binary_manifest_odrzuca_zly_magic_i_obciety_bufor() {
        let meta = build_binary_meta("abc", false, "1", "a.exe", "", 1);
        let mut data = build_binary_manifest(&meta, 1, 18);
        assert!(parse_binary_manifest_meta(&data).is_some());
        data[0] ^= 0xFF;
        assert!(parse_binary_manifest_meta(&data).is_none());
        let mut ok = build_binary_manifest(&meta, 1, 18);
        ok.truncate(20);
        assert!(parse_binary_manifest_meta(&ok).is_none());
        assert!(parse_binary_manifest_meta(&[]).is_none());
    }

    #[test]
    fn json_manifest_fallback() {
        let json = br#"{"AppNameString":"abc","LaunchExeString":"game.exe","BuildVersionString":"9"}"#;
        let parsed = parse_manifest_meta(json).expect("JSON manifest");
        assert_eq!(parsed.app_name, "abc");
        assert_eq!(parsed.launch_exe, "game.exe");
        assert_eq!(parsed.build_version, "9");
        assert!(parse_manifest_meta(b"nie-json").is_none());
    }

    #[test]
    fn scan_installed_none_nie_panikuje() {
        let _ = scan_installed(None);
    }

    #[test]
    fn egstore_ze_skrotem_url() {
        let tmp = TempDir::new("egstore");
        let lib_root = tmp.0.join("Epic Games");
        let game_dir = lib_root.join("PanicRoomGhostsofthePast");
        let egstore = game_dir.join(".egstore");
        fs::create_dir_all(&egstore).unwrap();
        fs::write(game_dir.join("launchpoint.exe"), b"stub").unwrap();
        let app = "626a7ac24e3949bd98c9cd01de9c9b17";
        let meta = build_binary_meta(app, false, "20261211094556", "launchpoint.exe", "", 2);
        let manifest = build_binary_manifest(&meta, 1, 18);
        fs::write(egstore.join("abc123.manifest"), &manifest).unwrap();

        let desktop = tmp.0.join("Desktop");
        fs::create_dir_all(&desktop).unwrap();
        let url = format!(
            "com.epicgames.launcher://apps/d71078eb0ad0408abc341a1bc41df2a1:6c5a2128e73040bfb6fe88de208592b3:{app}?action=launch"
        );
        let shortcut = format!(
            "[InternetShortcut]\r\nURL={url}\r\nIconFile={}\r\n",
            game_dir.join("launchpoint.ico").display()
        );
        fs::write(desktop.join("Panic Room Duchy Przeszłości.url"), shortcut).unwrap();

        let games = scan_egstore_dirs(&[lib_root], &[(desktop, 0)]);
        assert_eq!(games.len(), 1);
        let game = &games[0];
        assert_eq!(game.id, format!("epic:{app}"));
        assert_eq!(game.name, "Panic Room Duchy Przeszłości");
        assert_eq!(game.launch_target, url);
        assert_eq!(game.platform, Platform::Epic);
        assert!(game
            .exe_path
            .as_deref()
            .unwrap_or("")
            .ends_with("launchpoint.exe"));
    }

    #[test]
    fn epstore_pomija_katalogi_infrastruktury() {
        assert!(is_non_game_epic_folder("Epic Online Services"));
        assert!(is_non_game_epic_folder("Launcher"));
        assert!(!is_non_game_epic_folder("PanicRoomGhostsofthePast"));
    }

    #[test]
    fn scan_egstore_pomija_epic_online_services() {
        let tmp = TempDir::new("eos_skip");
        let lib_root = tmp.0.join("Epic Games");
        let eos = lib_root.join("Epic Online Services").join(".egstore");
        fs::create_dir_all(&eos).unwrap();
        let app = "eosservice";
        let meta = build_binary_meta(app, false, "1", "eos.exe", "", 2);
        let manifest = build_binary_manifest(&meta, 1, 18);
        fs::write(eos.join("service.manifest"), &manifest).unwrap();

        let games = scan_egstore_dirs(&[lib_root], &[]);
        assert!(games.is_empty(), "EOS nie może być grą");
    }

    /// Po aktualizacji Epic (2026) manifesty `.item` zniknęły, a gry
    /// w niestandardowych bibliotekach (np. `C:\EpicGames\Fortnite`) mają
    /// tylko `.egstore` — korzenie bibliotek bierzemy z `LauncherInstalled.dat`.
    #[test]
    fn launcher_installed_daje_korzenie_bibliotek() {
        let json = br#"{
            "InstallationList": [
                {"InstallLocation": "C:\\EpicGames\\Fortnite", "AppName": "Fortnite"},
                {"InstallLocation": "C:\\EpicGames\\Fortnite", "AppName": "94bc5ec13f8f438c97fdbef3e9019e27"},
                {"InstallLocation": "D:\\Gry\\Epic\\AlanWake2\\", "AppName": "AlanWake2"},
                {"InstallLocation": "  ", "AppName": "puste"}
            ]
        }"#;
        let roots = library_roots_from_launcher_installed(json);
        assert_eq!(
            roots,
            vec![
                PathBuf::from("C:\\EpicGames"),
                PathBuf::from("D:\\Gry\\Epic"),
            ]
        );
        assert!(library_roots_from_launcher_installed(b"nie-json").is_empty());
    }

    #[test]
    fn egstore_w_niestandardowej_bibliotece_z_dat() {
        let tmp = TempDir::new("egstore_custom");
        let lib_root = tmp.0.join("EpicGames");
        let game_dir = lib_root.join("Fortnite");
        let egstore = game_dir.join(".egstore");
        fs::create_dir_all(&egstore).unwrap();
        fs::write(game_dir.join("FortniteLauncher.exe"), b"stub").unwrap();
        let meta = build_binary_meta(
            "FortniteReleaseBuilds",
            false,
            "++Fortnite",
            "FortniteLauncher.exe",
            "",
            2,
        );
        let manifest = build_binary_manifest(&meta, 1, 18);
        fs::write(egstore.join("1F77.manifest"), &manifest).unwrap();

        let dat = format!(
            r#"{{"InstallationList":[{{"InstallLocation":"{}"}}]}}"#,
            game_dir.display().to_string().replace('\\', "\\\\")
        );
        let roots = library_roots_from_launcher_installed(dat.as_bytes());
        assert_eq!(roots, vec![lib_root.clone()]);

        let games = scan_egstore_dirs(&roots, &[]);
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].name, "Fortnite");
        assert_eq!(games[0].id, "epic:FortniteReleaseBuilds");
        assert_eq!(games[0].platform, Platform::Epic);
    }

    /// Fortnite ma w `.egstore` 5 manifestów — musi wybrać najnowszy
    /// (`FortniteBootstrapper.exe`), a nie leksykograficznie pierwszy starszy
    /// (`FortniteLauncher.exe`, którego bezpośredni start nie uruchamia gry).
    #[test]
    fn egstore_wybiera_najnowszy_manifest() {
        let tmp = TempDir::new("egstore_newest");
        let lib_root = tmp.0.join("EpicGames");
        let game_dir = lib_root.join("Fortnite");
        let egstore = game_dir.join(".egstore");
        fs::create_dir_all(&egstore).unwrap();
        fs::write(game_dir.join("FortniteLauncher.exe"), b"old").unwrap();
        fs::write(game_dir.join("FortniteBootstrapper.exe"), b"new").unwrap();

        let old_meta = build_binary_meta(
            "FortniteReleaseBuilds",
            false,
            "old",
            "FortniteLauncher.exe",
            "",
            2,
        );
        let old = build_binary_manifest(&old_meta, 1, 18);
        let new_meta = build_binary_meta(
            "FortniteReleaseBuilds",
            false,
            "new",
            "FortniteBootstrapper.exe",
            "",
            2,
        );
        let new = build_binary_manifest(&new_meta, 1, 18);

        // Starszy plik: leksykograficznie pierwsza nazwa i starszy mtime.
        let old_path = egstore.join("1F77.manifest");
        let new_path = egstore.join("562A.manifest");
        fs::write(&old_path, &old).unwrap();
        fs::write(&new_path, &new).unwrap();
        let old_time =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let new_time =
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_800_000_000);
        fs::File::options()
            .write(true)
            .open(&old_path)
            .unwrap()
            .set_modified(old_time)
            .unwrap();
        fs::File::options()
            .write(true)
            .open(&new_path)
            .unwrap()
            .set_modified(new_time)
            .unwrap();

        let games = scan_egstore_dirs(&[lib_root], &[]);
        assert_eq!(games.len(), 1);
        assert!(games[0]
            .exe_path
            .as_deref()
            .unwrap_or("")
            .ends_with("FortniteBootstrapper.exe"));
    }
}
