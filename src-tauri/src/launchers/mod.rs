//! Moduły skanerów poszczególnych platform.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::config;

pub mod battlenet;
pub mod discovery;
pub mod ea;
pub mod epic;
pub mod gog;
pub mod itch;
pub mod launch;
pub mod launcher_icons;
pub mod minecraft;
pub mod registry;
pub mod steam;
pub mod ubisoft;

/// Maksymalna liczba wpisów katalogu brana pod uwagę przy wyszukiwaniu `.exe`.
const EXE_SCAN_LIMIT: usize = 300;

/// Sprowadza nazwę platformy (config, UI, legacy Python) do jednego klucza:
/// `steam`, `epic`, `gog`, `ea`, `ubisoft`, `battlenet` oraz pozostałe klucze
/// z `Platform::key()`. Nieznane nazwy wracają małymi literami bez zmian.
fn canonical_platform(platform: &str) -> String {
    let lower = platform.trim().to_lowercase();
    match lower.as_str() {
        "steam" => "steam",
        "epic" | "epic games" => "epic",
        "gog" | "gog galaxy" => "gog",
        "ea" | "ea app" | "ea games" | "origin" => "ea",
        "ubisoft" | "uplay" | "ubisoft connect" => "ubisoft",
        "battlenet" | "battle.net" | "blizzard" => "battlenet",
        "xbox" | "gamepass" | "game pass" | "microsoft store" => "xbox",
        "amazon" | "amazon games" => "amazon",
        "rockstar" | "rockstar games" | "social club" => "rockstar",
        "itch" | "itch.io" => "itch",
        "riot" | "riot client" | "riot games" => "riot",
        "hoyoplay" | "hoyoverse" | "genshin" => "hoyoplay",
        "wargaming" | "wargaming.net" => "wargaming",
        "paradox" | "paradox launcher" => "paradox",
        "minecraft" | "minecraft launcher" => "minecraft",
        "roblox" => "roblox",
        _ => return lower,
    }
    .to_string()
}

/// Ręczna ścieżka platformy z mapy configu (klucz porównywany bez względu na
/// wielkość liter i spacje, z uwzględnieniem aliasów typu `"EA App"`).
fn configured_path(map: &BTreeMap<String, String>, platform: &str) -> Option<PathBuf> {
    let wanted = canonical_platform(platform);
    map.iter()
        .find(|(key, _)| canonical_platform(key.as_str()) == wanted)
        .map(|(_, path)| PathBuf::from(path))
}

/// Battle.net: katalog klienta w `Program Files (x86)` lub `ProgramData`.
fn detect_battlenet_path() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(pf86).join("Battle.net"));
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        candidates.push(PathBuf::from(program_data).join("Battle.net"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

/// Auto-detekcja katalogu platformy (bez wpisu z configu).
fn detect_path(platform: &str) -> Option<PathBuf> {
    match canonical_platform(platform).as_str() {
        "steam" => steam::detect_steam_path(),
        "epic" => epic::detect_path(),
        "gog" => gog::detect_path(),
        "ea" => ea::detect_path(),
        "ubisoft" => ubisoft::detect_path(),
        "battlenet" => detect_battlenet_path(),
        "itch" => itch::detect_path(),
        "minecraft" => minecraft::detect_path(),
        _ => None,
    }
}

/// Zwraca katalog platformy: najpierw ręczny wpis z `platform_paths`,
/// potem auto-detekcja. `None` = nieznana platforma lub brak instalacji.
pub fn resolve_platform_path(platform: &str) -> Option<PathBuf> {
    resolve_from(&config::platform_paths(), platform)
}

/// Logika `resolve_platform_path` z wstrzykiwaną mapą configu.
///
/// Wydzielona, aby testy nie zależały od prawdziwego `widget_config.json`.
/// Nieistniejąca ścieżka z configu jest ignorowana (spada na auto-detekcję).
pub(crate) fn resolve_from(map: &BTreeMap<String, String>, platform: &str) -> Option<PathBuf> {
    if let Some(path) = configured_path(map, platform) {
        if path.is_dir() {
            return Some(path);
        }
        log::warn!(
            "[launchers] Skonfigurowana ścieżka {} nie istnieje — auto-detekcja",
            path.display()
        );
    }
    detect_path(platform)
}

/// Kandydat na główny plik `.exe`: wynik punktacji, rozmiar i ścieżka.
struct ExeCandidate {
    score: i32,
    size: u64,
    path: PathBuf,
}

/// Normalizuje nazwę do porównań: usuwa znaki niealfanumeryczne i zamienia na
/// małe litery (np. `Business Tour` → `businesstour`).
fn normalize_name(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Czy ścieżka ma rozszerzenie `.exe` (case-insensitive).
fn is_exe_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false)
}

/// Twarda blokada nazw narzędziowych (instalery, redist, crash handlery…).
/// `name` — nazwa pliku (bez rozszerzenia).
fn is_hard_garbage(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        "unins",
        "setup",
        "redist",
        "vcredist",
        "vc_redist",
        "dxsetup",
        "dxwebsetup",
        "ue4prereq",
        "ue5prereq",
        "crash",
        "report",
        "touchup",
        "activation",
        "dotnet",
    ];
    const CONTAINS: &[&str] = &["crashhandler", "-setup", "_setup"];
    let lower = name.to_lowercase();
    PREFIXES.iter().any(|p| lower.starts_with(p)) || CONTAINS.iter().any(|c| lower.contains(c))
}

/// Punktuje kandydata `.exe` (bez I/O).
///
/// `name` — nazwa pliku bez rozszerzenia, `dir_name` — nazwa katalogu
/// instalacji, `depth` — `0` = katalog główny, `1` = podkatalog.
fn score_exe(name: &str, dir_name: &str, depth: u8) -> i32 {
    let name_norm = normalize_name(name);
    let dir_norm = normalize_name(dir_name);

    let mut score: i32 = 0;
    let mut hit_dir_name = false;
    if !dir_norm.is_empty() {
        // Nazwa exe może być też krótszą formą nazwy katalogu (np. katalog
        // „The Witcher 3”, plik `witcher3.exe` w `bin\x64_dx12`).
        let name_in_dir = name_norm.len() >= 3 && dir_norm.contains(name_norm.as_str());
        if name_norm == dir_norm {
            score += 100;
            hit_dir_name = true;
        } else if name_norm.contains(dir_norm.as_str()) || name_in_dir {
            score += 60;
            hit_dir_name = true;
        }
    }
    if name_norm.contains("shipping") {
        score += 50;
    }
    if name_norm == "game" || name_norm.starts_with("game") {
        score += 40;
    }
    // Launcher karzemy tylko wtedy, gdy nie trafił bonusu za nazwę katalogu
    // (np. `WardogsLauncher-Shipping.exe` jest prawidłowym celem).
    if name_norm.contains("launcher") && !hit_dir_name {
        score -= 40;
    }
    if depth == 0 {
        score += 10;
    }
    score
}

/// Dodaje plik `.exe` z wpisu katalogu do listy kandydatów (jeśli nie jest
/// śmieciem).
fn push_exe_candidate(
    entry: &fs::DirEntry,
    depth: u8,
    dir_norm: &str,
    candidates: &mut Vec<ExeCandidate>,
) {
    let path = entry.path();
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return;
    };
    if !is_exe_path(&path) || is_hard_garbage(stem) {
        return;
    }
    // Metadane z wpisu `read_dir` — bez drugiego syscalla na tę samą ścieżkę.
    let Ok(meta) = entry.metadata() else {
        return;
    };
    if !meta.is_file() {
        return;
    }
    let score = score_exe(stem, dir_norm, depth);
    candidates.push(ExeCandidate {
        score,
        size: meta.len(),
        path,
    });
}

/// Skanuje pliki `.exe` bezpośrednio w `dir` (jeśli istnieje) i dodaje je jako
/// kandydatów. Każdy odczytany wpis zwiększa wspólny licznik `visited` (limit
/// `EXE_SCAN_LIMIT` — ochrona przed bardzo dużymi katalogami).
fn scan_dir_exes(
    dir: &Path,
    depth: u8,
    dir_norm: &str,
    candidates: &mut Vec<ExeCandidate>,
    visited: &mut usize,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *visited >= EXE_SCAN_LIMIT {
            return;
        }
        *visited += 1;
        push_exe_candidate(&entry, depth, dir_norm, candidates);
    }
}

/// Wybiera zwycięzcę spośród kandydatów (najwyższy wynik, przy remisie większy
/// rozmiar). Wynik `<= 0` lub brak kandydatów → `None`.
fn pick_best(candidates: Vec<ExeCandidate>) -> Option<String> {
    candidates
        .into_iter()
        .filter(|c| c.score > 0)
        .max_by(|a, b| a.score.cmp(&b.score).then(a.size.cmp(&b.size)))
        .map(|c| c.path.to_string_lossy().into_owned())
}

/// Szuka głównego pliku `.exe` gry w katalogu instalacji.
///
/// Bez globalnej rekurencji — sprawdza typowe lokalizacje:
/// `<dir>\*.exe`, `<dir>\bin\*.exe`, `<dir>\bin64\*.exe`,
/// `<dir>\Binaries\Win64\*.exe` oraz dla każdego podkatalogu pierwszego
/// poziomu `<Sub>`: `<dir>\<Sub>\*.exe`, `<dir>\<Sub>\Bin\*.exe`,
/// `<dir>\<Sub>\Binaries\Win64\*.exe`.
///
/// Odfiltrowuje nazwy narzędziowe (instalery, redist, crash handlery) i spośród
/// pozostałych wybiera plik o najwyższej punktacji; przy remisie — większy
/// rozmiar. Wynik `<= 0` lub błąd I/O → `None`.
pub(crate) fn find_main_exe(install_dir: &Path) -> Option<String> {
    let dir_name = install_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let dir_norm = normalize_name(dir_name);

    let mut candidates: Vec<ExeCandidate> = Vec::new();
    let mut visited: usize = 0;

    // <dir>\*.exe
    scan_dir_exes(install_dir, 0, &dir_norm, &mut candidates, &mut visited);
    // <dir>\bin\*.exe, <dir>\bin64\*.exe
    scan_dir_exes(
        &install_dir.join("bin"),
        1,
        &dir_norm,
        &mut candidates,
        &mut visited,
    );
    scan_dir_exes(
        &install_dir.join("bin64"),
        1,
        &dir_norm,
        &mut candidates,
        &mut visited,
    );
    // <dir>\Binaries\Win64\*.exe
    scan_dir_exes(
        &install_dir.join("Binaries").join("Win64"),
        3,
        &dir_norm,
        &mut candidates,
        &mut visited,
    );

    // Podkatalogi pierwszego poziomu.
    if let Ok(root_entries) = fs::read_dir(install_dir) {
        for entry in root_entries.flatten() {
            if visited >= EXE_SCAN_LIMIT {
                break;
            }
            visited += 1;
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            // <dir>\<Sub>\*.exe
            scan_dir_exes(&path, 1, &dir_norm, &mut candidates, &mut visited);
            // <dir>\<Sub>\Bin\*.exe
            scan_dir_exes(
                &path.join("Bin"),
                2,
                &dir_norm,
                &mut candidates,
                &mut visited,
            );
            // <dir>\<Sub>\Binaries\Win64\*.exe
            scan_dir_exes(
                &path.join("Binaries").join("Win64"),
                4,
                &dir_norm,
                &mut candidates,
                &mut visited,
            );
        }
    }

    let found = pick_best(candidates);
    if found.is_some() {
        return found;
    }

    // Ostatnia deska: `<dir>\bin\x64*\*.exe` (The Witcher 3 Remastered ma w root
    // tylko `REDprelauncher.exe` z ujemną punktacją, a `witcher3.exe` leży
    // w `bin\x64_dx12`). Skanujemy dopiero, gdy wcześniejsze lokalizacje nic nie dały.
    let mut nested: Vec<ExeCandidate> = Vec::new();
    let mut nested_visited: usize = 0;
    for arch in ["x64", "x64_dx11", "x64_dx12"] {
        scan_dir_exes(
            &install_dir.join("bin").join(arch),
            2,
            &dir_norm,
            &mut nested,
            &mut nested_visited,
        );
    }
    pick_best(nested)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wybiera zwycięzcę spośród kandydatów (ta sama logika co w `find_main_exe`,
    /// ale bez I/O). `names` to trójki: (nazwa bez rozszerzenia, głębokość, rozmiar).
    fn pick(names: &[(&str, u8, u64)], dir_name: &str) -> Option<String> {
        let mut candidates: Vec<ExeCandidate> = names
            .iter()
            .filter(|(name, _, _)| !is_hard_garbage(name))
            .map(|(name, depth, size)| ExeCandidate {
                score: score_exe(name, dir_name, *depth),
                size: *size,
                path: PathBuf::from(*name),
            })
            .filter(|c| c.score > 0)
            .collect();
        candidates.sort_by(|a, b| b.score.cmp(&a.score).then(b.size.cmp(&a.size)));
        candidates
            .into_iter()
            .next()
            .map(|c| c.path.to_string_lossy().into_owned())
    }

    #[test]
    fn wardogs_picks_shipping_launcher() {
        let exe = pick(
            &[
                ("Elytra-Setup", 1, 3_700_000),
                ("WardogsLauncher-Shipping", 0, 1_300_000),
            ],
            "Wardogs",
        );
        assert_eq!(exe.as_deref(), Some("WardogsLauncher-Shipping"));
    }

    #[test]
    fn business_tour_ignores_crash_handler() {
        let exe = pick(
            &[
                ("UnityCrashHandler64", 0, 1_500_000),
                ("BusinessTour", 0, 600_000),
            ],
            "Business Tour",
        );
        assert_eq!(exe.as_deref(), Some("BusinessTour"));
    }

    #[test]
    fn no_sensible_candidate_returns_none() {
        let exe = pick(&[("Setup", 0, 1_000), ("Launcher", 0, 2_000)], "SomeGame");
        assert_eq!(exe, None);
    }

    #[test]
    fn tie_prefers_larger_file() {
        let exe = pick(&[("GameOne", 0, 100), ("GameTwo", 0, 500)], "Unrelated");
        assert_eq!(exe.as_deref(), Some("GameTwo"));
    }

    /// Struktura `Aion2\Binaries\Win64` (głębokość 3-4) musi zostać znaleziona,
    /// a śmieciowy `Setup.exe` w katalogu głównym — odrzucony.
    #[test]
    fn aion2_finds_exe_in_binaries_win64() {
        let base = std::env::temp_dir().join(format!(
            "fl_aion2_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let install = base.join("AION2");
        let binaries = install.join("Aion2").join("Binaries").join("Win64");
        std::fs::create_dir_all(&binaries).unwrap();

        let exe = binaries.join("Aion2-Win64-Shipping.exe");
        std::fs::write(&exe, b"fake").unwrap();
        std::fs::write(install.join("Setup.exe"), b"fake").unwrap();

        let found = find_main_exe(&install);
        assert_eq!(found.as_deref(), Some(exe.to_str().unwrap()));

        let _ = std::fs::remove_dir_all(&base);
    }

    /// The Witcher 3 Remastered: root ma tylko `REDprelauncher.exe` (ujemna
    /// punktacja), a `witcher3.exe` siedzi w `bin\x64_dx12`.
    #[test]
    fn witcher3_finds_exe_in_bin_x64_dx12() {
        let base = std::env::temp_dir().join(format!(
            "fl_witcher3_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let install = base.join("The Witcher 3");
        let bin = install.join("bin").join("x64_dx12");
        std::fs::create_dir_all(&bin).unwrap();

        let exe = bin.join("witcher3.exe");
        std::fs::write(&exe, b"fake").unwrap();
        std::fs::write(install.join("REDprelauncher.exe"), b"fake").unwrap();

        let found = find_main_exe(&install);
        assert_eq!(found.as_deref(), Some(exe.to_str().unwrap()));

        let _ = std::fs::remove_dir_all(&base);
    }

    /// Aliasy z UI/configu legacy muszą sprowadzać się do kluczy `Platform`.
    #[test]
    fn canonical_platform_aliases() {
        let cases = [
            ("Battle.net", "battlenet"),
            ("Blizzard", "battlenet"),
            ("Xbox", "xbox"),
            ("GamePass", "xbox"),
            ("Microsoft Store", "xbox"),
            ("Amazon Games", "amazon"),
            ("Rockstar Games", "rockstar"),
            ("Social Club", "rockstar"),
            ("itch.io", "itch"),
            ("HoYoverse", "hoyoplay"),
            ("Genshin", "hoyoplay"),
            ("Wargaming.net", "wargaming"),
            ("Minecraft Launcher", "minecraft"),
            ("EA App", "ea"),
            ("Uplay", "ubisoft"),
        ];
        for (input, want) in cases {
            assert_eq!(canonical_platform(input), want, "alias {input}");
        }
        // Nieznana nazwa wraca małymi literami bez zmian.
        assert_eq!(
            canonical_platform("  Nieznany Launcher "),
            "nieznany launcher"
        );
    }

    /// Wpis z configu ma pierwszeństwo przed auto-detekcją. Test nie dotyka
    /// rejestru ani prawdziwego `widget_config.json` — mapa jest wstrzykiwana.
    #[test]
    fn resolve_from_uses_configured_path() {
        let base = std::env::temp_dir().join(format!(
            "fl_platform_path_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();

        let mut map = BTreeMap::new();
        map.insert("Steam".to_string(), base.to_string_lossy().into_owned());

        // Alias z UI ("Steam") ma trafić w klucz legacy "Steam".
        let resolved = resolve_from(&map, "steam");
        assert_eq!(resolved.as_deref(), Some(base.as_path()));

        // Nieistniejąca ścieżka w configu nie może być zwrócona.
        let mut broken = BTreeMap::new();
        broken.insert(
            "gog".to_string(),
            base.join("nie_ma_tego_katalogu")
                .to_string_lossy()
                .into_owned(),
        );
        assert_ne!(
            resolve_from(&broken, "gog").as_deref(),
            Some(base.join("nie_ma_tego_katalogu").as_path())
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
