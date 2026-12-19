//! Ikona aplikacji z oficjalnego zasobu instalatora.
//!
//! Windows „Zainstalowane aplikacje” bierze ikonę wpisu z pola `DisplayIcon`
//! podklucza deinstalacji. Dla Cyberpunka z GOG jest to
//! `goggame-1423049311.ico` — dokładnie ten plik, którego oczekuje kaskada
//! `artwork.rs`. Dopasowanie idzie po **katalogu instalacji**, nie po nazwie:
//! nazwy kolidują („Cyberpunk 2077”, „…REDmod”, „…Phantom Liberty”).
//!
//! Skan rejestru jest współdzielony i trzymany w [`SNAPSHOT`] z TTL — kaskada
//! ikon woła [`display_icon_for_install_dir`] dla każdej gry z osobna.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use winreg::enums::*;
use winreg::{RegKey, HKEY};

/// Klucze deinstalacji: 64-bit HKLM, 32-bit HKLM (`WOW6432Node`) i profil
/// użytkownika. Kolejność = priorytet wpisu przy wielu trafieniach.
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

/// Jak długo migawka rejestru jest ważna. Skan (setki podkluczy) nie może
/// lecieć dla każdej gry z osobna; 5 minut to kompromis między świeżością
/// po instalacji a kosztem odczytu.
const SNAPSHOT_TTL: Duration = Duration::from_secs(300);

/// Rozszerzenia, które umiemy zamienić na PNG (`.ico` dekoduje `image`,
/// `.exe`/`.dll` ekstrahuje `icons::render_icon`).
const ICON_EXTENSIONS: [&str; 3] = ["ico", "exe", "dll"];

/// Ikona wskazana przez `DisplayIcon`: ścieżka pliku i opcjonalny indeks
/// zasobu (`"C:\x\a.ico",0` → `Some(0)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DisplayIcon {
    pub path: PathBuf,
    pub index: Option<i32>,
}

/// Wartości jednego wpisu deinstalacji, potrzebne do dopasowania.
#[derive(Clone)]
struct UninstallEntry {
    install_location: String,
    display_icon: String,
}

/// Ostatni odczyt rejestru wraz ze znacznikiem czasu (wzór: `SNAPSHOT`
/// w `launchers/gog.rs`) — jedna migawka na wszystkie gry.
static SNAPSHOT: Mutex<Option<(Instant, Vec<UninstallEntry>)>> = Mutex::new(None);

/// Rozbija surową wartość `DisplayIcon` na ścieżkę i indeks zasobu.
///
/// Obsługuje `"C:\x\a.ico",0`, `C:\x\a.exe, -123`, ścieżki ze spacjami oraz
/// wariant bez indeksu. Indeks to ostatni przecinek z liczbą całkowitą;
/// pusta wartość daje `None`.
pub(crate) fn parse_display_icon(raw: &str) -> Option<DisplayIcon> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }

    let (path_part, index) = if let Some(rest) = raw.strip_prefix('"') {
        // Ścieżka w cudzysłowach: koniec wyznacza drugi cudzysłów, reszta to
        // ewentualny `,<indeks>`. Niedomknięty cudzysłów → bierzemy całość.
        match rest.find('"') {
            Some(end) => (rest[..end].trim(), parse_index(&rest[end + 1..])),
            None => (rest.trim(), None),
        }
    } else {
        split_trailing_index(raw)
    };

    let path = path_part.trim().trim_end_matches(',');
    if path.is_empty() {
        return None;
    }

    Some(DisplayIcon {
        path: PathBuf::from(path),
        index,
    })
}

/// Część po cudzysłowie (`", 0"`). Brak przecinka lub nie-liczba → `None`.
fn parse_index(after_quote: &str) -> Option<i32> {
    after_quote
        .trim()
        .strip_prefix(',')
        .and_then(|rest| rest.trim().parse::<i32>().ok())
}

/// Wariant bez cudzysłowów: ostatni przecinek z liczbą całkowitą to indeks.
fn split_trailing_index(raw: &str) -> (&str, Option<i32>) {
    if let Some(comma) = raw.rfind(',') {
        if let Ok(index) = raw[comma + 1..].trim().parse::<i32>() {
            return (raw[..comma].trim_end(), Some(index));
        }
    }
    (raw.trim(), None)
}

/// Normalizacja ścieżki do porównań: trim, ukośniki `/` → `\`, bez końcowego
/// separatora, małe litery (Windows jest case-insensitive).
fn normalize_dir(raw: &str) -> String {
    let value = raw.trim().replace('/', "\\");
    let value = value.trim_end_matches('\\');
    value.to_lowercase()
}

/// Czy plik z `DisplayIcon` leży **w** katalogu instalacji? Prefix z granicą
/// separatora (żeby `…\Gra2` nie pasowało do `…\Gra`).
fn is_within_dir(icon_path: &str, normalized_dir: &str) -> bool {
    let icon = normalize_dir(icon_path);
    if icon.is_empty() || normalized_dir.is_empty() {
        return false;
    }
    icon == normalized_dir || icon.starts_with(&format!("{normalized_dir}\\"))
}

/// Czy rozszerzenie pliku mieści się w [`ICON_EXTENSIONS`].
fn has_icon_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| {
            ICON_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
        })
        .unwrap_or(false)
}

/// Ikona z oficjalnego wpisu deinstalacji dla katalogu instalacji gry.
///
/// Dopasowanie: znormalizowane `InstallLocation` równe `install_dir` **albo**
/// plik z `DisplayIcon` leżący w `install_dir`. Zwraca pierwszy pasujący wpis,
/// którego plik istnieje i ma rozszerzenie `ico|exe|dll`.
pub(crate) fn display_icon_for_install_dir(install_dir: &Path) -> Option<DisplayIcon> {
    let target = normalize_dir(&install_dir.to_string_lossy());
    if target.is_empty() {
        return None;
    }

    for entry in entries() {
        let Some(icon) = parse_display_icon(&entry.display_icon) else {
            continue;
        };
        let location_matches = !entry.install_location.trim().is_empty()
            && normalize_dir(&entry.install_location) == target;
        let path_matches = is_within_dir(&icon.path.to_string_lossy(), &target);
        if !(location_matches || path_matches) {
            continue;
        }
        if !has_icon_extension(&icon.path) || !icon.path.is_file() {
            continue;
        }
        return Some(icon);
    }
    None
}

/// Wpisy deinstalacji ze współdzielonej migawki (odświeżanej po TTL).
fn entries() -> Vec<UninstallEntry> {
    if let Ok(mut slot) = SNAPSHOT.lock() {
        if let Some((stamp, entries)) = slot.as_ref() {
            if stamp.elapsed() < SNAPSHOT_TTL {
                return entries.clone();
            }
        }
        let fresh = read_entries();
        *slot = Some((Instant::now(), fresh.clone()));
        return fresh;
    }
    // Zatruty mutex nie może blokować kaskady — czytamy bez migawki.
    read_entries()
}

/// Jeden przebieg po [`UNINSTALL_PATHS`]: błędy pojedynczych kluczy pomijamy,
/// wpisy bez `DisplayIcon` nie mają czego szukać.
fn read_entries() -> Vec<UninstallEntry> {
    let mut result = Vec::new();

    for (hive, path) in UNINSTALL_PATHS {
        let Ok(root) = RegKey::predef(*hive).open_subkey(path) else {
            continue;
        };
        for subkey_name in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&subkey_name) else {
                continue;
            };
            let display_icon = key.get_value::<String, _>("DisplayIcon").unwrap_or_default();
            if display_icon.trim().is_empty() {
                continue;
            }
            result.push(UninstallEntry {
                install_location: key
                    .get_value::<String, _>("InstallLocation")
                    .unwrap_or_default(),
                display_icon,
            });
        }
    }

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quoted_ico_with_index() {
        let icon =
            parse_display_icon(r#""C:\GOG\Cyberpunk 2077\goggame-1423049311.ico",0"#)
                .expect("ikona w cudzysłowach");
        assert_eq!(
            icon.path,
            PathBuf::from(r"C:\GOG\Cyberpunk 2077\goggame-1423049311.ico")
        );
        assert_eq!(icon.index, Some(0));
    }

    #[test]
    fn parses_unquoted_exe_with_negative_index() {
        let icon = parse_display_icon(r"C:\Gry\Gra\gra.exe, -123").expect("ikona .exe");
        assert_eq!(icon.path, PathBuf::from(r"C:\Gry\Gra\gra.exe"));
        assert_eq!(icon.index, Some(-123));
    }

    #[test]
    fn parses_path_without_index() {
        let icon = parse_display_icon(r#""C:\Gry\Gra\gra.exe""#).expect("bez indeksu");
        assert_eq!(icon.path, PathBuf::from(r"C:\Gry\Gra\gra.exe"));
        assert_eq!(icon.index, None);

        let plain = parse_display_icon(r"C:\Gry\Gra\gra.exe").expect("bez indeksu, bez cudzysłowów");
        assert_eq!(plain.index, None);
    }

    #[test]
    fn rejects_empty_value() {
        assert!(parse_display_icon("").is_none());
        assert!(parse_display_icon("   ").is_none());
        assert!(parse_display_icon(r#""""#).is_none());
    }

    #[test]
    fn normalizes_directory_for_comparison() {
        assert_eq!(normalize_dir(r"C:\GOG\Gra\"), r"c:\gog\gra");
        assert_eq!(normalize_dir("c:/gog/gra//"), r"c:\gog\gra");
        assert_eq!(normalize_dir("  "), "");
    }

    #[test]
    fn matches_display_icon_inside_install_dir() {
        let dir = normalize_dir(r"C:\GOG\Cyberpunk 2077");
        // Plik w katalogu gry (także w podkatalogu) pasuje.
        assert!(is_within_dir(
            r"C:\GOG\Cyberpunk 2077\goggame-1423049311.ico",
            &dir
        ));
        assert!(is_within_dir(r"C:\GOG\Cyberpunk 2077\bin\gra.exe", &dir));
        // Inna gra o wspólnym prefiksie nazwy NIE pasuje (granica separatora).
        assert!(!is_within_dir(r"C:\GOG\Cyberpunk 2077 REDmod\gra.exe", &dir));
        assert!(!is_within_dir(r"C:\GOG\Inna\gra.ico", &dir));
        assert!(!is_within_dir("", &dir));
    }

    #[test]
    fn accepts_only_supported_extensions() {
        assert!(has_icon_extension(Path::new(r"C:\a\b.ICO")));
        assert!(has_icon_extension(Path::new(r"C:\a\b.exe")));
        assert!(has_icon_extension(Path::new(r"C:\a\b.dll")));
        assert!(!has_icon_extension(Path::new(r"C:\a\b.png")));
        assert!(!has_icon_extension(Path::new(r"C:\a\b")));
    }
}
