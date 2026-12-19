//! Odczyt i zapis trybu startu aplikacji w `widget_config.json`.
//!
//! Tryb startu jest trzymany w polu `start_as_widget` (bool):
//! - `true`  → przy starcie widoczny tylko dock, okno główne ukryte,
//! - `false` → widoczne tylko okno główne, dock ukryty.
//!
//! Plik leży w katalogu danych aplikacji (`%LOCALAPPDATA%\FinalLauncher`) —
//! ścieżkę wyznacza [`crate::config::config_file_path`], wspólna dla całej
//! aplikacji. Wszystkie operacje są odporne na brak pliku i błędy I/O —
//! logują do `stderr` i zwracają bezpieczne wartości domyślne.

use std::path::PathBuf;

/// Ścieżka do `widget_config.json`.
///
/// Deleguje do [`crate::config::config_file_path`] — jedno miejsce decyduje
/// o lokalizacji (katalog danych + jednorazowa migracja ze starych miejsc).
fn config_path(_app: &tauri::AppHandle) -> PathBuf {
    crate::config::config_file_path()
}

/// Odczytuje `start_as_widget` z pliku configu. Domyślnie `false` przy braku
/// pliku, błędzie parsowania lub złym typie pola (loguje `eprintln!`).
pub fn read_start_as_widget(app: &tauri::AppHandle) -> bool {
    let path = config_path(app);
    let content = match std::fs::read_to_string(&path) {
        Ok(c) => c,
        Err(e) => {
            log::error!(
                "[widget_config] Nie udało się odczytać {}: {e}",
                path.display()
            );
            return false;
        }
    };
    match serde_json::from_str::<serde_json::Value>(&content) {
        Ok(root) => root
            .get("start_as_widget")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        Err(e) => {
            log::error!(
                "[widget_config] Nie udało się sparsować {}: {e}",
                path.display()
            );
            false
        }
    }
}

/// Ustawia `start_as_widget`, zachowując wszystkie pozostałe klucze bez zmian.
///
/// Zapis delegowany do [`crate::config::update_config`]: ta sama blokada RMW
/// per ścieżka i atomowy zapis (plik tymczasowy + `rename`) co reszta configu.
/// Brak pliku → wartości domyślne (`{}`); uszkodzony plik → błąd z nazwą pliku
/// (polityka `config.rs`: kopia `.corrupt` i propagacja błędu).
pub fn set_start_as_widget(_app: &tauri::AppHandle, value: bool) -> Result<(), String> {
    crate::config::update_config(serde_json::json!({ "start_as_widget": value }))
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    /// Zapisy przez `config::update_config_at` (ta sama ścieżka co
    /// `set_start_as_widget`): plik powstaje, a kolejne zapisy nie kasują
    /// pozostałych kluczy.
    #[test]
    fn writes_start_as_widget_and_preserves_other_keys() {
        let dir = std::env::temp_dir().join(format!("fl_widget_config_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("widget_config.json");
        let _ = std::fs::remove_file(&path);

        crate::config::update_config_at(&path, json!({ "start_as_widget": true, "lang": "pl" }))
            .expect("pierwszy zapis configu");
        let root: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("odczyt zapisanego configu"),
        )
        .expect("config to JSON");
        assert_eq!(root["start_as_widget"], Value::Bool(true));
        assert_eq!(root["lang"], json!("pl"));

        crate::config::update_config_at(&path, json!({ "start_as_widget": false }))
            .expect("drugi zapis configu");
        let root: Value = serde_json::from_str(
            &std::fs::read_to_string(&path).expect("odczyt zapisanego configu"),
        )
        .expect("config to JSON");
        assert_eq!(root["start_as_widget"], Value::Bool(false));
        assert_eq!(root["lang"], json!("pl"), "inne pola muszą zostać");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
