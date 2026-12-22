//! Uruchamianie launchera po jego id (`launch_launcher`) — akcja ikony w panelu
//! startowym. Samo wykrywanie celu (`detect_launcher`) zostaje w `registry.rs`;
//! ten moduł tylko startuje proces albo przywraca okno drugim startem `.exe`.

use std::path::Path;
use std::process::{Command, Stdio};

use crate::launchers::registry::{detect_launcher, LauncherTarget};

/// Uruchamia launcher po kluczu platformy (`"steam"`, `"battle.net"`…,
/// aliasy sprowadza `canonical_platform`).
///
/// `Exe` — startujemy plik ponownie nawet gdy proces już działa: launchery przy
/// drugim starcie przywracają własne okno. Nie ubicamy i nie czekamy na proces.
/// `Appx` — jedyna droga bez COM to `explorer.exe shell:AppsFolder\<AUMID>`.
///
/// `Err` niesie kontekst: który launcher i jaka ścieżka/cel.
pub fn launch_launcher(id: &str) -> Result<(), String> {
    let key = crate::launchers::canonical_platform(id);
    let Some(target) = detect_launcher(&key) else {
        return Err(format!(
            "Launcher „{id}” nie jest zainstalowany albo nie został wykryty — nie ma czego uruchomić"
        ));
    };
    match target {
        LauncherTarget::Exe(path) => spawn_exe(&key, &path),
        LauncherTarget::Appx(aumid) => spawn_appx(&key, &aumid),
    }
}

/// Startuje plik `.exe` launchera (bez `wait`). Działający proces jest tylko
/// logowany — zgodnie z założeniem drugi start przywraca okno.
fn spawn_exe(key: &str, path: &Path) -> Result<(), String> {
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        match crate::steam_accounts::process_running(name) {
            Ok(true) => log::warn!(
                "[launcher] {key}: {name} już działa — startuję ponownie (przywrócenie okna)"
            ),
            Ok(false) => {}
            // Diagnostyka tylko: brak `tasklist` nie może blokować startu launchera.
            Err(e) => log::error!("[launcher] {key}: nie można sprawdzić procesu {name}: {e}"),
        }
    }
    if !path.is_file() {
        return Err(format!(
            "Nie udało się uruchomić launchera {key} — brak pliku {}",
            path.display()
        ));
    }
    let mut cmd = Command::new(path);
    // Niektóre klienty czytają pliki względem własnego katalogu.
    if let Some(dir) = path.parent().filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    spawn_detached(&mut cmd).map_err(|e| {
        format!(
            "Nie udało się uruchomić launchera {key} ({}): {e}",
            path.display()
        )
    })
}

/// Aplikacja AppX/MSIX: `explorer.exe shell:AppsFolder\<AUMID>`.
///
/// `explorer.exe` jest procesem GUI, więc `CREATE_NO_WINDOW` niczego nie ukrywa;
/// kod wyjścia explorera nie mówi nic o starcie aplikacji, dlatego nie czekamy.
fn spawn_appx(key: &str, aumid: &str) -> Result<(), String> {
    let aumid = aumid.trim();
    if aumid.is_empty() {
        return Err(format!(
            "Nie udało się uruchomić launchera {key} — pusty identyfikator AppX (AUMID)"
        ));
    }
    let target = format!("shell:AppsFolder\\{aumid}");
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(&target);
    spawn_detached(&mut cmd)
        .map_err(|e| format!("Nie udało się uruchomić launchera {key} ({target}): {e}"))
}

/// Prefiks celu AppX (bez wielkości liter przy porównaniu).
const APPS_FOLDER_PREFIX: &str = "shell:AppsFolder\\";

/// Zwraca AUMID po prefiksie `shell:AppsFolder\` (case-insensitive),
/// albo `None` gdy cel nim nie jest. Sam prefiks daje `Some("")`.
fn strip_apps_folder_prefix(target: &str) -> Option<&str> {
    let trimmed = target.trim();
    let head = trimmed.get(..APPS_FOLDER_PREFIX.len())?;
    if !head.eq_ignore_ascii_case(APPS_FOLDER_PREFIX) {
        return None;
    }
    trimmed.get(APPS_FOLDER_PREFIX.len()..)
}

/// Czy `target` jest celem `shell:AppsFolder\<AUMID>` z niepustym AUMID.
pub(crate) fn is_apps_folder_target(target: &str) -> bool {
    strip_apps_folder_prefix(target)
        .map(|aumid| !aumid.trim().is_empty())
        .unwrap_or(false)
}

/// Start celu `shell:AppsFolder\<AUMID>` przez
/// `explorer.exe shell:AppsFolder\<AUMID>` (bez czekania, `Stdio::null`,
/// `CREATE_NO_WINDOW`). Waliduje prefiks (case-insensitive) i niepusty AUMID.
/// Błąd niesie kontekst z celem.
pub fn launch_apps_folder(target: &str) -> Result<(), String> {
    let trimmed = target.trim();
    let Some(aumid) = strip_apps_folder_prefix(trimmed) else {
        return Err(format!(
            "Nie udało się uruchomić celu „{trimmed}” — to nie jest ścieżka shell:AppsFolder\\<AUMID>"
        ));
    };
    let aumid = aumid.trim();
    if aumid.is_empty() {
        return Err(format!(
            "Nie udało się uruchomić celu „{trimmed}” — pusty identyfikator AppX (AUMID)"
        ));
    }
    let canonical = format!("shell:AppsFolder\\{aumid}");
    let mut cmd = Command::new("explorer.exe");
    cmd.arg(&canonical);
    spawn_detached(&mut cmd).map_err(|e| {
        format!("Nie udało się uruchomić celu AppX ({canonical}): {e}")
    })
}

/// `spawn` bez czekania i bez dziedziczonych potoków, z próbą odłączenia od joba
/// launchera (`CREATE_BREAKAWAY_FROM_JOB`, best-effort — jak `spawn_steam_child`).
/// Gdy job nie pozwala na breakaway, drugie podejście zostaje z samym
/// `CREATE_NO_WINDOW`.
fn spawn_detached(cmd: &mut Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        match cmd.spawn() {
            Ok(_) => return Ok(()),
            // Job launchera nie pozwala na breakaway — to oczekiwane, ale bez
            // śladu w logach nie da się odróżnić tej sytuacji od realnej awarii.
            Err(e) => log::warn!(
                "[launcher] start z CREATE_BREAKAWAY_FROM_JOB nie powiódł się ({e}) — ponawiam z samym CREATE_NO_WINDOW"
            ),
        }
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launchers::registry::LAUNCHERS;

    /// Nieznane id musi zwrócić `Err` z kontekstem, a nie panikę ani cichy `Ok`.
    #[test]
    fn unknown_launcher_returns_error() {
        let err = launch_launcher("nie-ma-takiego-launchera").unwrap_err();
        assert!(err.contains("nie-ma-takiego-launchera"), "{err}");
        assert!(err.contains("nie jest zainstalowany"), "{err}");
    }

    #[test]
    fn apps_folder_walidacja_odrzuca_zle_cele() {
        assert!(launch_apps_folder("   ").is_err());
        assert!(launch_apps_folder(r"shell:AppsFolder\").is_err());
        assert!(launch_apps_folder("steam://rungameid/1").is_err());
        let err = launch_apps_folder(r"shell:AppsFolder\  ").unwrap_err();
        assert!(err.contains("AUMID"), "{err}");
    }

    #[test]
    fn apps_folder_predykat_case_insensitive() {
        assert!(is_apps_folder_target(
            r"shell:appsfolder\Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game"
        ));
        assert!(!is_apps_folder_target(r"shell:AppsFolder\"));
        // Nie-ASCII na początku nie może panikować przy porównaniu prefiksu.
        assert!(!is_apps_folder_target("żółw"));
    }

    /// Każdy klucz z listy UI jest kanoniczny i `detect_launcher` go zna
    /// (nie panikuje); mapa id→target jest spójna z `LAUNCHERS`.
    #[test]
    fn launcher_ids_match_registry() {
        for (id, _) in LAUNCHERS {
            assert_eq!(
                crate::launchers::canonical_platform(id),
                id,
                "klucz {id} nie jest kanoniczny"
            );
            let _ = detect_launcher(id);
        }
    }
}
