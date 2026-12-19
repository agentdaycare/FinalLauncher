//! Ikony launcherów wyciągane z ich plików `.exe` (`launcher_icon`).
//!
//! Ekstrakcja reużywa `crate::icons::render_icon` — ten sam mechanizm co przy
//! ikonach skrótów, bez zmiany jego zachowania. Wynik ląduje w osobnym cache:
//! `%LOCALAPPDATA%\FinalLauncher\launcher_icons\<id>.png`, więc kolejne
//! wywołania nie dotykają WinAPI.

use std::path::{Path, PathBuf};

use image::codecs::png::PngEncoder;
use image::{ImageEncoder, RgbaImage};

use crate::icons;
use crate::launchers::registry::{detect_launcher, LauncherTarget, LAUNCHERS};

/// Czy `id` (wraz z aliasami typu `"Battle.net"`) wskazuje jeden z launcherów
/// z `LAUNCHERS`. Pozwala odróżnić nieznane id od AppX-a bez ikony.
pub fn is_known_launcher(id: &str) -> bool {
    let key = super::canonical_platform(id);
    LAUNCHERS.iter().any(|(known, _)| *known == key)
}

/// Ikona launchera w formie bajtów PNG.
///
/// `Exe` — najpierw cache `launcher_icons\<id>.png`; przy braku/uszkodzeniu
/// pliku ekstrakcja z `.exe` i zapis do cache (błąd zapisu nie psuje wyniku).
/// `Appx` — `None`: katalog `%LOCALAPPDATA%\Packages\<Family>` nie zawiera logo,
/// a czytanie manifestu pakietu wymaga COM/`Get-AppxPackage`. AppX pozostaje
/// bez ikony do czasu osobnego kroku — frontend używa fallbacku literowego.
pub fn launcher_icon_png(id: &str) -> Option<Vec<u8>> {
    let key = super::canonical_platform(id);
    match detect_launcher(&key)? {
        LauncherTarget::Exe(path) => icon_from_exe(&key, path.to_str()?),
        LauncherTarget::Appx(_) => None,
    }
}

/// Cache → ekstrakcja → cache. Uszkodzony (nieczytelny lub pusty) plik cache
/// jest nadpisywany.
fn icon_from_exe(id: &str, exe: &str) -> Option<Vec<u8>> {
    if exe.trim().is_empty() || !Path::new(exe).is_file() {
        return None;
    }
    let cache_file = cache_path(id);

    if let Some(file) = cache_file.as_deref().filter(|p| p.is_file()) {
        if let Some(bytes) = cached_png(file) {
            return Some(bytes);
        }
    }

    let image = icons::render_icon(exe).ok()?;
    let png = encode_png(&image)?;

    if let Some(file) = cache_file {
        // Zapis tylko dla kolejnych wywołań — nieudany zapis nie blokuje ikony.
        // Atomowo (temp + rename), żeby przerwany zapis nie zostawił obciętego
        // cache, który `cached_png` musiałby odrzucać.
        if let Err(e) = crate::artwork::write_bytes_atomic(&file, &png) {
            log::error!(
                "[launcher_icons] Nie udało się zapisać cache {} — ikona tylko w pamięci: {e}",
                file.display()
            );
        }
    }

    Some(png)
}

/// Sygnatura nagłówka PNG (8 bajtów) — jedno miejsce dla cache i testów.
const PNG_SIGNATURE: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

/// Czy `bytes` zaczynają się od poprawnego nagłówka PNG.
fn is_png(bytes: &[u8]) -> bool {
    bytes.len() >= PNG_SIGNATURE.len() && &bytes[..PNG_SIGNATURE.len()] == PNG_SIGNATURE
}

/// Odczyt poprawnego pliku cache. Plik pusty, obcięty lub o obcej sygnaturze
/// jest usuwany, żeby następne wywołanie znów wyciągnęło ikonę z `.exe`.
fn cached_png(path: &Path) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    if is_png(&bytes) {
        return Some(bytes);
    }
    log::warn!(
        "[launcher_icons] Uszkodzony plik cache {} — usuwam i ekstrahuję ponownie",
        path.display()
    );
    let _ = std::fs::remove_file(path);
    None
}

/// Koduje bitmapę do PNG w pamięci (bez pliku tymczasowego).
fn encode_png(image: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .ok()?;
    Some(out)
}

/// Wszystkie ikony zainstalowanych launcherów w jednej operacji: mapa
/// `id -> bajty PNG`. Iteracja jest sekwencyjna, więc `render_icon` nie
/// rywalizuje o powłokę (`icons::ICON_LOCK` i tak serializuje, ale kolejność
/// gwarantuje determinizm). Launchery bez ikony (AppX, brak exe, nieudana
/// ekstrakcja) są pomijane — mapa nie zawiera wpisów `null`.
pub fn launcher_icons_all_png() -> std::collections::HashMap<String, Vec<u8>> {
    let mut out = std::collections::HashMap::new();
    for (id, _) in LAUNCHERS {
        if let Some(bytes) = launcher_icon_png(id) {
            out.insert((*id).to_string(), bytes);
        }
    }
    out
}

/// Katalog cache ikon launcherów: `<data_dir>\launcher_icons`
/// (`data_dir` = [`crate::config::data_dir`], domyślnie `%LOCALAPPDATA%\FinalLauncher`).
pub fn cache_dir() -> PathBuf {
    crate::config::data_dir().join("launcher_icons")
}

/// Ścieżka cache: `<data_dir>\launcher_icons\<id>.png`.
/// `None`, gdy id nie daje poprawnej nazwy pliku.
fn cache_path(id: &str) -> Option<PathBuf> {
    let name = sanitize_id(id);
    if name.is_empty() {
        return None;
    }
    Some(cache_dir().join(format!("{name}.png")))
}

/// Nazwa pliku cache: małe litery, tylko `[a-z0-9_-]` (bez przejść katalogowych).
fn sanitize_id(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// Unikalny katalog danych testu, usuwany po zakończeniu (także przy panice).
    ///
    /// Testy tego modułu nie mogą dotykać prawdziwego `data_dir()`: cache ikon
    /// launcherów i `cache_icons` współdzielą `FINALLAUNCHER_DATA_DIR`, który
    /// inne testy (np. `config`) podmieniają globalnie.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "finallauncher-test-launcher-icons-{tag}-{}-{unique}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("katalog tymczasowy testu");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn unknown_launcher_has_no_icon() {
        assert!(!is_known_launcher("nie-ma-takiego-launchera-xyz"));
        assert_eq!(launcher_icon_png("nie-ma-takiego-launchera-xyz"), None);
    }

    #[test]
    fn aliases_are_known_launchers() {
        assert!(is_known_launcher("steam"));
        assert!(is_known_launcher("Battle.net"));
        assert!(is_known_launcher("Epic Games"));
        assert!(is_known_launcher("Uplay"));
    }

    #[test]
    fn cache_name_is_sanitized() {
        assert_eq!(sanitize_id("Epic Games"), "epic_games");
        assert_eq!(sanitize_id("battle.net"), "battle_net");
        assert_eq!(sanitize_id("../evil"), "___evil");
        // Izolacja: `cache_path` czyta `data_dir()`, więc nie może zależeć od
        // katalogu ustawionego przez inny test.
        let temp = TempDir::new("name");
        crate::config::with_data_dir(temp.path(), || {
            if let Some(path) = cache_path("steam") {
                assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("steam.png"));
                assert_eq!(
                    path.parent()
                        .and_then(|p| p.file_name())
                        .and_then(|n| n.to_str()),
                    Some("launcher_icons")
                );
            }
        });
    }

    #[test]
    fn missing_exe_path_has_no_icon() {
        // Pusta/nieistniejąca ścieżka nie dotyka rejestru ani WinAPI.
        assert_eq!(icon_from_exe("steam", ""), None);
        assert_eq!(icon_from_exe("steam", r"C:\nie\ma\takiego\pliku.exe"), None);
    }

    /// Unikalna ścieżka pliku tymczasowego dla testów cache.
    fn temp_cache_path(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir().join(format!(
            "fl_launcher_icon_{}_{}_{}.png",
            std::process::id(),
            name,
            nanos
        ))
    }

    #[test]
    fn corrupt_cache_file_is_rejected_and_removed() {
        let path = temp_cache_path("corrupt");
        std::fs::write(&path, b"not a png").expect("zapis uszkodzonego cache");

        assert_eq!(cached_png(&path), None, "uszkodzony plik nie może być ikoną");
        assert!(!path.exists(), "uszkodzony plik cache powinien zostać usunięty");
    }

    #[test]
    fn valid_header_cache_file_is_returned() {
        let path = temp_cache_path("valid");
        let mut bytes = PNG_SIGNATURE.to_vec();
        bytes.extend_from_slice(&[0u8; 16]);
        std::fs::write(&path, &bytes).expect("zapis poprawnego cache");

        assert_eq!(cached_png(&path), Some(bytes), "poprawny nagłówek → ikona");
        assert!(path.exists(), "poprawny plik cache zostaje na dysku");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn empty_cache_file_is_rejected_and_removed() {
        let path = temp_cache_path("empty");
        std::fs::write(&path, b"").expect("zapis pustego cache");

        assert_eq!(cached_png(&path), None);
        assert!(!path.exists(), "pusty plik cache powinien zostać usunięty");
    }

    /// End-to-end ścieżki zbiorczej (`launcher_icons_all`): po skasowaniu
    /// plików cache każdego launchera jedno przejście ma zwrócić ikony
    /// **wszystkich** zainstalowanych launcherów `Exe` i zapisać każdą do
    /// `<id>.png`. Regresja zjawiska „w cache tylko jeden plik po starcie".
    #[test]
    fn all_icons_in_one_pass_cover_every_installed_exe_launcher() {
        // Pełna izolacja: cache ikon launcherów (i `cache_icons`, do którego
        // sięga `render_icon`) muszą trafić do katalogu tymczasowego testu,
        // nigdy do prawdziwego `data_dir()` użytkownika.
        let temp = TempDir::new("all");
        crate::config::with_data_dir(temp.path(), || {
            // Zimny start: usuń tylko pliki cache launcherów (katalog zostaje).
            for (id, _) in LAUNCHERS {
                if let Some(file) = cache_path(id) {
                    let _ = std::fs::remove_file(file);
                }
            }

            let mut expected: Vec<&str> = Vec::new();
            for (id, _) in LAUNCHERS {
                if let Some(LauncherTarget::Exe(path)) = detect_launcher(id) {
                    if path.is_file() {
                        expected.push(id);
                    }
                }
            }

            let all = launcher_icons_all_png();
            println!(
                "[ALL] launcherów Exe z istniejącym plikiem: {} — wpisów w mapie: {}",
                expected.len(),
                all.len()
            );

            for id in &expected {
                let bytes = all
                    .get(*id)
                    .unwrap_or_else(|| panic!("[{id}] brak wpisu w mapie zbiorczej"));
                assert!(is_png(bytes), "[{id}] zwrócone bajty to nie PNG");
                let file = cache_path(id).unwrap_or_else(|| panic!("[{id}] brak ścieżki cache"));
                let on_disk = std::fs::read(&file)
                    .unwrap_or_else(|e| panic!("[{id}] brak pliku cache {}: {e}", file.display()));
                assert_eq!(
                    on_disk, *bytes,
                    "[{id}] cache różni się od zwróconych bajtów"
                );
                println!(
                    "[ALL][{id}] OK: {} bajtów PNG, cache {}",
                    bytes.len(),
                    file.display()
                );
            }
        });
    }
}
