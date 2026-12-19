//! Wspólne, „best effort” logi plikowe aplikacji (`steam_switch.log`, `remote_art.log`).
//!
//! Pliki żyją w `%LOCALAPPDATA%\FinalLauncher\` i rosłyby bez końca, bo nikt ich nie
//! czyści. [`append_rotating`] przed dopisaniem sprawdza rozmiar i po przekroczeniu
//! limitu przenosi plik do kopii `.1` (nadpisując starszą), a dopiero potem dopisuje
//! nową linię. Format linii ustalają wywołujący — tutaj zmienia się tylko zarządzanie
//! rozmiarem.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Domyślny limit pojedynczego logu (2 MiB) — po jego przekroczeniu plik jest rotowany.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

/// Ścieżka kopii rotowanego logu: `foo.log` → `foo.log.1`.
pub fn rotated_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    name.push(".1");
    path.with_file_name(name)
}

/// Dopisuje `line` (ze znakiem nowej linii) do `path`, rotując plik, jeśli przekroczył
/// `max_bytes`.
///
/// Rotacja jest „best effort”: jej błąd trafia tylko do `log::warn!` i nie blokuje
/// dopisania linii. Błąd samego dopisania jest zwracany, żeby wołający mógł go zalogować.
pub fn append_rotating(path: &Path, max_bytes: u64, line: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if let Err(err) = rotate_if_needed(path, max_bytes) {
        log::warn!(
            "[logging] rotacja {} nie powiodła się: {err}",
            path.display()
        );
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(file, "{line}")
}

/// Rotuje `path` do `path.1`, gdy rozmiar przekracza `max_bytes`.
///
/// Zwraca `Ok(true)`, gdy plik został obrócony. Brak pliku to nie błąd.
fn rotate_if_needed(path: &Path, max_bytes: u64) -> io::Result<bool> {
    let len = match std::fs::metadata(path) {
        Ok(meta) => meta.len(),
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    if len <= max_bytes {
        return Ok(false);
    }
    let rotated = rotated_path(path);
    // `rename` na Windows nie nadpisuje istniejącego celu — stara kopia musi zniknąć.
    match std::fs::remove_file(&rotated) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    std::fs::rename(path, &rotated)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Katalog tymczasowy unikalny dla procesu i wątku testu.
    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "final_launcher_logging_{tag}_{}_{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn rotates_when_limit_exceeded() {
        let dir = temp_dir("rotate");
        let path = dir.join("steam_switch.log");
        let limit = 16;
        std::fs::write(&path, "x".repeat(32)).expect("seed");

        append_rotating(&path, limit, "[t] nowy wpis").expect("append");

        let rotated = rotated_path(&path);
        assert!(rotated.exists(), "kopia .1 powinna istnieć");
        assert_eq!(std::fs::read_to_string(&rotated).unwrap().len(), 32);
        let current = std::fs::read_to_string(&path).unwrap();
        assert_eq!(current, "[t] nowy wpis\n");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn appends_without_rotation_below_limit() {
        let dir = temp_dir("no_rotate");
        let path = dir.join("remote_art.log");
        append_rotating(&path, MAX_LOG_BYTES, "[1] a").expect("first");
        append_rotating(&path, MAX_LOG_BYTES, "[2] b").expect("second");

        assert!(!rotated_path(&path).exists());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[1] a\n[2] b\n");
        std::fs::remove_dir_all(&dir).ok();
    }
}
