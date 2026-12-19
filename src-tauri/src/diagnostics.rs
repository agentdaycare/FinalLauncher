//! Diagnostyka aplikacji: jedno archiwum ZIP z materiałem do zgłoszenia błędu.
//!
//! Archiwum powstaje lokalnie w `data_dir()/diagnostics/` i zawiera wyłącznie
//! dane po redakcji: wersję i system, `widget_config.json` z zamaskowanymi
//! kluczami wrażliwymi, podsumowanie biblioteki (same liczby i identyfikatory),
//! listę launcherów oraz ostatnie fragmenty logów. Ścieżki gier, ikon i okładek
//! nie trafiają do ZIP-a — archiwum ma być bezpieczne do wysłania.
//!
//! Zapis jest ograniczony do katalogu wyjściowego (`data_dir()/diagnostics`);
//! moduł nie dotyka rejestru ani plików launcherów.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::config;
use crate::error::AppError;

/// Maksymalny fragment każdego logu w archiwum (ostatnie 256 KB pliku).
const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// Ile najnowszych plików `.log` trafia do archiwum.
const LOG_FILES_LIMIT: usize = 3;

/// Fragmenty nazw kluczy JSON uznawanych za wrażliwe (porównanie bez wielkości liter).
const REDACTED_MARKERS: [&str; 5] = ["path", "cmd", "key", "secret", "token"];

/// Wartość wstawiana w miejsce klucza wrażliwego.
const REDACTED_VALUE: &str = "<redacted>";

/// Wynik zbierania diagnostyki — dane dla UI (bez treści archiwum).
#[derive(serde::Serialize)]
pub struct DiagnosticsReport {
    /// Absolutna ścieżka utworzonego ZIP-a.
    pub path: String,
    /// Liczba wpisów w archiwum.
    pub files: usize,
    /// Rozmiar pliku na dysku (bajty).
    pub bytes: u64,
}

/// Buduje archiwum diagnostyki w `out_dir` (katalog tworzony, jeśli brakuje).
///
/// `log_dir` to katalog logów aplikacji; `None` (brak `app_log_dir()`) oznacza
/// pominięcie wpisów `logs/` bez błędu. Funkcja jest wydzielona z komendy, żeby
/// dała się testować bez okna i bez prawdziwego `widget_config.json`.
pub(crate) fn build_bundle(
    out_dir: &Path,
    log_dir: Option<&Path>,
) -> Result<DiagnosticsReport, AppError> {
    std::fs::create_dir_all(out_dir).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się utworzyć katalogu diagnostyki '{}': {e}",
            out_dir.display()
        ))
    })?;

    // Znacznik czasu UTC w nazwie: kolejne zbiory nie nadpisują się, a czas
    // powstania zgłoszenia widać bez otwierania archiwum.
    let path = out_dir.join(format!(
        "finallauncher-diagnostics-{}.zip",
        utc_stamp(now_epoch_secs())
    ));
    let file = std::fs::File::create(&path).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się utworzyć archiwum diagnostyki '{}': {e}",
            path.display()
        ))
    })?;

    let mut files = 0usize;
    {
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        // Wpisy bez kompresji (`Stored`): logi i JSON-y są małe, a archiwum ma
        // dać się rozpakować każdym narzędziem bez dodatkowych kodeków.
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);

        // 1) Metadane aplikacji.
        let app_json = app_section()?;
        add_entry(&mut zip, options, "app.json", app_json.as_bytes(), &mut files)?;

        // 2) Config bez danych wrażliwych.
        let config_json = redacted_config()?;
        add_entry(
            &mut zip,
            options,
            "config.json",
            config_json.as_bytes(),
            &mut files,
        )?;

        // 3) Podsumowanie biblioteki (bez ścieżek gier i grafik).
        let library_json = library_summary()?;
        add_entry(
            &mut zip,
            options,
            "library-summary.json",
            library_json.as_bytes(),
            &mut files,
        )?;

        // 4) Launchery (ścieżka instalacji launchera, bez ścieżek gier).
        let launchers_json = launchers_section()?;
        add_entry(
            &mut zip,
            options,
            "launchers.json",
            launchers_json.as_bytes(),
            &mut files,
        )?;

        // 5) Ostatnie fragmenty logów. Brak katalogu lub plików → wpisy pominięte.
        if let Some(dir) = log_dir {
            for (name, data) in log_tails(dir) {
                add_entry(
                    &mut zip,
                    options,
                    &format!("logs/{name}"),
                    &data,
                    &mut files,
                )?;
            }
        }

        zip.finish()
            .map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się zamknąć archiwum diagnostyki '{}': {e}",
                    path.display()
                ))
            })?
            .flush()
            .map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się zapisać archiwum diagnostyki '{}': {e}",
                    path.display()
                ))
            })?;
    }

    let bytes = std::fs::metadata(&path)
        .map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się odczytać rozmiaru archiwum '{}': {e}",
                path.display()
            ))
        })?
        .len();

    Ok(DiagnosticsReport {
        path: path.to_string_lossy().into_owned(),
        files,
        bytes,
    })
}

/// Dodaje jeden wpis do archiwum i zwiększa licznik plików.
fn add_entry<W: Write + Seek>(
    zip: &mut zip::ZipWriter<W>,
    options: zip::write::SimpleFileOptions,
    name: &str,
    data: &[u8],
    files: &mut usize,
) -> Result<(), AppError> {
    zip.start_file(name, options).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się dodać wpisu '{name}' do archiwum diagnostyki: {e}"
        ))
    })?;
    zip.write_all(data).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się zapisać wpisu '{name}' w archiwum diagnostyki: {e}"
        ))
    })?;
    *files += 1;
    Ok(())
}

/// Sekcja `app.json`: wersja aplikacji, system, architektura i schemat biblioteki.
///
/// `primary_scale_factor` i rozmiar monitora są świadomie pominięte:
/// [`build_bundle`] dostaje wyłącznie ścieżki (dzięki temu działa bez okna i w
/// testach), a monitor jest dostępny tylko przez `AppHandle`. Gdyby pola były
/// potrzebne, musiałyby przyjść argumentem — nie przez zmianę kontraktu testów.
fn app_section() -> Result<String, AppError> {
    let value = serde_json::json!({
        "app_version": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "library_schema": config::CURRENT_LIBRARY_SCHEMA,
    });
    to_pretty(&value, "app.json")
}

/// `widget_config.json` po redakcji kluczy wrażliwych. Brak pliku → `{}`.
///
/// Uszkodzony JSON nie blokuje zbierania diagnostyki (to właśnie taki przypadek
/// warto zgłaszać) — wpis zawiera wtedy pole `parse_error`.
fn redacted_config() -> Result<String, AppError> {
    let path = config::config_file_path();
    let raw = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => {
            return Err(AppError::Msg(format!(
                "Nie udało się odczytać configu '{}': {e}",
                path.display()
            )))
        }
    };

    let value = if raw.trim().is_empty() {
        serde_json::Value::Object(serde_json::Map::new())
    } else {
        match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(value) => redact(&value),
            Err(e) => {
                log::error!("[diagnostics] Uszkodzony widget_config.json: {e}");
                serde_json::json!({ "parse_error": e.to_string() })
            }
        }
    };
    to_pretty(&value, "config.json")
}

/// Czy nazwa klucza JSON zawiera fragment wrażliwy (`path`, `cmd`, `key`, …).
fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    REDACTED_MARKERS.iter().any(|marker| lower.contains(marker))
}

/// Rekurencyjnie maskuje wartości kluczy wrażliwych (obiekty i tablice).
fn redact(value: &serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => map
            .iter()
            .map(|(key, value)| {
                let value = if is_sensitive_key(key) {
                    serde_json::Value::String(REDACTED_VALUE.to_string())
                } else {
                    redact(value)
                };
                (key.clone(), value)
            })
            .collect::<serde_json::Map<String, serde_json::Value>>()
            .into(),
        serde_json::Value::Array(items) => {
            items.iter().map(redact).collect::<Vec<_>>().into()
        }
        other => other.clone(),
    }
}

/// Podsumowanie biblioteki: liczności, tryb sortowania i identyfikatory własnych
/// gier. Bez ścieżek `exe_path`, bez map `covers`/`art` i bez kont Steam.
fn library_summary() -> Result<String, AppError> {
    let library = config::get_library().map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się odczytać biblioteki na potrzeby diagnostyki: {e}"
        ))
    })?;

    let custom_games: Vec<serde_json::Value> = library
        .custom_games
        .iter()
        .map(|game| serde_json::json!({ "id": game.id, "title": game.name }))
        .collect();

    let value = serde_json::json!({
        "schema_version": library.schema_version,
        "counts": {
            "favorites": library.favorites.len(),
            "hidden": library.hidden.len(),
            "pinned": library.pinned.len(),
            "custom_games": library.custom_games.len(),
            "covers": library.covers.len(),
            "art": library.art.len(),
            "accounts": library.accounts.len(),
            "last_played": library.last_played.len(),
        },
        "sort_mode": library.sort_mode,
        "custom_games": custom_games,
    });
    to_pretty(&value, "library-summary.json")
}

/// Lista launcherów: `id`, nazwa, status instalacji i ścieżka instalacji
/// launchera jako `path` (pole `exe` w [`crate::models::LauncherStatus`]).
fn launchers_section() -> Result<String, AppError> {
    let launchers = crate::launchers::registry::list_launchers();
    let items: Vec<serde_json::Value> = launchers
        .iter()
        .map(|launcher| {
            serde_json::json!({
                "id": launcher.id,
                "name": launcher.name,
                "installed": launcher.installed,
                "path": launcher.exe,
            })
        })
        .collect();
    to_pretty(&serde_json::Value::Array(items), "launchers.json")
}

/// Najnowsze pliki `.log` z `dir` z ostatnim fragmentem treści (`files`, `bytes`).
///
/// Brak katalogu, brak plików i błędy pojedynczego pliku są pomijane — logi nie
/// mogą wywrócić całego zbierania diagnostyki.
fn log_tails(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            log::warn!(
                "[diagnostics] Nie udało się odczytać katalogu logów '{}': {e}",
                dir.display()
            );
            return Vec::new();
        }
    };

    let mut logs: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_log = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("log"))
            .unwrap_or(false);
        if !is_log {
            continue;
        }
        // Plik bez daty modyfikacji traktujemy jako najstarszy kandydat.
        let modified = entry
            .metadata()
            .ok()
            .and_then(|meta| meta.modified().ok())
            .unwrap_or(std::time::UNIX_EPOCH);
        logs.push((modified, path));
    }

    // Najnowsze pierwsze; limit dotyczy liczby wpisów, nie bajtów.
    logs.sort_by_key(|left| std::cmp::Reverse(left.0));
    logs.truncate(LOG_FILES_LIMIT);

    logs.into_iter()
        .filter_map(|(_, path)| {
            let name = path.file_name()?.to_string_lossy().into_owned();
            read_tail(&path, LOG_TAIL_BYTES).map(|data| (name, data))
        })
        .collect()
}

/// Ostatnie `max_bytes` pliku (przy mniejszym pliku — całość).
fn read_tail(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let mut file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) => {
            log::warn!(
                "[diagnostics] Nie udało się otworzyć logu '{}': {e}",
                path.display()
            );
            return None;
        }
    };
    let len = match file.metadata() {
        Ok(meta) => meta.len(),
        Err(e) => {
            log::warn!(
                "[diagnostics] Nie udało się odczytać rozmiaru logu '{}': {e}",
                path.display()
            );
            return None;
        }
    };
    if len > max_bytes {
        if let Err(e) = file.seek(SeekFrom::Start(len - max_bytes)) {
            log::warn!(
                "[diagnostics] Nie udało się przewinąć logu '{}': {e}",
                path.display()
            );
            return None;
        }
    }
    let mut buffer = Vec::new();
    if let Err(e) = file.read_to_end(&mut buffer) {
        log::warn!(
            "[diagnostics] Nie udało się odczytać logu '{}': {e}",
            path.display()
        );
        return None;
    }
    Some(buffer)
}

/// Serializuje wartość do JSON-a z wcięciami; błąd → komunikat po polsku.
fn to_pretty(value: &serde_json::Value, file: &str) -> Result<String, AppError> {
    serde_json::to_string_pretty(value)
        .map_err(|e| AppError::Msg(format!("Nie udało się zbudować '{file}': {e}")))
}

/// Bieżący czas jako sekundy UNIX (0, gdy zegar systemowy jest przed epoką).
fn now_epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|delta| delta.as_secs())
        .unwrap_or(0)
}

/// Formatuje sekundy UNIX jako `yyyyMMdd-HHmmss` w UTC.
///
/// Własny przelicznik zamiast `chrono`/`time`: potrzebny jest jeden format i
/// jedna strefa (UTC), a algorytm `civil_from_days` (Howard Hinnant) to kilka
/// linii pokrytych testem `utc_stamp_known_epochs`. `chrono` ciągnąłby całą
/// bibliotekę stref czasowych, `time` jest już w drzewie tylko jako zależność
/// przechodnia — świadomie nie zalezymy od niej bezpośrednio.
pub(crate) fn utc_stamp(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let rest = epoch_secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}",
        rest / 3_600,
        (rest % 3_600) / 60,
        rest % 60
    )
}

/// Data cywilna (rok, miesiąc, dzień) dla liczby dni od 1970-01-01 (algorytm
/// Howarda Hinnanta — poprawny także przed epoką).
fn civil_from_days(days_since_epoch: i64) -> (i64, u64, u64) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Katalog tymczasowy unikalny dla procesu i znacznika testu.
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|delta| delta.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "fl_diagnostics_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("katalog tymczasowy");
        dir
    }

    /// Nazwy wszystkich wpisów archiwum (kolejność zapisu).
    fn entry_names(path: &Path) -> Vec<String> {
        let file = std::fs::File::open(path).expect("archiwum");
        let mut archive = zip::ZipArchive::new(file).expect("odczyt archiwum");
        let mut names = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).expect("wpis archiwum");
            // `name()` w `zip` 9 zwraca `Result` — nazwa może nie być poprawnym UTF-8.
            names.push(
                entry
                    .name()
                    .map(|name| name.to_string())
                    .unwrap_or_default(),
            );
        }
        names
    }

    /// Bajty pojedynczego wpisu archiwum.
    fn entry_bytes(path: &Path, name: &str) -> Vec<u8> {
        let file = std::fs::File::open(path).expect("archiwum");
        let mut archive = zip::ZipArchive::new(file).expect("odczyt archiwum");
        let mut entry = archive.by_name(name).expect("wpis archiwum");
        let mut buffer = Vec::new();
        entry.read_to_end(&mut buffer).expect("odczyt wpisu");
        buffer
    }

    /// Archiwum powstaje, zawiera wymagane wpisy, a raport ma sensowne liczby.
    #[test]
    fn bundle_contains_required_entries() {
        let dir = temp_dir("bundle");
        config::with_data_dir(&dir, || {
            let report = build_bundle(&dir.join("diagnostics"), None).expect("archiwum");
            assert_eq!(report.files, 4, "cztery wpisy bazowe: {}", report.path);
            assert!(report.bytes > 0, "archiwum nie może być puste");
            assert!(report.path.ends_with(".zip"), "{}", report.path);
            let path = PathBuf::from(&report.path);
            assert!(path.is_file(), "brak pliku {}", report.path);
            let names = entry_names(&path);
            for required in [
                "app.json",
                "config.json",
                "library-summary.json",
                "launchers.json",
            ] {
                assert!(names.iter().any(|name| name == required), "brak {required}: {names:?}");
            }
            assert_eq!(report.files, names.len());
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Klucze wrażliwe trafiają do archiwum jako `<redacted>`, neutralne bez zmian.
    #[test]
    fn config_entry_redacts_sensitive_keys() {
        let dir = temp_dir("redact");
        config::with_data_dir(&dir, || {
            let raw = r#"{
                "custom_icon_path": "C:\\ikony\\gra.png",
                "launch_cmd": "gra.exe -windowed",
                "steamgriddb_api_key": "abc123",
                "panel": { "user_token": "tajne" },
                "dock_scale": 120
            }"#;
            std::fs::write(dir.join("widget_config.json"), raw).expect("config");

            let report = build_bundle(&dir.join("out"), None).expect("archiwum");
            let text = String::from_utf8(entry_bytes(Path::new(&report.path), "config.json"))
                .expect("UTF-8");
            let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");

            assert_eq!(value["custom_icon_path"], REDACTED_VALUE);
            assert_eq!(value["launch_cmd"], REDACTED_VALUE);
            assert_eq!(value["steamgriddb_api_key"], REDACTED_VALUE);
            assert_eq!(value["panel"]["user_token"], REDACTED_VALUE);
            // Klucz neutralny zostaje bez zmian — redakcja nie może kasować configu.
            assert_eq!(value["dock_scale"], 120);
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Podsumowanie biblioteki nie wynosi na zewnątrz ścieżek gier ani okładek.
    #[test]
    fn library_summary_has_no_exe_paths() {
        let dir = temp_dir("library");
        config::with_data_dir(&dir, || {
            let library = serde_json::json!({
                "schema_version": 1,
                "favorites": ["steam:1"],
                "pinned": ["steam:2", "steam:3"],
                "custom_games": [{
                    "id": "custom:abc",
                    "name": "Moja Gra",
                    "exe_path": "C:\\Users\\tester\\Gra\\gra.exe",
                    "platform": "other",
                    "added_at": 1
                }],
                "covers": { "steam:1": "C:\\Users\\tester\\okladki\\a.png" },
                "sort_mode": "name_asc"
            });
            std::fs::write(
                dir.join("library.json"),
                serde_json::to_string(&library).expect("JSON"),
            )
            .expect("library.json");

            let report = build_bundle(&dir.join("out"), None).expect("archiwum");
            let raw = entry_bytes(Path::new(&report.path), "library-summary.json");
            let text = String::from_utf8(raw).expect("UTF-8");

            assert!(
                !text.contains(r"C:\Users\tester\Gra\gra.exe"),
                "ścieżka exe w podsumowaniu: {text}"
            );
            assert!(!text.contains("tester"), "ścieżka użytkownika: {text}");
            assert!(!text.contains("okladki"), "ścieżka okładki: {text}");

            let value: serde_json::Value = serde_json::from_str(&text).expect("JSON");
            assert_eq!(value["counts"]["custom_games"], 1);
            assert_eq!(value["counts"]["pinned"], 2);
            assert_eq!(value["custom_games"][0]["title"], "Moja Gra");
            assert_eq!(value["sort_mode"], "name_asc");
        });
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Logi: maksymalnie 256 KB na wpis; brak katalogu logów to nie błąd.
    #[test]
    fn logs_are_trimmed_to_last_256kb() {
        let dir = temp_dir("logs");
        let log_dir = dir.join("logs");
        std::fs::create_dir_all(&log_dir).expect("katalog logów");
        std::fs::write(log_dir.join("duzy.log"), "x".repeat(300 * 1024)).expect("duzy.log");
        std::fs::write(log_dir.join("maly.log"), "abc").expect("maly.log");
        std::fs::write(log_dir.join("notatka.txt"), "pomijane").expect("notatka.txt");

        config::with_data_dir(&dir, || {
            let report = build_bundle(&dir.join("out"), Some(&log_dir)).expect("archiwum");
            let names = entry_names(Path::new(&report.path));
            assert!(names.contains(&"logs/duzy.log".to_string()), "{names:?}");
            assert!(names.contains(&"logs/maly.log".to_string()), "{names:?}");
            assert!(!names.iter().any(|name| name.ends_with("notatka.txt")));

            let big = entry_bytes(Path::new(&report.path), "logs/duzy.log");
            assert!(
                big.len() as u64 <= LOG_TAIL_BYTES,
                "wpis ma {} bajtów",
                big.len()
            );
            assert!(
                big.len() as u64 >= LOG_TAIL_BYTES / 2,
                "wpis obcięty za mocno: {}",
                big.len()
            );
            assert_eq!(
                entry_bytes(Path::new(&report.path), "logs/maly.log"),
                b"abc"
            );
        });

        // Brak katalogu logów: bez wpisów `logs/` i bez błędu.
        config::with_data_dir(&dir, || {
            let report = build_bundle(&dir.join("out2"), None).expect("archiwum bez logów");
            let names = entry_names(Path::new(&report.path));
            assert!(!names.iter().any(|name| name.starts_with("logs/")), "{names:?}");
            assert_eq!(report.files, 4);
        });

        std::fs::remove_dir_all(&dir).ok();
    }

    /// Helper daty UTC: znane epoki dają oczekiwane znaczniki.
    #[test]
    fn utc_stamp_known_epochs() {
        assert_eq!(utc_stamp(0), "19700101-000000");
        assert_eq!(utc_stamp(946_684_800), "20000101-000000");
        assert_eq!(utc_stamp(1_700_000_000), "20231114-221320");
        assert_eq!(utc_stamp(1_767_311_999), "20260101-235959");
    }
}
