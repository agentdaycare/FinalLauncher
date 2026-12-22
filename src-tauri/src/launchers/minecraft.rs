//! Skaner gier Minecraft: Java Edition z `%APPDATA%\.minecraft\versions\`
//! oraz Minecraft Bedrock (AppX „Minecraft for Windows”) z
//! `%LOCALAPPDATA%\Packages\<pakiet>`.
//!
//! Kompletna wersja to podkatalog `<id>\` zawierający niepuste pliki
//! `<id>.json` oraz `<id>.jar`. Same pliki `.json` (np. wersje RC bez jara)
//! są pomijane. `launcher_profiles.json` w v6 ma puste nazwy i aliasy
//! `latest-release`/`latest-snapshot`, więc nie jest w ogóle czytany.

use std::fs;
use std::path::{Path, PathBuf};

use crate::launchers::registry::{self, LauncherTarget};
use crate::models::{Game, Platform};

/// Rodzina pakietu AppX gry „Minecraft for Windows” (Bedrock).
const BEDROCK_PACKAGE: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe";
/// AUMID wpisu „Minecraft for Windows” w menu Start (`Get-StartApps`).
const BEDROCK_AUMID: &str = "Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game";

/// Katalog danych gry: `%APPDATA%\.minecraft`. `None`, gdy nie istnieje.
pub fn detect_path() -> Option<PathBuf> {
    let appdata = std::env::var("APPDATA").ok()?;
    let dir = PathBuf::from(appdata).join(".minecraft");
    dir.is_dir().then_some(dir)
}

/// Czy `path` jest istniejącym plikiem o rozmiarze większym od zera.
fn is_nonempty_file(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

/// Czy w `versions` istnieje co najmniej jedna kompletna wersja: podkatalog
/// `<id>` z niepustymi `<id>.json` i `<id>.jar`. Luźne pliki, puste katalogi
/// i błędy I/O pojedynczych wpisów są ignorowane.
fn has_complete_version(versions: &Path) -> bool {
    if !versions.is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(versions) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_dir() {
            continue;
        }
        let Some(id) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let dir = entry.path();
        let json = dir.join(format!("{id}.json"));
        let jar = dir.join(format!("{id}.jar"));
        if is_nonempty_file(&json) && is_nonempty_file(&jar) {
            return true;
        }
    }
    false
}

/// Ręczny fallback ścieżki launchera, gdy rejestr/discovery go nie znajdzie:
/// `%ProgramFiles(x86)%\Minecraft Launcher\MinecraftLauncher.exe` oraz
/// `%ProgramFiles%\Minecraft Launcher\MinecraftLauncher.exe`.
fn fallback_launcher_exe() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(
            PathBuf::from(pf86)
                .join("Minecraft Launcher")
                .join("MinecraftLauncher.exe"),
        );
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(
            PathBuf::from(pf)
                .join("Minecraft Launcher")
                .join("MinecraftLauncher.exe"),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Cel uruchomienia: najpierw `registry::detect_launcher("minecraft")`,
/// potem ręczny fallback `MinecraftLauncher.exe`. `None` = brak launchera.
fn resolve_target() -> Option<LauncherTarget> {
    registry::detect_launcher("minecraft")
        .or_else(|| fallback_launcher_exe().map(LauncherTarget::Exe))
}

/// Buduje jedyny wpis biblioteki dla Minecraft Java z wstrzykniętym celem.
/// Dla `.exe` ścieżka jest cytowana (spacje w `Program Files (x86)`), bo
/// fallback `launch_path_with_args` w config.rs rozumie cytowany path.
fn build_game(root: &Path, target: LauncherTarget) -> Game {
    let (exe_path, launch_target) = match target {
        LauncherTarget::Exe(p) => (
            Some(p.to_string_lossy().into_owned()),
            format!("\"{}\"", p.display()),
        ),
        LauncherTarget::Appx(aumid) => (None, format!("shell:AppsFolder\\{aumid}")),
    };
    Game {
        id: "minecraft:java".to_string(),
        name: "Minecraft".to_string(),
        platform: Platform::Minecraft,
        install_dir: Some(root.to_string_lossy().into_owned()),
        launch_target,
        last_owner: None,
        exe_path,
        cover: None,
    }
}

/// Logika `scan_games` z wstrzykiwanym celem startu (testy nie zależą od
/// obecności launchera na maszynie).
fn scan_games_with<F>(root: &Path, resolve: F) -> Vec<Game>
where
    F: FnOnce() -> Option<LauncherTarget>,
{
    if !has_complete_version(&root.join("versions")) {
        return Vec::new();
    }
    match resolve() {
        Some(target) => vec![build_game(root, target)],
        None => Vec::new(),
    }
}

/// Skanuje `root` (`.minecraft`): gdy istnieje choć jedna kompletna wersja
/// i launcher jest wykrywalny, zwraca dokładnie jeden `Game` („Minecraft”).
/// Brak wersji, brak launchera lub błąd I/O → pusta lista.
pub fn scan_games(root: &Path) -> Vec<Game> {
    scan_games_with(root, resolve_target)
}

/// Buduje wpis Bedrock, gdy katalog pakietu (`dir`) istnieje.
fn bedrock_game(dir: &Path) -> Option<Game> {
    if !dir.is_dir() {
        return None;
    }
    Some(Game {
        id: "minecraft:bedrock".to_string(),
        name: "Minecraft for Windows".to_string(),
        platform: Platform::Minecraft,
        install_dir: Some(dir.to_string_lossy().into_owned()),
        launch_target: format!("shell:AppsFolder\\{BEDROCK_AUMID}"),
        last_owner: None,
        exe_path: None,
        cover: None,
    })
}

/// Bedrock z wstrzykiwanym katalogiem `Packages` (testy nie zależą od
/// prawdziwego `%LOCALAPPDATA%`).
fn scan_bedrock_in(packages_root: &Path) -> Vec<Game> {
    bedrock_game(&packages_root.join(BEDROCK_PACKAGE))
        .into_iter()
        .collect()
}

/// Wykrywa Minecraft Bedrock (AppX): gdy istnieje katalog
/// `%LOCALAPPDATA%\Packages\<BEDROCK_PACKAGE>`, zwraca jeden `Game`
/// z celem `shell:AppsFolder\<AUMID>`. Brak katalogu → pusta lista.
pub fn scan_bedrock() -> Vec<Game> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    scan_bedrock_in(&PathBuf::from(local).join("Packages"))
}

/// Pełny skan Minecrafta: kafle Java (jeśli `root` istnieje i ma kompletną
/// wersję oraz wykrywalny launcher) ORAZ Bedrock (jeśli katalog pakietu
/// istnieje) — niezależnie od siebie. Brak `.minecraft` nie blokuje Bedrocka.
pub fn scan_all(root: Option<&Path>) -> Vec<Game> {
    scan_all_with(root, resolve_target, scan_bedrock())
}

/// Logika `scan_all` z wstrzykiwanym celem Java i listą Bedrock (testy).
fn scan_all_with<F>(root: Option<&Path>, resolve: F, bedrock: Vec<Game>) -> Vec<Game>
where
    F: FnOnce() -> Option<LauncherTarget>,
{
    let mut games = match root {
        Some(r) => scan_games_with(r, resolve),
        None => Vec::new(),
    };
    games.extend(bedrock);
    games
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
                "fl_mc_test_{tag}_{}_{unique}",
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

    fn version_dir(root: &Path, id: &str) -> PathBuf {
        let dir = root.join("versions").join(id);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_version(root: &Path, id: &str, json: bool, jar: bool) {
        let dir = version_dir(root, id);
        if json {
            fs::write(dir.join(format!("{id}.json")), br#"{"id":"x"}"#).unwrap();
        }
        if jar {
            fs::write(dir.join(format!("{id}.jar")), b"PK fake jar").unwrap();
        }
    }

    fn fake_target() -> LauncherTarget {
        LauncherTarget::Exe(PathBuf::from(
            r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe",
        ))
    }

    #[test]
    fn komplet_json_i_jar_daje_jedna_gre() {
        let tmp = TempDir::new("complete");
        write_version(&tmp.0, "26.4.1", true, true);

        assert!(has_complete_version(&tmp.0.join("versions")));

        let games = scan_games_with(&tmp.0, || Some(fake_target()));
        assert_eq!(games.len(), 1);
        let g = &games[0];
        assert_eq!(g.id, "minecraft:java");
        assert_eq!(g.name, "Minecraft");
        assert_eq!(g.platform, Platform::Minecraft);
        assert_eq!(
            g.install_dir.as_deref(),
            Some(tmp.0.to_string_lossy().as_ref())
        );
        assert_eq!(
            g.launch_target,
            r#""C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe""#
        );
        assert_eq!(
            g.exe_path.as_deref(),
            Some(r"C:\Program Files (x86)\Minecraft Launcher\MinecraftLauncher.exe")
        );
        assert!(g.last_owner.is_none());
        assert!(g.cover.is_none());
    }

    #[test]
    fn same_json_bez_jara_pomijane() {
        let tmp = TempDir::new("jsononly");
        write_version(&tmp.0, "26.4", true, false);
        write_version(&tmp.0, "26.4.1-rc-1", true, false);
        write_version(&tmp.0, "26.4.1-rc-2", true, false);

        assert!(!has_complete_version(&tmp.0.join("versions")));
        let games = scan_games_with(&tmp.0, || Some(fake_target()));
        assert!(games.is_empty());
    }

    #[test]
    fn miks_daje_dokladnie_jedna_gre() {
        let tmp = TempDir::new("mix");
        write_version(&tmp.0, "26.4.1", true, true);
        write_version(&tmp.0, "26.4", true, false);
        write_version(&tmp.0, "26.4.1-rc-1", true, false);

        let games = scan_games_with(&tmp.0, || Some(fake_target()));
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "minecraft:java");
    }

    #[test]
    fn brak_versions_daje_pusto() {
        let tmp = TempDir::new("noversions");
        assert!(!has_complete_version(&tmp.0.join("versions")));
        let games = scan_games_with(&tmp.0, || Some(fake_target()));
        assert!(games.is_empty());
    }

    #[test]
    fn luzne_pliki_i_puste_katalogi_ignorowane() {
        let tmp = TempDir::new("loose");
        let versions = tmp.0.join("versions");
        fs::create_dir_all(&versions).unwrap();
        fs::write(versions.join("26.4.1.json"), b"{}").unwrap();
        fs::write(versions.join("26.4.1.jar"), b"PK").unwrap();
        version_dir(&tmp.0, "pusta-wersja");
        // Pusty plik json + jar nie jest kompletną wersją.
        let dir = version_dir(&tmp.0, "zerowe");
        fs::write(dir.join("zerowe.json"), b"").unwrap();
        fs::write(dir.join("zerowe.jar"), b"PK").unwrap();

        assert!(!has_complete_version(&versions));
        let games = scan_games_with(&tmp.0, || Some(fake_target()));
        assert!(games.is_empty());
    }

    #[test]
    fn brak_launchera_daje_pusto() {
        let tmp = TempDir::new("nolauncher");
        write_version(&tmp.0, "26.4.1", true, true);
        let games = scan_games_with(&tmp.0, || None);
        assert!(games.is_empty());
    }

    #[test]
    fn appx_cel_to_shell_appsfolder() {
        let tmp = TempDir::new("appx");
        write_version(&tmp.0, "26.4.1", true, true);
        let games = scan_games_with(&tmp.0, || {
            Some(LauncherTarget::Appx(
                "Microsoft.4297127D64EC6_8wekyb3d8bbwe!App".to_string(),
            ))
        });
        assert_eq!(games.len(), 1);
        assert!(games[0].exe_path.is_none());
        assert_eq!(
            games[0].launch_target,
            r"shell:AppsFolder\Microsoft.4297127D64EC6_8wekyb3d8bbwe!App"
        );
    }

    #[test]
    fn bedrock_bez_javy_daje_jeden_kafel() {
        let tmp = TempDir::new("bedrockonly");
        let packages = tmp.0.join("Packages");
        let pkg_dir = packages.join(BEDROCK_PACKAGE);
        fs::create_dir_all(&pkg_dir).unwrap();

        let games = scan_all_with(None, || Some(fake_target()), scan_bedrock_in(&packages));
        assert_eq!(games.len(), 1);
        let g = &games[0];
        assert_eq!(g.id, "minecraft:bedrock");
        assert_eq!(g.name, "Minecraft for Windows");
        assert_eq!(g.platform, Platform::Minecraft);
        assert_eq!(
            g.install_dir.as_deref(),
            Some(pkg_dir.to_string_lossy().as_ref())
        );
        assert_eq!(
            g.launch_target,
            r"shell:AppsFolder\Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game"
        );
        assert!(g.exe_path.is_none());
        assert!(g.last_owner.is_none());
        assert!(g.cover.is_none());
    }

    #[test]
    fn java_i_bedrock_daja_dwa_kafle() {
        let tmp = TempDir::new("javaandbedrock");
        let java_root = tmp.0.join(".minecraft");
        write_version(&java_root, "26.4.1", true, true);
        let packages = tmp.0.join("Packages");
        fs::create_dir_all(packages.join(BEDROCK_PACKAGE)).unwrap();

        let games = scan_all_with(
            Some(&java_root),
            || Some(fake_target()),
            scan_bedrock_in(&packages),
        );
        assert_eq!(games.len(), 2);
        let ids: Vec<&str> = games.iter().map(|g| g.id.as_str()).collect();
        assert!(ids.contains(&"minecraft:java"));
        assert!(ids.contains(&"minecraft:bedrock"));
    }

    #[test]
    fn sam_java_bez_bedrocka_daje_jeden_kafel() {
        let tmp = TempDir::new("javaonly");
        let java_root = tmp.0.join(".minecraft");
        write_version(&java_root, "26.4.1", true, true);
        let packages = tmp.0.join("Packages");
        fs::create_dir_all(&packages).unwrap();

        let games = scan_all_with(
            Some(&java_root),
            || Some(fake_target()),
            scan_bedrock_in(&packages),
        );
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id, "minecraft:java");
    }

    #[test]
    fn nic_do_wykrycia_daje_pusto() {
        let tmp = TempDir::new("nothing");
        let packages = tmp.0.join("Packages");
        fs::create_dir_all(&packages).unwrap();

        let games = scan_all_with(None, || Some(fake_target()), scan_bedrock_in(&packages));
        assert!(games.is_empty());
    }

    #[test]
    fn brak_katalogu_pakietu_bedrock_daje_pusto() {
        let tmp = TempDir::new("nobedrockpkg");
        assert!(scan_bedrock_in(&tmp.0).is_empty());
    }
}
