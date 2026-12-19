//! Sprawdzanie aktualizacji FinalLauncher.
//!
//! Tylko odczyt wydania z GitHuba (`latest.json` opublikowany przy release)
//! i otwarcie strony wydania w domyślnej przeglądarce. Brak pobierania,
//! brak instalacji — aktualizacja pozostaje po stronie użytkownika.

use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::Emitter;
use tauri_plugin_updater::UpdaterExt;

/// Manifest najnowszego wydania (asset `latest.json` w GitHub Releases).
pub const UPDATE_URL: &str =
    "https://github.com/agentdaycare/FinalLauncher/releases/latest/download/latest.json";

/// Strona wydań — fallback, gdy `latest.json` nie podaje własnego `url`.
pub const FALLBACK_RELEASE_URL: &str =
    "https://github.com/agentdaycare/FinalLauncher/releases/latest";

/// Prefiks, od którego musi zaczynać się adres otwierany w przeglądarce.
const ALLOWED_RELEASE_PREFIX: &str =
    "https://github.com/agentdaycare/FinalLauncher/releases";

/// Wynik sprawdzenia aktualizacji zwracany frontendowi.
///
/// Komenda [`check_for_updates`] nigdy nie zwraca błędu w sensie Tauri —
/// problem (sieć, timeout, 404, zły JSON) ląduje w `error`, a `available`
/// zostaje `false`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    current: String,
    latest: Option<String>,
    available: bool,
    notes: Option<String>,
    url: Option<String>,
    error: Option<String>,
}

/// Zawartość `latest.json` z wydania na GitHubie.
#[derive(Debug, Clone, Deserialize)]
struct LatestJson {
    version: String,
    #[serde(default)]
    notes: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

/// Parsuje wersję `x.y.z` (opcjonalnie poprzedzoną `v`/`V`) do krotki liczb.
///
/// Kanał jest stabilny, więc **pre-release** (`-beta`, `-rc1`) jest odrzucany
/// (`None`). Metadane budowania po `+` są ignorowane (nie wpływają na kolejność).
/// Śmieci, zbyt krótkie (`1.2`) lub zbyt długie (`1.2.3.4`) wersje → `None`.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let trimmed = s.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    // Metadane `+build` ignorujemy — odcinamy je przed sprawdzaniem pre-release.
    let core = without_v.split('+').next().unwrap_or("");
    // Pre-release (kanał stabilny) — odrzucamy.
    if core.contains('-') {
        return None;
    }
    let mut parts = core.split('.');
    let major = parse_number(parts.next()?)?;
    let minor = parse_number(parts.next()?)?;
    let patch = parse_number(parts.next()?)?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn parse_number(part: &str) -> Option<u64> {
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    part.parse::<u64>().ok()
}

/// Czy wersja `latest` jest nowsza od `current` (porównanie krotek).
///
/// Nieparsowalna wersja po którejkolwiek stronie → `false` (bez paniki).
pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

/// Czy adres mieści się w wydaniach FinalLauncher na GitHubie.
///
/// Wymaga dokładnego prefiksu HTTPS (`https://github.com/agentdaycare/FinalLauncher/releases`),
/// granicy ścieżki po prefiksie (`/`, `?`, `#` albo koniec) oraz braku białych
/// znaków, znaków sterujących i cudzysłowów. Inne schematy (`http://`,
/// `javascript:`, `file:`), inne hosty i repozytoria są odrzucane.
fn is_allowed_release_url(url: &str) -> bool {
    if !url.starts_with(ALLOWED_RELEASE_PREFIX) {
        return false;
    }
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
    {
        return false;
    }
    let rest = &url[ALLOWED_RELEASE_PREFIX.len()..];
    rest.is_empty() || rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('#')
}

/// Pobiera i parsuje `latest.json` z GitHuba.
///
/// Komunikaty błędów są po polsku i nie zawierają szczegółów technicznych
/// (te trafiają tylko do logu).
async fn fetch_latest(app: &tauri::AppHandle) -> Result<LatestJson, String> {
    let user_agent = format!("FinalLauncher/{}", app.package_info().version);
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(8))
        .user_agent(user_agent)
        .build()
        .map_err(|e| {
            log::warn!("[updater] Nie udało się utworzyć klienta HTTP: {e}");
            "Nie udało się sprawdzić aktualizacji.".to_string()
        })?;

    let response = client.get(UPDATE_URL).send().await.map_err(|e| {
        log::warn!("[updater] Żądanie aktualizacji nie powiodło się: {e}");
        "Nie udało się połączyć z serwerem aktualizacji. Sprawdź połączenie z internetem."
            .to_string()
    })?;

    let status = response.status();
    if !status.is_success() {
        log::warn!("[updater] Serwer aktualizacji zwrócił status {status}");
        return Err(if status.as_u16() == 404 {
            "Nie znaleziono informacji o najnowszym wydaniu.".to_string()
        } else {
            "Serwer aktualizacji zwrócił błąd. Spróbuj ponownie później.".to_string()
        });
    }

    const MAX_BODY_BYTES: usize = 64 * 1024;
    let bytes = response.bytes().await.map_err(|e| {
        log::warn!("[updater] Nie udało się odczytać odpowiedzi aktualizacji: {e}");
        "Nie udało się połączyć z serwerem aktualizacji. Sprawdź połączenie z internetem."
            .to_string()
    })?;
    if bytes.len() > MAX_BODY_BYTES {
        log::warn!(
            "[updater] Odpowiedź serwera aktualizacji za duża: {} bajtów",
            bytes.len()
        );
        return Err("Odpowiedź serwera jest za duża.".to_string());
    }
    serde_json::from_slice::<LatestJson>(&bytes).map_err(|e| {
        log::warn!("[updater] Nieprawidłowy plik latest.json: {e}");
        "Odpowiedź serwera aktualizacji ma nieprawidłowy format.".to_string()
    })
}

/// Sprawdza, czy jest dostępna nowsza wersja FinalLaunchera.
///
/// Nigdy nie zwraca `Err` — każdy problem trafia do pola `error`
/// (`available: false`).
#[tauri::command]
pub async fn check_for_updates(app: tauri::AppHandle) -> UpdateCheckResult {
    let current = app.package_info().version.to_string();
    match fetch_latest(&app).await {
        Ok(latest_json) => {
            let available = is_newer(&latest_json.version, &current);
            let url = latest_json
                .url
                .filter(|u| is_allowed_release_url(u))
                .unwrap_or_else(|| FALLBACK_RELEASE_URL.to_string());
            UpdateCheckResult {
                current,
                latest: Some(latest_json.version),
                available,
                notes: latest_json.notes,
                url: Some(url),
                error: None,
            }
        }
        Err(message) => UpdateCheckResult {
            current,
            latest: None,
            available: false,
            notes: None,
            url: None,
            error: Some(message),
        },
    }
}

/// Otwiera stronę wydania w domyślnej przeglądarce.
///
/// Akceptuje wyłącznie adresy z [`is_allowed_release_url`] (HTTPS, repozytorium
/// FinalLauncher, ścieżka `releases...`).
#[tauri::command]
pub fn open_release_url(url: String) -> Result<(), String> {
    if !is_allowed_release_url(&url) {
        return Err(
            "Odmówiono otwarcia adresu — dozwolone są wyłącznie wydania FinalLauncher na GitHubie."
                .to_string(),
        );
    }
    open_in_browser(&url)
}

/// Postęp pobierania/instalacji aktualizacji (zdarzenie `update-progress`).
///
/// `stage`: `"downloading"`, `"installing"` albo `"restarting"`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub stage: String,
}

/// Globalna flaga re-entrancy: `true`, gdy trwa pobieranie/instalacja aktualizacji.
static INSTALLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Strażnik przywracający [`INSTALLING`] przy wyjściu z `install_update`
/// (błąd albo zwykły return). Przy `std::process::exit` nie ma znaczenia.
struct InstallGuard;

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALLING.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Pobiera podpisany pakiet aktualizacji z GitHub Releases i uruchamia
/// instalator NSIS w trybie passive (`installMode` z `tauri.conf.json`).
///
/// Postęp jest wysyłany do frontendu zdarzeniem `update-progress`. Na Windows
/// plugin po uruchomieniu instalatora kończy proces (`process::exit(0)`),
/// a instalator NSIS sam restartuje aplikację (`/R`); ścieżka `"restarting"`
/// + `app.restart()` obsługuje pozostałe platformy.
///
/// Re-entrancy: równoległe wywołanie w trakcie instalacji zwraca błąd
/// „Aktualizacja jest już w trakcie instalacji.”.
#[tauri::command]
pub async fn install_update(app: tauri::AppHandle) -> Result<(), String> {
    if INSTALLING.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return Err("Aktualizacja jest już w trakcie instalacji.".to_string());
    }
    // Strażnik utworzony zaraz po udanym `swap` — każdy `?`/return poniżej go zwolni.
    let _guard = InstallGuard;

    let updater = app.updater().map_err(|e| {
        log::warn!("[updater] Nie udało się utworzyć aktualizatora: {e}");
        format!("Nie udało się sprawdzić aktualizacji: {e}")
    })?;
    let update = updater
        .check()
        .await
        .map_err(|e| {
            log::warn!("[updater] Sprawdzenie aktualizacji nie powiodło się: {e}");
            format!("Nie udało się sprawdzić aktualizacji: {e}")
        })?
        .ok_or_else(|| "Brak dostępnej aktualizacji.".to_string())?;

    // Wspólny licznik dla `on_chunk` (FnMut) i `on_finish` (FnOnce).
    let progress = Arc::new(Mutex::new((0u64, None::<u64>)));

    let progress_chunk = Arc::clone(&progress);
    let app_chunk = app.clone();
    let progress_finish = Arc::clone(&progress);
    let app_finish = app.clone();

    let result = update
        .download_and_install(
            move |chunk_len: usize, chunk_total: Option<u64>| {
                let payload = {
                    let mut state = match progress_chunk.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    state.0 = state.0.saturating_add(chunk_len as u64);
                    if chunk_total.is_some() {
                        state.1 = chunk_total;
                    }
                    UpdateProgress {
                        downloaded: state.0,
                        total: state.1,
                        stage: "downloading".into(),
                    }
                };
                let _ = app_chunk.emit("update-progress", payload);
            },
            move || {
                let payload = {
                    let state = match progress_finish.lock() {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                    UpdateProgress {
                        downloaded: state.0,
                        total: state.1,
                        stage: "installing".into(),
                    }
                };
                let _ = app_finish.emit("update-progress", payload);
            },
        )
        .await;

    if let Err(e) = result {
        log::warn!("[updater] Instalacja aktualizacji nie powiodła się: {e}");
        return Err(format!("Nie udało się zainstalować aktualizacji: {e}"));
    }

    // Na Windows instalator NSIS kończy proces zanim `app.restart()` zostanie
    // wykonane; ten etap i restart dotyczą pozostałych platform.
    let payload = {
        let state = match progress.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        UpdateProgress {
            downloaded: state.0,
            total: state.1,
            stage: "restarting".into(),
        }
    };
    let _ = app.emit("update-progress", payload);
    app.restart()
}

#[cfg(target_os = "windows")]
fn open_in_browser(url: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    let operation = wide("open");
    let file = wide(url);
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
    if (ret as isize) > 32 {
        Ok(())
    } else {
        log::warn!(
            "[updater] ShellExecuteW nie otworzył przeglądarki (kod {})",
            ret as isize
        );
        Err("Nie udało się otworzyć przeglądarki".to_string())
    }
}

#[cfg(not(target_os = "windows"))]
fn open_in_browser(_url: &str) -> Result<(), String> {
    Err("Nie udało się otworzyć przeglądarki".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version_accepts_xyz_and_v_prefix() {
        assert_eq!(parse_version("0.1.34"), Some((0, 1, 34)));
        assert_eq!(parse_version("v0.1.35"), Some((0, 1, 35)));
        assert_eq!(parse_version("V1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version(" 2.10.0 "), Some((2, 10, 0)));
        // metadane budowania są ignorowane
        assert_eq!(parse_version("1.2.3+build.7"), Some((1, 2, 3)));
        assert_eq!(parse_version("1.2.3+build-7"), Some((1, 2, 3)));
    }

    #[test]
    fn parse_version_rejects_garbage_and_short() {
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("abc"), None);
        assert_eq!(parse_version("1"), None);
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.2.x"), None);
        assert_eq!(parse_version("1..3"), None);
        assert_eq!(parse_version("-1.2.3"), None);
    }

    #[test]
    fn parse_version_rejects_prerelease() {
        assert_eq!(parse_version("0.1.35-beta.1"), None);
        assert_eq!(parse_version("v0.2.0-rc1"), None);
        assert_eq!(parse_version("1.0.0-alpha"), None);
        assert_eq!(parse_version("1.2.3-rc1"), None);
    }

    #[test]
    fn is_newer_compares_numerically() {
        assert!(is_newer("0.1.35", "0.1.34"));
        assert!(!is_newer("0.1.34", "0.1.35"));
        assert!(!is_newer("0.1.34", "0.1.34"));
        assert!(is_newer("0.2.0", "0.1.99"));
        assert!(is_newer("0.1.10", "0.1.9"));
        assert!(is_newer("v0.2.0", "0.1.34"));
        assert!(!is_newer("v0.1.34", "0.1.34"));
    }

    #[test]
    fn is_newer_false_for_unparsable() {
        assert!(!is_newer("nie-wersja", "0.1.34"));
        assert!(!is_newer("0.1.35", "nie-wersja"));
        assert!(!is_newer("0.1.35-rc1", "0.1.34"));
    }

    #[test]
    fn latest_json_deserializes_with_notes_and_url() {
        let raw = r#"{"version":"0.1.35","notes":"Poprawki","url":"https://github.com/agentdaycare/FinalLauncher/releases/tag/v0.1.35"}"#;
        let parsed: LatestJson = serde_json::from_str(raw).expect("poprawny JSON");
        assert_eq!(parsed.version, "0.1.35");
        assert_eq!(parsed.notes.as_deref(), Some("Poprawki"));
        assert_eq!(
            parsed.url.as_deref(),
            Some("https://github.com/agentdaycare/FinalLauncher/releases/tag/v0.1.35")
        );
    }

    #[test]
    fn latest_json_deserializes_without_optional_fields() {
        let raw = r#"{"version":"0.1.35"}"#;
        let parsed: LatestJson = serde_json::from_str(raw).expect("poprawny JSON");
        assert_eq!(parsed.version, "0.1.35");
        assert!(parsed.notes.is_none());
        assert!(parsed.url.is_none());
    }

    #[test]
    fn latest_json_requires_version() {
        assert!(serde_json::from_str::<LatestJson>(r#"{"notes":"brak wersji"}"#).is_err());
        assert!(serde_json::from_str::<LatestJson>("nie json").is_err());
    }

    #[test]
    fn update_check_result_serializes_camel_case() {
        let result = UpdateCheckResult {
            current: "0.1.34".into(),
            latest: Some("0.1.35".into()),
            available: true,
            notes: None,
            url: Some(FALLBACK_RELEASE_URL.into()),
            error: None,
        };
        let json = serde_json::to_string(&result).expect("serializacja");
        assert!(json.contains("\"current\":\"0.1.34\""));
        assert!(json.contains("\"latest\":\"0.1.35\""));
        assert!(json.contains("\"available\":true"));
        assert!(json.contains("\"url\":"));
        assert!(json.contains("\"error\":null"));
    }

    #[test]
    fn allowed_release_url_accepts_github_release_paths() {
        assert!(is_allowed_release_url(
            "https://github.com/agentdaycare/FinalLauncher/releases/latest"
        ));
        assert!(is_allowed_release_url(
            "https://github.com/agentdaycare/FinalLauncher/releases/tag/v0.1.35"
        ));
        assert!(is_allowed_release_url(FALLBACK_RELEASE_URL));
        assert!(is_allowed_release_url(ALLOWED_RELEASE_PREFIX));
    }

    #[test]
    fn allowed_release_url_rejects_other_urls() {
        assert!(!is_allowed_release_url(""));
        assert!(!is_allowed_release_url(
            "http://github.com/agentdaycare/FinalLauncher/releases/latest"
        ));
        assert!(!is_allowed_release_url(
            "javascript:alert(1)"
        ));
        assert!(!is_allowed_release_url(
            "file:///C:/Windows/System32/calc.exe"
        ));
        assert!(!is_allowed_release_url(
            "https://evil.com/agentdaycare/FinalLauncher/releases/latest"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/agentdaycare/FinalLauncher/releases-evil"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/inny/FinalLauncher/releases/latest"
        ));
        assert!(!is_allowed_release_url(
            "https://github.com/agentdaycare/FinalLauncher/releases/latest \"x"
        ));
    }
}
