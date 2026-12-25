//! Trwały config (`widget_config.json`) oraz stan biblioteki (`library.json`).
//!
//! Wszystkie pliki leżą w katalogu danych aplikacji: `%LOCALAPPDATA%\FinalLauncher\`
//! (brak `LOCALAPPDATA` → `%TEMP%\FinalLauncher`, testy → `FINALLAUNCHER_DATA_DIR`).
//! Klucz API nie może leżeć w repozytorium ani obok `.exe` (Program Files bywa
//! niezapisywalny), dlatego jedynym miejscem zapisu jest ten katalog.
//!
//! Jednorazowa migracja: gdy plik w katalogu danych nie istnieje, a leży obok
//! `.exe` (produkcja) lub w katalogu głównym repozytorium (`CARGO_MANIFEST_DIR/..`),
//! jego treść jest kopiowana do katalogu danych, a stary plik przemianowywany na
//! `<nazwa>.migrated` — dzięki temu żadne źródło nie zostaje aktywne.
//!
//! Wszystkie zapisy są atomowe (plik `.tmp` + `rename`) i idempotentne.
//! Błędy I/O nigdy nie zostawiają częściowo zapisanego pliku ani nie panikują.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};

/// Własna gra dodana przez użytkownika (nie pochodząca ze skanera platform).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CustomGame {
    /// Identyfikator w formacie `"custom:<uuid4>"`.
    pub id: String,
    /// Wyświetlana nazwa gry.
    pub name: String,
    /// Ścieżka do pliku wykonywalnego.
    pub exe_path: String,
    /// Platforma (domyślnie `"other"`).
    pub platform: String,
    /// Ikona (data URL albo ścieżka).
    pub icon: Option<String>,
    /// Banner (data URL albo ścieżka).
    pub banner: Option<String>,
    /// Kolor akcentujący.
    pub color: Option<String>,
    /// Data dodania (ms epoch).
    pub added_at: u64,
    /// `true`, gdy ścieżka `exe_path` pochodzi z zaimportowanego profilu
    /// (`.flprofile`) i nie istnieje na tej maszynie — UI prosi o wskazanie pliku.
    /// `None` = stan normalny; pole nie trafia do `library.json`, gdy puste.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_repair: Option<bool>,
}

/// Bieżąca wersja schematu `library.json`.
///
/// Podnoszona **razem** z nowym krokiem w [`migrate_library`]; pliki bez pola
/// `schema_version` czytają się jako [`LEGACY_LIBRARY_SCHEMA`] i są migrowane
/// przy odczycie.
pub const CURRENT_LIBRARY_SCHEMA: u32 = 1;

/// Wersja plików sprzed pola `schema_version` (stare `library.json`).
pub const LEGACY_LIBRARY_SCHEMA: u32 = 0;

/// Stan biblioteki: ulubione, ukryte, przypięte, własne gry i statystyki.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    /// Wersja schematu pliku. Brak pola w starym `library.json` →
    /// [`LEGACY_LIBRARY_SCHEMA`], a [`migrate_library`] podnosi ją do
    /// [`CURRENT_LIBRARY_SCHEMA`]. Zapis zawsze wymusza wersję bieżącą.
    pub schema_version: u32,
    /// Identyfikatory gier oznaczonych jako ulubione.
    pub favorites: Vec<String>,
    /// Identyfikatory gier ukrytych.
    pub hidden: Vec<String>,
    /// Identyfikatory gier przypiętych.
    pub pinned: Vec<String>,
    /// Gry dodane ręcznie przez użytkownika.
    pub custom_games: Vec<CustomGame>,
    /// Mapa: identyfikator gry → czas ostatniego uruchomienia (ms epoch).
    pub last_played: std::collections::BTreeMap<String, u64>,
    /// Tryb sortowania: `"name_asc"` | `"name_desc"` | `"last_played"` | `"platform"` | `"date_added"`.
    pub sort_mode: String,
    /// Własne okładki gier: klucz `"{platform}:{id}"` → absolutna ścieżka do pliku obrazka.
    pub covers: std::collections::HashMap<String, String>,
    /// Własne grafiki gier (hero/logo/header/icon): klucz `"{platform}:{id}"`
    /// → mapa rodzaj grafiki (`"hero"`, `"logo"`, …) → absolutna ścieżka.
    /// Brak pola w starym `library.json` → mapa pusta (bez migracji).
    #[serde(default)]
    pub art: std::collections::HashMap<String, std::collections::HashMap<String, String>>,
    /// Ręcznie przypisane konta Steam: klucz = identyfikator gry podawany do
    /// `launch_game` (bez prefiksu platformy) → `AccountName` z `loginusers.vdf`.
    /// Wpis ma pierwszeństwo przed heurystyką `LastOwner` przy starcie gry ze Steam.
    /// Brak pola w starym `library.json` → mapa pusta (bez migracji).
    #[serde(default)]
    pub accounts: std::collections::HashMap<String, String>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            schema_version: LEGACY_LIBRARY_SCHEMA,
            favorites: Vec::new(),
            hidden: Vec::new(),
            pinned: Vec::new(),
            custom_games: Vec::new(),
            last_played: std::collections::BTreeMap::new(),
            sort_mode: "name_asc".to_string(),
            covers: std::collections::HashMap::new(),
            art: std::collections::HashMap::new(),
            accounts: std::collections::HashMap::new(),
        }
    }
}

/// Nazwa katalogu danych aplikacji (w `%LOCALAPPDATA%` lub `%TEMP%`).
const DATA_DIR_NAME: &str = "FinalLauncher";

/// Zmienna środowiskowa nadpisująca katalog danych (testy, przenośna instalacja).
const DATA_DIR_ENV: &str = "FINALLAUNCHER_DATA_DIR";

/// Katalog danych aplikacji.
///
/// Priorytet: `FINALLAUNCHER_DATA_DIR` (jeśli niepusty) → `%LOCALAPPDATA%\FinalLauncher`
/// → `%TEMP%\FinalLauncher`. Katalog **nie** jest tu tworzony — robi to pierwszy
/// zapis ([`write_atomic`]); sam odczyt nie zostawia śmieci na dysku.
pub(crate) fn data_dir() -> PathBuf {
    let env_dir = std::env::var_os(DATA_DIR_ENV).filter(|v| !v.is_empty());
    if let Some(dir) = env_dir {
        return PathBuf::from(dir);
    }
    match std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        Some(base) => PathBuf::from(base).join(DATA_DIR_NAME),
        None => std::env::temp_dir().join(DATA_DIR_NAME),
    }
}

/// Serializuje testy modyfikujące globalny `FINALLAUNCHER_DATA_DIR`.
///
/// Współdzielony przez wszystkie moduły testowe — bez niego testy `icons`
/// widzą katalog ustawiony przez testy `config`.
#[cfg(test)]
pub(crate) static ENV_LOCK: Mutex<()> = Mutex::new(());

/// Ustawia `FINALLAUNCHER_DATA_DIR` na `dir` na czas `f`, po czym przywraca
/// poprzednią wartość (albo usuwa zmienną). Trzyma [`ENV_LOCK`], więc żaden
/// inny test nie zobaczy katalogu tymczasowego.
#[cfg(test)]
pub(crate) fn with_data_dir<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    /// Przywraca poprzednią wartość zmiennej, także przy panice `f`.
    struct Restore(Option<std::ffi::OsString>);

    impl Drop for Restore {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => std::env::set_var(DATA_DIR_ENV, value),
                None => std::env::remove_var(DATA_DIR_ENV),
            }
        }
    }

    // Zatruty mutex (panika innego testu) nie może wywalać kolejnych testów.
    let _lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let restore = Restore(std::env::var_os(DATA_DIR_ENV));
    std::env::set_var(DATA_DIR_ENV, dir);
    let result = f();
    drop(restore);
    result
}

/// Katalog pliku wykonywalnego (pierwsze źródło migracji, produkcja).
fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// Katalog główny repozytorium (drugie źródło migracji, development).
fn repo_dir() -> Option<PathBuf> {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
}

/// Stare lokalizacje pliku, w kolejności sprawdzania: katalog `.exe`, potem repo.
fn legacy_sources(file_name: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = exe_dir() {
        out.push(dir.join(file_name));
    }
    if let Some(dir) = repo_dir() {
        let candidate = dir.join(file_name);
        if !out.contains(&candidate) {
            out.push(candidate);
        }
    }
    out
}

/// Nazwa pliku-po-migracji: `<nazwa>.migrated` (stary plik przestaje być aktywny).
fn migrated_name(file_name: &str) -> String {
    format!("{file_name}.migrated")
}

/// Jednorazowa migracja jednego pliku z podanych źródeł do `dest`.
///
/// Idempotentna: gdy `dest` już istnieje, nic nie robi. Błąd odczytu/zapisu jest
/// logowany i nie przerywa działania aplikacji. Po udanym zapisie źródło jest
/// przemianowywane na `<nazwa>.migrated`, żeby dev nie czytał nieświeżego stanu.
fn migrate_file_from(file_name: &str, dest: &Path, sources: &[PathBuf]) {
    if dest.exists() {
        return;
    }

    for source in sources {
        if !source.is_file() || source == dest {
            continue;
        }

        let content = match std::fs::read_to_string(source) {
            Ok(content) => content,
            Err(e) => {
                log::error!(
                    "[config] Nie udało się odczytać {} do migracji: {e}",
                    source.display()
                );
                continue;
            }
        };

        if let Err(e) = write_atomic(dest, &content) {
            log::error!(
                "[config] Nie udało się przenieść {} do {}: {e}",
                source.display(),
                dest.display()
            );
            continue;
        }

        // Bezpieczne wycofanie starego pliku: `rename` na `<nazwa>.migrated`.
        // Windows nie nadpisuje przy `rename`, więc najpierw usuwamy poprzedni
        // artefakt; gdy i to zawiedzie, usuwamy źródło, by nie było dwóch
        // aktywnych kopii configu.
        let retired = source.with_file_name(migrated_name(file_name));
        if std::fs::rename(source, &retired).is_err() {
            let _ = std::fs::remove_file(&retired);
            if let Err(e) = std::fs::rename(source, &retired) {
                log::error!(
                    "[config] Nie udało się oznaczyć {} jako {}: {e}",
                    source.display(),
                    retired.display()
                );
                if let Err(e) = std::fs::remove_file(source) {
                    log::error!(
                        "[config] Nie udało się usunąć starego pliku {}: {e}",
                        source.display()
                    );
                }
            }
        }

        return;
    }
}

/// Ścieżka pliku w katalogu danych z jednorazową migracją ze starych lokalizacji.
///
/// Migracja jest pomijana, gdy ustawiono [`DATA_DIR_ENV`] — nadpisanie ma
/// pierwszeństwo przed wszystkim (testy nie ruszają prawdziwego configu).
fn data_file_path(file_name: &str) -> PathBuf {
    let dest = data_dir().join(file_name);
    if std::env::var_os(DATA_DIR_ENV).is_none() {
        migrate_file_from(file_name, &dest, &legacy_sources(file_name));
    }
    dest
}

/// Ścieżka do `widget_config.json` — zawsze w katalogu danych aplikacji.
pub(crate) fn config_file_path() -> PathBuf {
    data_file_path("widget_config.json")
}

/// Ścieżka do `library.json` — zawsze w katalogu danych aplikacji.
pub(crate) fn library_file_path() -> PathBuf {
    data_file_path("library.json")
}

/// Ścieżka pliku pomocniczego w katalogu danych
/// (np. `remote_art_negative.json`). Katalog jest tworzony przy zapisie.
pub fn sidecar_path(file_name: &str) -> PathBuf {
    data_file_path(file_name)
}

/// Ścieżka kopii uszkodzonego pliku: `<pełna nazwa>.corrupt`
/// (np. `widget_config.json.corrupt`).
fn corrupt_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    path.with_file_name(format!("{name}.corrupt"))
}

/// Kopiuje uszkodzony plik do `<nazwa>.corrupt` (nadpisując poprzednią kopię),
/// żeby diagnostyka nie przepadła przy kolejnym zapisie. Błąd kopiowania jest
/// tylko logowany — oryginalny problem ma pierwszeństwo.
fn quarantine_corrupt(path: &Path) {
    let backup = corrupt_path(path);
    if let Err(e) = std::fs::copy(path, &backup) {
        log::error!(
            "[config] Nie udało się zachować kopii uszkodzonego pliku {}: {e}",
            backup.display()
        );
    }
}

/// Odczyt tekstu: `Ok(None)` tylko gdy pliku nie ma. Inne błędy I/O kończą się
/// kwarantanną pliku i błędem — ciche `{}` skasowałoby dane przy następnym zapisie.
fn read_text_checked(path: &Path) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(content) => Ok(Some(content)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => {
            log::error!("[config] Nie udało się odczytać {}: {e}", path.display());
            quarantine_corrupt(path);
            Err(format!("Nie można odczytać pliku '{}': {e}", path.display()))
        }
    }
}

/// Odczytuje dokument JSON. Brak pliku → `{}`. Błąd I/O lub parsowania →
/// kopia `<nazwa>.corrupt` obok i propagacja błędu.
fn read_json_value(path: &Path) -> Result<serde_json::Value, String> {
    let Some(content) = read_text_checked(path)? else {
        return Ok(serde_json::Value::Object(Default::default()));
    };
    serde_json::from_str(&content).map_err(|e| {
        log::error!("[config] Nie udało się sparsować {}: {e}", path.display());
        quarantine_corrupt(path);
        format!(
            "Uszkodzony plik '{}' (kopia zapisana jako '{}'): {e}",
            path.display(),
            corrupt_path(path).display()
        )
    })
}

/// Zwraca wartość pojedynczego klucza z `widget_config.json` (klucze płaskie).
/// Brak pliku, błąd parsowania lub brak klucza → `None`.
pub fn config_value(key: &str) -> Option<serde_json::Value> {
    let root = read_json_value(&config_file_path()).ok()?;
    root.get(key).cloned()
}

/// Klucz configu z limitem rozmiaru pliku grafiki (bajty).
pub const ART_MAX_BYTES_KEY: &str = "art_max_bytes";
/// Domyślny limit rozmiaru pliku grafiki: 20 MB.
pub const DEFAULT_ART_MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Limit rozmiaru pliku grafiki z `widget_config.json`.
/// Brak klucza, `0`, liczba ujemna lub inny typ → [`DEFAULT_ART_MAX_BYTES`].
pub fn art_max_bytes() -> u64 {
    match config_value(ART_MAX_BYTES_KEY)
        .as_ref()
        .and_then(serde_json::Value::as_u64)
    {
        Some(value) if value > 0 => value,
        _ => DEFAULT_ART_MAX_BYTES,
    }
}

/// Klucz configu ze zgodą użytkownika na źródła sieciowe grafiki.
pub const ART_WEB_SOURCES_KEY: &str = "art_web_sources";

/// Czy źródła sieciowe grafiki są włączone.
///
/// Wyłącznie jawne `true` (bool) włącza funkcję: brak klucza, `false`, `"true"`,
/// `1` lub inny typ → `false` (spójnie z odczytem bool w `src/lib/settings.ts`).
pub fn art_web_sources_enabled() -> bool {
    config_value(ART_WEB_SOURCES_KEY)
        .as_ref()
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false)
}

/// Migruje bibliotekę do [`CURRENT_LIBRARY_SCHEMA`] krok po kroku.
///
/// Idempotentna: biblioteka już w bieżącej (lub nowszej) wersji zostaje
/// nietknięta. Każdy krok to jedno przejście `version → version + 1`; dziś
/// istnieje tylko krok `0 → 1` (no-op — pole wersji dopiero powstaje), więc
/// kolejne migracje dopisujemy jako nowe gałęzie `match`.
///
/// Wynik migracji jest logowany (`info`), a nie zapisywany: zapis robi
/// [`write_library`] po stronie wołającego (odczyt nigdy nie pisze na dysk).
fn migrate_library(lib: &mut Library) {
    let from = lib.schema_version;
    if from > CURRENT_LIBRARY_SCHEMA {
        // Plik z nowszej wersji aplikacji: nie cofamy schematu (utrata danych),
        // tylko zostawiamy go bez zmian i sygnalizujemy w logu.
        log::warn!(
            "[config] library.json ma schemat {from}, nowszy niż obsługiwany {CURRENT_LIBRARY_SCHEMA} — zostawiam bez zmian"
        );
        return;
    }

    while lib.schema_version < CURRENT_LIBRARY_SCHEMA {
        let step_from = lib.schema_version;
        match step_from {
            LEGACY_LIBRARY_SCHEMA => {
                // 0 → 1: plik sprzed pola `schema_version`. Brak realnych zmian
                // danych (wszystkie pola mają `serde(default)`); krok istnieje,
                // by przyszłe migracje miały od czego zacząć.
            }
            other => {
                // Brak zdefiniowanego kroku dla tej wersji — nie zgadujemy,
                // tylko przeskakujemy do bieżącej i kończymy pętlę.
                log::warn!(
                    "[config] Brak kroku migracji library.json z wersji {other} — ustawiam {CURRENT_LIBRARY_SCHEMA}"
                );
                lib.schema_version = CURRENT_LIBRARY_SCHEMA;
                continue;
            }
        }
        lib.schema_version = step_from + 1;
    }

    if from < lib.schema_version {
        log::info!(
            "[config] Zmigrowano schemat library.json: {from} → {}",
            lib.schema_version
        );
    }
}

/// Odczytuje bibliotekę; brak pliku → domyślna. Błąd I/O lub parsowania →
/// kopia `<nazwa>.corrupt` obok i propagacja błędu.
///
/// Wczytana biblioteka przechodzi [`migrate_library`] (w pamięci); brak pliku
/// daje od razu wersję bieżącą, żeby odczyt nie logował migracji przy każdym
/// starcie bez `library.json`.
pub(crate) fn read_library(path: &Path) -> Result<Library, String> {
    let Some(content) = read_text_checked(path)? else {
        return Ok(Library {
            schema_version: CURRENT_LIBRARY_SCHEMA,
            ..Library::default()
        });
    };
    let mut lib: Library = serde_json::from_str(&content).map_err(|e| {
        log::error!("[config] Nie udało się sparsować {}: {e}", path.display());
        quarantine_corrupt(path);
        format!(
            "Uszkodzony plik '{}' (kopia zapisana jako '{}'): {e}",
            path.display(),
            corrupt_path(path).display()
        )
    })?;
    migrate_library(&mut lib);
    Ok(lib)
}

/// Rekurencyjnie scala `patch` do `target`: obiekty łączy klucz po kluczu,
/// skalary, tablice i `null` nadpisują wartość docelową.
fn deep_merge(target: &mut serde_json::Value, patch: serde_json::Value) {
    match (target, patch) {
        (serde_json::Value::Object(dst), serde_json::Value::Object(src)) => {
            for (key, value) in src {
                match dst.get_mut(&key) {
                    Some(existing) => deep_merge(existing, value),
                    None => {
                        dst.insert(key, value);
                    }
                }
            }
        }
        (dst, src) => *dst = src,
    }
}

/// Aktualny czas w milisekundach od epoki Uniksa (0 przy błędzie zegara).
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Licznik udanych zapisów danych aplikacji (config **i** `library.json`).
/// Odczyty, które muszą być tanie (np. pozycja docka liczona w każdej klatce
/// przeciągania), trzymają stan w pamięci i odświeżają go tylko wtedy, gdy ten
/// licznik się zmienił — bez czytania pliku na każde zdarzenie.
static WRITE_GENERATION: AtomicU64 = AtomicU64::new(0);

/// Licznik zapisów — rośnie po każdym udanym zapisie configu lub biblioteki.
pub(crate) fn write_generation() -> u64 {
    WRITE_GENERATION.load(Ordering::SeqCst)
}

/// Blokady read-modify-write per plik (ścieżka → mutex).
static RMW_LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();

/// Zwraca blokadę RMW dla `path`. Globalny mutex rejestru trzymany jest tylko
/// przez chwilę potrzebną na pobranie/utworzenie wpisu — nigdy podczas I/O.
pub(crate) fn rmw_lock(path: &Path) -> Arc<Mutex<()>> {
    let registry = RMW_LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let mut map = match registry.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    map.entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

/// Unikalna ścieżka pliku tymczasowego obok `path` (pid + licznik + nanos),
/// żeby równoległe zapisy nie walczyły o ten sam `*.tmp`.
fn temp_path(path: &Path) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "config".to_string());
    path.with_file_name(format!("{name}.{}.{seq}.{nanos}.tmp", std::process::id()))
}

/// Atomowy zapis treści do pliku: najpierw unikalny plik tymczasowy, potem `rename`.
/// Tworzy brakujące katalogi nadrzędne.
pub(crate) fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("Nie udało się utworzyć katalogu {}: {e}", dir.display()))?;
    }

    let tmp = temp_path(path);
    std::fs::write(&tmp, content).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!(
            "Nie udało się zapisać pliku tymczasowego {}: {e}",
            tmp.display()
        )
    })?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Nie udało się zastąpić pliku {}: {e}", path.display())
    })
}

/// Dopisuje czas ostatniego uruchomienia gry do `library.json`.
/// Zapis idzie przez [`update_library`] — ta sama blokada RMW co pozostałe
/// modyfikacje biblioteki.
fn record_last_played(id: &str) -> Result<(), String> {
    update_library(|lib| {
        lib.last_played.insert(id.to_string(), now_ms());
        Ok(())
    })
}

/// Buduje `Library` z kluczy legacy obecnych w `widget_config.json`.
/// Mapowanie: `hidden_games` → `hidden`, `pinned_games` → `pinned`.
fn library_from_legacy(root: &serde_json::Value) -> Library {
    let mut lib = Library::default();

    if let Some(v) = root.get("favorites").and_then(|v| v.as_array()) {
        lib.favorites = v
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
    }
    if let Some(v) = root.get("hidden_games").and_then(|v| v.as_array()) {
        lib.hidden = v
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
    }
    if let Some(v) = root.get("pinned_games").and_then(|v| v.as_array()) {
        lib.pinned = v
            .iter()
            .filter_map(|x| x.as_str().map(String::from))
            .collect();
    }
    if let Some(v) = root.get("sort_mode").and_then(|v| v.as_str()) {
        lib.sort_mode = v.to_string();
    }
    // Klucz legacy `view_mode` jest celowo ignorowany (tryb compact wycofany).

    lib
}

/// Klucz configu z listą przypiętych kont Steam (SteamID64).
pub const PINNED_STEAM_ACCOUNTS_KEY: &str = "pinned_steam_accounts";

/// Maksymalna liczba przypiętych kont Steam.
pub const MAX_PINNED_STEAM_ACCOUNTS: usize = 6;

/// Czy tekst jest poprawnym SteamID64: dokładnie 17 cyfr (bez znaku i spacji).
fn is_steam_id64(s: &str) -> bool {
    s.len() == 17 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Sanityzuje listę przypiętych kont: obcina spacje wokół wpisu, odrzuca wpisy
/// niebędące 17-cyfrowym SteamID64, usuwa duplikaty (zachowując kolejność)
/// i obcina wynik do [`MAX_PINNED_STEAM_ACCOUNTS`] pozycji.
pub fn sanitize_pinned_accounts(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for id in ids {
        let trimmed = id.trim();
        if !is_steam_id64(trimmed) || out.iter().any(|kept| kept == trimmed) {
            continue;
        }
        out.push(trimmed.to_string());
        if out.len() >= MAX_PINNED_STEAM_ACCOUNTS {
            break;
        }
    }
    out
}

/// Sanityzuje pole [`PINNED_STEAM_ACCOUNTS_KEY`] w dokumencie configu.
///
/// Brak klucza → nic nie zmienia (stare pliki wczytują się bez listy, front
/// podstawia `[]`). Klucz o złym typie → pusta tablica. Funkcja jest
/// idempotentna, więc nadaje się zarówno na odczyt, jak i na zapis.
fn sanitize_pinned_in_value(root: &mut serde_json::Value) {
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    let Some(raw) = obj.get(PINNED_STEAM_ACCOUNTS_KEY) else {
        return;
    };
    let ids: Vec<String> = raw
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let cleaned = sanitize_pinned_accounts(&ids);
    obj.insert(
        PINNED_STEAM_ACCOUNTS_KEY.to_string(),
        serde_json::Value::Array(cleaned.into_iter().map(serde_json::Value::String).collect()),
    );
}

/// Zwraca cały config `widget_config.json` jako dokument JSON.
/// Brak pliku lub błąd parsowania → `{}` (z logiem na `stderr`).
/// Pole `pinned_steam_accounts` jest sanityzowane przy odczycie.
#[tauri::command]
pub fn get_config() -> serde_json::Value {
    // Błąd odczytu/parsowania jest już zalogowany i plik trafił do `.corrupt`
    // (patrz `read_json_value`); kontrakt komendy to zawsze dokument JSON.
    match read_json_value(&config_file_path()) {
        Ok(mut v) => {
            sanitize_pinned_in_value(&mut v);
            v
        }
        Err(e) => {
            log::error!("[config] get_config: {e}");
            serde_json::Value::Object(Default::default())
        }
    }
}

/// Nakłada `patch` na config (deep merge) i zapisuje atomowo.
#[tauri::command]
pub fn set_config(patch: serde_json::Value) -> Result<(), String> {
    update_config(patch)
}

/// Wspólny zapis configu: odczyt, deep merge `patch`, sanityzacja
/// `pinned_steam_accounts`, atomowy zapis.
/// Używany przez wszystkie miejsca modyfikujące `widget_config.json`.
pub(crate) fn update_config(patch: serde_json::Value) -> Result<(), String> {
    update_config_at(&config_file_path(), patch)
}

/// Jak [`update_config`], ale dla dowolnej ścieżki — wspólna ścieżka zapisu dla
/// `widget_config` i testów (ta sama blokada RMW per plik i atomowy zapis).
pub(crate) fn update_config_at(path: &Path, patch: serde_json::Value) -> Result<(), String> {
    let lock = rmw_lock(path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let mut root = read_json_value(path)?;
    deep_merge(&mut root, patch);
    sanitize_pinned_in_value(&mut root);

    let content = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("Nie udało się zserializować configu: {e}"))?;
    write_atomic(path, &content)?;
    // Dopiero po udanym zapisie: cache trzymające się tego licznika widzą nową
    // treść, a nieudany zapis nie unieważnia im stanu bez powodu.
    WRITE_GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Klucz configu z ręcznie ustawionymi katalogami platform.
const PLATFORM_PATHS_KEY: &str = "platform_paths";

/// Zwraca ręcznie ustawione katalogi platform z klucza `platform_paths`.
///
/// Oczekiwany format: `{ "steam": "C:\\...", "epic": "C:\\..." }`.
/// Wartości puste, nie-tekstowe oraz uszkodzona sekcja są pomijane — wynik
/// jest zawsze poprawną (być może pustą) mapą.
pub fn platform_paths() -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    let Some(serde_json::Value::Object(map)) = config_value(PLATFORM_PATHS_KEY) else {
        return out;
    };
    for (platform, value) in map {
        let Some(path) = value.as_str().map(str::trim) else {
            continue;
        };
        if !path.is_empty() {
            out.insert(platform, path.to_string());
        }
    }
    out
}

/// Usuwa z mapy wszystkie klucze platformy, ignorując wielkość liter i spacje
/// (config legacy może mieć `"Steam"` zamiast `"steam"`).
fn remove_platform_key(map: &mut serde_json::Map<String, serde_json::Value>, platform: &str) {
    let doomed: Vec<String> = map
        .keys()
        .filter(|k| k.trim().to_lowercase() == platform)
        .cloned()
        .collect();
    for key in doomed {
        map.remove(&key);
    }
}

/// Ustawia (`Some`) lub usuwa (`None`) ręczny katalog platformy w
/// `widget_config.json`, zachowując resztę pliku. Zapis jest atomowy i
/// idempotentny: pusta ścieżka działa jak `None`.
pub fn set_platform_path(platform: &str, path: Option<&str>) -> Result<(), String> {
    let key = platform.trim().to_lowercase();
    if key.is_empty() {
        return Err("Nie podano nazwy platformy".to_string());
    }

    let file = config_file_path();
    let lock = rmw_lock(&file);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let mut root = read_json_value(&file)?;
    let root_obj = root
        .as_object_mut()
        .ok_or_else(|| format!("Config {} nie jest obiektem JSON", file.display()))?;

    // Uszkodzoną sekcję (np. tekst zamiast obiektu) zastępujemy pustym obiektem.
    let entry = root_obj
        .entry(PLATFORM_PATHS_KEY)
        .or_insert_with(|| serde_json::Value::Object(Default::default()));
    if !entry.is_object() {
        *entry = serde_json::Value::Object(Default::default());
    }
    let Some(map) = entry.as_object_mut() else {
        return Err("Nie udało się przygotować sekcji platform_paths w configu".to_string());
    };

    // Najpierw czyścimy wpisy legacy (różna wielkość liter), potem ewentualnie
    // wstawiamy nowy — dzięki temu zapis jest idempotentny.
    remove_platform_key(map, &key);
    if let Some(cleaned) = path.map(str::trim).filter(|p| !p.is_empty()) {
        map.insert(key, serde_json::Value::String(cleaned.to_string()));
    }

    let content = serde_json::to_string_pretty(&root)
        .map_err(|e| format!("Nie udało się zserializować configu: {e}"))?;
    write_atomic(&file, &content)
}

/// Zwraca stan biblioteki. Brak pliku → pusta biblioteka (`Ok`).
/// Błąd I/O lub parsowania → `Err` z powodem; **nigdy** cicha pusta biblioteka,
/// bo frontend zapisałby ją potem nad plikiem z danymi (incydent 2026-12-07).
///
/// Odczyt idzie pod tą samą blokadą RMW co [`update_library`], więc nigdy nie
/// trafia w środek cudzego cyklu odczyt–modyfikacja–zapis.
#[tauri::command]
pub fn get_library() -> Result<Library, String> {
    let path = library_file_path();
    let lock = rmw_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    read_library(&path)
}

/// Zapisuje cały stan biblioteki (atomowo, pretty-print).
///
/// `force` (domyślnie `false`) wyłącza bramkę „pusta biblioteka nie nadpisuje
/// pliku z danymi”; frontend go nie używa.
#[tauri::command]
pub fn set_library(library: Library, force: Option<bool>) -> Result<(), String> {
    let path = library_file_path();
    let lock = rmw_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    write_library(&library, force.unwrap_or(false))
}

/// Kasuje uszkodzoną bibliotekę po zachowaniu kopii `.corrupt`.
///
/// Idempotentna: brak pliku → `Ok(())`, nic nie powstaje na dysku. Plik poprawny
/// → `Err` **bez** zmian (zabezpieczenie przed resetem wywołanym z nieaktualnego
/// UI). Kopie `library.json.bak*` są nietknięte — ostatnia dobra wersja zostaje.
fn reset_library_at(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    if read_library(path).is_ok() {
        return Err("Biblioteka jest poprawna — reset odrzucony".to_string());
    }
    quarantine_corrupt(path);
    std::fs::remove_file(path)
        .map_err(|e| format!("Nie udało się usunąć pliku '{}': {e}", path.display()))?;
    WRITE_GENERATION.fetch_add(1, Ordering::SeqCst);
    log::warn!(
        "[config] Uszkodzona biblioteka {} usunięta (kopia: {})",
        path.display(),
        corrupt_path(path).display()
    );
    Ok(())
}

/// Kasuje uszkodzoną bibliotekę, żeby kolejny odczyt wystartował od zera
/// (ratunek dla UI błędu — „Spróbuj ponownie” samo nie rusza pliku).
#[tauri::command]
pub fn reset_library() -> Result<(), String> {
    let path = library_file_path();
    let lock = rmw_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    reset_library_at(&path)
}

/// Czy biblioteka zawiera jakiekolwiek dane użytkownika (poza `sort_mode`)?
///
/// Służy bramce [`write_library`]: całkowicie pusta biblioteka nie może
/// nadpisać pliku z danymi (incydent 2026-12-07 — frontend zapisał
/// `defaultLibrary()` po nieudanym odczycie).
fn library_has_data(lib: &Library) -> bool {
    !lib.favorites.is_empty()
        || !lib.hidden.is_empty()
        || !lib.pinned.is_empty()
        || !lib.custom_games.is_empty()
        || !lib.last_played.is_empty()
        || !lib.covers.is_empty()
        || !lib.art.is_empty()
        || !lib.accounts.is_empty()
}

/// Liczba historycznych kopii poza bieżącym `.bak` (`library.json.bak.1` …
/// `library.json.bak.3`).
const BACKUP_ROTATIONS: u8 = 3;

/// Ścieżka kopii roboczej biblioteki: `library.json` → `library.json.bak`.
fn backup_path(path: &Path) -> PathBuf {
    backup_slot_path(path, None)
}

/// Ścieżka kopii historycznej: `slot = Some(1)` → `library.json.bak.1`, itd.
fn backup_slot_path(path: &Path, slot: Option<u8>) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "library.json".to_string());
    match slot {
        Some(n) => path.with_file_name(format!("{name}.bak.{n}")),
        None => path.with_file_name(format!("{name}.bak")),
    }
}

/// Przenosi `from` → `to`, milcząco pomijając brak pliku źródłowego.
/// Każdy inny błąd I/O jest tylko ostrzeżeniem: rotacja nie może przerwać zapisu.
fn move_backup(from: &Path, to: &Path) {
    match std::fs::rename(from, to) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!(
            "[config] Nie udało się przesunąć kopii {} → {}: {e}",
            from.display(),
            to.display()
        ),
    }
}

/// Przesuwa łańcuch kopii o jedno miejsce przed nadpisaniem `.bak`:
/// najstarszy `.bak.3` jest usuwany, potem `.bak.2` → `.bak.3`, `.bak.1` →
/// `.bak.2`, a `.bak` → `.bak.1`. Brak plików to normalny stan (pierwsze
/// uruchomienie); błędy I/O są logowane jako `warn` i nie przerywają rotacji
/// ani późniejszego zapisu biblioteki.
fn rotate_backups(path: &Path) {
    let oldest = backup_slot_path(path, Some(BACKUP_ROTATIONS));
    match std::fs::remove_file(&oldest) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => log::warn!("[config] Nie udało się usunąć {}: {e}", oldest.display()),
    }
    for slot in (1..BACKUP_ROTATIONS).rev() {
        move_backup(
            &backup_slot_path(path, Some(slot)),
            &backup_slot_path(path, Some(slot + 1)),
        );
    }
    move_backup(&backup_path(path), &backup_slot_path(path, Some(1)));
}

/// Kopiuje obecny `library.json` do `.bak` przed zapisem, najpierw rotując
/// istniejące kopie (`.bak` → `.bak.1` → … → `.bak.3`). Brak pliku źródłowego
/// → no-op; błąd rotacji lub kopiowania jest tylko logowany (zapis ma
/// pierwszeństwo).
fn backup_library(path: &Path) {
    if !path.is_file() {
        return;
    }
    rotate_backups(path);
    if let Err(e) = std::fs::copy(path, backup_path(path)) {
        log::error!(
            "[config] Nie udało się utworzyć kopii {}: {e}",
            path.display()
        );
    }
}

/// Bramka przed zapisem: odmawia nadpisania pliku z danymi przez całkowicie
/// pustą bibliotekę (wszystkie kolekcje puste, domyślny `sort_mode`).
///
/// `force` w [`set_library`] wyłącza bramkę. Gdy istniejącego pliku nie da się
/// odczytać, zapis jest odrzucany — nie wiemy, czy nie zawiera danych.
fn reject_empty_overwrite(incoming: &Library, path: &Path) -> Result<(), String> {
    if library_has_data(incoming) || incoming.sort_mode != Library::default().sort_mode {
        return Ok(());
    }
    let existing = match read_text_checked(path) {
        Ok(Some(content)) => content,
        Ok(None) => return Ok(()),
        Err(e) => {
            return Err(format!(
                "odmowa nadpisania pustą biblioteką: nie można zweryfikować istniejącego pliku ({e})"
            ));
        }
    };
    match serde_json::from_str::<Library>(&existing) {
        Ok(on_disk) if library_has_data(&on_disk) => {
            log::error!(
                "[config] Odmowa zapisu pustej biblioteki nad plikiem z danymi {}",
                path.display()
            );
            Err("odmowa nadpisania pustą biblioteką".to_string())
        }
        // Plik bez danych albo nieczytelny (uszkodzony) — zapis nie traci danych.
        _ => Ok(()),
    }
}

/// Zapisuje bibliotekę do `library.json` (atomowo, pretty-print).
///
/// Zawsze zapisuje [`CURRENT_LIBRARY_SCHEMA`] — także gdy wołający podał
/// starszą wersję (np. `set_library` ze starego frontu) albo `Library::default()`.
/// Jedyne miejsce zapisu tego pliku — po udanym zapisie podbija
/// [`WRITE_GENERATION`], więc cache zbudowane na tym liczniku (m.in.
/// `dock_layout_cached`) widzą także zmiany biblioteki, nie tylko configu.
///
/// Przed podmianą treści obecny plik ląduje w `library.json.bak`, a poprzednie
/// kopie przesuwają się o jedno miejsce (`.bak.1` … `.bak.3`, patrz
/// [`rotate_backups`]). `force = false` włącza bramkę [`reject_empty_overwrite`].
pub(crate) fn write_library(library: &Library, force: bool) -> Result<(), String> {
    let path = library_file_path();
    if !force {
        reject_empty_overwrite(library, &path)?;
    }
    let mut snapshot = library.clone();
    snapshot.schema_version = CURRENT_LIBRARY_SCHEMA;
    let content = serde_json::to_string_pretty(&snapshot)
        .map_err(|e| format!("Nie udało się zserializować biblioteki: {e}"))?;
    backup_library(&path);
    write_atomic(&path, &content)?;
    WRITE_GENERATION.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Aktualizuje `library.json` pod blokadą RMW przez **cały** cykl
/// odczyt–modyfikacja–zapis: dzięki temu równoległe aktualizacje nie gubią
/// cudzych zmian (wzorzec [`set_platform_path`]).
///
/// `f` dostaje bibliotekę do zmiany; jego błąd przerywa operację bez zapisu.
/// Odczyt idzie przez [`read_library`], więc `f` dostaje **już zmigrowany**
/// schemat ([`migrate_library`]) i nie musi znać wersji pliku.
/// Zapis jest atomowy (temp + rename). `f` **nie może** wołać funkcji biorących
/// tę samą blokadę ([`get_library`], [`set_library`], [`set_platform_path`],
/// [`update_library`]) — `std::sync::Mutex` nie jest reentrantny (deadlock).
pub(crate) fn update_library<F>(f: F) -> Result<(), String>
where
    F: FnOnce(&mut Library) -> Result<(), String>,
{
    let path = library_file_path();
    let lock = rmw_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let mut library = read_library(&path)?;
    f(&mut library)?;
    // Dane pochodzą ze świeżego odczytu pod tą samą blokadą — bramka zbędna.
    write_library(&library, true)
}

/// Maksymalna długość nazwy gry własnej (w znakach, nie bajtach).
const CUSTOM_GAME_NAME_MAX: usize = 120;

/// Generuje identyfikator gry własnej `custom:<32 hex>` bez zależności `uuid`.
///
/// Dwa niezależne `RandomState` (seed z OS) po 64 bity dają 128 bitów entropii;
/// różne wartości wejściowe (`nanos`, licznik, stała mieszająca) gwarantują, że
/// dwa wywołania pod rząd nie trafią w ten sam wynik nawet przy tej samej sekwie.
fn generate_custom_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);

    let mut hi = RandomState::new().build_hasher();
    hi.write_u64(nanos);
    hi.write_u64(seq);
    let mut lo = RandomState::new().build_hasher();
    lo.write_u64(seq ^ 0x9E37_79B9_7F4A_7C15);
    lo.write_u64(nanos);

    format!("custom:{:016x}{:016x}", hi.finish(), lo.finish())
}

/// Normalizuje platformę gry własnej do klucza [`crate::models::Platform`].
///
/// `None` → `"other"`. Podana wartość musi być znanym wariantem unionu
/// (walidacja przez serde, więc lista nie rozjeżdża się z `models.rs`);
/// nieznana wartość to jawny błąd, nie ciche `"other"` (decyzja D3).
fn normalize_custom_platform(platform: Option<String>) -> Result<String, String> {
    let Some(raw) = platform else {
        return Ok("other".to_string());
    };
    let raw = raw.trim();
    let parsed: crate::models::Platform =
        serde_json::from_value(serde_json::Value::String(raw.to_ascii_lowercase()))
            .map_err(|_| format!("Nieznana platforma: \"{raw}\". Wybierz jedną z listy."))?;
    Ok(parsed.key().to_string())
}

/// Ścieżka do zapisu w `library.json`: zdejmuje prefiks `\\?\` z kanonicznej
/// ścieżki Windows (dla czytelności w UI). UNC zachowuje prefiks bez zmian.
fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        if rest.as_bytes().get(1) == Some(&b':') {
            return rest.to_string();
        }
    }
    text.into_owned()
}

/// Waliduje ścieżkę do pliku gry: trim (niepusta), `canonicalize` (plik musi
/// istnieć i być dostępny), `is_file` i rozszerzenie `.exe` bez względu na
/// wielkość liter. Zwraca ścieżkę kanoniczną w formie [`display_path`] — gotową
/// do zapisu w `library.json`.
fn validate_exe_path(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Nie wybrano pliku gry (.exe).".to_string());
    }
    let canonical = std::fs::canonicalize(raw)
        .map_err(|e| format!("Plik gry nie istnieje lub jest niedostępny: {e}"))?;
    if !canonical.is_file() {
        return Err("Wybrana ścieżka nie jest plikiem.".to_string());
    }
    let is_exe = canonical
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe {
        return Err("Wybrany plik nie jest plikiem .exe.".to_string());
    }
    Ok(display_path(&canonical))
}

/// Dodaje własną grę do biblioteki (jedno przejście RMW przez [`update_library`]).
///
/// Walidacja odbywa się **przed** wejściem w blokadę: nazwa (trim, 1–120
/// znaków), `exe_path` (przez [`validate_exe_path`]) i platforma (znany wariant
/// albo `None` → `"other"`). Zwraca utworzony wpis, bo frontend potrzebuje
/// jego `id`.
#[tauri::command]
pub fn add_custom_game(
    name: String,
    exe_path: String,
    platform: Option<String>,
) -> Result<CustomGame, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Nazwa gry nie może być pusta.".to_string());
    }
    if name.chars().count() > CUSTOM_GAME_NAME_MAX {
        return Err(format!(
            "Nazwa gry może mieć maksymalnie {CUSTOM_GAME_NAME_MAX} znaków."
        ));
    }

    let platform = normalize_custom_platform(platform)?;

    let exe_path = validate_exe_path(&exe_path)?;

    let game = CustomGame {
        id: generate_custom_id(),
        name: name.to_string(),
        exe_path,
        platform,
        icon: None,
        banner: None,
        color: None,
        added_at: now_ms(),
        // Nowa ścieżka jest zweryfikowana przez `canonicalize` powyżej, więc
        // flaga „do naprawy” z importu profilu nie ma tu czego znaczyć.
        needs_repair: None,
    };
    let created = game.clone();
    update_library(move |library| {
        library.custom_games.push(game);
        Ok(())
    })?;
    Ok(created)
}

/// Poprawia `exe_path` istniejącej własnej gry (np. po imporcie profilu
/// `.flprofile` z innej maszyny) i czyści flagę `needs_repair`.
///
/// Walidacja **przed** wejściem w blokadę: `id` (trim, niepuste) i nowa
/// ścieżka przez [`validate_exe_path`] (`canonicalize`, istniejący plik `.exe`
/// bez względu na wielkość liter). Brak wpisu o podanym `id` to jawny błąd.
/// Przy udanym zapisie `needs_repair` ustawiane na `None` (pole znika z pliku),
/// bo ścieżka jest już zweryfikowana. Zwraca zaktualizowany wpis.
#[tauri::command]
pub fn set_custom_game_path(id: String, exe_path: String) -> Result<CustomGame, String> {
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("Brak identyfikatora gry do naprawy.".to_string());
    }

    let exe_path = validate_exe_path(&exe_path)?;

    let mut updated: Option<CustomGame> = None;
    update_library(|library| match library.custom_games.iter_mut().find(|g| g.id == id) {
        Some(game) => {
            game.exe_path = exe_path;
            game.needs_repair = None;
            updated = Some(game.clone());
            Ok(())
        }
        None => Err(format!("Nie znaleziono gry o identyfikatorze \"{id}\".")),
    })?;

    updated.ok_or_else(|| format!("Nie znaleziono gry o identyfikatorze \"{id}\"."))
}

/// Usuwa własną grę z biblioteki i (best-effort) jej katalog grafiki.
///
/// Brak wpisu o podanym `id` to jawny błąd — UI wie, że nic nie usunięto.
/// Katalog cache kasujemy **po** udanym zapisie; błąd I/O tylko logujemy
/// (osierocone pliki są mniejsze złym skutkiem niż wpis bez grafiki).
#[tauri::command]
pub fn remove_custom_game(id: String) -> Result<(), String> {
    let id = id.trim().to_string();
    if id.is_empty() {
        return Err("Brak identyfikatora gry do usunięcia.".to_string());
    }

    let mut removed: Option<CustomGame> = None;
    update_library(|library| match library.custom_games.iter().position(|g| g.id == id) {
        Some(index) => {
            removed = Some(library.custom_games.remove(index));
            Ok(())
        }
        None => Err(format!("Nie znaleziono gry o identyfikatorze \"{id}\".")),
    })?;

    if let Some(game) = removed {
        let dir = crate::artwork::game_dir(&game.platform, &game.id);
        if dir.exists() {
            if let Err(e) = std::fs::remove_dir_all(&dir) {
                log::warn!(
                    "[config] Nie udało się usunąć katalogu grafik {}: {e}",
                    dir.display()
                );
            }
        }
    }
    Ok(())
}

/// Klucz map grafiki/okładek: `"{platform}:{id}"` (platforma małymi literami,
/// bez spacji). Gdy `id` już zaczyna się od prefiksu platformy (Epic daje
/// `epic:Fortnite`), prefiks nie jest dublowany — kluczem zostaje samo `id`.
pub(crate) fn art_key(platform: &str, id: &str) -> String {
    let platform = platform.trim().to_lowercase();
    let id = id.trim();
    let prefix = format!("{platform}:");
    match id.get(..prefix.len()) {
        Some(head) if head.eq_ignore_ascii_case(&prefix) => id.to_string(),
        _ => format!("{platform}:{id}"),
    }
}

/// Klucz sprzed N13, z podwójnym prefiksem (`epic:epic:Fortnite`), dla `id`
/// zaczynającego się od platformy. Służy tylko do odczytu starych wpisów
/// `library.json` — plik nie jest migrowany.
pub(crate) fn legacy_art_key(platform: &str, id: &str) -> Option<String> {
    let platform = platform.trim().to_lowercase();
    let id = id.trim();
    let prefix = format!("{platform}:");
    let head = id.get(..prefix.len())?;
    head.eq_ignore_ascii_case(&prefix)
        .then(|| format!("{platform}:{id}"))
}

/// Odczyt z mapy biblioteki po nowym kluczu, z fallbackiem na klucz legacy.
pub(crate) fn art_lookup<'a, V>(
    map: &'a HashMap<String, V>,
    platform: &str,
    id: &str,
) -> Option<&'a V> {
    if let Some(value) = map.get(&art_key(platform, id)) {
        return Some(value);
    }
    legacy_art_key(platform, id).and_then(|legacy| map.get(&legacy))
}

/// Jednorazowa migracja kluczy biblioteki z `widget_config.json` do `library.json`.
///
/// Zwraca `Ok(true)` gdy wykonano migrację, `Ok(false)` gdy nie było czego
/// migrować (plik `library.json` już istnieje lub brak kluczy legacy).
/// Klucze legacy w `widget_config.json` pozostają nietknięte.
#[tauri::command]
pub fn migrate_legacy_config() -> Result<bool, String> {
    let lib_path = library_file_path();
    let lock = rmw_lock(&lib_path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    if lib_path.is_file() {
        return Ok(false);
    }

    let root = read_json_value(&config_file_path())?;
    const LEGACY_KEYS: [&str; 4] = ["favorites", "hidden_games", "pinned_games", "sort_mode"];
    if !LEGACY_KEYS.iter().any(|k| root.get(*k).is_some()) {
        return Ok(false);
    }

    let lib = library_from_legacy(&root);
    write_library(&lib, true)?;
    Ok(true)
}

/// Migruje wpisy `library.json` ze starych identyfikatorów EA na stabilne id
/// ze skanera (`ea:<contentID>` / `ea:<GUID>`).
///
/// Stare wpisy (ulubione, ukryte, przypięte, `last_played`, `covers`, `art`)
/// mogły używać `ea:<DisplayName>` lub historycznego podwójnego prefiksu
/// `ea:ea:<DisplayName>` (stary `legacy_art_key`). Funkcja jest idempotentna:
/// brak pasujących wpisów = brak zapisu i `Ok(false)`. Wołana po skanie EA
/// (raz na skan); błąd nie może wywrócić skanowania — loguje go wołający.
pub(crate) fn migrate_ea_game_ids(games: &[crate::models::Game]) -> Result<bool, String> {
    let mut mappings: Vec<(String, String)> = Vec::new();
    for game in games {
        if game.platform != crate::models::Platform::Ea {
            continue;
        }
        let new_id = game.id.trim();
        if new_id.is_empty() {
            continue;
        }
        let mut candidates: Vec<String> = Vec::new();
        for name in [game.name.as_str(), game.name.trim()] {
            if name.is_empty() {
                continue;
            }
            let old = format!("ea:{name}");
            let legacy = format!("ea:{old}");
            for candidate in [old, legacy] {
                if candidate != new_id && !candidates.contains(&candidate) {
                    candidates.push(candidate);
                }
            }
        }
        for old in candidates {
            if !mappings.iter().any(|(existing, _)| existing == &old) {
                mappings.push((old, new_id.to_string()));
            }
        }
    }
    if mappings.is_empty() {
        return Ok(false);
    }

    let path = library_file_path();
    let lock = rmw_lock(&path);
    let _guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    let mut library = read_library(&path)?;
    if !apply_ea_id_migration(&mut library, &mappings) {
        return Ok(false);
    }
    // Dane ze świeżego odczytu pod tą samą blokadą — bramka zbędna.
    write_library(&library, true)?;
    log::info!(
        "[config] Zmigrowano identyfikatory EA w bibliotece ({} mapowań)",
        mappings.len()
    );
    Ok(true)
}

/// Przenosi wpisy biblioteki według par `(stary_id, nowy_id)`. Zwraca `true`,
/// gdy cokolwiek zostało zmienione.
fn apply_ea_id_migration(library: &mut Library, mappings: &[(String, String)]) -> bool {
    let mut changed = false;
    for (old, new) in mappings {
        if old == new {
            continue;
        }
        changed |= migrate_id_vec(&mut library.favorites, old, new);
        changed |= migrate_id_vec(&mut library.hidden, old, new);
        changed |= migrate_id_vec(&mut library.pinned, old, new);
        if let Some(timestamp) = library.last_played.remove(old) {
            library.last_played.entry(new.clone()).or_insert(timestamp);
            changed = true;
        }
        changed |= migrate_art_map(&mut library.covers, old, new);
        changed |= migrate_art_map(&mut library.art, old, new);
    }
    changed
}

/// Przenosi wpis w liście identyfikatorów; gdy nowy już istnieje, usuwa stary
/// (bez duplikatu). Zachowuje pozycję przy zwykłym przeniesieniu.
fn migrate_id_vec(list: &mut Vec<String>, old: &str, new: &str) -> bool {
    if !list.iter().any(|item| item == old) {
        return false;
    }
    if list.iter().any(|item| item == new) {
        list.retain(|item| item != old);
    } else {
        for item in list.iter_mut() {
            if item == old {
                *item = new.to_string();
            }
        }
    }
    true
}

/// Przenosi wpis w mapie grafiki/okładek (`old` → `new`); istniejący `new` ma
/// pierwszeństwo, stary wpis jest wtedy usuwany.
fn migrate_art_map<V>(
    map: &mut std::collections::HashMap<String, V>,
    old: &str,
    new: &str,
) -> bool {
    let Some(value) = map.remove(old) else {
        return false;
    };
    map.entry(new.to_string()).or_insert(value);
    true
}

/// Uruchamia grę w zależności od dostępnych danych.
///
/// Priorytet: dla gier Steam zawsze cel URI `steam://rungameid/…` (gra musi
/// iść przez klienta); dla pozostałych bezpośredni `.exe` (gdy ścieżka
/// istnieje), potem cel URI (`"scheme://..."`), potem cel „ścieżka + argumenty"
/// startowany jako proces (bez powłoki).
/// Nie czeka na zakończenie procesu. Przed startem gry ze Steam przełącza konto właściciela (błąd tego
/// kroku trafia tylko do logu). Po starcie dopisuje `last_played[id]` — błąd
/// tego zapisu nie psuje uruchomienia (tylko log).
#[tauri::command]
pub async fn launch_game(
    id: String,
    launch_target: String,
    exe_path: Option<String>,
) -> Result<(), String> {
    // Start gry trwa kilka sekund (przełączenie konta Steam + start procesu) —
    // flaga blokuje zamykanie popupu wyszukiwania po utracie fokusu. Strażnik
    // zwalnia ją także przy błędzie.
    let _launching = crate::GameLaunchGuard::acquire();
    tauri::async_runtime::spawn_blocking(move || {
        launch_game_blocking(&id, &launch_target, exe_path.as_deref())
    })
    .await
    .map_err(|e| format!("Nie udało się uruchomić gry: {e}"))?
}

/// Ciało `launch_game` — poza wątkiem głównym, bo przełączenie konta Steam
/// (rejestr + restart) może trwać kilka sekund.
fn launch_game_blocking(
    id: &str,
    launch_target: &str,
    exe_path: Option<&str>,
) -> Result<(), String> {
    if id.trim().is_empty() {
        return Err("Nie podano identyfikatora gry do uruchomienia".to_string());
    }

    // Gra ze Steam: przełącz konto właściciela PRZED startem. Gdy przełączenie
    // było wymagane, a Steam nie wstał, przerywamy — `steam://rungameid/…`
    // uruchomiłby Steam na starym koncie (albo bez konta).
    // Ręczne przypisanie z `library.json` (`accounts[id]`) ma pierwszeństwo
    // przed heurystyką `LastOwner`; brak wpisu = dotychczasowe zachowanie.
    let is_steam_game = launch_target.starts_with("steam://rungameid/");
    let preferred = if is_steam_game {
        read_library(&library_file_path())
            .ok()
            .and_then(|lib| lib.accounts.get(id).cloned())
    } else {
        None
    };
    if let Err(e) =
        crate::steam_accounts::switch_account_for_steam_game(launch_target, preferred.as_deref())
    {
        log::error!("[config] Nie udało się przełączyć konta Steam dla '{id}': {e}");
        return Err(e.to_string());
    }

    // Gra Steam startuje ZAWSZE przez `steam://rungameid/…`: bezpośredni `.exe`
    // ominąłby klienta (gra bez działającego Steam/konta), więc jest tu pomijany.
    if is_steam_game {
        launch_target_dispatch(launch_target)?;
    } else if prefer_epic_uri(id, launch_target) {
        // Epic z pełnym adresem z `.url` (np. Fortnite): start przez klienta Epic.
        // Bezpośredni `FortniteBootstrapper.exe` kończy się bez uruchomienia gry —
        // URI przekazuje start klientowi (logowanie, aktualizacje). Gdy URI
        // zawiedzie, zostaje dawna ścieżka bezpośredniego `.exe`.
        if let Err(uri_err) = launch_target_dispatch(launch_target) {
            let exe_target = exe_path.map(str::trim).filter(|exe| !exe.is_empty());
            let launched = match exe_target {
                Some(exe) if Path::new(exe).is_file() => launch_direct(Path::new(exe)),
                _ => false,
            };
            if !launched {
                return Err(uri_err);
            }
        }
    } else {
        let exe_target = exe_path.map(str::trim).filter(|exe| !exe.is_empty());
        let launched = match exe_target {
            Some(exe) if Path::new(exe).is_file() => launch_direct(Path::new(exe)),
            _ => false,
        };

        if !launched {
            // Cel jest przycinany raz, na wejściu do dispatchu: spacje wokół
            // zapisanego celu nie mogą zmienić rozpoznania URI ani ścieżki.
            let target = launch_target.trim();
            if crate::launchers::launch::is_apps_folder_target(target) {
                crate::launchers::launch::launch_apps_folder(target)?;
            } else if is_uri_target(target) {
                launch_target_dispatch(target)?;
            } else if !launch_path_with_args(target)? {
                return Err(format!("Nie znam sposobu uruchomienia gry {id}"));
            }
        }
    }

    if let Err(e) = record_last_played(id) {
        log::error!("[config] Nie udało się zapisać last_played dla '{id}': {e}");
    }

    Ok(())
}

/// Sam zapis `last_played[id]` (gdy start robi inny moduł).
#[tauri::command]
pub fn record_launch(id: String) -> Result<(), String> {
    if id.trim().is_empty() {
        return Err("Nie podano identyfikatora gry".to_string());
    }
    record_last_played(&id)
}

/// Startuje proces **bez powłoki**: katalog roboczy ustawiony na katalog
/// `.exe`, bez okna konsoli. Wspólne dla `launch_direct` i
/// `launch_path_with_args`.
fn spawn_exe(exe: &Path, args: &[String]) -> Result<(), String> {
    let mut cmd = std::process::Command::new(exe);
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    cmd.args(args);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW — nie pokazuj okna konsoli.
        cmd.creation_flags(0x08000000);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("Nie udało się uruchomić {}: {e}", exe.display()))
}

/// Uruchamia plik wykonywalny wprost, bez argumentów. Zwraca `true` gdy udało
/// się wystartować proces (błąd startu trafia tylko do logu).
fn launch_direct(exe: &Path) -> bool {
    match spawn_exe(exe, &[]) {
        Ok(()) => true,
        Err(e) => {
            log::error!("[config] {e}");
            false
        }
    }
}

/// Uruchamia cel bez powłoki: URI (`scheme://…`) przez `ShellExecuteW`, a cel
/// „ścieżka + argumenty" jako bezpośredni proces (pierwszy token to `.exe`,
/// resztę stanowią argumenty).
///
/// **`cmd.exe` nie jest używany nigdzie**: ani URI, ani ścieżka, ani argumenty
/// nie przechodzą przez interpreter powłoki, więc `&`, `|`, `%` w nazwie
/// katalogu (i w argumentach) nie są interpretowane.
fn launch_target_dispatch(target: &str) -> Result<(), String> {
    let target = target.trim();
    if is_uri_target(target) {
        launch_via_shell(target)
    } else if launch_path_with_args(target)? {
        Ok(())
    } else {
        Err(format!(
            "Nie znam sposobu uruchomienia celu \"{target}\"."
        ))
    }
}

/// Uruchamia cel „ścieżka + argumenty" **bez powłoki**.
///
/// `Ok(true)` — proces wystartował; `Ok(false)` — plik wykonywalny nie istnieje
/// (nie ma czego startować); `Err` — argument odrzucony przez
/// `launch_target_is_safe` albo błąd startu procesu.
fn launch_path_with_args(target: &str) -> Result<bool, String> {
    let Some((exe, args)) = split_target_and_args(target) else {
        return Ok(false);
    };
    let exe_path = Path::new(&exe);
    if !exe_path.is_file() {
        return Ok(false);
    }
    for arg in &args {
        // Argumenty idą do `argv` procesu, nie do powłoki — walidacja jest
        // celowo zachowawcza (jeden token, bez cudzysłowów i spacji).
        if !launch_target_is_safe(arg) {
            return Err(format!(
                "Nie uruchomię gry: argument \"{arg}\" zawiera znaki, których nie przekazuję bez powłoki."
            ));
        }
    }
    spawn_exe(exe_path, &args).map(|()| true)
}

/// Rozbija cel „ścieżka + argumenty" na plik wykonywalny i argumenty.
///
/// Ścieżkę można ująć w cudzysłowy (`"C:\Games\My Game\game.exe" -novid`) —
/// katalog gry często zawiera spacje; bez cudzysłowów granicą jest pierwsza
/// biała spacja. `None` dla celu pustego albo pustej ścieżki.
fn split_target_and_args(target: &str) -> Option<(String, Vec<String>)> {
    let trimmed = target.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (exe, rest) = match trimmed.strip_prefix('"') {
        Some(quoted) => {
            let end = quoted.find('"')?;
            (&quoted[..end], &quoted[end + 1..])
        }
        None => match trimmed.find(char::is_whitespace) {
            Some(i) => (&trimmed[..i], &trimmed[i..]),
            None => (trimmed, ""),
        },
    };
    let exe = exe.trim();
    if exe.is_empty() {
        return None;
    }
    Some((
        exe.to_string(),
        rest.split_whitespace().map(str::to_string).collect(),
    ))
}

/// Czy grę Epic uruchamiać przez URI klienta Epic zamiast bezpośrednio `.exe`?
///
/// Tylko pełny adres pochodzący ze skrótu `.url` — trzyczęściowy
/// `Namespace:CatalogItem:AppName`, w którym separatory są zakodowane jako
/// `%3A` (np. `com.epicgames.launcher://apps/fn%3A4fe75…%3AFortnite?action=launch`).
/// Awaryjny adres z samą nazwą `app_name` nie jest gwarantowany dla klienta Epic,
/// więc dla niego zostaje bezpośredni `.exe`.
fn prefer_epic_uri(id: &str, launch_target: &str) -> bool {
    let target = launch_target.trim().to_ascii_lowercase();
    id.trim().starts_with("epic:")
        && target.starts_with("com.epicgames.launcher://")
        && target.contains("%3a")
}

/// Czy cel ma postać `<scheme>://…`? Schemat: litera, potem litery/cyfry/`+.-`.
fn is_uri_target(target: &str) -> bool {
    let Some((scheme, _rest)) = target.split_once("://") else {
        return false;
    };
    !scheme.is_empty()
        && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
}

/// Walidacja URI przed `ShellExecuteW`: parsowalny schemat, niepusta reszta,
/// brak `"`, `\`, białych i sterujących znaków (`\n`, `\r`, `\0`), długość ≤ 2048.
///
/// `& | < > ^ %` są **dozwolone** — URI nie przechodzi przez powłokę, więc nie
/// ma czego interpretować (Epic używa `…/apps/<id>?action=launch&silent=true`).
fn uri_target_is_safe(uri: &str) -> bool {
    if uri.is_empty() || uri.len() > 2048 || !is_uri_target(uri) {
        return false;
    }
    let rest = uri.split_once("://").map(|(_, r)| r).unwrap_or("");
    !rest.is_empty()
        && !uri.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '"' | '\\')
        })
}

/// Uruchamia URI przez `ShellExecuteW` z operacją `open` — bez powłoki, więc
/// `&`/`%` są bezpieczne. Zwraca błąd dla kodów `SE_ERR_*` (≤ 32).
#[cfg(target_os = "windows")]
fn launch_via_shell(uri: &str) -> Result<(), String> {
    if !uri_target_is_safe(uri) {
        return Err(format!(
            "Nie uruchomię gry: cel \"{uri}\" nie jest poprawnym adresem URI."
        ));
    }

    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let operation = wide("open");
    let file = wide(uri);

    let ret = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            operation.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };

    // `ShellExecuteW` zwraca wartość > 32 przy sukcesie; 0..=32 to kody SE_ERR_*.
    let code = ret as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "Nie udało się uruchomić URI \"{uri}\": kod błędu {code} (ShellExecuteW)."
        ))
    }
}

/// Poza Windows URI nie ma natywnego `ShellExecuteW` — ta ścieżka jest
/// zablokowana z jasnym komunikatem (aplikacja jest Windows-only).
#[cfg(not(target_os = "windows"))]
fn launch_via_shell(uri: &str) -> Result<(), String> {
    if !uri_target_is_safe(uri) {
        return Err(format!(
            "Nie uruchomię gry: cel \"{uri}\" nie jest poprawnym adresem URI."
        ));
    }
    Err("Uruchamianie adresów URI jest obsługiwane tylko na Windows.".to_string())
}

/// Zachowawcza walidacja argumentu przekazywanego do `argv` procesu
/// uruchamianego bez powłoki: brak znaków interpretowanych przez powłokę
/// (`& | < > ^ " %` i backtick), brak białych i sterujących znaków, długość
/// ≤ 2048. `cmd.exe` nie jest już używany, więc `&`/`%` byłyby bezpieczne —
/// lista zostaje jako nadmiarowa ostrożność (jeden argument = jeden token).
fn launch_target_is_safe(target: &str) -> bool {
    !target.trim().is_empty()
        && target.len() <= 2048
        && !target.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '&' | '|' | '<' | '>' | '^' | '"' | '%' | '`')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn art_key_nie_dubluje_prefiksu_platformy() {
        assert_eq!(art_key("epic", "epic:Fortnite"), "epic:Fortnite");
        assert_eq!(art_key("steam", "2139460"), "steam:2139460");
        assert_eq!(art_key("epic", "Fortnite"), "epic:Fortnite");
        assert_eq!(art_key(" Steam ", " 730 "), "steam:730");
        assert_eq!(art_key("EPIC", "Epic:Fortnite"), "Epic:Fortnite");
    }

    #[test]
    fn art_lookup_czyta_legacy_klucz_okladki() {
        let mut covers = HashMap::new();
        covers.insert(
            "epic:epic:Fortnite".to_string(),
            "C:\\covers\\fortnite.png".to_string(),
        );
        assert_eq!(
            art_lookup(&covers, "epic", "epic:Fortnite").map(String::as_str),
            Some("C:\\covers\\fortnite.png")
        );
    }

    #[test]
    fn art_lookup_preferuje_nowy_klucz() {
        let mut covers = HashMap::new();
        covers.insert("epic:Fortnite".to_string(), "nowy.png".to_string());
        covers.insert("epic:epic:Fortnite".to_string(), "stary.png".to_string());
        assert_eq!(
            art_lookup(&covers, "epic", "epic:Fortnite").map(String::as_str),
            Some("nowy.png")
        );
    }

    #[test]
    fn art_lookup_bez_prefiksu_nie_siega_legacy() {
        let mut covers = HashMap::new();
        covers.insert("steam:steam:730".to_string(), "stary.png".to_string());
        assert!(art_lookup(&covers, "steam", "730").is_none());
    }

    #[test]
    fn apps_folder_predicate_rozpoznaje_cel_appx() {
        use crate::launchers::launch::is_apps_folder_target;
        assert!(is_apps_folder_target(
            r"shell:AppsFolder\Microsoft.MinecraftUWP_8wekyb3d8bbwe!Game"
        ));
        assert!(is_apps_folder_target(
            r"shell:appsfolder\microsoft.minecraftuwp_8wekyb3d8bbwe!game"
        ));
        assert!(!is_apps_folder_target("steam://rungameid/1"));
        assert!(!is_apps_folder_target(r"shell:AppsFolder\"));
        assert!(!is_apps_folder_target(r"C:\Games\gra\game.exe"));
    }

    #[test]
    fn epic_uri_with_ampersand_is_valid_for_shell() {
        // Regresja: `&` w URI Epic nie może blokować startu (brak `cmd`).
        let uri = "com.epicgames.launcher://apps/EpicId?action=launch&silent=true";
        assert!(is_uri_target(uri));
        assert!(uri_target_is_safe(uri));
        // Ścieżka pliku z `&`/`%` nadal odrzucana jako argument (jeden token).
        assert!(!launch_target_is_safe(r"C:\Games\A&B\game%20.exe"));
    }

    #[test]
    fn epic_start_preferuje_pelne_uri_ze_skrotu() {
        // Fortnite: adres z `Fortnite.url` (trzyczęściowy, `%3A`) → start przez klienta Epic.
        let fortnite = "com.epicgames.launcher://apps/fn%3A4fe75bbc5a674f4f9b356b5c90567da5%3AFortnite?action=launch&silent=true";
        assert!(prefer_epic_uri("epic:FortniteReleaseBuilds", fortnite));
        // Awaryjny adres z samą nazwą `app_name` — zostaje bezpośredni `.exe`.
        let fallback = "com.epicgames.launcher://apps/FortniteReleaseBuilds?action=launch&silent=true";
        assert!(!prefer_epic_uri("epic:FortniteReleaseBuilds", fallback));
        // Inne platformy / bez prefiksu epic: — bez zmian.
        assert!(!prefer_epic_uri("gog:123", fortnite));
        assert!(!prefer_epic_uri("epic:abc", r"C:\Games\gra.exe"));
    }

    #[test]
    fn target_split_handles_quoted_path_and_args() {
        let (exe, args) =
            split_target_and_args("\"C:\\Games\\My Game\\game.exe\" -novid -x").unwrap();
        assert_eq!(exe, r"C:\Games\My Game\game.exe");
        assert_eq!(args, vec!["-novid".to_string(), "-x".to_string()]);

        let (exe, args) = split_target_and_args(r"C:\Games\game.exe").unwrap();
        assert_eq!(exe, r"C:\Games\game.exe");
        assert!(args.is_empty());

        assert!(split_target_and_args("   ").is_none());
        assert!(split_target_and_args("\"\"").is_none());
    }

    #[test]
    fn uri_validation_rejects_control_quotes_and_spaces() {
        assert!(!uri_target_is_safe("steam://rungameid/1 2"));
        assert!(!uri_target_is_safe("steam://rungameid/\"1"));
        assert!(!uri_target_is_safe("steam://rungameid/1\n"));
        assert!(!uri_target_is_safe("steam://"));
        assert!(!uri_target_is_safe("nie-uri"));
        assert!(!uri_target_is_safe(&format!("steam://{}", "a".repeat(2100))));
    }

    #[test]
    fn deep_merge_overwrites_scalar() {
        let mut target = json!({ "a": 1, "b": "x" });
        deep_merge(&mut target, json!({ "a": 2 }));
        assert_eq!(target["a"], json!(2));
        assert_eq!(target["b"], json!("x"));
    }

    #[test]
    fn deep_merge_overwrites_array() {
        let mut target = json!({ "a": [1, 2, 3] });
        deep_merge(&mut target, json!({ "a": [9] }));
        assert_eq!(target["a"], json!([9]));
    }

    #[test]
    fn deep_merge_merges_nested_objects() {
        let mut target = json!({ "a": { "b": 1, "c": 2 } });
        deep_merge(&mut target, json!({ "a": { "b": 3, "d": 4 } }));
        assert_eq!(target["a"]["b"], json!(3));
        assert_eq!(target["a"]["c"], json!(2));
        assert_eq!(target["a"]["d"], json!(4));
    }

    #[test]
    fn deep_merge_replaces_object_with_scalar() {
        let mut target = json!({ "a": { "b": 1 } });
        deep_merge(&mut target, json!({ "a": 5 }));
        assert_eq!(target["a"], json!(5));
    }

    #[test]
    fn legacy_mapping_hidden_and_pinned() {
        // `view_mode` jest kluczem wycofanym — musi być ignorowany bez błędu.
        let root = json!({
            "favorites": ["g1", "g2"],
            "hidden_games": ["h1"],
            "pinned_games": ["p1", "p2"],
            "sort_mode": "last_played",
            "view_mode": "compact"
        });
        let lib = library_from_legacy(&root);
        assert_eq!(lib.favorites, vec!["g1".to_string(), "g2".to_string()]);
        assert_eq!(lib.hidden, vec!["h1".to_string()]);
        assert_eq!(lib.pinned, vec!["p1".to_string(), "p2".to_string()]);
        assert_eq!(lib.sort_mode, "last_played");
    }

    #[test]
    fn library_default_sort_mode() {
        assert_eq!(Library::default().sort_mode, "name_asc");
    }

    #[test]
    fn library_deserializes_with_missing_fields() {
        let lib: Library = serde_json::from_value(json!({ "favorites": ["a"] })).unwrap();
        assert_eq!(lib.favorites, vec!["a".to_string()]);
        assert_eq!(lib.sort_mode, "name_asc");
        assert!(lib.hidden.is_empty());
        assert!(lib.custom_games.is_empty());
        assert!(lib.last_played.is_empty());
    }

    #[test]
    fn library_ignores_removed_view_mode_key() {
        // Stary `library.json` z wycofanym polem `view_mode` musi wczytać się bez błędu.
        let lib: Library = serde_json::from_value(json!({
            "favorites": ["a"],
            "sort_mode": "platform",
            "view_mode": "compact"
        }))
        .expect("stary library.json z view_mode musi się wczytać");
        assert_eq!(lib.favorites, vec!["a".to_string()]);
        assert_eq!(lib.sort_mode, "platform");
        assert!(lib.covers.is_empty());
    }

    #[test]
    fn library_without_schema_version_reads_as_current() {
        // Stary plik bez pola → wersja legacy, po odczycie bieżąca; dane nietknięte.
        let dir = TempDir::new("lib-schema-missing");
        let path = dir.path().join("library.json");
        std::fs::write(&path, r#"{"favorites":["a"],"sort_mode":"platform"}"#).unwrap();

        let lib = read_library(&path).expect("stary library.json musi się wczytać");

        assert_eq!(lib.schema_version, CURRENT_LIBRARY_SCHEMA);
        assert_eq!(lib.favorites, vec!["a".to_string()]);
        assert_eq!(lib.sort_mode, "platform");
    }

    #[test]
    fn library_with_lower_schema_version_is_migrated() {
        // Plik jawnie w wersji 0 → migracja podnosi numer, dane bez zmian.
        let dir = TempDir::new("lib-schema-migrate");
        let path = dir.path().join("library.json");
        std::fs::write(
            &path,
            r#"{"schema_version":0,"favorites":["a"],"hidden":["b"]}"#,
        )
        .unwrap();

        let lib = read_library(&path).expect("library.json w wersji 0 musi się wczytać");

        assert_eq!(lib.schema_version, CURRENT_LIBRARY_SCHEMA);
        assert_eq!(lib.favorites, vec!["a".to_string()]);
        assert_eq!(lib.hidden, vec!["b".to_string()]);
        // Idempotencja: druga migracja nic nie zmienia.
        let mut again = lib.clone();
        migrate_library(&mut again);
        assert_eq!(again.schema_version, CURRENT_LIBRARY_SCHEMA);
    }

    #[test]
    fn write_library_always_writes_current_schema() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-schema-write");
        let _env = DataDirEnv::set(temp.path());

        // `Library::default()` ma wersję legacy — zapis wymusza bieżącą.
        let stale = Library::default();
        assert_eq!(stale.schema_version, LEGACY_LIBRARY_SCHEMA);
        write_library(&stale, false).expect("zapis biblioteki");

        let raw = std::fs::read_to_string(temp.path().join("library.json")).unwrap();
        let written: Library = serde_json::from_str(&raw).unwrap();
        assert_eq!(written.schema_version, CURRENT_LIBRARY_SCHEMA);
    }

    #[test]
    fn migruje_stare_id_ea_w_bibliotece_i_jest_idempotentna() {
        let _guard = env_lock();
        let temp = TempDir::new("ea-id-migrate");
        let _env = DataDirEnv::set(temp.path());

        let game = crate::models::Game {
            id: "ea:1184493".to_string(),
            name: "skate.".to_string(),
            platform: crate::models::Platform::Ea,
            install_dir: None,
            launch_target: String::new(),
            last_owner: None,
            exe_path: None,
            cover: None,
        };

        let mut lib = Library::default();
        lib.favorites = vec!["ea:skate.".to_string(), "steam:730".to_string()];
        lib.hidden = vec!["ea:skate.".to_string(), "ea:1184493".to_string()];
        lib.pinned = vec!["ea:ea:skate.".to_string()];
        lib.last_played.insert("ea:skate.".to_string(), 1234);
        lib.covers
            .insert("ea:skate.".to_string(), "C:\\covers\\skate.png".to_string());
        lib.covers
            .insert("ea:ea:skate.".to_string(), "C:\\covers\\legacy.png".to_string());
        lib.art.insert(
            "ea:skate.".to_string(),
            HashMap::from([("grid".to_string(), "C:\\art\\grid.png".to_string())]),
        );
        write_library(&lib, true).unwrap();

        assert!(migrate_ea_game_ids(&[game.clone()]).unwrap());
        let after = get_library().unwrap();
        assert_eq!(
            after.favorites,
            vec!["ea:1184493".to_string(), "steam:730".to_string()]
        );
        assert_eq!(
            after.hidden,
            vec!["ea:1184493".to_string()],
            "stary wpis bez duplikatu"
        );
        assert_eq!(after.pinned, vec!["ea:1184493".to_string()]);
        assert_eq!(after.last_played.get("ea:1184493"), Some(&1234));
        assert!(!after.last_played.contains_key("ea:skate."));
        assert_eq!(
            after.covers.get("ea:1184493").map(String::as_str),
            Some("C:\\covers\\skate.png")
        );
        assert!(!after.covers.contains_key("ea:skate."));
        assert!(!after.covers.contains_key("ea:ea:skate."));
        assert_eq!(
            after
                .art
                .get("ea:1184493")
                .and_then(|m| m.get("grid"))
                .map(String::as_str),
            Some("C:\\art\\grid.png")
        );
        assert!(!after.art.contains_key("ea:skate."));

        // Idempotencja: drugi przebieg bez zmian (i bez zapisu).
        assert!(!migrate_ea_game_ids(&[game]).unwrap());
    }

    #[test]
    fn reset_library_usuwa_uszkodzony_plik_zostawiajac_corrupt_i_bak() {
        let dir = TempDir::new("lib-reset-corrupt");
        let path = dir.path().join("library.json");
        let broken = "{ to nie jest json";
        std::fs::write(&path, broken).unwrap();
        let bak = dir.path().join("library.json.bak");
        let bak_content = r#"{"pinned":["dobra"]}"#;
        std::fs::write(&bak, bak_content).unwrap();

        reset_library_at(&path).expect("reset uszkodzonej biblioteki");

        assert!(!path.exists(), "uszkodzony library.json musi zniknąć");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("library.json.corrupt")).unwrap(),
            broken
        );
        assert_eq!(std::fs::read_to_string(&bak).unwrap(), bak_content);
        assert!(!dir.path().join("library.json.bak.1").exists());
    }

    #[test]
    fn reset_library_bez_pliku_nic_nie_tworzy() {
        let dir = TempDir::new("lib-reset-missing");
        let path = dir.path().join("library.json");

        reset_library_at(&path).expect("brak pliku to nie błąd");

        assert!(!path.exists());
        assert!(!dir.path().join("library.json.corrupt").exists());
        assert!(!dir.path().join("library.json.bak").exists());
    }

    #[test]
    fn reset_library_odrzuca_poprawny_plik() {
        let dir = TempDir::new("lib-reset-valid");
        let path = dir.path().join("library.json");
        let good = r#"{"pinned":["a"],"sort_mode":"platform"}"#;
        std::fs::write(&path, good).unwrap();

        let err = reset_library_at(&path).expect_err("poprawna biblioteka blokuje reset");

        assert!(err.contains("reset odrzucony"), "nieoczekiwany komunikat: {err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), good);
        assert!(!dir.path().join("library.json.corrupt").exists());
        assert!(!dir.path().join("library.json.bak").exists());
    }

    /// Odczytuje `pinned` z pliku kopii (marker kolejności w treści).
    fn pinned_of(path: &Path) -> Vec<String> {
        let raw = std::fs::read_to_string(path).expect("kopia musi istnieć");
        serde_json::from_str::<Library>(&raw)
            .expect("kopia musi być poprawnym JSON-em")
            .pinned
    }

    fn library_with_pinned(marker: &str) -> Library {
        let mut lib = Library::default();
        lib.pinned.push(marker.to_string());
        lib
    }

    #[test]
    fn pierwszy_zapis_tworzy_tylko_bak() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-bak-first");
        let _env = DataDirEnv::set(temp.path());
        std::fs::write(
            temp.path().join("library.json"),
            r#"{"pinned":["seed"]}"#,
        )
        .unwrap();

        write_library(&library_with_pinned("gen1"), true).expect("zapis biblioteki");

        assert!(temp.path().join("library.json.bak").is_file());
        for slot in 1..=3 {
            assert!(
                !temp.path().join(format!("library.json.bak.{slot}")).exists(),
                "pierwszy zapis nie może tworzyć .bak.{slot}"
            );
        }
    }

    #[test]
    fn cztery_zapisy_rotuja_kopie_w_kolejnosci() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-bak-rotate");
        let _env = DataDirEnv::set(temp.path());
        std::fs::write(temp.path().join("library.json"), r#"{"pinned":["gen0"]}"#).unwrap();

        for i in 1..=4 {
            write_library(&library_with_pinned(&format!("gen{i}")), true)
                .expect("zapis biblioteki");
        }

        assert_eq!(pinned_of(&temp.path().join("library.json.bak")), ["gen3"]);
        assert_eq!(pinned_of(&temp.path().join("library.json.bak.1")), ["gen2"]);
        assert_eq!(pinned_of(&temp.path().join("library.json.bak.2")), ["gen1"]);
        assert_eq!(pinned_of(&temp.path().join("library.json.bak.3")), ["gen0"]);
        assert!(
            !temp.path().join("library.json.bak.4").exists(),
            "łańcuch kopii kończy się na .bak.3"
        );
    }

    #[test]
    fn brak_plikow_nie_przerywa_zapisu_ani_rotacji() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-bak-missing");
        let _env = DataDirEnv::set(temp.path());

        // Pusty katalog danych: rotacja nie ma czego przesuwać.
        rotate_backups(&temp.path().join("library.json"));

        write_library(&library_with_pinned("gen1"), true)
            .expect("brak plików nie może wywalać zapisu");

        assert!(temp.path().join("library.json").is_file());
        assert!(!temp.path().join("library.json.bak").exists());
        for slot in 1..=3 {
            assert!(!temp.path().join(format!("library.json.bak.{slot}")).exists());
        }
    }

    /// Fixture v0 (bez `schema_version`) z danymi we wszystkich kolekcjach.
    const V0_FIXTURE: &str = r#"{
        "favorites": ["steam:730"],
        "pinned": ["steam:570"],
        "last_played": {"steam:730": 1700000000000},
        "covers": {"steam:730": "C:\\covers\\730.png"},
        "art": {"steam:730": {"hero": "C:\\art\\730-hero.jpg"}},
        "accounts": {"730": "konto1"}
    }"#;

    #[test]
    fn library_round_trip_zachowuje_dane_v0() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-round-trip");
        let _env = DataDirEnv::set(temp.path());
        std::fs::write(temp.path().join("library.json"), V0_FIXTURE).unwrap();

        let read = get_library().expect("odczyt library.json v0");
        assert_eq!(read.schema_version, CURRENT_LIBRARY_SCHEMA);
        assert_eq!(read.favorites, vec!["steam:730".to_string()]);
        assert_eq!(read.pinned, vec!["steam:570".to_string()]);

        write_library(&read, false).expect("zapis biblioteki");
        assert!(
            temp.path().join("library.json.bak").is_file(),
            "rolling backup musi powstać"
        );

        let again = get_library().expect("ponowny odczyt po zapisie");
        assert_eq!(again.schema_version, CURRENT_LIBRARY_SCHEMA);
        assert_eq!(again.favorites, vec!["steam:730".to_string()]);
        assert_eq!(again.pinned, vec!["steam:570".to_string()]);
        assert_eq!(again.last_played.get("steam:730"), Some(&1_700_000_000_000));
        assert_eq!(
            again.covers.get("steam:730").map(String::as_str),
            Some("C:\\covers\\730.png")
        );
        assert_eq!(
            again
                .art
                .get("steam:730")
                .and_then(|kinds| kinds.get("hero"))
                .map(String::as_str),
            Some("C:\\art\\730-hero.jpg")
        );
        assert_eq!(again.accounts.get("730").map(String::as_str), Some("konto1"));
    }

    #[test]
    fn pusty_zapis_nie_nadpisuje_biblioteki_z_danymi() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-guard");
        let _env = DataDirEnv::set(temp.path());
        let path = temp.path().join("library.json");
        std::fs::write(&path, V0_FIXTURE).unwrap();
        let before = std::fs::read_to_string(&path).unwrap();

        let err = set_library(Library::default(), None)
            .expect_err("pusta biblioteka nie może nadpisać pliku z danymi");
        assert!(
            err.contains("odmowa nadpisania pustą biblioteką"),
            "nieoczekiwany błąd: {err}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        // Furtka `force` nadal pozwala (świadome wyczyszczenie przez użytkownika).
        set_library(Library::default(), Some(true)).expect("force=true ma zapisać");
        let cleared: Library = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(cleared.favorites.is_empty());
    }

    #[test]
    fn brak_pliku_daje_pusta_biblioteke_bez_bledu() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-missing");
        let _env = DataDirEnv::set(temp.path());

        let lib = get_library().expect("brak pliku to pierwsze uruchomienie, nie błąd");
        assert!(lib.favorites.is_empty());
        assert!(lib.art.is_empty());
        assert_eq!(lib.sort_mode, "name_asc");
        assert_eq!(lib.schema_version, CURRENT_LIBRARY_SCHEMA);
    }

    #[test]
    fn uszkodzony_json_zwraca_blad_zamiast_pustej_biblioteki() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-corrupt");
        let _env = DataDirEnv::set(temp.path());
        let path = temp.path().join("library.json");
        let corrupt = "{ to nie jest json";
        std::fs::write(&path, corrupt).unwrap();

        let err = get_library().expect_err("uszkodzony plik musi zwrócić błąd");
        assert!(err.contains("library.json"), "brak ścieżki w błędzie: {err}");
        // Odczyt nie może nadpisać ani skasować danych: plik zostaje bajt w bajt.
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
        // Diagnostyka trafia do kopii `.corrupt` obok oryginału.
        assert_eq!(
            std::fs::read_to_string(temp.path().join("library.json.corrupt")).unwrap(),
            corrupt
        );
    }

    #[test]
    fn nieczytelny_plik_zwraca_blad_io_zamiast_pustej_biblioteki() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-unreadable");
        let _env = DataDirEnv::set(temp.path());
        // Katalog w miejscu pliku daje błąd I/O inny niż „nie ma pliku”.
        let path = temp.path().join("library.json");
        std::fs::create_dir(&path).unwrap();

        let err = get_library().expect_err("błąd I/O musi zwrócić błąd, nie pustą bibliotekę");
        assert!(
            err.contains("Nie można odczytać pliku"),
            "nieoczekiwany komunikat: {err}"
        );
        assert!(path.is_dir(), "odczyt nie może usunąć zastanego wpisu");
    }

    #[test]
    fn update_library_przerywa_zapis_gdy_biblioteka_uszkodzona() {
        let _guard = env_lock();
        let temp = TempDir::new("lib-rmw-corrupt");
        let _env = DataDirEnv::set(temp.path());
        let path = temp.path().join("library.json");
        let corrupt = "{\"schema_version\": 0, uszkodzone";
        std::fs::write(&path, corrupt).unwrap();

        let err = update_library(|lib| {
            lib.sort_mode = "date_desc".to_string();
            Ok(())
        })
        .expect_err("RMW musi przerwać zapis przy nieczytelnym pliku");
        assert!(err.contains("library.json"), "brak ścieżki w błędzie: {err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), corrupt);
    }

    #[test]
    fn add_custom_game_tworzy_wpis_i_zwraca_id() {
        let temp = TempDir::new("custom-add");
        let exe = temp.path().join("Moja Gra.EXE");
        std::fs::write(&exe, b"stub").unwrap();

        with_data_dir(temp.path(), || {
            let game = add_custom_game(
                "  Moja Gra  ".to_string(),
                exe.to_string_lossy().into_owned(),
                None,
            )
            .expect("poprawne dane muszą dodać grę");

            assert_eq!(game.name, "Moja Gra");
            assert_eq!(game.platform, "other");
            assert!(game.added_at > 0, "added_at musi być ms epoch");
            let hex = game
                .id
                .strip_prefix("custom:")
                .expect("id musi mieć prefiks custom:");
            assert_eq!(hex.len(), 32, "id: {}", game.id);
            assert!(
                hex.chars().all(|c| c.is_ascii_hexdigit()),
                "id musi być hex: {}",
                game.id
            );

            let library = get_library().expect("odczyt biblioteki");
            assert_eq!(library.custom_games.len(), 1);
            assert_eq!(library.custom_games[0].id, game.id);
            assert_eq!(library.custom_games[0].exe_path, display_path(&exe.canonicalize().unwrap()));
        });
    }

    #[test]
    fn add_custom_game_odrzuca_bledne_dane_bez_zmian_w_bibliotece() {
        let temp = TempDir::new("custom-invalid");
        let exe = temp.path().join("gra.exe");
        std::fs::write(&exe, b"stub").unwrap();
        let txt = temp.path().join("gra.txt");
        std::fs::write(&txt, b"stub").unwrap();
        let exe_path = exe.to_string_lossy().into_owned();

        with_data_dir(temp.path(), || {
            assert!(add_custom_game("   ".to_string(), exe_path.clone(), None).is_err());
            assert!(
                add_custom_game("x".repeat(CUSTOM_GAME_NAME_MAX + 1), exe_path.clone(), None)
                    .is_err()
            );
            let missing = temp.path().join("brak.exe").to_string_lossy().into_owned();
            assert!(add_custom_game("Gra".to_string(), missing, None).is_err());
            assert!(add_custom_game(
                "Gra".to_string(),
                txt.to_string_lossy().into_owned(),
                None
            )
            .is_err());
            assert!(add_custom_game(
                "Gra".to_string(),
                exe_path.clone(),
                Some("nieznana".to_string())
            )
            .is_err());

            let library = get_library().expect("odczyt biblioteki");
            assert!(
                library.custom_games.is_empty(),
                "błędne dane nie mogą zapisać wpisu"
            );
        });
    }

    #[test]
    fn set_custom_game_path_naprawia_sciezke_i_czysci_flage() {
        let temp = TempDir::new("custom-repair");
        let exe = temp.path().join("Nowa Gra.EXE");
        std::fs::write(&exe, b"stub").unwrap();

        with_data_dir(temp.path(), || {
            update_library(|library| {
                library.custom_games.push(CustomGame {
                    id: "custom:do-naprawy".to_string(),
                    name: "Gra".to_string(),
                    exe_path: r"D:\Inny PC\gra.exe".to_string(),
                    platform: "other".to_string(),
                    needs_repair: Some(true),
                    ..CustomGame::default()
                });
                Ok(())
            })
            .expect("zapis stanu wyjściowego");

            let game = set_custom_game_path(
                "  custom:do-naprawy  ".to_string(),
                exe.to_string_lossy().into_owned(),
            )
            .expect("poprawna ścieżka musi naprawić wpis");

            let expected = display_path(&exe.canonicalize().unwrap());
            assert_eq!(game.exe_path, expected);
            assert_eq!(game.needs_repair, None, "flaga naprawy musi zniknąć");

            let library = get_library().expect("odczyt biblioteki");
            assert_eq!(library.custom_games.len(), 1, "RMW nie może gubić wpisów");
            assert_eq!(library.custom_games[0].exe_path, expected);
            assert_eq!(library.custom_games[0].needs_repair, None);

            let raw = std::fs::read_to_string(temp.path().join("library.json"))
                .expect("odczyt library.json");
            assert!(
                !raw.contains("needs_repair"),
                "wyzerowana flaga nie może trafić do pliku: {raw}"
            );
        });
    }

    #[test]
    fn set_custom_game_path_nieznane_id_zwraca_blad() {
        let temp = TempDir::new("custom-repair-missing");
        let exe = temp.path().join("gra.exe");
        std::fs::write(&exe, b"stub").unwrap();

        with_data_dir(temp.path(), || {
            update_library(|library| {
                library.custom_games.push(CustomGame {
                    id: "custom:inna".to_string(),
                    name: "Gra".to_string(),
                    exe_path: r"D:\Inny PC\gra.exe".to_string(),
                    platform: "other".to_string(),
                    needs_repair: Some(true),
                    ..CustomGame::default()
                });
                Ok(())
            })
            .expect("zapis stanu wyjściowego");

            let err = set_custom_game_path(
                "custom:brak".to_string(),
                exe.to_string_lossy().into_owned(),
            )
            .expect_err("nieznane id musi być błędem");
            assert!(err.contains("custom:brak"), "brak id w błędzie: {err}");

            let library = get_library().expect("odczyt biblioteki");
            assert_eq!(library.custom_games.len(), 1, "biblioteka bez zmian");
            assert_eq!(library.custom_games[0].exe_path, r"D:\Inny PC\gra.exe");
            assert_eq!(library.custom_games[0].needs_repair, Some(true));
        });
    }

    #[test]
    fn set_custom_game_path_odrzuca_bledna_sciezke_i_zostawia_flage() {
        let temp = TempDir::new("custom-repair-invalid");
        let txt = temp.path().join("gra.txt");
        std::fs::write(&txt, b"stub").unwrap();

        with_data_dir(temp.path(), || {
            update_library(|library| {
                library.custom_games.push(CustomGame {
                    id: "custom:do-naprawy".to_string(),
                    name: "Gra".to_string(),
                    exe_path: r"D:\Inny PC\gra.exe".to_string(),
                    platform: "other".to_string(),
                    needs_repair: Some(true),
                    ..CustomGame::default()
                });
                Ok(())
            })
            .expect("zapis stanu wyjściowego");

            let missing = temp.path().join("brak.exe").to_string_lossy().into_owned();
            assert!(set_custom_game_path("custom:do-naprawy".to_string(), missing).is_err());
            assert!(set_custom_game_path(
                "custom:do-naprawy".to_string(),
                txt.to_string_lossy().into_owned()
            )
            .is_err());

            let library = get_library().expect("odczyt biblioteki");
            assert_eq!(library.custom_games[0].exe_path, r"D:\Inny PC\gra.exe");
            assert_eq!(
                library.custom_games[0].needs_repair,
                Some(true),
                "nieudana walidacja nie może czyścić flagi"
            );
        });
    }

    #[test]
    fn remove_custom_game_usuwa_wpis() {
        let temp = TempDir::new("custom-remove");
        let exe = temp.path().join("gra.exe");
        std::fs::write(&exe, b"stub").unwrap();

        with_data_dir(temp.path(), || {
            let game = add_custom_game(
                "Gra".to_string(),
                exe.to_string_lossy().into_owned(),
                Some("Steam".to_string()),
            )
            .expect("dodanie gry");
            assert_eq!(game.platform, "steam", "platforma bez względu na wielkość liter");

            remove_custom_game(game.id.clone()).expect("usunięcie istniejącego wpisu");
            assert!(get_library().unwrap().custom_games.is_empty());

            // Drugie usunięcie tego samego id to jawny błąd.
            assert!(remove_custom_game(game.id).is_err());
        });
    }

    #[test]
    fn add_custom_game_dwa_razy_nie_gubi_wpisow() {
        let temp = TempDir::new("custom-twice");
        let exe = temp.path().join("gra.exe");
        std::fs::write(&exe, b"stub").unwrap();
        let exe_path = exe.to_string_lossy().into_owned();

        with_data_dir(temp.path(), || {
            let first = add_custom_game("Pierwsza".to_string(), exe_path.clone(), None)
                .expect("pierwsze dodanie");
            let second =
                add_custom_game("Druga".to_string(), exe_path, None).expect("drugie dodanie");
            assert_ne!(first.id, second.id, "id muszą być unikalne");

            let library = get_library().expect("odczyt biblioteki");
            assert_eq!(library.custom_games.len(), 2, "RMW nie może gubić wpisów");
        });
    }

    #[test]
    fn pinned_accounts_sanitize_dedup_invalid_and_limit() {
        // 7 poprawnych ID + duplikat + wpisy niepoprawne (16 cyfr, litera, spacje).
        let ids: Vec<String> = vec![
            "76561190000000001".into(),
            "76561190000000001".into(),   // duplikat
            "7656119000000000".into(),    // 16 cyfr
            "7656119000000000X".into(),   // litera
            " 76561190000000002 ".into(), // spacje wokół — poprawny po trimie
            "76561190000000003".into(),
            "76561190000000004".into(),
            "76561190000000005".into(),
            "76561190000000006".into(),
            "76561190000000007".into(), // ponad limit
        ];
        let cleaned = sanitize_pinned_accounts(&ids);
        assert_eq!(cleaned.len(), MAX_PINNED_STEAM_ACCOUNTS);
        assert_eq!(cleaned[0], "76561190000000001");
        assert_eq!(cleaned[1], "76561190000000002");
        assert_eq!(
            cleaned,
            vec![
                "76561190000000001".to_string(),
                "76561190000000002".to_string(),
                "76561190000000003".to_string(),
                "76561190000000004".to_string(),
                "76561190000000005".to_string(),
                "76561190000000006".to_string(),
            ]
        );
        // Sanityzacja jest idempotentna.
        assert_eq!(sanitize_pinned_accounts(&cleaned), cleaned);
    }

    #[test]
    fn pinned_accounts_value_sanitized_on_read_and_write() {
        let mut root = json!({
            "slots": 6,
            "pinned_steam_accounts": ["76561190000000000", "76561190000000000", "zle", 42]
        });
        sanitize_pinned_in_value(&mut root);
        assert_eq!(root["slots"], json!(6));
        assert_eq!(root["pinned_steam_accounts"], json!(["76561190000000000"]));

        // Zły typ pola → pusta tablica; brak klucza → klucz nie powstaje.
        let mut bad = json!({ "pinned_steam_accounts": "tekst" });
        sanitize_pinned_in_value(&mut bad);
        assert_eq!(bad["pinned_steam_accounts"], json!([]));

        let mut legacy = json!({ "slots": 4 });
        sanitize_pinned_in_value(&mut legacy);
        assert!(legacy.get("pinned_steam_accounts").is_none());
    }

    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::MutexGuard;

    /// Unikalny katalog tymczasowy, usuwany po zakończeniu testu.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "finallauncher-test-{tag}-{}-{unique}",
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

    /// Serializuje testy ruszające `FINALLAUNCHER_DATA_DIR` (globalny stan procesu).
    fn env_lock() -> MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ustawia `FINALLAUNCHER_DATA_DIR` na czas życia strażnika, potem przywraca.
    struct DataDirEnv(Option<std::ffi::OsString>);

    impl DataDirEnv {
        fn set(dir: &Path) -> Self {
            let previous = std::env::var_os(DATA_DIR_ENV);
            std::env::set_var(DATA_DIR_ENV, dir);
            Self(previous)
        }
    }

    impl Drop for DataDirEnv {
        fn drop(&mut self) {
            match self.0.take() {
                Some(value) => std::env::set_var(DATA_DIR_ENV, value),
                None => std::env::remove_var(DATA_DIR_ENV),
            }
        }
    }

    #[test]
    fn migration_copies_old_file_and_retires_source() {
        let legacy = TempDir::new("migrate-legacy");
        let target = TempDir::new("migrate-target");
        let source = legacy.path().join("widget_config.json");
        let content = r#"{"steamgriddb_api_key": "abc"}"#;
        std::fs::write(&source, content).unwrap();
        let dest = target.path().join("widget_config.json");

        migrate_file_from("widget_config.json", &dest, std::slice::from_ref(&source));

        assert_eq!(std::fs::read_to_string(&dest).unwrap(), content);
        assert!(!source.exists(), "stary plik nie może zostać aktywny");
        assert!(legacy.path().join("widget_config.json.migrated").is_file());
    }

    #[test]
    fn migration_skips_existing_destination_and_keeps_source() {
        let legacy = TempDir::new("migrate-keep");
        let target = TempDir::new("migrate-keep-target");
        let source = legacy.path().join("library.json");
        std::fs::write(&source, r#"{"favorites":["old"]}"#).unwrap();
        let dest = target.path().join("library.json");
        std::fs::write(&dest, r#"{"favorites":["new"]}"#).unwrap();

        migrate_file_from("library.json", &dest, std::slice::from_ref(&source));

        assert_eq!(
            std::fs::read_to_string(&dest).unwrap(),
            r#"{"favorites":["new"]}"#
        );
        assert!(source.is_file(), "źródło nietknięte, gdy cel istnieje");
    }

    #[test]
    fn env_override_wins_for_data_dir() {
        let _guard = env_lock();
        let temp = TempDir::new("env");
        let _env = DataDirEnv::set(temp.path());

        assert_eq!(data_dir(), temp.path());
        assert_eq!(config_file_path(), temp.path().join("widget_config.json"));
        assert_eq!(library_file_path(), temp.path().join("library.json"));
        // Sama ścieżka nie tworzy katalogu ani plików (zapis robi to później).
        assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
    }

    #[test]
    fn sidecar_path_lands_in_data_dir() {
        let _guard = env_lock();
        let temp = TempDir::new("sidecar");
        let _env = DataDirEnv::set(temp.path());

        let path = sidecar_path("remote_art_negative.json");
        assert_eq!(path, temp.path().join("remote_art_negative.json"));
        assert_eq!(path, data_dir().join("remote_art_negative.json"));
    }
}
