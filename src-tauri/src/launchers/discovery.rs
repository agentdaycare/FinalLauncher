//! Wykrywanie launcherów po źródłach systemowych, bez ręcznie wypisanych ścieżek.
//!
//! Trzy źródła, w kolejności zaufania:
//! 1. klucze `Uninstall` („Aplikacje i funkcje”) — `DisplayName`, `Publisher`,
//!    `InstallLocation`, `DisplayIcon`,
//! 2. `App Paths` (nazwa podklucza = nazwa `.exe`, wartość domyślna = ścieżka),
//! 3. skróty Menu Start (`.lnk` rozwiązywane przez COM `IShellLinkW`).
//!
//! Każdy zwracany plik musi istnieć (`is_file`), a katalog z rejestru jest
//! brany tylko wtedy, gdy naprawdę zawiera oczekiwany `.exe` — inaczej
//! schodzimy do kolejnego kandydata. Ręcznie wypisane ścieżki w `registry.rs`
//! zostają wyłącznie jako fallback.
//!
//! Skan (setki podkluczy rejestru + rozwiązywanie skrótów) jest współdzielony
//! w [`SNAPSHOT`] z TTL, wzorem `uninstall_icons.rs`, żeby `list_launchers`
//! nie chodził po rejestrze szesnaście razy.

use std::ffi::{c_void, OsStr};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::UI::Shell::ShellLink;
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

/// Klucze `App Paths` w tej samej kolejności co [`UNINSTALL_PATHS`].
const APP_PATH_KEYS: &[(HKEY, &str)] = &[
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
    ),
    (
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\App Paths",
    ),
    (
        HKEY_CURRENT_USER,
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths",
    ),
];

/// Jak długo migawka jest ważna. Jeden skan obsługuje wszystkie launchery
/// (`list_launchers` pyta o każdy z osobna), a 60 s wystarcza, żeby świeżo
/// zainstalowany klient pojawił się bez restartu aplikacji.
const SNAPSHOT_TTL: Duration = Duration::from_secs(60);

/// Ile poziomów katalogów Menu Start schodzimy (katalog `Programs` to poziom 1).
const SHORTCUT_DEPTH: usize = 3;

/// `IID_IShellLinkW` — odczyt celu skrótu (`GetPath`).
const IID_ISHELL_LINK_W: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
/// `IID_IPersistFile` — wczytanie pliku `.lnk` do obiektu `ShellLink`.
const IID_PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);
/// `STGM_READ` — `IPersistFile::Load` tylko do odczytu.
const STGM_READ: u32 = 0;
/// Bufor na ścieżkę celu skrótu (znaki UTF-16, z terminatorem).
const LINK_PATH_CHARS: usize = 2048;

/// Wpis „Aplikacji i funkcji” — tylko pola potrzebne do dopasowania.
#[derive(Debug, Clone)]
pub(crate) struct InstallEntry {
    pub display_name: String,
    pub publisher: String,
    pub install_location: Option<PathBuf>,
    pub display_icon: Option<String>,
}

/// Wynik jednego przebiegu po wszystkich źródłach.
#[derive(Clone, Default)]
struct Snapshot {
    uninstall: Vec<InstallEntry>,
    /// `(nazwa podklucza, ścieżka)` z `App Paths`; nazwa to zwykle nazwa `.exe`.
    app_paths: Vec<(String, PathBuf)>,
    /// Cele skrótów Menu Start, które istnieją na dysku.
    shortcuts: Vec<PathBuf>,
}

/// Ostatni skan wraz ze znacznikiem czasu (wzór: `SNAPSHOT` w `uninstall_icons.rs`).
///
/// `Arc`, bo migawka ma ~setki wpisów i skrótów — klon wskaźnika jest tańszy
/// niż kopiowanie wektorów przy każdym z 16 zapytań `list_launchers`.
static SNAPSHOT: Mutex<Option<(Instant, Arc<Snapshot>)>> = Mutex::new(None);

// ── API ──────────────────────────────────────────────────────────────────────

/// Pierwszy katalog instalacji wpisu spełniającego `matches`, który istnieje.
///
/// Część kontraktu discovery — skanery, które potrzebują katalogu, a nie pliku.
#[allow(dead_code)] // świadomie nieużywane przez `registry.rs` (tam liczy się plik)
pub(crate) fn find_install_dir(matches: impl Fn(&InstallEntry) -> bool) -> Option<PathBuf> {
    with_snapshot(|snapshot| {
        snapshot
            .uninstall
            .iter()
            .filter(|entry| matches(entry))
            // Filtr katalogu musi być wewnątrz pętli: wpis bez `InstallLocation`
            // albo z nieistniejącym katalogiem ustępuje kolejnemu kandydatowi,
            // zamiast kończyć wyszukiwanie pustym wynikiem.
            .filter_map(|entry| entry.install_location.as_ref())
            .find(|dir| dir_exists(dir))
            .cloned()
    })
}

/// Plik `.exe` o podanej nazwie wśród wpisów spełniających `matches`:
/// `DisplayIcon` → `App Paths` → skróty Menu Start.
///
/// `DisplayIcon` bierzemy **tylko** z wpisu pasującego do predykatu — inaczej
/// cudzy wpis (np. inny launcher z katalogu `Steam`) podsunąłby swój plik.
/// Kandydat jest zwracany tylko wtedy, gdy istnieje i faktycznie nazywa się
/// `exe_name` (bez rozróżniania wielkości liter).
pub(crate) fn find_exe_named(
    matches: impl Fn(&InstallEntry) -> bool,
    exe_name: &str,
) -> Option<PathBuf> {
    if exe_name.trim().is_empty() {
        return None;
    }
    with_snapshot(|snapshot| exe_named_in(snapshot, &matches, exe_name))
}

/// [`find_exe_named`] na gotowej migawce — testowalne bez prawdziwego rejestru.
fn exe_named_in(
    snapshot: &Snapshot,
    matches: &impl Fn(&InstallEntry) -> bool,
    exe_name: &str,
) -> Option<PathBuf> {
    for entry in snapshot.uninstall.iter().filter(|entry| matches(entry)) {
        if let Some(path) = display_icon_exe(entry, exe_name) {
            return Some(path);
        }
    }
    for (name, path) in &snapshot.app_paths {
        if name.eq_ignore_ascii_case(exe_name) && file_exists(path) && file_name_eq(path, exe_name) {
            return Some(path.clone());
        }
    }
    snapshot
        .shortcuts
        .iter()
        .find(|target| file_name_eq(target, exe_name) && file_exists(target))
        .cloned()
}

/// Plik `exe_name` wewnątrz katalogu instalacji wpisu spełniającego `matches`.
///
/// Iteruje po **wszystkich** pasujących wpisach: katalog bez oczekiwanego `.exe`
/// nie kończy wyszukiwania, tylko ustępuje kolejnemu kandydatowi.
pub(crate) fn find_exe_in_install_dir(
    matches: impl Fn(&InstallEntry) -> bool,
    exe_name: &str,
) -> Option<PathBuf> {
    if exe_name.trim().is_empty() {
        return None;
    }
    with_snapshot(|snapshot| {
        for entry in snapshot.uninstall.iter().filter(|entry| matches(entry)) {
            if let Some(dir) = &entry.install_location {
                let candidate = dir.join(exe_name);
                if file_exists(&candidate) {
                    return Some(candidate);
                }
            }
            if let Some(path) = display_icon_exe(entry, exe_name) {
                return Some(path);
            }
        }
        None
    })
}

// ── Migawka ──────────────────────────────────────────────────────────────────

/// Uruchamia `f` na migawce skanu, odświeżając ją po [`SNAPSHOT_TTL`].
fn with_snapshot<T>(f: impl FnOnce(&Snapshot) -> T) -> T {
    let snapshot = snapshot_arc();
    f(&snapshot)
}

/// Bieżąca migawka: `Arc` z cache albo wynik nowego przebiegu.
///
/// Blokady **nie trzymamy podczas skanu** (double-check): gdy migawka jest
/// przeterminowana, wątek zwalnia mutex, zbiera dane i dopiero potem zapisuje
/// wynik — inaczej jeden wolny odczyt rejestru blokowałby wszystkie wywołania.
/// Zatruty mutex przejmujemy (`into_inner`), żeby pojedynczy panic nie wyłączył
/// detekcji do końca życia procesu.
fn snapshot_arc() -> Arc<Snapshot> {
    {
        let slot = SNAPSHOT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((stamp, snapshot)) = slot.as_ref() {
            if stamp.elapsed() < SNAPSHOT_TTL {
                return Arc::clone(snapshot);
            }
        }
    }

    let scanned = read_snapshot();

    let mut slot = SNAPSHOT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((stamp, snapshot)) = slot.as_ref() {
        // Inny wątek zdążył zapisać świeżą migawkę w czasie naszego skanu.
        if stamp.elapsed() < SNAPSHOT_TTL {
            return Arc::clone(snapshot);
        }
    }
    match scanned {
        Some(snapshot) => {
            let snapshot = Arc::new(snapshot);
            *slot = Some((Instant::now(), Arc::clone(&snapshot)));
            snapshot
        }
        // Rejestr `Uninstall` niedostępny: nie podbijamy znacznika, więc stara
        // migawka zostaje przeterminowana (następne wywołanie spróbuje ponownie)
        // zamiast udawać świeży, pusty wynik przez 60 s.
        None => match slot.as_ref() {
            Some((_, previous)) => Arc::clone(previous),
            None => Arc::new(Snapshot::default()),
        },
    }
}

/// Jeden przebieg po wszystkich źródłach. `None` = skan bezwartościowy
/// (żadnego korzenia `Uninstall` nie udało się odczytać).
fn read_snapshot() -> Option<Snapshot> {
    Some(Snapshot {
        uninstall: read_uninstall()?,
        app_paths: read_app_paths(),
        shortcuts: read_shortcuts(),
    })
}

/// `Uninstall`: pomijamy `SystemComponent=1` i wpisy bez żadnej użytecznej
/// wartości; błędy pojedynczych kluczy ignorujemy, ale gdy **wszystkie** korzenie
/// zawiodą, zwracamy `None` — to nie jest „pusto”, to awaria odczytu.
fn read_uninstall() -> Option<Vec<InstallEntry>> {
    let mut entries = Vec::new();
    let mut opened = 0usize;

    for (hive, path) in UNINSTALL_PATHS {
        let Ok(root) = RegKey::predef(*hive).open_subkey(path) else {
            continue;
        };
        opened += 1;
        for subkey in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&subkey) else {
                continue;
            };
            if key.get_value::<u32, _>("SystemComponent").unwrap_or(0) == 1 {
                continue;
            }
            let display_name = key
                .get_value::<String, _>("DisplayName")
                .unwrap_or_default()
                .trim()
                .to_string();
            let publisher = key
                .get_value::<String, _>("Publisher")
                .unwrap_or_default()
                .trim()
                .to_string();
            let install_location = key
                .get_value::<String, _>("InstallLocation")
                .unwrap_or_default();
            let display_icon = key.get_value::<String, _>("DisplayIcon").unwrap_or_default();

            let install_location = install_dir_from_value(&install_location);
            let display_icon = (!display_icon.trim().is_empty()).then_some(display_icon);
            if display_name.is_empty() && install_location.is_none() && display_icon.is_none() {
                continue;
            }
            entries.push(InstallEntry {
                display_name,
                publisher,
                install_location,
                display_icon,
            });
        }
    }

    (opened > 0).then_some(entries)
}

/// `App Paths`: nazwa podklucza (`EADesktop.exe`) → wartość domyślna (ścieżka).
fn read_app_paths() -> Vec<(String, PathBuf)> {
    let mut paths = Vec::new();

    for (hive, path) in APP_PATH_KEYS {
        let Ok(root) = RegKey::predef(*hive).open_subkey(path) else {
            continue;
        };
        for subkey in root.enum_keys().flatten() {
            let Ok(key) = root.open_subkey(&subkey) else {
                continue;
            };
            let Ok(raw) = key.get_value::<String, _>("") else {
                continue;
            };
            let candidate = expand_env_path(Path::new(raw.trim().trim_matches('"')));
            if file_exists(&candidate) {
                paths.push((subkey, candidate));
            }
        }
    }

    paths
}

/// Skróty Menu Start (użytkownika i wspólne), rekurencyjnie do [`SHORTCUT_DEPTH`].
fn read_shortcuts() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for (var, tail) in [
        ("APPDATA", r"Microsoft\Windows\Start Menu\Programs"),
        ("PROGRAMDATA", r"Microsoft\Windows\Start Menu\Programs"),
    ] {
        let Some(base) = std::env::var_os(var) else {
            continue;
        };
        roots.push(PathBuf::from(base).join(tail));
    }

    let mut links = Vec::new();
    for root in &roots {
        collect_links(root, 1, &mut links);
    }
    if links.is_empty() {
        return Vec::new();
    }

    let Some(_com) = com_init() else {
        return Vec::new();
    };
    links.iter().filter_map(|link| link_target(link)).collect()
}

/// Zbiera pliki `.lnk` z `dir`; `level` to numer poziomu (katalog `Programs` = 1).
fn collect_links(dir: &Path, level: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if level < SHORTCUT_DEPTH {
                collect_links(&path, level + 1, out);
            }
            continue;
        }
        let is_link = path
            .extension()
            .and_then(|ext| ext.to_str())
            .map(|ext| ext.eq_ignore_ascii_case("lnk"))
            .unwrap_or(false);
        if is_link {
            out.push(path);
        }
    }
}

// ── Dopasowanie ──────────────────────────────────────────────────────────────

/// Plik `.exe` wskazany przez `DisplayIcon` wpisu, gdy nazywa się `exe_name`.
///
/// Ikona musi leżeć w katalogu instalacji wpisu — inaczej to najpewniej
/// współdzielony zasób innego programu (np. cudzy `Launcher.exe`).
fn display_icon_exe(entry: &InstallEntry, exe_name: &str) -> Option<PathBuf> {
    let raw = entry.display_icon.as_deref()?;
    let path = expand_env_path(&parse_display_icon_path(raw)?);
    if !file_exists(&path) || !file_name_eq(&path, exe_name) {
        return None;
    }
    match &entry.install_location {
        Some(dir) => is_within(&path, dir).then_some(path),
        None => Some(path),
    }
}

/// Czy ścieżka wskazuje udział sieciowy (`\\serwer\udział`)? Martwy udział
/// potrafi zablokować `is_file`/`is_dir`, więc takich kandydatów nie sprawdzamy
/// wcale. Prefiks `\\?\` (verbatim) to ścieżka lokalna, nie UNC.
fn is_network_path(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let trimmed = raw.trim();
    (trimmed.starts_with(r"\\") && !trimmed.starts_with(r"\\?\")) || trimmed.starts_with("//")
}

/// `is_file` z pominięciem ścieżek sieciowych (patrz [`is_network_path`]).
fn file_exists(path: &Path) -> bool {
    !is_network_path(path) && path.is_file()
}

/// `is_dir` z pominięciem ścieżek sieciowych (patrz [`is_network_path`]).
fn dir_exists(path: &Path) -> bool {
    !is_network_path(path) && path.is_dir()
}

/// `"C:\x\a.exe",0` → `C:\x\a.exe`: zdejmuje cudzysłowy i `,<indeks>`.
fn parse_display_icon_path(raw: &str) -> Option<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let unquoted = match raw.strip_prefix('"') {
        // Koniec ścieżki wyznacza drugi cudzysłów; reszta to `,<indeks>`.
        Some(rest) => match rest.find('"') {
            Some(end) => rest[..end].trim(),
            None => rest.trim(),
        },
        None => raw,
    };
    let path = strip_icon_index(unquoted);
    if path.is_empty() {
        None
    } else {
        Some(PathBuf::from(path))
    }
}

/// Odcina końcowe `,<liczba>` (indeks zasobu ikony), jeśli tam jest.
fn strip_icon_index(raw: &str) -> &str {
    if let Some(comma) = raw.rfind(',') {
        if raw[comma + 1..].trim().parse::<i32>().is_ok() {
            return raw[..comma].trim().trim_matches('"').trim();
        }
    }
    raw.trim()
}

/// Czy nazwa pliku to `exe_name` (bez wielkości liter)?
fn file_name_eq(path: &Path, exe_name: &str) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.eq_ignore_ascii_case(exe_name.trim()))
        .unwrap_or(false)
}

/// Rozwija `%VAR%` w ścieżce; nieznana zmienna zostaje w postaci źródłowej.
fn expand_env_path(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if !raw.contains('%') {
        return path.to_path_buf();
    }

    let mut out = String::with_capacity(raw.len());
    let mut rest: &str = &raw;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let Some(end) = after.find('%') else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let var = &after[..end];
        match std::env::var(var) {
            Ok(value) => out.push_str(&value),
            Err(_) => {
                out.push('%');
                out.push_str(var);
                out.push('%');
            }
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    PathBuf::from(out)
}

/// `InstallLocation` z rejestru: wartość `REG_EXPAND_SZ` może trzymać
/// `%ProgramFiles%`, więc najpierw rozwijamy zmienne, potem normalizujemy.
fn install_dir_from_value(raw: &str) -> Option<PathBuf> {
    let expanded = expand_env_path(Path::new(raw));
    dir_from_value(&expanded.to_string_lossy())
}

/// Wartość `InstallLocation` jako katalog: bez cudzysłowów i końcowych separatorów.
fn dir_from_value(raw: &str) -> Option<PathBuf> {
    let value = raw.trim().trim_matches('"').trim().trim_end_matches(['\\', '/']);
    if value.is_empty() || value.len() == 2 && value.ends_with(':') {
        // Sama nazwa dysku (`C:`) byłaby ścieżką względną — odrzucamy.
        return None;
    }
    Some(PathBuf::from(value))
}

/// Normalizacja ścieżki do porównań: trim, `/` → `\`, bez końcowego separatora,
/// małe litery (Windows jest case-insensitive).
fn normalize_dir(raw: &str) -> String {
    raw.trim()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

/// Czy `path` leży w katalogu `dir`? Prefix z granicą separatora, żeby
/// `…\Gra2` nie pasowało do `…\Gra`.
fn is_within(path: &Path, dir: &Path) -> bool {
    let file = normalize_dir(&path.to_string_lossy());
    let base = normalize_dir(&dir.to_string_lossy());
    if file.is_empty() || base.is_empty() {
        return false;
    }
    file == base || file.starts_with(&format!("{base}\\"))
}

// ── COM: cel skrótu `.lnk` ───────────────────────────────────────────────────

/// Pierwsze cztery sloty vtable `IShellLinkW` (IUnknown + `GetPath`). Prefiks
/// layoutu jest identyczny z oryginałem, więc dalsze sloty nie są potrzebne.
#[repr(C)]
struct ShellLinkVtbl {
    _query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    _add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> i32,
}

/// Pierwsze sześć slotów vtable `IPersistFile` (IUnknown + `GetClassID`,
/// `IsDirty`, `Load`).
#[repr(C)]
struct PersistFileVtbl {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32,
    _add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    _get_class_id: unsafe extern "system" fn(*mut c_void, *mut GUID) -> i32,
    _is_dirty: unsafe extern "system" fn(*mut c_void) -> i32,
    load: unsafe extern "system" fn(*mut c_void, *const u16, u32) -> i32,
}

/// Strażnik pary `CoInitializeEx`/`CoUninitialize` na wątku wywołującym.
struct ComGuard {
    owned: bool,
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.owned {
            // SAFETY: wywołanie na tym samym wątku, na którym zainicjowano COM.
            unsafe { CoUninitialize() };
        }
    }
}

/// Inicjalizuje COM jako STA. `RPC_E_CHANGED_MODE` (wątek już w MTA) nie jest
/// błędem — COM jest wtedy gotowy, tylko nie my go zwalniamy.
fn com_init() -> Option<ComGuard> {
    // SAFETY: brak wskaźników wejściowych; wynik sparowany z `ComGuard`.
    let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    if hr >= 0 {
        Some(ComGuard { owned: true })
    } else if hr == RPC_E_CHANGED_MODE {
        Some(ComGuard { owned: false })
    } else {
        None
    }
}

/// Cel skrótu `.lnk` przez `ShellLink` + `IShellLinkW::GetPath`.
fn link_target(link: &Path) -> Option<PathBuf> {
    let wide = wide_null(link.as_os_str());
    let mut persist: *mut c_void = std::ptr::null_mut();

    // SAFETY: COM zainicjalizowane przez `com_init` na tym wątku. Wskaźniki
    // pochodzą z `CoCreateInstance`/`QueryInterface` i są zwalniane przez
    // `Release`; layout vtable odpowiada prefiksowi deklarowanych struktur.
    unsafe {
        let hr = CoCreateInstance(
            &ShellLink,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_PERSIST_FILE,
            &mut persist,
        );
        if hr < 0 || persist.is_null() {
            return None;
        }

        let persist_vtbl = *(persist as *const *const PersistFileVtbl);
        let hr = ((*persist_vtbl).load)(persist, wide.as_ptr(), STGM_READ);
        if hr < 0 {
            ((*persist_vtbl).release)(persist);
            return None;
        }

        let mut shell_link: *mut c_void = std::ptr::null_mut();
        let hr = ((*persist_vtbl).query_interface)(
            persist,
            &IID_ISHELL_LINK_W,
            &mut shell_link,
        );
        ((*persist_vtbl).release)(persist);
        if hr < 0 || shell_link.is_null() {
            return None;
        }

        let link_vtbl = *(shell_link as *const *const ShellLinkVtbl);
        let mut buffer = [0u16; LINK_PATH_CHARS];
        let hr = ((*link_vtbl).get_path)(
            shell_link,
            buffer.as_mut_ptr(),
            LINK_PATH_CHARS as i32,
            std::ptr::null_mut(),
            0,
        );
        ((*link_vtbl).release)(shell_link);
        if hr < 0 {
            return None;
        }

        let len = buffer.iter().position(|ch| *ch == 0)?;
        let target = PathBuf::from(String::from_utf16_lossy(&buffer[..len]));
        file_exists(&target).then_some(target)
    }
}

/// Ścieżka jako UTF-16 zakończona zerem (format Win32).
fn wide_null(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_icon_drops_index_and_quotes() {
        assert_eq!(
            parse_display_icon_path(r#""C:\Gry\Steam\steam.exe",0"#),
            Some(PathBuf::from(r"C:\Gry\Steam\steam.exe"))
        );
        assert_eq!(
            parse_display_icon_path(r#"C:\Gry\App\gra.exe, -12"#),
            Some(PathBuf::from(r"C:\Gry\App\gra.exe"))
        );
        assert_eq!(
            parse_display_icon_path(r"C:\Gry\App\gra.exe"),
            Some(PathBuf::from(r"C:\Gry\App\gra.exe"))
        );
        // Przecinek w nazwie bez liczby to część ścieżki, nie indeks.
        assert_eq!(
            parse_display_icon_path(r#""C:\Gry\A, b\gra.exe""#),
            Some(PathBuf::from(r"C:\Gry\A, b\gra.exe"))
        );
        assert_eq!(parse_display_icon_path("   "), None);
        assert_eq!(parse_display_icon_path(r#"""""#), None);
    }

    #[test]
    fn path_prefix_respects_separator() {
        assert!(is_within(
            Path::new(r"C:\Gry\Gra\a.exe"),
            Path::new(r"C:\Gry\Gra")
        ));
        assert!(is_within(
            Path::new("c:/gry/gra/a.exe"),
            Path::new(r"C:\Gry\Gra\")
        ));
        assert!(!is_within(
            Path::new(r"C:\Gry\Gra2\a.exe"),
            Path::new(r"C:\Gry\Gra")
        ));
        assert!(!is_within(
            Path::new(r"C:\GryGra\a.exe"),
            Path::new(r"C:\Gry")
        ));
        assert!(!is_within(Path::new(r"C:\Gry\a.exe"), Path::new("  ")));
    }

    #[test]
    fn file_name_comparison_ignores_case() {
        assert!(file_name_eq(Path::new(r"C:\A\EADesktop.EXE"), "EADesktop.exe"));
        assert!(file_name_eq(Path::new(r"C:\A\wgc.exe"), " wgc.exe "));
        assert!(!file_name_eq(Path::new(r"C:\A\EADesktop.exe"), "EADesktop"));
        assert!(!file_name_eq(Path::new(r"C:\"), "A"));
    }

    #[test]
    fn env_vars_in_icon_path_are_expanded() {
        std::env::set_var("FINALLAUNCHER_DISCOVERY_TEST", r"C:\Test");
        assert_eq!(
            expand_env_path(Path::new(r"%FINALLAUNCHER_DISCOVERY_TEST%\app.exe")),
            PathBuf::from(r"C:\Test\app.exe")
        );
        assert_eq!(
            expand_env_path(Path::new(r"%FINALLAUNCHER_BRAK_TAKIEJ%\a.exe")),
            PathBuf::from(r"%FINALLAUNCHER_BRAK_TAKIEJ%\a.exe")
        );
        assert_eq!(
            expand_env_path(Path::new(r"C:\Bez\a.exe")),
            PathBuf::from(r"C:\Bez\a.exe")
        );
        assert_eq!(
            expand_env_path(Path::new(r"C:\Ostatni\%")),
            PathBuf::from(r"C:\Ostatni\%")
        );
    }

    #[test]
    fn install_location_value_is_cleaned() {
        assert_eq!(
            dir_from_value(r#""C:\Gry\App\"#),
            Some(PathBuf::from(r"C:\Gry\App"))
        );
        assert_eq!(dir_from_value("   "), None);
        assert_eq!(dir_from_value("C:"), None);
    }

    /// `InstallLocation` typu `REG_EXPAND_SZ` trzyma `%ProgramFiles%` — bez
    /// rozwinięcia katalog nigdy by nie istniał i `.exe` nie zostałby znaleziony.
    #[test]
    fn install_location_with_env_var_is_expanded() {
        std::env::set_var("FINALLAUNCHER_INSTALL_TEST", r"C:\Program Files\TestGry");
        assert_eq!(
            install_dir_from_value(r"%FINALLAUNCHER_INSTALL_TEST%\Klient\"),
            Some(PathBuf::from(r"C:\Program Files\TestGry\Klient"))
        );
        assert_eq!(
            install_dir_from_value("   "),
            None,
            "pusta wartość to nadal brak katalogu"
        );
    }

    /// Ścieżki sieciowe są pomijane, zanim trafią do `is_file`/`is_dir`.
    #[test]
    fn network_paths_are_detected() {
        assert!(is_network_path(Path::new(r"\\serwer\udzial\gra.exe")));
        assert!(is_network_path(Path::new(r"\\serwer\udzial")));
        assert!(!is_network_path(Path::new(r"C:\Gry\gra.exe")));
        assert!(!is_network_path(Path::new(r"\\?\C:\Gry\gra.exe")));
        assert!(!file_exists(Path::new(r"\\serwer\udzial\gra.exe")));
    }

    /// `find_exe_named`/`exe_named_in` bierze `DisplayIcon` tylko z wpisu
    /// pasującego do predykatu — cudzy wpis z tym samym `steam.exe` nie może
    /// wygrać.
    #[test]
    fn exe_named_ignores_entries_outside_predicate() {
        let root = std::env::temp_dir().join(format!(
            "final_launcher_discovery_{}",
            std::process::id()
        ));
        let own_dir = root.join("Valve");
        let other_dir = root.join("Inny");
        for dir in [&own_dir, &other_dir] {
            std::fs::create_dir_all(dir).expect("katalog testowy");
            std::fs::write(dir.join("steam.exe"), b"x").expect("plik testowy");
        }
        let own_exe = own_dir.join("steam.exe");
        let other_exe = other_dir.join("steam.exe");

        let snapshot = Snapshot {
            uninstall: vec![
                InstallEntry {
                    display_name: "Cudzy program".to_string(),
                    publisher: "Inny Wydawca".to_string(),
                    install_location: Some(other_dir.clone()),
                    display_icon: Some(format!(r#""{}",0"#, other_exe.display())),
                },
                InstallEntry {
                    display_name: "Steam".to_string(),
                    publisher: "Valve".to_string(),
                    install_location: Some(own_dir.clone()),
                    display_icon: Some(format!(r#""{}",0"#, own_exe.display())),
                },
            ],
            app_paths: Vec::new(),
            shortcuts: Vec::new(),
        };

        let is_valve = |entry: &InstallEntry| entry.publisher.eq_ignore_ascii_case("valve");
        assert_eq!(exe_named_in(&snapshot, &is_valve, "steam.exe"), Some(own_exe));
        assert_eq!(
            exe_named_in(&snapshot, &|_: &InstallEntry| false, "steam.exe"),
            None,
            "bez pasującego wpisu nie wolno brać pliku cudzego wydawcy"
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
