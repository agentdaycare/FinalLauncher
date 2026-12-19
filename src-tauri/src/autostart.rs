//! Autostart aplikacji w rejestrze Windows.
//!
//! Wpis jest trzymany w `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`
//! pod nazwą wartości `FinalLauncher` (REG_SZ). Rejestr jest **źródłem prawdy**:
//! `is_enabled()` sprawdza wyłącznie obecność wartości w kluczu Run. Config
//! (`widget_config.json`, pole `autostart`) jest jedynie kopią stanu, zapisywaną
//! przez `set_enabled` dla spójności z UI.
//!
//! Wszystkie operacje są idempotentne (usunięcie nieistniejącej wartości to
//! sukces) i zwracają polskie komunikaty błędów — bez `unwrap()`/`expect()`.
//!
//! **Build dev nie zapisuje klucza Run** ([`is_dev_build`]): debug czyta frontend
//! z `devUrl`, więc wpis z `target\debug` dawał po restarcie puste okno. Dev może
//! tylko wyłączać autostart (czyścić wpis); włączanie wymaga builda release.

use std::path::Path;

use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

/// Klucz rejestru, w którym trzymany jest wpis autostartu (HKCU Run).
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Nazwa wartości REG_SZ w kluczu Run.
const VALUE_NAME: &str = "FinalLauncher";
/// Nazwa pliku wykonywalnego Tauri — po niej rozpoznajemy własny wpis autostartu
/// (starsza aplikacja Python używała tej samej nazwy wartości w rejestrze).
const EXE_NAME: &str = "finallauncher.exe";

/// `true` w buildzie dev (`npm run tauri dev`, `cargo build` bez `--release`).
///
/// Taki build czyta frontend z `build.devUrl` (`http://localhost:1420`), więc wpis
/// w kluczu Run utworzony z niego **nie uruchomi aplikacji** po restarcie (puste
/// okno bez Vite). Dlatego build dev nigdy nie zapisuje klucza Run; wyłączać
/// (czyli czyścić) wpis może — to jedyna bezpieczna operacja z dev.
fn is_dev_build() -> bool {
    cfg!(debug_assertions)
}

/// Komunikat dla UI, gdy build dev próbuje włączyć autostart.
const DEV_BUILD_MESSAGE: &str =
    "Autostart ustawia się z wersji release — build dev nie ma wbudowanego interfejsu.";

/// Zwraca `true`, gdy wartość `FinalLauncher` istnieje w kluczu Run **i**
/// wskazuje plik `finallauncher.exe` (rejestr jest źródłem prawdy).
///
/// Sprawdzamy treść, bo starsza wersja aplikacji (Python) używała tej samej
/// nazwy wartości — sam wpis nie znaczy jeszcze, że to my.
pub fn is_enabled() -> bool {
    match open_run_key(KEY_QUERY_VALUE) {
        Ok(hkey) => {
            let command = query_value_string(hkey).unwrap_or(None);
            unsafe {
                RegCloseKey(hkey);
            }
            command
                .map(|cmd| cmd.to_lowercase().contains(EXE_NAME))
                .unwrap_or(false)
        }
        Err(e) => {
            log::error!("[autostart] Nie udało się sprawdzić autostartu: {e}");
            false
        }
    }
}

/// Włącza lub wyłącza autostart.
///
/// - `true`  → tworzy (nadpisuje) wartość REG_SZ z komendą uruchomienia:
///   `"<pełna ścieżka current_exe>" --dock` albo `--app` zależnie od bieżącego
///   trybu startu (`start_as_widget` z configu, ten sam odczyt co
///   `widget_config::read_start_as_widget`). W buildzie dev to **błąd** (patrz
///   [`is_dev_build`]) — dev nie ma wbudowanego frontendu, więc taki wpis byłby zepsuty.
/// - `false` → usuwa wartość z klucza Run (usunięcie nieistniejącej = sukces).
///   Dozwolone także z dev — czyszczenie zawsze jest bezpieczne.
///
/// W obu przypadkach zapisuje `autostart: true/false` w configu jako kopię
/// stanu. Rejestr pozostaje źródłem prawdy.
pub fn set_enabled(enabled: bool) -> Result<(), String> {
    if enabled && is_dev_build() {
        return Err(DEV_BUILD_MESSAGE.to_string());
    }
    if enabled {
        write_run_command()?;
    } else {
        delete_run_value()?;
    }

    crate::config::set_config(serde_json::json!({ "autostart": enabled }))?;
    Ok(())
}

/// Odświeża wpis autostartu: bieżąca ścieżka `current_exe` + flaga trybu startu
/// (`--dock`/`--app` z `start_as_widget`).
///
/// Wołane po zmianie trybu startu (`set_start_mode`) i przy starcie aplikacji —
/// bez tego w rejestrze zostaje komenda z poprzedniej instalacji (inna ścieżka
/// exe) albo ze starego trybu. Działa **wyłącznie** gdy autostart jest włączony
/// (wartość naszego exe istnieje w kluczu Run); przy wyłączonym nic nie tworzy,
/// więc zachowanie "brak wpisu" zostaje. Idempotentne.
///
/// W buildzie dev to **no-op**: dev odpala się z `target\debug`, a wpis z taką
/// ścieżką nie wstanie bez Vite. Bez tego każde uruchomienie dev „naprawiało”
/// poprawny wpis release na ścieżkę dev (objaw: puste okno po logowaniu).
pub fn refresh_if_enabled() -> Result<(), String> {
    if is_dev_build() || !is_enabled() {
        return Ok(());
    }
    write_run_command()
}

/// Zapisuje do klucza Run komendę z bieżącego `current_exe` i trybu startu.
fn write_run_command() -> Result<(), String> {
    let exe =
        std::env::current_exe().map_err(|e| format!("Nie udało się pobrać ścieżki aplikacji: {e}"))?;
    let dock = crate::config::get_config()
        .get("start_as_widget")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    set_run_value(&command_line(&exe, dock))
}

/// Buduje komendę uruchomienia: ścieżka exe w cudzysłowach + ` --dock`/` --app`.
///
/// Cudzysłowy chronią ścieżki zawierające spacje. Czysta funkcja — testowalna
/// bez dotykania rejestru.
fn command_line(exe: &Path, dock: bool) -> String {
    let arg = if dock { " --dock" } else { " --app" };
    format!("\"{}\"{arg}", exe.display())
}

/// Konwertuje tekst do zakończonego NUL bufora UTF-16 (format wymagany przez
/// `Reg*W`).
fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Otwiera klucz Run z żądanym dostępem; zwraca uchwyt lub komunikat błędu.
fn open_run_key(access: u32) -> Result<HKEY, String> {
    let subkey = to_wide(RUN_KEY);
    let mut hkey: HKEY = std::ptr::null_mut();
    let ret = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, access, &mut hkey) };
    if ret != ERROR_SUCCESS {
        return Err(format!(
            "Nie udało się otworzyć klucza rejestru '{RUN_KEY}' (kod Win32: {ret})"
        ));
    }
    Ok(hkey)
}

/// Odczytuje treść wartości `VALUE_NAME` jako `String` (REG_SZ, UTF-16).
/// Brak wartości → `Ok(None)`.
fn query_value_string(hkey: HKEY) -> Result<Option<String>, String> {
    let name = to_wide(VALUE_NAME);
    let mut data_size: u32 = 0;
    let ret = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut data_size,
        )
    };
    match ret {
        ERROR_SUCCESS => {}
        ERROR_FILE_NOT_FOUND => return Ok(None),
        other => {
            return Err(format!(
                "Nie udało się odczytać wartości '{VALUE_NAME}' z rejestru (kod Win32: {other})"
            ))
        }
    }

    // Bufor w jednostkach u16 (data_size jest w bajtach) + zapas na NUL.
    let mut buf: Vec<u16> = vec![0; (data_size as usize / 2) + 2];
    let mut size = (buf.len() * 2) as u32;
    let ret = unsafe {
        RegQueryValueExW(
            hkey,
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null_mut(),
            buf.as_mut_ptr() as *mut u8,
            &mut size,
        )
    };
    if ret != ERROR_SUCCESS {
        return Err(format!(
            "Nie udało się odczytać wartości '{VALUE_NAME}' z rejestru (kod Win32: {ret})"
        ));
    }
    let len = (size as usize / 2).min(buf.len());
    let text = String::from_utf16_lossy(&buf[..len]);
    Ok(Some(text.trim_end_matches('\0').to_string()))
}

/// Tworzy/nadpisuje wartość REG_SZ `VALUE_NAME` podaną komendą.
fn set_run_value(command: &str) -> Result<(), String> {
    let hkey = open_run_key(KEY_SET_VALUE)?;
    let name = to_wide(VALUE_NAME);
    let value = to_wide(command);
    // Długość w bajtach obejmuje końcowy NUL (to_wide go dokleja).
    let byte_len = (value.len() * std::mem::size_of::<u16>()) as u32;
    let ret = unsafe {
        RegSetValueExW(
            hkey,
            name.as_ptr(),
            0,
            REG_SZ,
            value.as_ptr() as *const u8,
            byte_len,
        )
    };
    unsafe {
        RegCloseKey(hkey);
    }
    if ret != ERROR_SUCCESS {
        return Err(format!(
            "Nie udało się zapisać wartości '{VALUE_NAME}' w rejestrze (kod Win32: {ret})"
        ));
    }
    Ok(())
}

/// Usuwa wartość `VALUE_NAME` z klucza Run (brak wartości = sukces).
fn delete_run_value() -> Result<(), String> {
    let hkey = open_run_key(KEY_SET_VALUE)?;
    let name = to_wide(VALUE_NAME);
    let ret = unsafe { RegDeleteValueW(hkey, name.as_ptr()) };
    unsafe {
        RegCloseKey(hkey);
    }
    match ret {
        ERROR_SUCCESS | ERROR_FILE_NOT_FOUND => Ok(()),
        other => Err(format!(
            "Nie udało się usunąć wartości '{VALUE_NAME}' z rejestru (kod Win32: {other})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::{command_line, EXE_NAME};
    use std::path::Path;

    /// Ta sama logika rozpoznawania własnego wpisu co w `is_enabled`.
    fn is_ours(command: &str) -> bool {
        command.to_lowercase().contains(EXE_NAME)
    }

    #[test]
    fn legacy_python_entry_is_not_ours() {
        let cmd = r#""C:\Users\Example\AppData\Local\Programs\Python\Python312\pythonw.exe" "C:\Users\Example\Desktop\multi_launcher_manager.pyw" --widget"#;
        assert!(
            !is_ours(cmd),
            "wpis starej aplikacji nie może być uznany za nasz"
        );
    }

    #[test]
    fn own_entry_is_ours_even_with_uppercase() {
        let cmd = r#""C:\Apps\FinalLauncher.EXE" --dock"#;
        assert!(is_ours(cmd));
    }

    #[test]
    fn command_line_quotes_path_and_ends_with_dock() {
        let exe = Path::new(r"C:\Program Files\FinalLauncher\finallauncher.exe");
        let cmd = command_line(exe, true);
        assert!(
            cmd.starts_with('"'),
            "ścieżka ma zaczynać się cudzysłowem: {cmd}"
        );
        assert!(
            cmd.contains(r"C:\Program Files\FinalLauncher\finallauncher.exe"),
            "ścieżka ma być zawarta w komendzie: {cmd}"
        );
        assert!(
            cmd.ends_with(" --dock"),
            "komenda ma kończyć się --dock: {cmd}"
        );
    }

    #[test]
    fn command_line_app_mode_ends_with_app() {
        let cmd = command_line(Path::new(r"C:\finallauncher.exe"), false);
        assert!(
            cmd.ends_with(" --app"),
            "komenda ma kończyć się --app: {cmd}"
        );
    }

    #[test]
    fn command_line_wraps_plain_path_in_quotes() {
        let cmd = command_line(Path::new(r"C:\finallauncher.exe"), false);
        assert_eq!(cmd, "\"C:\\finallauncher.exe\" --app");
    }
}
