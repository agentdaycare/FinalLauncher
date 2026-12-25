//! Automatyczne dociąganie brakujących grafik (ikona + baner) po skanie launcherów.
//!
//! Przebieg działa w tle, po skanie wszystkich platform, i korzysta wyłącznie
//! z istniejącego klienta SteamGridDB ([`crate::artwork`]). Kolejność
//! rozwiązywania gry: appid platformy (`steam`) → [`steam_appid`] po tytule →
//! autocomplete SGDB po nazwie. Gra bez trafienia trafia do cache negatywnego
//! (`remote_art_negative.json`, TTL 7 dni), więc nie jest pytana ponownie;
//! błąd sieci/HTTP nie trafia do cache — następny przebieg pyta ponownie.
//!
//! „Baner” to kafelek 16:9 z UI (`ArtKind::Grid`, plik `grid_wide.*`): najpierw
//! `grids` SGDB, a gdy gra ich nie ma — pierwszy sensowny `heroes`.
//!
//! [`steam_appid`]: crate::artwork::steam_appid

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::Emitter;

use crate::artwork::{self, ArtKind};
use crate::config;
use crate::error::AppError;
use crate::models::{Game, Platform};

/// Twardy odstęp między requestami do API SteamGridDB.
const THROTTLE_MS: u64 = 1500;
/// TTL cache negatywnego: 7 dni.
const NEGATIVE_TTL_SECS: u64 = 7 * 24 * 60 * 60;
/// Nazwa pliku cache negatywnego (obok `library.json`).
const NEGATIVE_FILE: &str = "remote_art_negative.json";
/// Nazwa eventu postępu (`{done, total, found, skipped, failed}`).
const PROGRESS_EVENT: &str = "fl:autofetch-progress";
/// Rodzaje grafiki uzupełniane automatycznie (kolejność = priorytet).
const KINDS: [ArtKind; 2] = [ArtKind::Grid, ArtKind::Icon];
/// Klucz configu: przełącznik auto-pobierania grafiki (bool, domyślnie `true`).
const AUTO_KEY: &str = "remote_art_auto";

/// Flaga „przebieg trwa”; drugie wywołanie kończy się natychmiast.
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Natychmiastowa odpowiedź komendy [`autofetch_missing_art`].
#[derive(Debug, Clone, Serialize)]
pub struct AutofetchReport {
    /// Czy uruchomiono nowy przebieg w tle.
    pub started: bool,
    /// Liczba gier znana w chwili startu (0 — skan jeszcze trwa).
    pub total: usize,
    /// Powód pominięcia: `disabled` | `no_api_key` | `already_running`.
    pub reason: Option<String>,
}

/// Payload eventu `fl:autofetch-progress`.
#[derive(Debug, Clone, Serialize)]
struct AutofetchProgress {
    done: usize,
    total: usize,
    found: usize,
    skipped: usize,
    /// Błędy pobrania (HTTP/sieć/zapis) — nie liczone jako `skipped`.
    failed: usize,
}

/// Wpis cache negatywnego: czas nieudanej próby + powód.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct NegativeEntry {
    ts_unix: u64,
    reason: String,
}

impl AutofetchReport {
    /// Raport „nie uruchomiono” z podanym powodem.
    fn not_started(reason: &str) -> Self {
        Self {
            started: false,
            total: 0,
            reason: Some(reason.to_string()),
        }
    }
}

/// Komenda Tauri: uruchamia w tle uzupełnianie brakujących ikon i banerów.
///
/// Nie blokuje UI — zwraca natychmiast raport startowy, a wynik wędruje
/// eventem `fl:autofetch-progress`. Drugie wywołanie w trakcie przebiegu
/// zwraca `reason = "already_running"` (bez błędu). Brak klucza SGDB →
/// `reason = "no_api_key"` (bez błędu dla użytkownika).
#[tauri::command]
pub async fn autofetch_missing_art(app: tauri::AppHandle) -> Result<AutofetchReport, AppError> {
    Ok(start(app))
}

/// Uruchamia przebieg w tle; zwraca raport startowy (idempotentne).
pub fn start(app: tauri::AppHandle) -> AutofetchReport {
    begin(app, None)
}

/// Jak [`start`], ale bez ponownego skanu — używa listy z `scan_all_games`.
pub(crate) fn start_with_games(app: tauri::AppHandle, games: Vec<Game>) -> AutofetchReport {
    begin(app, Some(games))
}

/// Wspólny start: przełącznik w configu, sprawdzenie klucza, blokada jednego przebiegu, spawn.
fn begin(app: tauri::AppHandle, games: Option<Vec<Game>>) -> AutofetchReport {
    // Wyłączone w Ustawieniach → zero requestów i zero wpisów w logu.
    if !auto_enabled() {
        return AutofetchReport::not_started("disabled");
    }
    if artwork::sgdb_key().is_none() {
        log_info("Brak klucza SteamGridDB — pomijam automatyczne grafiki.");
        return AutofetchReport::not_started("no_api_key");
    }
    if RUNNING.swap(true, Ordering::SeqCst) {
        return AutofetchReport::not_started("already_running");
    }
    // Ręczne „Odśwież grafiki" ma ponownie zapytać SGDB o gry odrzucone wcześniej.
    artwork::clear_sgdb_misses();

    tauri::async_runtime::spawn(async move {
        run_job(app, games).await;
        RUNNING.store(false, Ordering::SeqCst);
    });
    AutofetchReport {
        started: true,
        total: 0,
        reason: None,
    }
}

/// Czy auto-pobieranie grafiki jest włączone (`remote_art_auto`).
///
/// Brak klucza, inny typ niż bool lub błąd odczytu configu → `true`
/// (zachowanie sprzed wprowadzenia przełącznika).
fn auto_enabled() -> bool {
    config::config_value(AUTO_KEY)
        .as_ref()
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true)
}

/// Jeden przebieg: skan gier (gdy nie podano listy), potem brakujące grafiki.
async fn run_job(app: tauri::AppHandle, preloaded: Option<Vec<Game>>) {
    let games = match preloaded {
        Some(games) => games,
        None => match crate::scan_all_games(app.clone()).await {
            Ok(games) => games,
            Err(e) => {
                log(&format!("Skan gier nie powiódł się: {e}"));
                return;
            }
        },
    };

    let api_key = match artwork::sgdb_key() {
        Some(key) => key,
        None => {
            log_info("Brak klucza SteamGridDB — przerywam przebieg.");
            return;
        }
    };

    let now = now_unix();
    let mut negative = load_negative();
    let before = negative.len();
    negative.retain(|_, entry| negative_fresh(entry.ts_unix, now));
    let mut dirty = negative.len() != before;

    let library = match config::get_library() {
        Ok(library) => library,
        Err(e) => {
            // Biblioteka nieczytelna → pomijamy nakładanie okładek; sieć działa dalej.
            log(&format!("Odczyt biblioteki nie powiódł się: {e}"));
            return;
        }
    };
    let total = games.len();
    let (mut done, mut found, mut skipped, mut failed) = (0usize, 0usize, 0usize, 0usize);

    for game in &games {
        let platform = game.platform.key();
        let key = game_key(platform, &game.id);

        let wanted: Vec<ArtKind> = KINDS
            .iter()
            .copied()
            .filter(|kind| !user_has_art(&library, platform, &game.id, *kind))
            .filter(|kind| !art_present(platform, &game.id, *kind))
            .collect();

        if wanted.is_empty() || negative.contains_key(&key) || is_epic_app_proxy(game) {
            skipped += 1;
            done += 1;
            emit_progress(&app, done, total, found, skipped, failed);
            continue;
        }

        match resolve_game_id(&api_key, game, platform).await {
            ResolveOutcome::Found(game_id) => {
                let mut got_any = false;
                let mut had_error = false;
                for kind in wanted {
                    match fetch_kind(&api_key, game_id, platform, &game.id, kind).await {
                        FetchOutcome::Saved => got_any = true,
                        FetchOutcome::Empty => {}
                        FetchOutcome::Failed => had_error = true,
                    }
                }
                if got_any {
                    found += 1;
                } else if had_error {
                    // Błąd HTTP/sieci/zapisu nie jest „brakiem grafiki” — bez cache.
                    failed += 1;
                    log(&format!(
                        "Nie udało się dociągnąć grafiki dla {platform}:{} — bez wpisu w cache negatywnym.",
                        game.id
                    ));
                } else {
                    skipped += 1;
                    negative.insert(
                        key,
                        NegativeEntry {
                            ts_unix: now_unix(),
                            reason: "no_art".to_string(),
                        },
                    );
                    dirty = true;
                }
            }
            outcome => {
                if caches_no_match(outcome) {
                    skipped += 1;
                    negative.insert(
                        key,
                        NegativeEntry {
                            ts_unix: now_unix(),
                            reason: "no_match".to_string(),
                        },
                    );
                    dirty = true;
                } else {
                    // Błąd transportu/HTTP/timeout nie jest „brakiem gry” — bez
                    // wpisu w cache, kolejna próba ma zapytać ponownie.
                    failed += 1;
                    log(&format!(
                        "Nie udało się ustalić identyfikatora SGDB dla {platform}:{} — bez wpisu w cache negatywnym.",
                        game.id
                    ));
                }
            }
        }

        done += 1;
        emit_progress(&app, done, total, found, skipped, failed);
    }

    if dirty {
        save_negative(&negative);
    }
    let summary = format!(
        "Zakończono: {done}/{total} gier, grafiki dla {found}, pominięto {skipped}, nieudane {failed}."
    );
    if failed > 0 {
        // Nieudane pobrania to realny problem — podsumowanie zostaje ostrzeżeniem.
        log(&summary);
    } else {
        log_info(&summary);
    }
}

/// Wynik rozpoznania gry w SGDB — rozróżnienie „brak trafienia” od błędu,
/// bo tylko pierwsze wolno zapisać w cache negatywnym.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResolveOutcome {
    /// Gra znaleziona (identyfikator SGDB).
    Found(u64),
    /// Definitywny brak trafienia — SGDB nie zna tytułu; wpis `no_match` OK.
    NotFound,
    /// Błąd transportu/HTTP/timeout/klucza — bez wpisu w cache.
    Failed,
}

/// Czy dla tego wyniku wolno zapisać negatywny wpis `no_match`? Tylko
/// definitywny brak trafienia — błąd sieci nie może zamrozić gry na 7 dni.
fn caches_no_match(outcome: ResolveOutcome) -> bool {
    matches!(outcome, ResolveOutcome::NotFound)
}

/// Klasyfikuje błąd [`artwork::sgdb_game_id`]: komunikat „nie zna gry” to brak
/// trafienia, wszystko inne (połączenie, timeout, HTTP≠200, zły klucz) to błąd.
fn resolve_error(err: &str) -> ResolveOutcome {
    if err.starts_with("SteamGridDB nie zna gry") {
        ResolveOutcome::NotFound
    } else {
        ResolveOutcome::Failed
    }
}

/// Identyfikator gry w SGDB: appid Steam → `steam_appid()` po tytule → nazwa.
async fn resolve_game_id(api_key: &str, game: &Game, platform: &str) -> ResolveOutcome {
    if platform.eq_ignore_ascii_case("steam") {
        throttle().await;
        return match artwork::sgdb_game_id(api_key, platform, &game.id, &game.name).await {
            Ok(id) => ResolveOutcome::Found(id),
            Err(e) => resolve_error(&e),
        };
    }

    // Gra spoza Steama: appid ustalony po tytule, potem zwykłe autocomplete.
    throttle().await;
    if let Some(appid) = artwork::steam_appid(platform, &game.id, &game.name).await {
        throttle().await;
        if let Ok(id) = artwork::sgdb_game_id(api_key, "steam", &appid, &game.name).await {
            return ResolveOutcome::Found(id);
        }
    }

    throttle().await;
    match artwork::sgdb_game_id(api_key, platform, &game.id, &game.name).await {
        Ok(id) => ResolveOutcome::Found(id),
        Err(e) => resolve_error(&e),
    }
}

/// Maks. liczba wariantów grafiki próbowanych w jednym przebiegu (`candidates[0..3]`).
const MAX_DOWNLOAD_ATTEMPTS: usize = 3;

/// Wynik pobrania jednego rodzaju grafiki.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchOutcome {
    /// Plik zapisany w cache.
    Saved,
    /// SGDB nie zwrócił żadnego kandydata — wpis negatywny `no_art` jest OK.
    Empty,
    /// Błąd API, sieci albo zapisu pliku — bez cache negatywnego.
    Failed,
}

/// Pobiera najlepszy wariant jednego rodzaju grafiki do cache gry.
///
/// „Baner” (`Grid`) bez własnych `grids` korzysta z pierwszego sensownego `hero`.
/// Próbuje do [`MAX_DOWNLOAD_ATTEMPTS`] kandydatów (PNG/JPG przed `.ico`),
/// pierwszy udany zapis wygrywa. Plik z CDN jest publiczny — token API nigdy
/// nie idzie w nagłówku żądania obrazka (Cloudflare odpowiada wtedy 401).
async fn fetch_kind(
    api_key: &str,
    game_id: u64,
    platform: &str,
    id: &str,
    kind: ArtKind,
) -> FetchOutcome {
    throttle().await;
    let mut candidates = match artwork::sgdb_fetch_candidates(api_key, game_id, kind).await {
        Ok(list) => list,
        Err(e) => {
            log(&format!("SGDB {platform}:{id} ({}) — {e}", kind.as_str()));
            return FetchOutcome::Failed;
        }
    };

    if candidates.is_empty() && kind == ArtKind::Grid {
        throttle().await;
        if let Ok(list) = artwork::sgdb_fetch_candidates(api_key, game_id, ArtKind::Hero).await {
            candidates = list;
        }
    }
    if candidates.is_empty() {
        return FetchOutcome::Empty;
    }

    // Preferencja PNG/JPG/WebP przed `.ico` (stabilnie: kolejność API zachowana).
    candidates.sort_by_key(|c| {
        let ico = c.mime.to_ascii_lowercase().contains("icon")
            || c.url.to_ascii_lowercase().ends_with(".ico");
        u8::from(ico)
    });

    let dir = artwork::game_dir(platform, id);
    let mut last_error: Option<String> = None;
    for candidate in candidates.iter().take(MAX_DOWNLOAD_ATTEMPTS) {
        throttle().await;
        // Klucz API wyłącznie do `api.steamgriddb.com` — CDN jest publiczny.
        match artwork::download_to_inner(&dir, kind, &candidate.url, None).await {
            Ok(path) => {
                log_info(&format!(
                    "Pobrano {} dla {platform}:{id} → {}",
                    kind.as_str(),
                    path.display()
                ));
                return FetchOutcome::Saved;
            }
            Err(e) => {
                log(&format!(
                    "Nie udało się pobrać {} dla {platform}:{id}: {e}",
                    kind.as_str()
                ));
                last_error = Some(e);
            }
        }
    }

    if last_error.is_some() {
        log(&format!(
            "Wszystkie warianty {} dla {platform}:{id} nieudane — bez wpisu w cache negatywnym.",
            kind.as_str()
        ));
    }
    FetchOutcome::Failed
}

/// Bramka throttlingu: pilnuje odstępu [`THROTTLE_MS`] między requestami SGDB.
async fn throttle() {
    let wait = {
        let mut guard = match gate_cell().lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let now = Instant::now();
        let wait = guard
            .map(|last| Duration::from_millis(THROTTLE_MS).saturating_sub(now - last))
            .unwrap_or_default();
        *guard = Some(now + wait);
        wait
    };
    if !wait.is_zero() {
        // Brak tokio w zależnościach — odczekanie na wątku puli blokującej.
        let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(wait)).await;
    }
}

/// Ostatni czas zwolnienia bramki throttlingu.
fn gate_cell() -> &'static Mutex<Option<Instant>> {
    static GATE: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(None))
}

/// Czy gra ma już plik danego rodzaju w cache (`{kind}.{ext}`)?
fn art_present(platform: &str, id: &str, kind: ArtKind) -> bool {
    artwork::cached_file(&artwork::game_dir(platform, id), kind).is_some()
}

/// Czy użytkownik ustawił grafikę ręcznie w `library.json`? Czyta też klucz
/// legacy (podwójny prefiks platformy).
fn user_has_art(
    library: &config::Library,
    platform: &str,
    id: &str,
    kind: ArtKind,
) -> bool {
    if kind == ArtKind::Grid {
        return config::art_lookup(&library.covers, platform, id).is_some();
    }
    config::art_lookup(&library.art, platform, id)
        .map(|kinds| kinds.contains_key(kind.as_str()))
        .unwrap_or(false)
}

/// Czy gra to aplikacja z Epic AppProxy (np. Discord instalowany przez Epic)?
///
/// Epic zapisuje takie aplikacje jako katalog z `AppProxy.ini` + `AppProxy.exe`
/// i `.egstore`. SGDB szuka ich po nazwie („Discord”) i trafia w cudzą grę o tej
/// nazwie, więc automatyczne grafiki sieciowe dla AppProxy pomijamy — kafelek
/// korzysta z lokalnej ikony (`AppProxy.ico`) albo ręcznie ustawionej okładki.
fn is_epic_app_proxy(game: &Game) -> bool {
    game.platform == Platform::Epic
        && game
            .install_dir
            .as_deref()
            .map(|dir| Path::new(dir).join("AppProxy.ini").is_file())
            .unwrap_or(false)
}

/// Klucz map biblioteki: `"{platform}:{id}"` (bez dublowania prefiksu).
fn game_key(platform: &str, id: &str) -> String {
    config::art_key(platform, id)
}

/// Ścieżka cache negatywnego (obok `library.json`).
fn negative_path() -> PathBuf {
    config::sidecar_path(NEGATIVE_FILE)
}

/// Odczyt cache negatywnego; uszkodzony plik = pusty cache (bez paniki).
fn load_negative() -> HashMap<String, NegativeEntry> {
    let path = negative_path();
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return HashMap::new();
    };
    match serde_json::from_str(&raw) {
        Ok(map) => map,
        Err(e) => {
            log(&format!("Nie udało się odczytać {}: {e}", path.display()));
            HashMap::new()
        }
    }
}

/// Atomowy zapis cache negatywnego (plik tymczasowy + `rename`).
fn save_negative(map: &HashMap<String, NegativeEntry>) {
    let content = match serde_json::to_string_pretty(map) {
        Ok(content) => content,
        Err(e) => {
            log(&format!(
                "Nie udało się zserializować cache negatywnego: {e}"
            ));
            return;
        }
    };
    if let Err(e) = config::write_atomic(&negative_path(), &content) {
        log(&format!("Nie udało się zapisać cache negatywnego: {e}"));
    }
}

/// Czy wpis cache negatywnego jest jeszcze ważny (TTL [`NEGATIVE_TTL_SECS`]).
///
/// Znacznik z przyszłości (przestawiony zegar) traktujemy jako świeży —
/// kolejna próba nastąpi po TTL, nie od razu.
fn negative_fresh(ts_unix: u64, now_unix: u64) -> bool {
    now_unix.saturating_sub(ts_unix) < NEGATIVE_TTL_SECS
}

/// Wysyła event postępu; błąd emisji tylko logujemy.
fn emit_progress(
    app: &tauri::AppHandle,
    done: usize,
    total: usize,
    found: usize,
    skipped: usize,
    failed: usize,
) {
    if let Err(e) = app.emit(
        PROGRESS_EVENT,
        AutofetchProgress {
            done,
            total,
            found,
            skipped,
            failed,
        },
    ) {
        log(&format!("Nie udało się wysłać postępu: {e}"));
    }
}

/// Znacznik czasu w sekundach od epoki Uniksa (0 przy błędzie zegara).
fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Log „best effort” dla realnych problemów: poziom `warn` w logu aplikacji
/// + wpis w `<data_dir>\remote_art.log` (`config::data_dir`).
fn log(message: &str) {
    log::warn!("[remote_art] {message}");
    append_log_file(message);
}

/// Jak [`log`], ale poziom `info` — dla stanu i sukcesu (skan, cache, pobrane okładki,
/// podsumowanie bez nieudanych). Plik `remote_art.log` dostaje identyczny wpis.
fn log_info(message: &str) {
    log::info!("[remote_art] {message}");
    append_log_file(message);
}

fn append_log_file(message: &str) {
    let dir = crate::config::data_dir();
    let line = format!("[{}] {message}", now_unix());
    if let Err(err) =
        crate::logging::append_rotating(&dir.join("remote_art.log"), crate::logging::MAX_LOG_BYTES, &line)
    {
        log::warn!("[remote_art] zapis remote_art.log nie powiódł się: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_cache_respects_ttl() {
        let now = 1_700_000_000u64;
        // Świeży wpis blokuje kolejne pytania.
        assert!(negative_fresh(now, now));
        assert!(negative_fresh(now - NEGATIVE_TTL_SECS + 1, now));
        // Po 7 dniach jedna ponowna próba.
        assert!(!negative_fresh(now - NEGATIVE_TTL_SECS, now));
        assert!(!negative_fresh(now - 10 * NEGATIVE_TTL_SECS, now));
        // Znacznik z przyszłości nie blokuje na zawsze.
        assert!(negative_fresh(now + 60, now));
    }

    #[test]
    fn negative_entries_pruned_by_ttl() {
        let now = 1_700_000_000u64;
        let mut map: HashMap<String, NegativeEntry> = HashMap::new();
        map.insert(
            "steam:1".to_string(),
            NegativeEntry {
                ts_unix: now - 60,
                reason: "no_match".to_string(),
            },
        );
        map.insert(
            "gog:2".to_string(),
            NegativeEntry {
                ts_unix: now - NEGATIVE_TTL_SECS - 1,
                reason: "no_art".to_string(),
            },
        );
        map.retain(|_, entry| negative_fresh(entry.ts_unix, now));
        assert_eq!(map.len(), 1);
        assert!(map.contains_key("steam:1"));
    }

    #[test]
    fn game_key_is_lowercase_platform() {
        assert_eq!(game_key(" Steam ", " 730 "), "steam:730");
    }

    /// Błąd sieci/HTTP nie może udawać „braku trafienia” — inaczej wpis
    /// `no_match` zamroziłby grę na 7 dni i kolejna próba już nie zapyta.
    #[test]
    fn network_error_never_creates_negative_entry() {
        assert_eq!(
            resolve_error("SteamGridDB zwrócił HTTP 502."),
            ResolveOutcome::Failed
        );
        assert!(!caches_no_match(resolve_error(
            "SteamGridDB zwrócił HTTP 502."
        )));
        assert!(!caches_no_match(resolve_error(
            "Błąd połączenia ze SteamGridDB: timed out"
        )));
        assert!(!caches_no_match(resolve_error(
            "SteamGridDB odrzucił klucz API (HTTP 401/403)."
        )));
        // Definitywny brak trafienia nadal trafia do cache negatywnego.
        let miss = "SteamGridDB nie zna gry \"Nie Ma Takiej\".";
        assert_eq!(resolve_error(miss), ResolveOutcome::NotFound);
        assert!(caches_no_match(resolve_error(miss)));
    }

    #[test]
    fn epic_appproxy_nie_dostaje_grafik_z_sgdb() {
        let base = std::env::temp_dir().join(format!("fl_appproxy_test_{}", std::process::id()));
        let dir = base.join("Discord");
        std::fs::create_dir_all(&dir).unwrap();
        let game = Game {
            id: "epic:6fbbc".to_string(),
            name: "Discord".to_string(),
            platform: Platform::Epic,
            install_dir: Some(dir.to_string_lossy().into_owned()),
            launch_target: String::new(),
            last_owner: None,
            exe_path: None,
            cover: None,
        };
        // Zwykły folder gry Epic (bez AppProxy.ini) nie jest AppProxy.
        assert!(!is_epic_app_proxy(&game));
        std::fs::write(dir.join("AppProxy.ini"), "[Setup]\n").unwrap();
        assert!(is_epic_app_proxy(&game));
        // Ta sama nazwa na innej platformie — nie dotyczy.
        let mut other = game.clone();
        other.platform = Platform::Steam;
        assert!(!is_epic_app_proxy(&other));
        let _ = std::fs::remove_dir_all(&base);
    }
}
