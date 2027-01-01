pub mod artwork;
pub mod battlenet_art;
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub mod autostart;
pub mod config;
pub mod diagnostics;
pub mod dock;
pub mod ea_art;
pub mod epic_art;
pub mod error;
pub mod fullscreen;
pub mod gog_art;
pub mod icons;
pub mod itch_art;
pub mod launchers;
pub mod logging;
mod media;
pub mod minecraft_art;
pub mod models;
pub mod profile;
pub mod remote_art;
pub mod steam_accounts;
pub mod steam_avatar;
pub mod tray;
mod uninstall_icons;
pub mod updater;
mod webview_memory;
pub mod widget_config;
pub mod window_frame;

use error::AppError;
use models::{Game, SteamAccount};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{Emitter, Manager};

/// Opóźnienie (ms) wykrycia krawędzi po ostatnim ruchu docka.
///
/// Krótkie celowo (45 ms): dock ma się obrócić/przykleić, gdy kursor
/// **dojedzie** do krawędzi, jeszcze przed puszczeniem przycisku myszy.
/// Dłuższe opóźnienie zostałoby tylko w ścieżce zapisu pozycji
/// (`DOCK_SAVE_DELAY_MS`). 130 ms dawało wyraźne opóźnienie przyciągania.
const DOCK_EDGE_PROBE_DELAY_MS: u64 = 45;
/// Opóźnienie (ms) zapisu pozycji docka — chroni config przed zapisem przy
/// każdym pikselu przeciągania.
const DOCK_SAVE_DELAY_MS: u64 = 600;
/// Tolerancja (px) porównania pozycji okna z pozycją zgłoszoną przez `Moved`.
const DOCK_DRAG_TOLERANCE_PX: i32 = 2;

/// Generacja obsługi `WindowEvent::Moved` docka.
///
/// Każdy ruch zwiększa numer; opóźnione sprawdzenia z starszą generacją kończą
/// się bez działania (debounce bez anulowania wątków).
static DOCK_MOVED_GEN: AtomicU64 = AtomicU64::new(0);

/// Opóźnienie (ms) zamknięcia popupu wyszukiwania po utracie fokusu.
///
/// Krótkie okno na powrót fokusu: klik w lupę w docku (toggle) albo w pole
/// wyszukiwania nie może migać oknem. Zamknięcie jest anulowalne — patrz
/// `DOCK_SEARCH_BLUR_GEN`.
const DOCK_SEARCH_BLUR_DELAY_MS: u64 = 140;

/// Generacja obsługi `WindowEvent::Focused` popupu `dock-search`.
///
/// Każda zmiana fokusu zwiększa numer; zaplanowane zamknięcie z starszą
/// generacją kończy się bez działania (debounce bez zabijania wątków). Numer
/// jest też bumpowany przy zniszczeniu okna (`destroy_dock_popup`/`Destroyed`),
/// więc czekające wątki blur nie dotkną martwego okna.
static DOCK_SEARCH_BLUR_GEN: AtomicU64 = AtomicU64::new(0);

/// Opóźnienie (ms) zamknięcia menu kontekstowego docka po utracie fokusu.
///
/// Jak przy `dock-search`: krótkie okno na powrót fokusu (klik w inny kafel
/// docka przełącza menu bez migania), a zamknięcie jest anulowalne.
const DOCK_MENU_BLUR_DELAY_MS: u64 = 140;

/// Generacja obsługi `WindowEvent::Focused` okna `dock-menu` (bump także przy
/// zniszczeniu okna — unieważnia czekające wątki blur).
static DOCK_MENU_BLUR_GEN: AtomicU64 = AtomicU64::new(0);

/// Limit (ms) oczekiwania na zniknięcie okna-popupu po `destroy()` oraz limit
/// oczekiwania w `ensure_popup_window` na zakończenie trwającego niszczenia.
const DOCK_POPUP_DESTROY_TIMEOUT_MS: u64 = 2000;
/// Odstęp (ms) pollowania stanu okna przy niszczeniu/tworzeniu popupu.
const DOCK_POPUP_DESTROY_POLL_MS: u64 = 5;

/// Flagi „trwa niszczenie okna" dla popupów niszczonych przez reaper
/// (po 2 min ukrycia) lub natychmiast przy przejściu do trybu aplikacji
/// (`dock-search`, `dock-menu`). `ensure_popup_window` czeka, aż flaga zniknie,
/// żeby nie zwrócić okna, które za chwilę zostanie usunięte.
static DOCK_SEARCH_DESTROYING: AtomicBool = AtomicBool::new(false);
static DOCK_MENU_DESTROYING: AtomicBool = AtomicBool::new(false);

/// Opóźnienie (ms) zniszczenia ukrytego popupu docka po bezczynności (reaper).
///
/// Zamknięcie popupu tylko go ukrywa (szybkie, ciepłe ponowne otwarcie); ukryte
/// okno jest niszczone dopiero po tym czasie bez pokazania go, żeby zwolnić
/// WebView2/renderer.
const DOCK_POPUP_REAP_DELAY_MS: u64 = 120_000;

/// Generacje reapera (`dock-search`, `dock-menu`): bump unieważnia zaplanowane
/// zniszczenie ukrytego popupu (ponowne pokazanie, nowy timer, zniszczenie).
static DOCK_SEARCH_REAP_GEN: AtomicU64 = AtomicU64::new(0);
static DOCK_MENU_REAP_GEN: AtomicU64 = AtomicU64::new(0);

/// Czas (ms) animacji znikania tooltipa docka — po nim backend sam chowa okno.
/// Musi się zgadzać z `FADE_OUT_MS` w `src/components/dock/DockTooltip.tsx`.
const DOCK_TOOLTIP_FADE_OUT_MS: u64 = 140;

/// Ostatni zaakceptowany numer `seq` żądań tooltipa (`show`/`hide` z docka).
/// Kolejność wywołań async w Rust nie musi równać się kolejności z docka
/// (np. `hide` wyprzedza `show`), więc wygrywa najnowszy `seq` — starsze
/// żądania są odrzucane albo unieważniane w locie.
static DOCK_TOOLTIP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Akceptuje `seq` tylko gdy jest nowszy od ostatniego zaakceptowanego.
fn accept_tooltip_seq(seq: u64) -> bool {
    let mut current = DOCK_TOOLTIP_SEQ.load(Ordering::SeqCst);
    loop {
        if seq <= current {
            return false;
        }
        match DOCK_TOOLTIP_SEQ.compare_exchange(
            current,
            seq,
            Ordering::SeqCst,
            Ordering::SeqCst,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

/// Czy `seq` nadal jest najnowszym żądaniem tooltipa.
fn tooltip_seq_is_current(seq: u64) -> bool {
    DOCK_TOOLTIP_SEQ.load(Ordering::SeqCst) == seq
}

/// Kotwica ostatniego `show_dock_menu` (prostokąt kafla w logicznych pikselach
/// okna docka). Bez niej `resize_dock_menu` nie potrafiłby przeliczyć pozycji
/// po zmianie wysokości treści (rozwinięcie podmenu Steam).
static DOCK_MENU_ANCHOR: Mutex<Option<dock::TooltipAnchor>> = Mutex::new(None);

/// Parametry odroczonego pokazania tooltipa (`show_dock_tooltip` przed
/// zgłoszeniem gotowości okna przez frontend — `dock_popup_ready`).
struct PendingTooltip {
    title: String,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
    anchor: Option<dock::TooltipAnchor>,
    width: Option<f64>,
    seq: u64,
}

/// Parametry odroczonego pokazania menu docka (wraz z payloadem gry, który
/// frontend dostaje eventem `fl:dock-menu` dopiero po gotowości okna).
struct PendingMenu {
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: f64,
    anchor_h: f64,
    width: f64,
    height: f64,
    payload: serde_json::Value,
}

/// Stan leniwie tworzonych okien-popupów docka (`dock-search`, `dock-tooltip`,
/// `dock-menu`): flaga gotowości frontendu i bufor żądań sprzed gotowości.
/// Zamknięcie `dock-search`/`dock-menu` to `hide` + reaper (zniszczenie
/// `destroy` po `DOCK_POPUP_REAP_DELAY_MS` bezczynności), więc ponowne otwarcie
/// jest ciepłe; natychmiastowo (`destroy`) są niszczone przy przejściu do trybu
/// aplikacji (`apply_start_mode(false)`). Po zniszczeniu `reset_dock_popup_ready`
/// + bump generacji blur unieważniają stare czekające wątki, a
/// `ensure_popup_window` zeruje gotowość nowego okna. `dock-tooltip` zostaje ciepły.
struct DockPopupState {
    search_ready: bool,
    tooltip_ready: bool,
    menu_ready: bool,
    pending_search: bool,
    pending_tooltip: Option<PendingTooltip>,
    pending_menu: Option<PendingMenu>,
}

static DOCK_POPUP_STATE: Mutex<DockPopupState> = Mutex::new(DockPopupState {
    search_ready: false,
    tooltip_ready: false,
    menu_ready: false,
    pending_search: false,
    pending_tooltip: None,
    pending_menu: None,
});

/// Serializuje sprawdzenie istnienia + leniwe utworzenie okna-popupu. Dwa
/// równoległe żądania (np. async `open_dock_search` i tooltip/menu) nie mogą
/// zbudować drugi raz tego samego labelu.
static DOCK_POPUP_CREATE_LOCK: Mutex<()> = Mutex::new(());

fn lock_dock_popup_create() -> std::sync::MutexGuard<'static, ()> {
    match DOCK_POPUP_CREATE_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("[dock] Muteks tworzenia popupów był zatruty — czytam mimo to.");
            poisoned.into_inner()
        }
    }
}

/// Stan leniwie tworzonego okna głównego (`main`) — pojedyncze źródło prawdy.
/// `want_visible` zmienia wyłącznie `apply_start_mode` (true w trybie app przed
/// utworzeniem okna, false przy przejściu do docka / ukryciu).
struct MainState {
    ready: bool,
    want_visible: bool,
    first_show_logged: bool,
}

static MAIN_STATE: Mutex<MainState> = Mutex::new(MainState {
    ready: false,
    want_visible: false,
    first_show_logged: false,
});

/// Generacja widoczności okna głównego. Każde ukrycie / przejście do docka ją
/// inkrementuje; ścieżka pokazująca zapamiętuje ją przed `show()` i po nim
/// sprawdza, czy równoległe ukrycie nie unieważniło pokazania.
static MAIN_VISIBILITY_GEN: AtomicU64 = AtomicU64::new(0);

/// Serializuje sprawdzenie istnienia + leniwe utworzenie okna `main`.
static MAIN_CREATE_LOCK: Mutex<()> = Mutex::new(());

fn lock_main_create() -> std::sync::MutexGuard<'static, ()> {
    match MAIN_CREATE_LOCK.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("[main] Muteks tworzenia okna głównego był zatruty — czytam mimo to.");
            poisoned.into_inner()
        }
    }
}

fn lock_main_state() -> std::sync::MutexGuard<'static, MainState> {
    match MAIN_STATE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("[main] Muteks stanu okna głównego był zatruty — czytam mimo to.");
            poisoned.into_inner()
        }
    }
}

fn set_main_want_visible(visible: bool) {
    let mut state = lock_main_state();
    state.want_visible = visible;
    if !visible {
        MAIN_VISIBILITY_GEN.fetch_add(1, Ordering::SeqCst);
    }
}

/// Pokazuje okno `main` z ochroną generacji. Sprawdza `want_visible` i zapamiętuje
/// generację przed `show()` (bez trzymania mutexa wokół wywołań Tauri); jeśli po
/// `show()` generacja się zmieniła (równoległe przejście do docka), natychmiast
/// ukrywa okno. Zwraca `true`, jeśli okno zostało pokazane.
fn show_main_now(main: &tauri::WebviewWindow) -> Result<bool, String> {
    let (want_visible, gen_before) = {
        let state = lock_main_state();
        (state.want_visible, MAIN_VISIBILITY_GEN.load(Ordering::SeqCst))
    };
    if !want_visible {
        return Ok(false);
    }
    webview_memory::resume(main);
    main.show().map_err(|e| e.to_string())?;
    main.set_focus().map_err(|e| e.to_string())?;
    let still_wanted = {
        let state = lock_main_state();
        state.want_visible && MAIN_VISIBILITY_GEN.load(Ordering::SeqCst) == gen_before
    };
    if !still_wanted {
        match main.hide() {
            Ok(()) => webview_memory::suspend(main),
            Err(e) => {
                log::error!("[main] Nie udało się ukryć okna głównego po zmianie trybu: {e}");
            }
        }
        return Ok(false);
    }
    log_main_first_show();
    Ok(true)
}

fn log_main_first_show() {
    let mut state = lock_main_state();
    if !state.first_show_logged {
        state.first_show_logged = true;
        log::info!("[main] Pierwsze pokazanie okna głównego po gotowości frontendu.");
    }
}

/// Żądanie zrealizowane po zgłoszeniu gotowości popupu (`dock_popup_ready`).
enum DockPopupAction {
    None,
    ShowSearch,
    ShowTooltip(PendingTooltip),
    ShowMenu(PendingMenu),
}

fn lock_dock_popup_state() -> std::sync::MutexGuard<'static, DockPopupState> {
    match DOCK_POPUP_STATE.lock() {
        Ok(guard) => guard,
        Err(poisoned) => {
            log::warn!("[dock] Muteks stanu popupów był zatruty — czytam mimo to.");
            poisoned.into_inner()
        }
    }
}

/// Zeruje gotowość popupu przy (ponownym) utworzeniu okna — nowy webview
/// musi najpierw zamontować listenery i zawołać `dock_popup_ready`.
fn reset_dock_popup_ready(label: &str) {
    let mut state = lock_dock_popup_state();
    match label {
        "dock-search" => state.search_ready = false,
        "dock-tooltip" => state.tooltip_ready = false,
        "dock-menu" => state.menu_ready = false,
        _ => {}
    }
}

/// Czy popup `label` istnieje i zgłosił gotowość (`dock_popup_ready`).
fn is_dock_popup_ready(app: &tauri::AppHandle, label: &str) -> bool {
    let ready = {
        let state = lock_dock_popup_state();
        match label {
            "dock-search" => state.search_ready,
            "dock-tooltip" => state.tooltip_ready,
            "dock-menu" => state.menu_ready,
            _ => false,
        }
    };
    ready && app.get_webview_window(label).is_some()
}

fn set_pending_search(pending: bool) {
    lock_dock_popup_state().pending_search = pending;
}

fn set_pending_tooltip(params: Option<PendingTooltip>) {
    lock_dock_popup_state().pending_tooltip = params;
}

fn set_pending_menu(params: Option<PendingMenu>) {
    lock_dock_popup_state().pending_menu = params;
}

/// Flaga „trwa niszczenie" dla popupu niszczonego przez reaper / przy
/// przejściu do trybu aplikacji (`dock-search` / `dock-menu`). `None` dla
/// pozostałych labeli (`dock-tooltip` zostaje ciepły).
fn dock_popup_destroy_flag(label: &str) -> Option<&'static AtomicBool> {
    match label {
        "dock-search" => Some(&DOCK_SEARCH_DESTROYING),
        "dock-menu" => Some(&DOCK_MENU_DESTROYING),
        _ => None,
    }
}

/// Czy dla popupu `label` trwa właśnie niszczenie okna (`destroy` w toku).
fn is_dock_popup_destroying(label: &str) -> bool {
    dock_popup_destroy_flag(label).is_some_and(|flag| flag.load(Ordering::SeqCst))
}

/// Zwiększa generację blur popupu `label` — unieważnia czekające wątki blur.
fn bump_dock_popup_blur_gen(label: &str) {
    match label {
        "dock-search" => {
            DOCK_SEARCH_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
        }
        "dock-menu" => {
            DOCK_MENU_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
        }
        _ => {}
    }
}

/// Zdejmuje flagę „trwa niszczenie" popupu `label` (jeśli obsługiwany).
fn clear_dock_popup_destroying(label: &str) {
    if let Some(flag) = dock_popup_destroy_flag(label) {
        flag.store(false, Ordering::SeqCst);
    }
}

/// Generacja reapera dla popupu `label` (`dock-search` / `dock-menu`).
fn dock_popup_reap_gen(label: &str) -> Option<&'static AtomicU64> {
    match label {
        "dock-search" => Some(&DOCK_SEARCH_REAP_GEN),
        "dock-menu" => Some(&DOCK_MENU_REAP_GEN),
        _ => None,
    }
}

/// Zwiększa generację reapera popupu `label` (unieważnia zaplanowane
/// zniszczenie ukrytego okna) i zwraca nową wartość. Dla nieobsługiwanych
/// labeli zwraca 0.
fn bump_dock_popup_reap_gen(label: &str) -> u64 {
    match dock_popup_reap_gen(label) {
        Some(gen) => gen.fetch_add(1, Ordering::SeqCst) + 1,
        None => 0,
    }
}

/// Odczytuje bieżącą generację reapera popupu `label` (0 dla nieobsługiwanych).
fn read_dock_popup_reap_gen(label: &str) -> u64 {
    match dock_popup_reap_gen(label) {
        Some(gen) => gen.load(Ordering::SeqCst),
        None => 0,
    }
}

/// Strażnik flagi „trwa niszczenie": uzbrojony `Drop` zdejmuje flagę przy
/// błędzie lub panice przed powrotem z `destroy_dock_popup`; po udanym
/// `destroy()` strażnik jest rozbrajany, bo flagę zdejmuje `WindowEvent::Destroyed`.
struct DockPopupDestroyGuard {
    flag: &'static AtomicBool,
    armed: bool,
}

impl DockPopupDestroyGuard {
    fn new(flag: &'static AtomicBool) -> Self {
        Self { flag, armed: true }
    }

    fn disarm(mut self) {
        self.armed = false;
    }
}

impl Drop for DockPopupDestroyGuard {
    fn drop(&mut self) {
        if self.armed {
            self.flag.store(false, Ordering::SeqCst);
        }
    }
}

/// Niszczy okno-popup `label` (`"dock-search"` albo `"dock-menu"`) **bez
/// czekania** — `destroy()` tylko kolejkuje zdarzenie w pętli zdarzeń (w
/// tauri-runtime-wry zawsze przez `proxy.send_event`), więc wolno go wołać
/// także z wątku głównego (tray, fullscreen) bez blokowania. Wywoływany przez
/// reaper (po 2 min ukrycia) i natychmiast przy `apply_start_mode(false)`;
/// zwykłe zamknięcie popupu to `hide` + reaper. `dock-tooltip` nie jest tu
/// obsługiwany (zostaje ciepły, hide/show przez WinAPI).
///
/// Idempotentne: brak okna → `Ok(())` (i tak zeruje gotowość/pending/bump
/// generacji). Kolejność: reset gotowości → wyczyszczenie bufora → bump
/// generacji blur (unieważnia czekające blur-timery) i generacji reapera
/// (unieważnia zaplanowane zniszczenie) → flaga „destroy w toku" → `destroy()`
/// (omija `CloseRequested`) → natychmiastowy powrót. Po udanym `destroy()`
/// flagę zdejmuje `WindowEvent::Destroyed` (razem z resetem gotowości i bumpem
/// generacji blur); przy błędzie/panice zdejmuje ją strażnik.
/// `ensure_popup_window` (ścieżki async) sam czeka na zniknięcie okna/flagi.
pub(crate) fn destroy_dock_popup(app: &tauri::AppHandle, label: &str) -> Result<(), String> {
    let flag = match label {
        "dock-search" | "dock-menu" => dock_popup_destroy_flag(label)
            .ok_or_else(|| format!("Nie znaleziono flagi niszczenia dla okna '{label}'"))?,
        other => {
            return Err(format!(
                "Okna '{other}' nie wolno niszczyć przy zamknięciu (obsługiwane tylko 'dock-search' i 'dock-menu')"
            ));
        }
    };
    reset_dock_popup_ready(label);
    match label {
        "dock-search" => set_pending_search(false),
        "dock-menu" => set_pending_menu(None),
        _ => {}
    }
    bump_dock_popup_blur_gen(label);
    bump_dock_popup_reap_gen(label);

    let Some(window) = app.get_webview_window(label) else {
        return Ok(());
    };

    flag.store(true, Ordering::SeqCst);
    let guard = DockPopupDestroyGuard::new(flag);
    if let Err(e) = window.destroy() {
        // `guard` (uzbrojony) zdejmie flagę przy Drop.
        return Err(format!("Nie udało się zniszczyć okna '{label}': {e}"));
    }
    // Flaga zostaje zapalona do `WindowEvent::Destroyed`.
    guard.disarm();
    Ok(())
}

/// Planuje zniszczenie ukrytego popupu `label` (`dock-search` / `dock-menu`)
/// po `DOCK_POPUP_REAP_DELAY_MS` bezczynności. Bump generacji unieważnia
/// poprzednie zaplanowane zniszczenie; wątek po sleepie wywołuje
/// [`reap_dock_popup_if_idle`]. `dock-tooltip` nie jest planowany (zostaje ciepły).
fn schedule_dock_popup_reap(app: &tauri::AppHandle, label: &str) {
    if dock_popup_reap_gen(label).is_none() {
        return;
    }
    let generation = bump_dock_popup_reap_gen(label);
    let app_handle = app.clone();
    let label_owned = label.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(DOCK_POPUP_REAP_DELAY_MS));
        reap_dock_popup_if_idle(&app_handle, &label_owned, generation);
    });
}

/// Zniszczenie ukrytego popupu `label` przez reaper, jeśli wciąż jest bezczynny.
///
/// Bierze `lock_dock_popup_create()`, więc wyścig z `ensure_popup_window` i
/// pokazaniem (`show_dock_search_now`/`show_dock_menu_now` trzymają ten sam
/// muteks w finałowych krokach) jest rozstrzygany przez generację: reaper
/// rezygnuje, gdy generacja ≠ `generation` (ponowne otwarcie / nowy timer),
/// gdy trwa już niszczenie, gdy okna brak albo gdy okno jest widoczne.
/// `destroy_dock_popup` nie bierze tego muteksa, więc trzymanie go tutaj nie
/// grozi zakleszczeniem. Po zniszczeniu bump generacji unieważnia inne timery.
fn reap_dock_popup_if_idle(app: &tauri::AppHandle, label: &str, generation: u64) {
    if dock_popup_reap_gen(label).is_none() {
        return;
    }
    let _create_guard = lock_dock_popup_create();
    if read_dock_popup_reap_gen(label) != generation {
        return;
    }
    if is_dock_popup_destroying(label) {
        return;
    }
    let Some(window) = app.get_webview_window(label) else {
        return;
    };
    match window.is_visible() {
        Ok(true) => return,
        Ok(false) => {}
        Err(e) => {
            log::warn!(
                "[dock] Reaper nie sprawdził widoczności popupu '{label}': {e} — zostawiam okno"
            );
            return;
        }
    }
    bump_dock_popup_reap_gen(label);
    match destroy_dock_popup(app, label) {
        Ok(()) => log::info!(
            "[dock] Reaper zniszczył bezczynny popup '{label}' (ukryty dłużej niż {DOCK_POPUP_REAP_DELAY_MS} ms)"
        ),
        Err(e) => log::error!(
            "[dock] Reaper nie zdołał zniszczyć bezczynnego popupu '{label}': {e}"
        ),
    }
}

/// Oznacza popup jako gotowy i zwraca (jednorazowo) oczekujące żądanie.
fn mark_popup_ready_and_take_pending(label: &str) -> Result<DockPopupAction, String> {
    let mut state = lock_dock_popup_state();
    match label {
        "dock-search" => {
            state.search_ready = true;
            if state.pending_search {
                state.pending_search = false;
                Ok(DockPopupAction::ShowSearch)
            } else {
                Ok(DockPopupAction::None)
            }
        }
        "dock-tooltip" => {
            state.tooltip_ready = true;
            Ok(match state.pending_tooltip.take() {
                Some(params) => DockPopupAction::ShowTooltip(params),
                None => DockPopupAction::None,
            })
        }
        "dock-menu" => {
            state.menu_ready = true;
            Ok(match state.pending_menu.take() {
                Some(params) => DockPopupAction::ShowMenu(params),
                None => DockPopupAction::None,
            })
        }
        other => Err(format!(
            "Nieznane okno-popup docka: '{other}' (oczekiwano 'dock-search', 'dock-tooltip' albo 'dock-menu')"
        )),
    }
}

/// `true`, gdy trwa uruchamianie gry (`config::launch_game`).
///
/// Podczas startu gry (przełączenie konta Steam, start `.exe`) utrata fokusu
/// przez popup nie zamyka go — system może odebrać fokus bez udziału użytkownika.
pub static GAME_LAUNCHING: AtomicBool = AtomicBool::new(false);

/// Strażnik startu gry: `Drop` zwalnia [`GAME_LAUNCHING`] także przy błędzie,
/// więc flaga nie zostaje zapalona po nieudanym uruchomieniu.
pub(crate) struct GameLaunchGuard;

impl GameLaunchGuard {
    /// Zaznacza start gry i zwraca strażnik zwalniający flagę przy `Drop`.
    pub(crate) fn acquire() -> Self {
        GAME_LAUNCHING.store(true, Ordering::SeqCst);
        GameLaunchGuard
    }
}

impl Drop for GameLaunchGuard {
    fn drop(&mut self) {
        GAME_LAUNCHING.store(false, Ordering::SeqCst);
    }
}

/// Start aplikacji: okna deklaratywnie w tauri.conf.json
/// (`main` 1280×720, `dock` przezroczysty 960×132, hidden na start).
pub fn run() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            detect_steam,
            list_launchers,
            launch_launcher,
            launcher_icon,
            launcher_icons_all,
            detect_platform_path,
            test_platform_path,
            set_platform_path,
            scan_steam,
            scan_epic,
            scan_gog,
            scan_ea,
            scan_itch,
            scan_battlenet,
            scan_ubisoft,
            scan_all_games,
            list_steam_accounts,
            switch_steam_account,
            current_steam_account,
            steam_avatar::steam_avatar,
            get_game_icon,
            artwork::get_game_art,
            artwork::sgdb_candidates,
            artwork::download_art_url,
            artwork::web_art_candidates,
            artwork::stage_web_art,
            artwork::set_game_art,
            artwork::clear_game_art,
            artwork::art_cache_info,
            artwork::art_cache_clear,
            artwork::ensure_game_art,
            artwork::inspect_art_file,
            artwork::preview_art_file,
            artwork::local_art_variants,
            remote_art::autofetch_missing_art,
            show_dock,
            hide_dock,
            layout_dock,
            dock_effective_scale,
            dock_preview_scale,
            collect_diagnostics,
            export_profile,
            import_profile,
            dock_set_trim,
            dock_drag_delta,
            dock_drag_end,
            open_dock_search,
            close_dock_search,
            show_dock_tooltip,
            hide_dock_tooltip,
            show_dock_menu,
            resize_dock_menu,
            hide_dock_menu,
            dock_popup_ready,
            main_ready,
            get_start_mode,
            set_start_mode,
            config::get_config,
            config::set_config,
            config::get_library,
            config::set_library,
            config::reset_library,
            config::add_custom_game,
            config::set_custom_game_path,
            config::remove_custom_game,
            config::migrate_legacy_config,
            config::launch_game,
            config::record_launch,
            get_autostart,
            set_autostart,
            updater::check_for_updates,
            updater::install_update,
            updater::open_release_url
        ])
        // Logowanie: plik w katalogu logów aplikacji (LogDir) + stdout. Rotacja
        // po ~1 MB, jeden plik archiwalny. Rejestrowany przed pozostałymi pluginami.
        .plugin(
            tauri_plugin_log::Builder::new()
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: None,
                    }),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                ])
                .level(log::LevelFilter::Info)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepOne)
                .max_file_size(1_000_000)
                .build(),
        )
        // Natywne dialogi (wybór pliku/katalogu). Rejestrowany przed `setup`.
        .plugin(tauri_plugin_dialog::init())
        // Oficjalny aktualizator (podpisany pakiet z GitHub Releases,
        // instalacja NSIS quiet (cicha, bez okna), restart). Konfiguracja w `tauri.conf.json`.
        .plugin(tauri_plugin_updater::Builder::new().build())
        .setup(|app| {
            // Jednorazowa migracja kluczy biblioteki z configu legacy. Błąd nie
            // może blokować startu aplikacji — jedynie logujemy.
            if let Err(e) = config::migrate_legacy_config() {
                log::error!("[config] Migracja legacy configu nie powiodła się: {e}");
            }
            // Autostart: w kluczu Run mogła zostać komenda starej instalacji
            // (inna ścieżka exe) albo inny tryb startu. Odświeżamy ją w tle
            // (rejestr + config to I/O), ale tylko gdy autostart jest włączony —
            // przy wyłączonym nie tworzymy wpisu. Błąd nie blokuje startu.
            std::thread::spawn(|| {
                if let Err(e) = autostart::refresh_if_enabled() {
                    log::error!("[autostart] Nie udało się odświeżyć wpisu autostartu: {e}");
                }
            });
            // Okno `main` jest tworzone leniwie (`"create": false` w
            // tauri.conf.json) — w trybie dock nie powstaje wcale, a w trybie
            // aplikacji tworzy je `apply_start_mode` przez `ensure_main_window`.
            let is_dock = startup_dock_mode(app.handle());
            // Zawsze jawnie ustawiamy widoczność okien; przy błędzie
            // pokazujemy okno główne, żeby użytkownik nie został bez okna.
            if let Err(e) = apply_start_mode(app.handle(), is_dock) {
                log::error!("[start] Nie udało się ustawić trybu startu ({e}); pokazuję okno główne.");
                set_main_want_visible(true);
                match ensure_main_window(app.handle()) {
                    Ok(main) => {
                        if let Err(e) = show_main_when_ready(app.handle(), &main) {
                            log::error!("[start] Nie udało się pokazać okna głównego: {e}");
                        }
                    }
                    Err(e) => {
                        set_main_want_visible(false);
                        log::error!("[start] Nie udało się utworzyć okna głównego: {e}");
                    }
                }
            }

            // Obsługa przeciągania docka. Dwa niezależne opóźnienia, oba
            // oparte na `DOCK_MOVED_GEN` (działa tylko obsługa ostatniego
            // ruchu):
            //  1) `DOCK_EDGE_PROBE_DELAY_MS` — wykrycie krawędzi i przyklejenie
            //     **jeszcze w trakcie** przeciągania (obrót docka, gdy kursor
            //     dojedzie do krawędzi),
            //  2) `DOCK_SAVE_DELAY_MS` — zapis pozycji po ustabilizowaniu okna.
            // Dotyczy wyłącznie okna `dock` — okno `main` zachowuje domyślne
            // zachowanie.
            if let Some(dock) = app.get_webview_window("dock") {
                let dock_window = dock.as_ref().window();
                let app_handle = app.handle().clone();
                dock.on_window_event(move |event| {
                    if let tauri::WindowEvent::Moved(pos) = event {
                        // Programowe ustawienie pozycji (layout, przyklejenie,
                        // przeciąganie z frontendu) nie jest przeciąganiem —
                        // pomijamy. `is_programmatic` zużywa wpis, więc wołamy
                        // je zawsze, także gdy flaga `SNAPPING` już jest uzbrojona.
                        let programmatic = dock::is_programmatic((pos.x, pos.y));
                        if programmatic
                            || dock::is_snapping()
                            || dock::is_drag_session_active()
                        {
                            return;
                        }
                        let moved_to = (pos.x, pos.y);
                        let generation = DOCK_MOVED_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                        let window = dock_window.clone();
                        let app_handle = app_handle.clone();
                        std::thread::spawn(move || {
                            // 1) Szybka detekcja krawędzi (przed puszczeniem).
                            std::thread::sleep(std::time::Duration::from_millis(
                                DOCK_EDGE_PROBE_DELAY_MS,
                            ));
                            if DOCK_MOVED_GEN.load(Ordering::SeqCst) == generation {
                                probe_dock_edge(&window, &app_handle, moved_to);
                            }

                            // 2) Zapis pozycji — dopiero gdy okno przestało się
                            //    ruszać, żeby nie zapisywać przy każdym pikselu.
                            std::thread::sleep(std::time::Duration::from_millis(
                                DOCK_SAVE_DELAY_MS.saturating_sub(DOCK_EDGE_PROBE_DELAY_MS),
                            ));
                            if DOCK_MOVED_GEN.load(Ordering::SeqCst) != generation {
                                return;
                            }
                            save_dropped_dock_position(&window, &app_handle, moved_to);
                        });
                    }
                });
            }

            // Popupy docka (`dock-search`, `dock-tooltip`, `dock-menu`) mają w
            // `tauri.conf.json` `"create": false` — są tworzone leniwie przy
            // pierwszym żądaniu (`ensure_popup_window`), które po utworzeniu
            // podpina handlery auto-hide po utracie fokusu
            // (`attach_popup_blur_handlers`).

            // Ikona w zasobniku systemowym (tray). Błąd nie może blokować
            // startu aplikacji — jedynie logujemy.
            if let Err(e) = tray::setup(app.handle()) {
                log::error!("[tray] {e}");
            }
            // Strażnik pełnego ekranu: dock (i popupy) mają `alwaysOnTop`, więc
            // na czas gry w exclusive/borderless fullscreen muszą zniknąć.
            // Wątek żyje do końca procesu; zmiana widoczności okien idzie przez
            // `run_on_main_thread` z wnętrza modułu.
            fullscreen::start_watchdog(app.handle().clone());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running FinalLauncher");
}

/// Wykrywa krawędź, do której dojechał kursor, i zapisuje ją w configu —
/// **bez zmiany geometrii w trakcie ruchu**.
///
/// `moved_to` to pozycja z obsługiwanego zdarzenia `Moved`. Jeśli okno zdążyło
/// już ujechać (użytkownik nadal przeciąga), funkcja nic nie robi — świeższe
/// zdarzenie ma własne, nowsze opóźnienie.
///
/// Resize/obrót w trakcie ruchu (`snap_during_drag`) jest **wyłączony**: własne
/// przeciąganie sterowane z frontendu (`dock_drag_delta`) samo obraca dock, a
/// programowa zmiana geometrii w trakcie natywnego move-loop powodowała pętlę
/// snap↔resize. Ta ścieżka jest już tylko fallbackiem dla `data-tauri-drag-region`:
/// zapisuje pozycję i powiadamia frontend.
fn probe_dock_edge(window: &tauri::Window, app: &tauri::AppHandle, moved_to: (i32, i32)) {
    // Gest z frontendu (`dock_drag_delta`/`dock_drag_end`) zapisał już krawędź
    // wyznaczoną z pozycji kursora. Późne `Moved` z tego samego gestu nie mogą
    // jej nadpisać progiem liczonym od bryły okna — dock dociśnięty przez clamp
    // do prawej krawędzi stoi 15 px od niej i obracałby się o 90°.
    if dock::is_drag_settling() {
        return;
    }
    match window.outer_position() {
        Ok(current) => {
            if (current.x - moved_to.0).abs() > DOCK_DRAG_TOLERANCE_PX
                || (current.y - moved_to.1).abs() > DOCK_DRAG_TOLERANCE_PX
            {
                return;
            }
        }
        Err(e) => {
            log::error!("[dock] Nie udało się pobrać pozycji okna: {e}");
            return;
        }
    }

    // Zapis jest idempotentny i sam wyznacza krawędź (próg `DOCK_SNAP_PX`).
    match dock::save_drag_position(window) {
        Ok(edge) => emit_dock_edge(app, edge),
        Err(e) => log::error!("[dock] Nie udało się zapisać krawędzi docka: {e}"),
    }
}

/// Zapisuje pozycję docka po ustabilizowaniu okna (upuszczenie przeciągania).
///
/// Gdy wykryta krawędź różni się od zapisanej w configu, dodatkowo przełącza
/// geometrię przez `snap_to_edge` (wyrównuje tylko oś przyklejaną — dock nie
/// przeskakuje wzdłuż krawędzi). Na koniec powiadamia frontend zdarzeniem
/// `fl:dock-edge`.
fn save_dropped_dock_position(
    window: &tauri::Window,
    app: &tauri::AppHandle,
    moved_to: (i32, i32),
) {
    // Zob. `probe_dock_edge`: po geście z frontendu krawędź i pozycja są już
    // zapisane z kursora (`end_drag`), a `snap_to_edge` z krawędzi liczonej od
    // bryły obróciłby dock o 90° wzdłuż krawędzi ekranu.
    if dock::is_drag_settling() {
        return;
    }
    let current = match window.outer_position() {
        Ok(p) => (p.x, p.y),
        Err(e) => {
            log::error!("[dock] Nie udało się pobrać pozycji okna: {e}");
            return;
        }
    };
    // Użytkownik nadal przeciąga — nie zapisuj.
    if (current.0 - moved_to.0).abs() > DOCK_DRAG_TOLERANCE_PX
        || (current.1 - moved_to.1).abs() > DOCK_DRAG_TOLERANCE_PX
    {
        return;
    }

    let previous = dock::current_edge();
    match dock::save_drag_position(window) {
        Ok(edge) => {
            if edge != previous {
                if let Err(e) = dock::snap_to_edge(window, edge) {
                    log::error!(
                        "[dock] Nie udało się przełożyć docka na krawędź {}: {e}",
                        edge.as_str()
                    );
                }
            }
            emit_dock_edge(app, edge);
        }
        Err(e) => log::error!("[dock] Nie udało się zapisać pozycji docka: {e}"),
    }
}

/// Wysyła do frontendu aktualną krawędź docka (`fl:dock-edge`).
fn emit_dock_edge(app: &tauri::AppHandle, edge: dock::Edge) {
    if let Err(e) = app.emit("fl:dock-edge", serde_json::json!({ "edge": edge.as_str() })) {
        log::error!("[dock] Nie udało się wysłać zdarzenia krawędzi: {e}");
    }
}

/// Tryb startu dla bieżącego uruchomienia.
///
/// Argumenty `--dock`/`--app` nadpisują config **wyłącznie dla tej sesji**
/// (bez zapisu do pliku); w pozostałych przypadkach decyduje `start_as_widget`.
fn startup_dock_mode(app: &tauri::AppHandle) -> bool {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--dock") {
        return true;
    }
    if args.iter().any(|a| a == "--app") {
        return false;
    }
    widget_config::read_start_as_widget(app)
}

/// Przełącza widoczność okien zgodnie z trybem startu.
///
/// - `true`  (dock): pokaż dock, ukryj main (jeżeli istnieje — w trybie dock
///   okno główne nie jest tworzone),
/// - `false` (app):  ukryj dock, natychmiast zniszcz popupy docka (`destroy`
///   dla `dock-search` i `dock-menu` — bez czekania na reaper; `dock-tooltip`
///   tylko ukrywany), utwórz main leniwie (jeśli brak) i pokaż go po
///   zgłoszeniu gotowości frontendu (`main_ready`).
pub(crate) fn apply_start_mode(app: &tauri::AppHandle, is_dock: bool) -> Result<(), String> {
    if is_dock {
        // Spóźnione `main_ready` ani fallback nie może pokazać okna głównego w
        // trybie dock. Inkrementacja generacji unieważnia trwające pokazanie.
        set_main_want_visible(false);
        let dock = app
            .get_webview_window("dock")
            .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?
            .as_ref()
            .window();
        dock::show_dock(&dock, None).map_err(|e| e.to_string())?;
        if let Some(main) = app.get_webview_window("main") {
            main.hide().map_err(|e| e.to_string())?;
            webview_memory::suspend(&main);
        }
        return Ok(());
    }

    // `want_visible` przed utworzeniem okna — `main_ready` z nowego webview
    // może wyprzedzić resztę tej funkcji.
    set_main_want_visible(true);
    let result = (|| -> Result<(), String> {
        let dock = app
            .get_webview_window("dock")
            .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?
            .as_ref()
            .window();
        dock::hide_dock(&dock).map_err(|e| e.to_string())?;
        // Popup wyszukiwania i menu są przyklejone do docka — przy powrocie
        // do aplikacji nie mogą zostać same na ekranie. Zamknięcie ich zwykłą
        // ścieżką tylko by je ukryło i zaplanowało reaper (2 min), więc tu
        // niszczymy je **natychmiast** (`destroy`, zwalnia WebView2/renderer;
        // pending czyści sam destroy), a kolejne otwarcie odtworzy świeże okno.
        // Dock dostaje `fl:dock-search-closed` przed zniszczeniem popupu.
        // Tooltip zostaje ciepły (ukrywany przez WinAPI). Gałęzi `is_dock` nie
        // ruszamy — `show_dock_search_now` woła `apply_start_mode(true)` przed
        // pokazaniem świeżo utworzonego popupu.
        if let Err(e) = dock.emit("fl:dock-search-closed", serde_json::json!({})) {
            log::error!("[dock] Nie udało się wysłać zdarzenia zamknięcia wyszukiwania: {e}");
        }
        close_dock_tooltip(app)?;
        destroy_dock_popup(app, "dock-search")?;
        destroy_dock_popup(app, "dock-menu")?;
        // Bufor żądań sprzed gotowości popupów też trzeba wyczyścić (tooltip
        // wyczyścił `close_dock_tooltip`, search/menu — `destroy_dock_popup`) — inaczej
        // popup w trakcie ładowania po `dock_popup_ready` pokazałby się już w
        // trybie aplikacji (a `open_dock_search` dodatkowo przełączyłby tryb
        // startu z powrotem na dock). W gałęzi `is_dock` bufor zostaje nietknięty,
        // więc start w trybie dock działa jak dotąd.
        set_pending_search(false);
        set_pending_menu(None);
        let main = ensure_main_window(app)?;
        show_main_when_ready(app, &main)
    })();
    if result.is_err() {
        set_main_want_visible(false);
    }
    result
}

/// Pokazuje okno `main`, jeśli frontend zgłosił gotowość i `want_visible` jest
/// ustawione (decyzję podejmuje `show_main_now` na aktualnym stanie); w
/// przeciwnym razie czeka na `main_ready` lub fallback. Nie modyfikuje stanu.
fn show_main_when_ready(
    _app: &tauri::AppHandle,
    main: &tauri::WebviewWindow,
) -> Result<(), String> {
    let ready = { lock_main_state().ready };
    if ready {
        show_main_now(main)?;
    }
    Ok(())
}

/// Komenda frontendu: okno główne zgłasza gotowość (pierwszy paint).
/// Ustawia `ready` i pokazuje okno tylko wtedy, gdy `want_visible` jest ustawione.
#[tauri::command]
fn main_ready(app: tauri::AppHandle) -> Result<(), String> {
    let should_show = {
        let mut state = lock_main_state();
        state.ready = true;
        state.want_visible
    };
    if should_show {
        if let Some(main) = app.get_webview_window("main") {
            show_main_now(&main)?;
        }
    }
    Ok(())
}

/// Podpina ramkę okna `main` i obsługę `CloseRequested` (chowanie do docka).
fn attach_main_handlers(window: &tauri::WebviewWindow, app: &tauri::AppHandle) {
    // Ramka okna `main` (dekoracje wyłączone): przeciąganie każdej
    // krawędzi przez WM_NCHITTEST — także na oknach-dzieciach WebView2,
    // które przykrywają obszar klienta — oraz twarde minimum rozmiaru
    // (1280×720 logicznych) wymuszone w WM_GETMINMAXINFO.
    let raw: tauri::Window = window.as_ref().window();
    if let Err(e) = window_frame::install(&raw) {
        log::error!("[window_frame] {e}");
    }
    // `×` okna głównego nie kończy procesu — chowa aplikację do
    // docka. Prawdziwe wyjście zostaje w trayu („Zakończ" →
    // `app.exit(0)`), a minimize działa jak dotąd (pasek zadań).
    let app_handle = app.clone();
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            // `prevent_close` zostaje na wątku UI (to jedyny sposób
            // zatrzymania zamknięcia), ale reszta pracy idzie w tło:
            // `apply_start_mode` czyta config i ustawia geometrię
            // docka (`SetWindowPos` + pętla samo-naprawy ze `sleep`
            // w `dock.rs`), więc nie może blokować wątku UI.
            // `show`/`hide`/`set_focus` Tauri samo dyspozycjonuje na
            // wątek główny, więc wywołania z wątku roboczego są
            // bezpieczne — tak jak w obsłudze `Moved` niżej.
            api.prevent_close();
            let app_handle = app_handle.clone();
            std::thread::spawn(move || {
                let has_dock = app_handle.get_webview_window("dock").is_some();
                match close_action(has_dock) {
                    CloseAction::HideToDock => {
                        if let Err(e) = apply_start_mode(&app_handle, true) {
                            // Dock nie wstał — nie ubijamy procesu:
                            // chowamy tylko okno główne, użytkownik
                            // wraca przez tray („Pokaż bibliotekę").
                            log::error!(
                                "[close] Nie udało się pokazać docka ({e}); okno główne zostaje ukryte."
                            );
                            hide_main(&app_handle);
                        }
                    }
                    CloseAction::HideOnly => hide_main(&app_handle),
                }
            });
        }
    });
}

/// Zwraca okno `main`, tworząc je leniwie z `tauri.conf.json` (`"create": false`),
/// gdy jeszcze nie istnieje. Okno powstaje ukryte (`visible: false`); gotowość
/// zgłasza frontend przez `main_ready`.
pub(crate) fn ensure_main_window(app: &tauri::AppHandle) -> Result<tauri::WebviewWindow, String> {
    let _create_guard = lock_main_create();
    if let Some(window) = app.get_webview_window("main") {
        return Ok(window);
    }
    // Zerowanie gotowości PRZED buildem — wczesne `main_ready` nie może zostać
    // nadpisane z powrotem na `false`.
    {
        let mut state = lock_main_state();
        state.ready = false;
        state.first_show_logged = false;
    }
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == "main")
        .cloned()
        .ok_or_else(|| "Nie znaleziono konfiguracji okna 'main' w tauri.conf.json".to_string())?;
    let window = tauri::WebviewWindowBuilder::from_config(app, &config)
        .map_err(|e| format!("Nie udało się przygotować okna 'main': {e}"))?
        .build()
        .map_err(|e| format!("Nie udało się utworzyć okna 'main': {e}"))?;
    attach_main_handlers(&window, app);
    log::info!("[main] Utworzono okno główne (leniwie, ukryte do main_ready).");
    // Fallback czasowy: w ukrytym WebView2 `requestAnimationFrame` /
    // `visibilitychange` mogą nie odpalić, więc `main_ready` może nigdy nie
    // przyjść. Po 800 ms od utworzenia okna, jeśli nadal czeka `want_visible`
    // i okno nie jest widoczne, pokazujemy je. W trybie dock `want_visible`
    // jest false, więc fallback nic nie zrobi.
    let app_handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(800));
        let want_visible = { lock_main_state().want_visible };
        if !want_visible {
            return;
        }
        let Some(main) = app_handle.get_webview_window("main") else {
            return;
        };
        match main.is_visible() {
            Ok(true) => return,
            Ok(false) => {}
            Err(e) => {
                log::warn!("[main] Fallback nie mógł sprawdzić widoczności okna: {e}");
                return;
            }
        }
        log::info!("[main] Fallback po 800 ms bez main_ready — pokazuję okno główne.");
        if let Err(e) = show_main_now(&main) {
            log::error!("[main] Fallback nie zdołał pokazać okna głównego: {e}");
        }
    });
    Ok(window)
}

/// Decyzja przy `×` okna głównego.
///
/// Proces nigdy nie kończy się z tego miejsca — wyjście jest wyłącznie
/// w trayu („Zakończ" → `app.exit(0)`).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CloseAction {
    /// Okno docka istnieje: pokaż dock i ukryj okno główne.
    HideToDock,
    /// Brak okna docka: samo ukrycie okna głównego (powrót przez tray).
    HideOnly,
}

/// Wybiera reakcję na `×` na podstawie dostępności okna docka.
pub(crate) fn close_action(is_dock_available: bool) -> CloseAction {
    if is_dock_available {
        CloseAction::HideToDock
    } else {
        CloseAction::HideOnly
    }
}

/// Awaryjne ukrycie okna głównego (gdy `apply_start_mode(true)` zawiedzie).
/// Błąd tylko logujemy — proces ma przeżyć. Gdy okna jeszcze nie ma (tryb dock),
/// jest to no-op.
fn hide_main(app: &tauri::AppHandle) {
    set_main_want_visible(false);
    match app.get_webview_window("main") {
        Some(main) => match main.hide() {
            Ok(()) => webview_memory::suspend(&main),
            Err(e) => log::error!("[close] Nie udało się ukryć okna głównego: {e}"),
        },
        None => {}
    }
}

/// Wykrywa ścieżkę instalacji Steam (rejestr + fallbacki). `None`, gdy brak Steam.
#[tauri::command]
async fn detect_steam() -> Option<String> {
    match tauri::async_runtime::spawn_blocking(launchers::steam::detect_steam_path).await {
        Ok(path) => path.map(|p| p.to_string_lossy().into_owned()),
        Err(e) => {
            // `JoinError` (panic w zadaniu) nie może zniknąć po cichu.
            log::error!("[steam] Nie udało się wykryć ścieżki Steam: {e}");
            None
        }
    }
}

/// Lista 16 launcherów ze statusem instalacji i celem uruchomienia
/// (ścieżka `.exe` albo `shell:AppsFolder\…` dla aplikacji AppX).
#[tauri::command]
async fn list_launchers() -> Vec<models::LauncherStatus> {
    match tauri::async_runtime::spawn_blocking(launchers::registry::list_launchers).await {
        Ok(list) => list,
        Err(e) => {
            log::error!("[launchers] Nie udało się pobrać listy launcherów: {e}");
            Vec::new()
        }
    }
}

/// Uruchamia launcher po `id` (np. `"steam"`, `"battle.net"`): drugi start
/// `.exe` przywraca okno, aplikacje AppX idą przez `shell:AppsFolder\<AUMID>`.
#[tauri::command]
async fn launch_launcher(id: String) -> Result<(), String> {
    let key = id.clone();
    tauri::async_runtime::spawn_blocking(move || launchers::launch::launch_launcher(&key))
        .await
        .unwrap_or_else(|e| Err(format!("Nie udało się uruchomić launchera {id}: {e}")))
}

/// Ikona launchera wyciągnięta z jego `.exe` jako `data:image/png;base64,…`
/// (cache: `%LOCALAPPDATA%\FinalLauncher\launcher_icons\<id>.png`).
///
/// `Ok(None)` — launcher to aplikacja AppX (brak ikony, frontend ma fallback
/// literowy) albo system nie pozwolił wyciągnąć ikony. `Err` — nieznane `id`,
/// spójnie z `launch_launcher`.
#[tauri::command]
async fn launcher_icon(id: String) -> Result<Option<String>, String> {
    if !launchers::launcher_icons::is_known_launcher(&id) {
        return Err(format!(
            "Launcher „{id}” nie jest znany — nie ma ikony do pokazania"
        ));
    }
    let key = id.clone();
    let png = tauri::async_runtime::spawn_blocking(move || {
        launchers::launcher_icons::launcher_icon_png(&key)
    })
    .await
    .map_err(|e| format!("Nie udało się odczytać ikony launchera {id}: {e}"))?;
    Ok(png.map(|bytes| format!("data:image/png;base64,{}", icons::base64_encode(&bytes))))
}

/// Ikony wszystkich zainstalowanych launcherów w **jednym** wywołaniu: mapa
/// `id -> data:image/png;base64,…`. Cała praca idzie w jednym `spawn_blocking`
/// i jest sekwencyjna, więc unikamy wyścigu `SHGetFileInfoW` (nietrwale
/// wątkowo; dodatkowo serializowany mutexem `icons::ICON_LOCK`). Launchery bez
/// ikony (AppX, brak exe) są pomijane — brak wpisów `null`.
#[tauri::command]
async fn launcher_icons_all() -> Result<std::collections::HashMap<String, String>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        launchers::launcher_icons::launcher_icons_all_png()
            .into_iter()
            .map(|(id, bytes)| {
                (
                    id,
                    format!("data:image/png;base64,{}", icons::base64_encode(&bytes)),
                )
            })
            .collect::<std::collections::HashMap<_, _>>()
    })
    .await
    .map_err(|e| format!("Nie udało się odczytać ikon launcherów: {e}"))
}

/// Zwraca katalog platformy: ręczny wpis z configu, potem auto-detekcja.
#[tauri::command]
async fn detect_platform_path(platform: String) -> Option<String> {
    match tauri::async_runtime::spawn_blocking(move || {
        launchers::resolve_platform_path(&platform).map(|p| p.to_string_lossy().into_owned())
    })
    .await
    {
        Ok(path) => path,
        Err(e) => {
            log::error!("[launchers] Nie udało się wykryć katalogu platformy: {e}");
            None
        }
    }
}

/// Sprawdza, czy `path` jest sensownym katalogiem platformy.
///
/// Steam musi mieć w środku `steamapps`; Epic i GOG nie mogą być puste
/// (same manifesty/instalacje); pozostałe platformy — wystarczy istniejący katalog.
#[tauri::command]
async fn test_platform_path(platform: String, path: String) -> bool {
    match tauri::async_runtime::spawn_blocking(move || validate_platform_path(&platform, &path))
        .await
    {
        Ok(valid) => valid,
        Err(e) => {
            log::error!("[launchers] Nie udało się sprawdzić katalogu platformy: {e}");
            false
        }
    }
}

/// Logika `test_platform_path` wydzielona poza wątek Tauri (łatwiejsze testy).
fn validate_platform_path(platform: &str, path: &str) -> bool {
    let dir = Path::new(path.trim());
    if !dir.is_dir() {
        return false;
    }
    match platform.trim().to_lowercase().as_str() {
        "steam" => dir.join("steamapps").is_dir(),
        "epic" | "epic games" | "gog" | "gog galaxy" => std::fs::read_dir(dir)
            .map(|mut entries| entries.next().is_some())
            .unwrap_or(false),
        _ => true,
    }
}

/// Zapisuje (`Some`) lub usuwa (`None`) ręczny katalog platformy w configu.
#[tauri::command]
async fn set_platform_path(platform: String, path: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        config::set_platform_path(&platform, path.as_deref())
    })
    .await
    .map_err(|e| format!("Nie udało się zapisać ścieżki platformy: {e}"))?
}

/// Wypełnia `Game.cover` ścieżkami z `library.json` (mapa `covers`), po kluczu
/// `"{platform}:{id}"`. Brak wpisu → `None` (frontend użyje okładki z sieci).
fn apply_custom_covers(games: &mut [Game]) {
    if games.is_empty() {
        return;
    }
    let covers = match config::get_library() {
        Ok(library) => library.covers,
        Err(e) => {
            // Okładki nie da się nałożyć, ale skan nie może się przez to wywrócić.
            log::error!("[lib] Nie udało się odczytać biblioteki dla okładek: {e}");
            return;
        }
    };
    for game in games.iter_mut() {
        game.cover = config::art_lookup(&covers, game.platform.key(), &game.id).cloned();
    }
}

/// Tożsamość gry w obrębie jednej platformy na potrzeby dedupu w
/// [`scan_all_games`]. `id` jest kluczem podstawowym; gdy jest puste (wpisy
/// lokalne/nietypowe), rolę id przejmuje znormalizowana ścieżka instalacji
/// albo nazwa — porównanie bez wielkości liter i z ujednoliconymi separatorami.
fn dedup_identity(game: &Game) -> String {
    let id = game.id.trim();
    if !id.is_empty() {
        return format!("id:{id}");
    }
    let normalize = |raw: &str| -> String {
        raw.replace('/', "\\")
            .trim_end_matches(['\\', '/'])
            .to_lowercase()
    };
    match game.install_dir.as_deref().map(str::trim) {
        Some(dir) if !dir.is_empty() => format!("dir:{}", normalize(dir)),
        _ => format!("name:{}", game.name.trim().to_lowercase()),
    }
}

/// Skanuje biblioteki Steam i zwraca listę zainstalowanych gier.
#[tauri::command]
async fn scan_steam() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let steam = launchers::resolve_platform_path("steam")
            .ok_or_else(|| "Nie znaleziono instalacji Steam".to_string())?;
        let mut games = launchers::steam::scan_games(&steam);
        apply_custom_covers(&mut games);
        Ok(games)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Skanuje gry Epic Games.
#[tauri::command]
async fn scan_epic() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let root = launchers::resolve_platform_path("epic");
        let mut games = launchers::epic::scan_installed(root.as_deref());
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Skanuje gry GOG.
#[tauri::command]
async fn scan_gog() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut games = launchers::resolve_platform_path("gog")
            .map(|p| launchers::gog::scan_games(&p))
            .unwrap_or_default();
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Jednorazowa migracja wpisów biblioteki ze starych identyfikatorów EA
/// (`ea:<DisplayName>`) na stabilne id skanera (`ea:<contentID>`/GUID).
/// Błąd tylko logujemy — nie może przerwać skanu ani biblioteki.
fn migrate_ea_library(games: &[Game]) {
    if let Err(e) = config::migrate_ea_game_ids(games) {
        log::error!("[ea] Nie udało się zmigrować identyfikatorów EA w bibliotece: {e}");
    }
}

/// Skanuje gry EA.
#[tauri::command]
async fn scan_ea() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let root = launchers::resolve_platform_path("ea");
        let mut games = launchers::ea::scan_games_any(root.as_deref());
        migrate_ea_library(&games);
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Skanuje gry itch.io.
#[tauri::command]
async fn scan_itch() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut games = launchers::resolve_platform_path("itch")
            .map(|p| launchers::itch::scan_games(&p))
            .unwrap_or_default();
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Skanuje gry Battle.net.
#[tauri::command]
async fn scan_battlenet() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut games = launchers::battlenet::scan_installed();
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Skanuje gry Ubisoft.
#[tauri::command]
async fn scan_ubisoft() -> Result<Vec<Game>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut games = launchers::resolve_platform_path("ubisoft")
            .map(|p| launchers::ubisoft::scan_games(&p))
            .unwrap_or_default();
        apply_custom_covers(&mut games);
        games
    })
    .await
    .map_err(|e| e.to_string())
}

/// Czy skanery mają być wyłączone zmienną `FINALLAUNCHER_NO_SCANNERS`?
///
/// Włączony jest każdy niepusty fragment po `trim` (`1`, `true`), bo PowerShell
/// potrafi ustawić pusty łańcuch przy czyszczonym env — to ma znaczyć „brak
/// zmiennej”. Odczyt jest tani i celowo bez cache: test może zmienić env
/// między wywołaniami.
fn scanners_disabled() -> bool {
    std::env::var("FINALLAUNCHER_NO_SCANNERS")
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

/// Skanuje wszystkie platformy równolegle i zwraca gry posortowane po nazwie.
///
/// Po skanie startuje w tle uzupełnianie brakujących grafik
/// (`remote_art::start`); nie wpływa na wynik ani czas odpowiedzi.
#[tauri::command]
async fn scan_all_games(app: tauri::AppHandle) -> Result<Vec<Game>, String> {
    // Tryb testowy (`scripts/test-env/start-test.ps1 -NoScanners`): zero I/O na
    // rejestrach i dyskach launcherów, bez unieważniania cache Steam i bez
    // pobierania grafik. Biblioteka custom żyje po stronie frontendu
    // (`library.json` + `mergeGames`), więc backend nie dopisuje tu nic.
    if scanners_disabled() {
        return Ok(Vec::new());
    }

    // Pełny rescan jest jedynym miejscem unieważniającym cache ścieżki Steam:
    // instalacja/przeniesienie w trakcie działania aplikacji ma szansę zostać
    // wykryte bez restartu (cache zostaje dla pojedynczych komend odczytu).
    launchers::steam::clear_steam_path_cache();

    // `platform_paths()` czyta `widget_config.json`; jeden odczyt na przebieg —
    // mapa trafia do wszystkich ośmiu skanerów (wcześniej: pięć odczytów pliku).
    let paths = std::sync::Arc::new(config::platform_paths());
    let steam_paths = std::sync::Arc::clone(&paths);
    let steam = tauri::async_runtime::spawn_blocking(move || {
        launchers::resolve_from(&steam_paths, "steam")
            .map(|p| launchers::steam::scan_games(&p))
            .unwrap_or_default()
    });
    let epic_paths = std::sync::Arc::clone(&paths);
    let epic = tauri::async_runtime::spawn_blocking(move || {
        let root = launchers::resolve_from(&epic_paths, "epic");
        launchers::epic::scan_installed(root.as_deref())
    });
    let gog_paths = std::sync::Arc::clone(&paths);
    let gog = tauri::async_runtime::spawn_blocking(move || {
        launchers::resolve_from(&gog_paths, "gog")
            .map(|p| launchers::gog::scan_games(&p))
            .unwrap_or_default()
    });
    let ea_paths = std::sync::Arc::clone(&paths);
    let ea = tauri::async_runtime::spawn_blocking(move || {
        let root = launchers::resolve_from(&ea_paths, "ea");
        launchers::ea::scan_games_any(root.as_deref())
    });
    let ubisoft_paths = std::sync::Arc::clone(&paths);
    let ubisoft = tauri::async_runtime::spawn_blocking(move || {
        launchers::resolve_from(&ubisoft_paths, "ubisoft")
            .map(|p| launchers::ubisoft::scan_games(&p))
            .unwrap_or_default()
    });
    let itch_paths = std::sync::Arc::clone(&paths);
    let itch = tauri::async_runtime::spawn_blocking(move || {
        launchers::resolve_from(&itch_paths, "itch")
            .map(|p| launchers::itch::scan_games(&p))
            .unwrap_or_default()
    });
    let minecraft_paths = std::sync::Arc::clone(&paths);
    let minecraft = tauri::async_runtime::spawn_blocking(move || {
        let root = launchers::resolve_from(&minecraft_paths, "minecraft");
        launchers::minecraft::scan_all(root.as_deref())
    });
    let battlenet = tauri::async_runtime::spawn_blocking(|| launchers::battlenet::scan_installed());

    let mut games: Vec<Game> = Vec::new();
    for (platform, result) in [
        ("steam", steam.await),
        ("epic", epic.await),
        ("gog", gog.await),
        ("ea", ea.await),
        ("ubisoft", ubisoft.await),
        ("itch", itch.await),
        ("minecraft", minecraft.await),
        ("battlenet", battlenet.await),
    ] {
        match result {
            Ok(list) => games.extend(list),
            // Panic w skanerze (JoinError) nie może zniknąć bez śladu — reszta
            // platform nadal się scala, ale błąd trafia do logu.
            Err(e) => log::error!("[scan] {platform}: {e}"),
        }
    }

    // Przenieś stare wpisy biblioteki EA na stabilne id ze skanera, zanim
    // nałożymy własne okładki i zwrócimy listę do UI.
    migrate_ea_library(&games);

    // Usuń ewentualne duplikaty: ten sam wpis w obrębie jednej platformy
    // (np. GOG w dwóch widokach rejestru). Klucz to `(platforma, id)`; gdy `id`
    // jest puste (wpisy lokalne), rolę id przejmuje znormalizowana ścieżka
    // instalacji, a w ostateczności nazwa — inaczej gry o tym samym `id`
    // z dwóch platform (np. „epic:123” vs „steam:123”) zostałyby zgubione.
    let dedup_key = |g: &Game| (g.platform.key(), dedup_identity(g));
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert(dedup_key(g)));
    // Klucz liczony raz na grę: `to_lowercase` w komparatorze alokowało dwa
    // napisy na każde porównanie. Sortowanie stabilne, kolejność bez zmian.
    games.sort_by_cached_key(|g| (g.name.to_lowercase(), g.platform.key(), g.id.clone()));
    apply_custom_covers(&mut games);

    // Ikony i banery dla gier bez grafiki — w tle, po zwróceniu listy.
    remote_art::start_with_games(app, games.clone());

    Ok(games)
}

/// Zwraca listę kont Steam odczytanych z `loginusers.vdf`.
///
/// Flaga `most_recent` (mapowana we froncie na „aktywne konto") pochodzi z
/// rejestru `AutoLoginUser`, nie z pliku VDF — patrz `apply_active_account`.
#[tauri::command]
async fn list_steam_accounts() -> Result<Vec<SteamAccount>, String> {
    tauri::async_runtime::spawn_blocking(|| -> Result<Vec<SteamAccount>, AppError> {
        let steam = launchers::steam::detect_steam_path()
            .ok_or_else(|| AppError::Msg("Nie znaleziono instalacji Steam".to_string()))?;
        let mut accounts = steam_accounts::read_accounts(&steam)?;
        steam_accounts::apply_active_account(&mut accounts);
        Ok(accounts)
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Przełącza konto Steam: zapisuje `AutoLoginUser`, opcjonalnie restartuje Steam.
#[tauri::command]
async fn switch_steam_account(steam_id64: String, restart: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<(), AppError> {
        let steam = launchers::steam::detect_steam_path()
            .ok_or_else(|| AppError::Msg("Nie znaleziono instalacji Steam".to_string()))?;
        let account = steam_accounts::read_accounts(&steam)?
            .into_iter()
            .find(|a| a.steam_id64 == steam_id64)
            .ok_or_else(|| {
                AppError::Msg(format!("Nie znaleziono konta Steam o ID '{steam_id64}'"))
            })?;
        // Kolejność ma znaczenie: `MostRecent` w `loginusers.vdf` jest tym, co
        // czyta start Steam z `-silent`; samo `AutoLoginUser` w rejestrze nie
        // wystarcza (Steam wraca wtedy do starego konta z pliku). Błąd zapisu
        // VDF nie blokuje przełączenia w rejestrze — trafia do logu.
        let mut vdf_saved = true;
        if let Err(e) = steam_accounts::set_most_recent(&steam, &account.account_name) {
            vdf_saved = false;
            log::error!(
                "[steam] przełączenie konta '{}': nie udało się ustawić MostRecent: {e}",
                account.account_name
            );
        }
        // Wpis rejestru nie ma rollbacku VDF: przy błędzie `loginusers.vdf`
        // wskazuje już nowe konto, więc komunikat musi to powiedzieć wprost.
        if let Err(e) = steam_accounts::set_auto_login_user(
            &account.steam_id64,
            Some(account.account_name.as_str()),
        ) {
            return Err(AppError::Msg(if vdf_saved {
                format!(
                    "Przełączono częściowo: konto '{}' zapisane w loginusers.vdf (MostRecent), wpis rejestru AutoLoginUser nieudany: {e}",
                    account.account_name
                )
            } else {
                format!(
                    "Przełączono częściowo: wpis rejestru AutoLoginUser nieudany, a zapis MostRecent w loginusers.vdf też się nie udał (szczegóły w logu): {e}"
                )
            }));
        }
        if restart {
            steam_accounts::restart_steam(&steam)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Zwraca nazwę konta ustawionego do automatycznego logowania (rejestr).
#[tauri::command]
async fn current_steam_account() -> Option<String> {
    match tauri::async_runtime::spawn_blocking(steam_accounts::current_steam_account).await {
        Ok(account) => account,
        Err(e) => {
            // `JoinError` (panic w zadaniu) nie może zniknąć po cichu: front
            // dostaje `None`, ale przyczyna trafia do logu.
            log::error!("[steam] nie udało się odczytać konta AutoLoginUser: {e}");
            None
        }
    }
}

/// Zwraca ikonę gry jako data URL PNG. Domyślny rozmiar: 48 px.
///
/// Gdy nie uda się wyodrębnić ikony z `.exe` (brak pliku, brak kolorowej
/// bitmapy…), sięga po gotowy plik z `cache_icons/` dopasowany po platformie
/// i nazwie gry.
#[tauri::command]
async fn get_game_icon(
    exe_path: String,
    size: Option<u32>,
    name: Option<String>,
    platform: Option<String>,
) -> Result<String, String> {
    let size = size.unwrap_or(48);
    tauri::async_runtime::spawn_blocking(move || match icons::extract_exe_icon(&exe_path, size) {
        Ok(data_url) if !data_url.is_empty() => Ok(data_url),
        _ => match (name.as_deref(), platform.as_deref()) {
            (Some(n), Some(p)) => icons::icon_from_cache(p, n)
                .ok_or_else(|| AppError::Msg("Nie udało się uzyskać ikony gry".to_string())),
            _ => Err(AppError::Msg("Nie udało się uzyskać ikony gry".to_string())),
        },
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())
}

/// Pokazuje dock na wybranym (lub bieżącym) monitorze, nie kradnąc fokusa.
///
/// Geometrię ustawia `dock::show_dock_async` na pulę `blocking` — pętla
/// samo-naprawy ze `sleep` nie blokuje wątku głównego.
#[tauri::command]
async fn show_dock(window: tauri::Window, monitor_index: Option<usize>) -> Result<(), String> {
    dock::show_dock_async(&window, monitor_index)
        .await
        .map_err(|e| e.to_string())
}

/// Ukrywa dock.
#[tauri::command]
fn hide_dock(window: tauri::Window) -> Result<(), String> {
    dock::hide_dock(&window).map_err(|e| e.to_string())
}

/// Ustawia rozmiar i pozycję docka według ustawień z configu (bez `show()`).
///
/// `extra_long` (JS: `extraLong`) to dodatkowe piksele **logiczne** dodawane do
/// dłuższego boku docka — np. gdy otwarte jest pole szukania. `Some` jest
/// przycinane do `0..=400` i zapamiętywane; `None`/brak argumentu powtarza
/// ostatnią zapamiętaną wartość. Wyzerowanie wymaga jawnego `extraLong: 0`.
#[tauri::command]
async fn layout_dock(window: tauri::Window, extra_long: Option<i32>) -> Result<(), String> {
    dock::layout_dock_async(&window, extra_long)
        .await
        .map_err(|e| e.to_string())
}

/// Skala, której backend faktycznie używa do rozmiaru okna docka (po
/// `fit_dock_scale`, z bieżącym `edge`/`dock_vertical`/monitorem i
/// `extra_long`/`trim`). Frontend liczy z niej CSS `k`, żeby treść nie uciekała
/// poza przyciętą kapsułę.
#[tauri::command]
fn dock_effective_scale(window: tauri::Window) -> f32 {
    dock::dock_effective_scale(&window)
}

/// Efektywna skala kapsuły dla **podglądu w Ustawieniach** — z podanej
/// długości dłuższego boku i krawędzi, ale z monitorem wybranym tą samą ścieżką
/// co realny dock (`dock::preview_scale_for` → `layout_monitor_for`).
///
/// Wcześniejsza wersja brała `current_monitor()` okna docka i dawała inny
/// `scale_factor` niż layout (208% zwracało 1.30 zamiast przyciętej skali).
/// Gdy okna `"dock"` nie ma (np. panel przed pierwszym pokazaniem docka),
/// zostaje skala z configu bez clampu — bez duplikowania łańcucha monitorów.
#[tauri::command]
fn dock_preview_scale(
    app: tauri::AppHandle,
    scale_percent: i64,
    long: u32,
    edge: String,
    vertical: bool,
) -> f32 {
    let edge = dock::edge_from_str(&edge);
    match app.get_webview_window("dock") {
        Some(dock) => {
            let window: tauri::Window = dock.as_ref().window();
            dock::preview_scale_for(&window, edge, scale_percent, long, vertical)
        }
        None => {
            log::error!(
                "[dock] dock_preview_scale: brak okna docka — zwracam skalę z configu ({scale_percent}%)"
            );
            dock::normalized_dock_scale(scale_percent)
        }
    }
}

/// Zbiera diagnostykę do ZIP-a w `data_dir()/diagnostics/` i zwraca raport dla UI.
///
/// Cała praca (odczyt configu, biblioteki, logów i zapis archiwum) idzie na pulę
/// `blocking` — komenda tylko rozwiązuje ścieżki, tak jak `art_cache_info`.
#[tauri::command]
async fn collect_diagnostics(
    app: tauri::AppHandle,
) -> Result<diagnostics::DiagnosticsReport, AppError> {
    let out_dir = config::data_dir().join("diagnostics");
    // Brak katalogu logów (np. inna konfiguracja) nie blokuje zbierania —
    // archiwum powstaje wtedy bez wpisów `logs/`.
    let log_dir = app.path().app_log_dir().ok();
    tauri::async_runtime::spawn_blocking(move || {
        diagnostics::build_bundle(&out_dir, log_dir.as_deref())
    })
    .await
    .map_err(|e| AppError::Msg(format!("Nie udało się zebrać diagnostyki: {e}")))?
}

/// Eksportuje profil `.flprofile` (ZIP) do `dest_path` i zwraca raport dla UI.
///
/// Cała praca (odczyt configu/biblioteki, kopiowanie obrazków, zapis ZIP-a) idzie
/// na pulę `blocking`, tak jak [`collect_diagnostics`].
#[tauri::command]
async fn export_profile(dest_path: String) -> Result<profile::ProfileExportReport, AppError> {
    let dest = std::path::PathBuf::from(dest_path);
    tauri::async_runtime::spawn_blocking(move || profile::export_profile(&dest))
        .await
        .map_err(|e| AppError::Msg(format!("Nie udało się wyeksportować profilu: {e}")))?
}

/// Importuje profil `.flprofile` w trybie `merge` lub `replace`.
///
/// Walidacja archiwum i scalanie biblioteki to I/O i praca na JSON-ach — pula
/// `blocking`, żeby nie blokować wątku UI. Zero zapisów przy błędzie walidacji.
#[tauri::command]
async fn import_profile(
    src_path: String,
    mode: profile::ImportMode,
) -> Result<profile::ProfileImportReport, AppError> {
    let src = std::path::PathBuf::from(src_path);
    tauri::async_runtime::spawn_blocking(move || profile::import_profile(&src, mode))
        .await
        .map_err(|e| AppError::Msg(format!("Nie udało się zaimportować profilu: {e}")))?
}

/// Ustawia skrócenie dłuższego boku docka (`trim`, piksele logiczne, ≤ 0) i od
/// razu przebudowuje layout. Wartość liczy **frontend** z pomiaru taśmy
/// (`Dock.tsx`: `stripContentPx(target) - stripBase - extraLong`), bo tylko on
/// zna przypięte kafle i faktyczną pojemność kapsuły. Zwraca przycięte `trim`.
#[tauri::command]
async fn dock_set_trim(app: tauri::AppHandle, trim: i32) -> Result<i32, String> {
    let trim = dock::set_trim(trim);
    if let Some(dock) = app.get_webview_window("dock") {
        let window: tauri::Window = dock.as_ref().window();
        dock::layout_dock_async(&window, None)
            .await
            .map_err(|e| e.to_string())?;
    }
    Ok(trim)
}

/// Przesuwa dock o deltę kursorową — własne przeciąganie sterowane z frontendu
/// (bez natywnego `data-tauri-drag-region`, które nadpisywało geometrię).
///
/// `dx`/`dy` (JS: `dx`, `dy`) to delta w pikselach **logicznych** od poprzedniego
/// wywołania; frontend woła tę komendę na każdy `pointermove` (także z zerem).
/// Gdy dock dojedzie bliżej niż `DOCK_SNAP_PX` do krawędzi `work_area`, okno jest
/// obracane i przyklejane (jedno `SetWindowPos`, bez pętli samo-naprawy).
///
/// Zwrotka: `{ edge, orientation, x, y, width, height }` — `edge` to
/// `"top" | "bottom" | "left" | "right" | "floating"`, `orientation` to
/// `"horizontal" | "vertical"`, a `x`/`y`/`width`/`height` są w pikselach
/// **fizycznych** (tak jak `outer_position`/`outer_size`).
#[tauri::command]
fn dock_drag_delta(app: tauri::AppHandle, dx: f64, dy: f64) -> Result<dock::DockDragState, String> {
    let dock = app
        .get_webview_window("dock")
        .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?;
    let window: tauri::Window = dock.as_ref().window();
    dock::drag_delta(&window, dx, dy).map_err(|e| e.to_string())
}

/// Kończy przeciąganie sterowane z frontendu: utrwala pozycję/krawędź docka
/// w `widget_config.json` i emituje `fl:dock-edge` (`{ edge }`).
#[tauri::command]
fn dock_drag_end(app: tauri::AppHandle) -> Result<(), String> {
    let dock = app
        .get_webview_window("dock")
        .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?;
    let window: tauri::Window = dock.as_ref().window();

    let edge = dock::end_drag(&window).map_err(|e| e.to_string())?;
    emit_dock_edge(&app, edge);
    Ok(())
}

/// Zwraca okno-popup `label`, tworząc je leniwie z konfiguracji
/// `tauri.conf.json` (`"create": false`), gdy jeszcze nie istnieje. Po
/// utworzeniu podpina handlery auto-zamknięcia po utracie fokusu (`dock-search`,
/// `dock-menu`) i zeruje gotowość — frontend zgłosi ją przez `dock_popup_ready`.
/// Dla popupów niszczonych przez reaper / przy przejściu do trybu aplikacji
/// (`dock-search`, `dock-menu`) pod muteksem tworzenia czeka najpierw (bounded
/// ~2000 ms), aż zakończy się trwające `destroy` (zniknie okno / flaga zgaśnie w
/// `Destroyed`) — inaczej zwróciłoby okno, które zaraz zniknie; nowe okno jest
/// tworzone od nowa w tym samym procesie (ścieżki async, nigdy wątek główny).
pub(crate) fn ensure_popup_window(
    app: &tauri::AppHandle,
    label: &str,
) -> Result<tauri::WebviewWindow, String> {
    let _create_guard = lock_dock_popup_create();
    if is_dock_popup_destroying(label) {
        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(DOCK_POPUP_DESTROY_TIMEOUT_MS);
        loop {
            // Okno już zniknęło z mapy (albo flaga zgasła w `Destroyed`) — można tworzyć.
            if app.get_webview_window(label).is_none() || !is_dock_popup_destroying(label) {
                clear_dock_popup_destroying(label);
                break;
            }
            if std::time::Instant::now() >= deadline {
                log::warn!(
                    "[dock] Nie doczekano końca niszczenia okna '{label}' ({DOCK_POPUP_DESTROY_TIMEOUT_MS} ms) — zdejmuję flagę i próbuję utworzyć mimo to"
                );
                clear_dock_popup_destroying(label);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(DOCK_POPUP_DESTROY_POLL_MS));
        }
    }
    if let Some(window) = app.get_webview_window(label) {
        return Ok(window);
    }
    reset_dock_popup_ready(label);
    let config = app
        .config()
        .app
        .windows
        .iter()
        .find(|w| w.label == label)
        .cloned()
        .ok_or_else(|| {
            format!("Nie znaleziono konfiguracji okna '{label}' w tauri.conf.json")
        })?;
    let window = tauri::WebviewWindowBuilder::from_config(app, &config)
        .map_err(|e| format!("Nie udało się przygotować okna '{label}': {e}"))?
        .build()
        .map_err(|e| format!("Nie udało się utworzyć okna '{label}': {e}"))?;
    attach_popup_blur_handlers(&window, app);
    Ok(window)
}

/// Podpina auto-zamknięcie po utracie fokusu dla świeżo utworzonego popupu docka.
///
/// `dock-search`: zamknięcie popupu po utracie fokusu (klik poza polem
/// wyszukiwania, klik w dock albo w okno `main`) to `hide` + reaper (zniszczenie
/// `destroy` po 2 min ukrycia — patrz `close_dock_search_popup`). Zamknięcie
/// jest opóźnione i anulowalne: powrót fokusu w oknie `DOCK_SEARCH_BLUR_DELAY_MS`
/// (klik w lupę w docku = toggle) unieważnia je, więc okno nie miga.
/// `Destroyed` zeruje gotowość, zdejmuje flagę `DOCK_SEARCH_DESTROYING`
/// (ustawioną w `destroy_dock_popup`) i bumpuje generację.
///
/// `dock-menu`: menu kontekstowe docka jest zamykane po utracie fokusu — tak
/// jak popup wyszukiwania (`hide` + reaper). Handler wisi **tylko** na oknie
/// `dock-menu`, więc przejęcie fokusu przez menu z docka niczego nie zamyka;
/// zamknięcie jest opóźnione i anulowalne powrotem fokusu. `Destroyed` zeruje
/// gotowość, zdejmuje flagę `DOCK_MENU_DESTROYING` i bumpuje generację.
fn attach_popup_blur_handlers(window: &tauri::WebviewWindow, app: &tauri::AppHandle) {
    match window.label() {
        "dock-search" => {
            let popup_window = window.as_ref().window();
            let app_handle = app.clone();
            window.on_window_event(move |event| match event {
                tauri::WindowEvent::Focused(true) => {
                    // Fokus wrócił — unieważniamy zaplanowane zamknięcie.
                    DOCK_SEARCH_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
                }
                tauri::WindowEvent::Focused(false) => {
                    let generation = DOCK_SEARCH_BLUR_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                    let popup_window = popup_window.clone();
                    let app_handle = app_handle.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(
                            DOCK_SEARCH_BLUR_DELAY_MS,
                        ));
                        // Nowszy blur/fokus albo powrót fokusu anuluje zamknięcie.
                        if DOCK_SEARCH_BLUR_GEN.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        // Okno już zniszczone — nie sprawdzamy fokusu na martwym oknie.
                        if app_handle.get_webview_window("dock-search").is_none() {
                            return;
                        }
                        if GAME_LAUNCHING.load(Ordering::SeqCst) {
                            return;
                        }
                        match popup_window.is_focused() {
                            Ok(true) => return,
                            Ok(false) => {}
                            Err(e) => {
                                log::error!(
                                    "[dock] Nie udało się sprawdzić fokusu okna wyszukiwania: {e}"
                                );
                            }
                        }
                        match popup_window.is_visible() {
                            Ok(true) => {}
                            Ok(false) => return,
                            Err(e) => {
                                log::error!(
                                    "[dock] Nie udało się sprawdzić widoczności okna wyszukiwania: {e}"
                                );
                                return;
                            }
                        }
                        if let Err(e) = close_dock_search_popup(&app_handle) {
                            log::error!("[dock] Nie udało się zamknąć okna wyszukiwania: {e}");
                        }
                    });
                }
                tauri::WindowEvent::Destroyed => {
                    // Okno zniknęło — zerwij gotowość, zdejmij flagę niszczenia
                    // i unieważnij blur-timery.
                    reset_dock_popup_ready("dock-search");
                    clear_dock_popup_destroying("dock-search");
                    DOCK_SEARCH_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            });
        }
        "dock-menu" => {
            let menu_window = window.as_ref().window();
            let app_handle = app.clone();
            window.on_window_event(move |event| match event {
                tauri::WindowEvent::Focused(true) => {
                    DOCK_MENU_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
                }
                tauri::WindowEvent::Focused(false) => {
                    let generation = DOCK_MENU_BLUR_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                    let menu_window = menu_window.clone();
                    let app_handle = app_handle.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(
                            DOCK_MENU_BLUR_DELAY_MS,
                        ));
                        // Nowszy blur/fokus anuluje zamknięcie.
                        if DOCK_MENU_BLUR_GEN.load(Ordering::SeqCst) != generation {
                            return;
                        }
                        // Okno już zniszczone — nie sprawdzamy fokusu na martwym oknie.
                        if app_handle.get_webview_window("dock-menu").is_none() {
                            return;
                        }
                        if GAME_LAUNCHING.load(Ordering::SeqCst) {
                            return;
                        }
                        match menu_window.is_focused() {
                            Ok(true) => return,
                            Ok(false) => {}
                            Err(e) => {
                                log::error!(
                                    "[dock] Nie udało się sprawdzić fokusu menu docka: {e}"
                                );
                            }
                        }
                        match menu_window.is_visible() {
                            Ok(true) => {}
                            Ok(false) => return,
                            Err(e) => {
                                log::error!(
                                    "[dock] Nie udało się sprawdzić widoczności menu docka: {e}"
                                );
                                return;
                            }
                        }
                        if let Err(e) = close_dock_menu(&app_handle) {
                            log::error!("[dock] Nie udało się zamknąć menu docka: {e}");
                        }
                    });
                }
                tauri::WindowEvent::Destroyed => {
                    reset_dock_popup_ready("dock-menu");
                    clear_dock_popup_destroying("dock-menu");
                    DOCK_MENU_BLUR_GEN.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            });
        }
        _ => {}
    }
}

/// Pokazuje okno wyszukiwania przyklejone do docka (bez zmiany rozmiaru
/// docka). Gdy dock jest ukryty, najpierw włącza tryb docka — `apply_start_mode`
/// ustawia jego rozmiar i pozycję, więc popup ma do czego się przykleić.
async fn show_dock_search_now(app: tauri::AppHandle) -> Result<(), String> {
    let dock = app
        .get_webview_window("dock")
        .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?;
    let popup = app
        .get_webview_window("dock-search")
        .ok_or_else(|| "Nie znaleziono okna wyszukiwania (label 'dock-search')".to_string())?;

    let dock_visible = dock
        .is_visible()
        .map_err(|e| format!("Nie udało się sprawdzić widoczności docka: {e}"))?;
    if !dock_visible {
        // `apply_start_mode` ustawia geometrię docka (`SetWindowPos` + pętla
        // samo-naprawy ze `sleep`) — poza wątkiem głównym, żeby komenda nie
        // blokowała UI. Pozostałe okna (`show`/`hide`) i tak idą przez
        // dyspozytor Tauri.
        let start_app = app.clone();
        tauri::async_runtime::spawn_blocking(move || apply_start_mode(&start_app, true))
            .await
            .map_err(|e| e.to_string())??;
    }

    // Finałowe kroki pod muteksem tworzenia: reaper trzymający ten sam muteks
    // nie zniszczy popupu w trakcie pokazywania, a bump generacji sprawia, że
    // czekający reaper po zwolnieniu muteksa odpuści. Mutex nie jest trzymany
    // przez żaden `.await` (wszystkie są wyżej).
    let _create_guard = lock_dock_popup_create();
    bump_dock_popup_reap_gen("dock-search");
    dock::place_search_popup(&dock, &popup)
        .map_err(|e| format!("Nie udało się ustawić pozycji okna wyszukiwania: {e}"))?;
    webview_memory::resume(&popup);
    popup
        .show()
        .map_err(|e| format!("Nie udało się pokazać okna wyszukiwania: {e}"))?;
    popup
        .set_focus()
        .map_err(|e| format!("Nie udało się ustawić fokusu okna wyszukiwania: {e}"))?;
    Ok(())
}

/// Pokazuje osobne okno wyszukiwania przyklejone do docka (bez zmiany rozmiaru
/// docka). Okno `dock-search` jest tworzone leniwie: dopóki frontend nie
/// zgłosi gotowości (`dock_popup_ready`), żądanie czeka w `DOCK_POPUP_STATE`.
#[tauri::command]
async fn open_dock_search(app: tauri::AppHandle) -> Result<(), String> {
    if is_dock_popup_ready(&app, "dock-search") {
        return show_dock_search_now(app).await;
    }
    // Pending zapisujemy przed utworzeniem okna — gotowość z nowego webview nie
    // może wyprzedzić bufora.
    set_pending_search(true);
    if let Err(e) = ensure_popup_window(&app, "dock-search") {
        set_pending_search(false);
        return Err(e);
    }
    Ok(())
}

/// Zamyka okno wyszukiwania (ukrywa je — dock pozostaje bez zmian; ukryte okno
/// zostanie zniszczone przez reaper po 2 min bezczynności) i informuje frontend
/// docka, żeby zsynchronizował stan lupy.
///
/// `async`, żeby hide/schedule nie blokowały wątku głównego (spójnie z resztą
/// ścieżek popupów; komenda zostaje async).
#[tauri::command]
async fn close_dock_search(app: tauri::AppHandle) -> Result<(), String> {
    close_dock_search_popup(&app)
}

/// Wspólna logika zamknięcia popupu: ukrycie okna `dock-search` (jeśli już
/// istnieje) i event `fl:dock-search-closed` na okno `dock`. Ukryte okno
/// planuje reaper (`schedule_dock_popup_reap`: `destroy` po 2 min bez
/// pokazania; natychmiastowe zniszczenie tylko przy `apply_start_mode(false)`).
/// Idempotentna — powtórne zamknięcie ukrytego okna nic nie psuje, a brak okna
/// (popup jeszcze nieutworzony) czyści tylko oczekujące żądanie i nie planuje
/// reapera.
pub(crate) fn close_dock_search_popup(app: &tauri::AppHandle) -> Result<(), String> {
    set_pending_search(false);
    let popup = app.get_webview_window("dock-search");
    if let Some(popup) = &popup {
        popup
            .hide()
            .map_err(|e| format!("Nie udało się ukryć okna wyszukiwania: {e}"))?;
        webview_memory::suspend(popup);
    }
    // Brak okna docka nie jest błędem zamknięcia popupu — tylko log.
    match app.get_webview_window("dock") {
        Some(dock) => {
            if let Err(e) = dock.emit("fl:dock-search-closed", serde_json::json!({})) {
                log::error!("[dock] Nie udało się wysłać zdarzenia zamknięcia wyszukiwania: {e}");
            }
        }
        None => log::warn!("[dock] Brak okna 'dock' — nie wysłano fl:dock-search-closed"),
    }
    if popup.is_some() {
        schedule_dock_popup_reap(app, "dock-search");
    }
    Ok(())
}

/// Pokazuje okno tooltipa **bez aktywacji** (Windows: `SW_SHOWNOACTIVATE`).
///
/// `WebviewWindow::show()` woła `ShowWindow(SW_SHOW)`, co odbiera fokus oknu
/// docka: gdy przycisk docka ma fokus, WebView2 wysyła `blur`/`focus` na
/// owym przycisku, a `onFocus` kafla woła z powrotem `handleTip` — okno
/// mrugało i pokazywało poprzedni tytuł (pętla blur→focus, 0.1.16).
/// `SW_SHOWNOACTIVATE` wyświetla okno, zostawiając fokus w docku.
/// Ukrywanie idzie symetrycznie przez WinAPI ([`hide_tooltip_raw`]), bo Tauri
/// nie wie o tym `show` (jego `hide()` byłoby no-opem).
fn show_tooltip_no_activate(tooltip: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        let hwnd = tooltip
            .hwnd()
            .map_err(|e| format!("Nie udało się pobrać uchwytu okna tooltipa: {e}"))?;
        // `ShowWindow` zwraca poprzedni stan widoczności (0 = ukryte) — to nie
        // jest błąd, więc wyniku nie sprawdzamy.
        unsafe {
            ShowWindow(hwnd.0, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        tooltip
            .show()
            .map_err(|e| format!("Nie udało się pokazać tooltipa: {e}"))
    }
}

/// Ukrywa okno tooltipa przez `ShowWindow(SW_HIDE)` — para do
/// [`show_tooltip_no_activate`] (Tauri śledzi własną flagę widoczności, która
/// po surowym `ShowWindow` zostałaby „ukryta”, więc `hide()` byłoby no-opem).
fn hide_tooltip_raw(tooltip: &tauri::WebviewWindow) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
        let hwnd = tooltip
            .hwnd()
            .map_err(|e| format!("Nie udało się pobrać uchwytu okna tooltipa: {e}"))?;
        unsafe {
            ShowWindow(hwnd.0, SW_HIDE);
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        tooltip
            .hide()
            .map_err(|e| format!("Nie udało się ukryć tooltipa: {e}"))
    }
}

/// Pokazuje tooltip w już utworzonym i gotowym oknie `dock-tooltip`.
/// Żądanie z bufora mogło zostać wyparte przez nowszy `hide`/`show` (także
/// wywołanie z `dock_popup_ready`) — wtedy no-op.
fn show_dock_tooltip_now(
    app: &tauri::AppHandle,
    params: PendingTooltip,
) -> Result<(), String> {
    if !tooltip_seq_is_current(params.seq) {
        return Ok(());
    }
    let dock = app
        .get_webview_window("dock")
        .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?;
    let tooltip = app
        .get_webview_window("dock-tooltip")
        .ok_or_else(|| "Nie znaleziono okna tooltipa (label 'dock-tooltip')".to_string())?;

    dock::place_tooltip(
        &dock,
        &tooltip,
        params.anchor_x,
        params.anchor_y,
        params.anchor,
        params.width,
    )
    .map_err(|e| format!("Nie udało się ustawić pozycji tooltipa: {e}"))?;
    // Błąd ignorujemy — bez tego tylko tooltip mógłby „łapać” kursor.
    if let Err(e) = tooltip.set_ignore_cursor_events(true) {
        log::error!("[dock] Tooltip nie może ignorować kursora: {e}");
    }
    tooltip
        .emit_to("dock-tooltip", "fl:dock-tooltip", serde_json::json!({ "title": params.title }))
        .map_err(|e| format!("Nie udało się wysłać zdarzenia tooltipa: {e}"))?;
    show_tooltip_no_activate(&tooltip)
}

/// Pokazuje tooltip z nazwą gry/elementu przy najechanym elemencie docka
/// (kafel albo przycisk: lupa, zębatka, powrót do pełnej aplikacji; bez fokusa).
///
/// `anchor` to prostokąt elementu w **logicznych** pikselach okna docka;
/// `anchor_x`/`anchor_y` to starszy wariant (sam środek elementu). Brak obu
/// oznacza wyśrodkowanie względem docka. `width` to szerokość zmierzonej
/// pigułki tytułu (logiczne px) — `None` → fallback `TOOLTIP_W`. Okno tooltipa
/// ignoruje kursor, więc nie wywołuje ponownego `mouseenter`/`mouseleave`.
///
/// Okno jest tworzone leniwie; żądanie sprzed gotowości (`dock_popup_ready`)
/// trafia do bufora (wygrywa ostatnie). `seq` numeruje żądania docka —
/// starsze niż już przyjęte (np. `hide` z wyższym `seq`) są ignorowane.
#[tauri::command]
async fn show_dock_tooltip(
    app: tauri::AppHandle,
    title: String,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
    anchor: Option<dock::TooltipAnchor>,
    width: Option<f64>,
    seq: u64,
) -> Result<(), String> {
    if !accept_tooltip_seq(seq) {
        return Ok(());
    }
    let params = PendingTooltip {
        title,
        anchor_x,
        anchor_y,
        anchor,
        width,
        seq,
    };
    if is_dock_popup_ready(&app, "dock-tooltip") {
        return show_dock_tooltip_now(&app, params);
    }
    set_pending_tooltip(Some(params));
    if let Err(e) = ensure_popup_window(&app, "dock-tooltip") {
        set_pending_tooltip(None);
        return Err(e);
    }
    Ok(())
}

/// Wymuszone (poza kolejnością docka) ukrycie tooltipa: czyści oczekujące
/// żądanie, chowa okno, jeśli istnieje i unieważnia żądania `show` będące
/// w locie (bump `seq`). Brak okna (jeszcze nieutworzony popup) to no-op.
/// Bump „spala” jeden numer `seq` docka — najwyżej jeden kolejny dymek się nie
/// pokaże. Wołane z `apply_start_mode(false)`.
pub(crate) fn close_dock_tooltip(app: &tauri::AppHandle) -> Result<(), String> {
    set_pending_tooltip(None);
    DOCK_TOOLTIP_SEQ.fetch_add(1, Ordering::SeqCst);
    let Some(tooltip) = app.get_webview_window("dock-tooltip") else {
        return Ok(());
    };
    hide_tooltip_raw(&tooltip)
}

/// Ukrywa tooltip docka na żądanie z docka (`seq` porządkuje wyścig z
/// `show_dock_tooltip`: wygrywa nowszy `seq`). Najpierw event
/// `fl:dock-tooltip-hide` (renderer odtwarza animację znikania), a backend sam
/// chowa okno po `DOCK_TOOLTIP_FADE_OUT_MS`, o ile w międzyczasie nie przyszło
/// nowsze żądanie. Brak okna (jeszcze nieutworzony popup) to no-op.
#[tauri::command]
async fn hide_dock_tooltip(app: tauri::AppHandle, seq: u64) -> Result<(), String> {
    if !accept_tooltip_seq(seq) {
        return Ok(());
    }
    set_pending_tooltip(None);
    let Some(tooltip) = app.get_webview_window("dock-tooltip") else {
        return Ok(());
    };
    if let Err(e) = tooltip.emit_to("dock-tooltip", "fl:dock-tooltip-hide", serde_json::json!({})) {
        log::error!("[dock] Nie udało się wysłać zdarzenia ukrycia tooltipa: {e}");
    }
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(DOCK_TOOLTIP_FADE_OUT_MS));
        if !tooltip_seq_is_current(seq) {
            return;
        }
        let app_main = app.clone();
        if let Err(e) = app.run_on_main_thread(move || {
            if tooltip_seq_is_current(seq) {
                if let Some(t) = app_main.get_webview_window("dock-tooltip") {
                    if let Err(e) = hide_tooltip_raw(&t) {
                        log::error!("[dock] Nie udało się ukryć tooltipa po fade-out: {e}");
                    }
                }
            }
        }) {
            log::warn!("[dock] Nie udało się zlecić ukrycia tooltipa wątkowi głównemu: {e}");
        }
    });
    Ok(())
}

/// Zapisuje kotwicę menu docka (albo ją czyści) — bez paniki na zatrutym
/// muteksie: błąd tylko logujemy, menu i tak działa z kotwicą `None`.
fn store_dock_menu_anchor(anchor: Option<dock::TooltipAnchor>) {
    match DOCK_MENU_ANCHOR.lock() {
        Ok(mut guard) => *guard = anchor,
        Err(poisoned) => {
            log::warn!("[dock] Muteks kotwicy menu był zatruty — nadpisuję kotwicę.");
            *poisoned.into_inner() = anchor;
        }
    }
}

/// Odczytuje zapisaną kotwicę menu docka (`None`, gdy menu nie było pokazane).
fn dock_menu_anchor() -> Option<dock::TooltipAnchor> {
    match DOCK_MENU_ANCHOR.lock() {
        Ok(guard) => *guard,
        Err(poisoned) => {
            log::warn!("[dock] Muteks kotwicy menu był zatruty — czytam mimo to.");
            *poisoned.into_inner()
        }
    }
}

/// Zamyka okno menu kontekstowego docka: ukrywa je (jeśli istnieje) i planuje
/// reaper (`destroy` po 2 min bezczynności; natychmiastowe zniszczenie tylko
/// przy `apply_start_mode(false)`) oraz czyści zapamiętaną kotwicę.
///
/// Wspólna ścieżka dla komendy `hide_dock_menu`, obsługi utraty fokusu,
/// strażnika pełnego ekranu (`fullscreen`) i `apply_start_mode(false)` (który
/// potem i tak niszczy popup natychmiast). Brak okna (popup jeszcze
/// nieutworzony) to no-op — czyści tylko oczekujące żądanie i kotwicę, bez
/// planowania reapera.
pub(crate) fn close_dock_menu(app: &tauri::AppHandle) -> Result<(), String> {
    set_pending_menu(None);
    if let Some(menu) = app.get_webview_window("dock-menu") {
        menu.hide()
            .map_err(|e| format!("Nie udało się ukryć menu docka: {e}"))?;
        webview_memory::suspend(&menu);
        schedule_dock_popup_reap(app, "dock-menu");
    }
    store_dock_menu_anchor(None);
    Ok(())
}

/// Pokazuje menu w już utworzonym i gotowym oknie `dock-menu`: emituje do
/// niego `fl:dock-menu` z payloadem gry i wykonuje pozostałe kroki.
fn show_dock_menu_now(app: &tauri::AppHandle, params: PendingMenu) -> Result<(), String> {
    let PendingMenu {
        anchor_x,
        anchor_y,
        anchor_w,
        anchor_h,
        width,
        height,
        payload,
    } = params;
    let dock = app
        .get_webview_window("dock")
        .ok_or_else(|| "Nie znaleziono okna docka (label 'dock')".to_string())?;
    let menu = app
        .get_webview_window("dock-menu")
        .ok_or_else(|| "Nie znaleziono okna menu docka (label 'dock-menu')".to_string())?;

    menu.emit_to("dock-menu", "fl:dock-menu", payload)
        .map_err(|e| format!("Nie udało się wysłać zdarzenia menu docka: {e}"))?;

    // Finałowe kroki pod muteksem tworzenia: reaper trzymający ten sam muteks
    // nie zniszczy popupu w trakcie pokazywania, a bump generacji sprawia, że
    // czekający reaper po zwolnieniu muteksa odpuści.
    let _create_guard = lock_dock_popup_create();
    bump_dock_popup_reap_gen("dock-menu");
    let anchor = dock::TooltipAnchor {
        x: anchor_x,
        y: anchor_y,
        width: anchor_w,
        height: anchor_h,
    };
    dock::place_dock_menu(&dock, &menu, Some(anchor), (width, height))
        .map_err(|e| format!("Nie udało się ustawić pozycji menu docka: {e}"))?;
    // Menu — inaczej niż tooltip — musi „łapać” kursor.
    if let Err(e) = menu.set_ignore_cursor_events(false) {
        log::error!("[dock] Menu docka nie może przyjmować kursora: {e}");
    }
    store_dock_menu_anchor(Some(anchor));
    webview_memory::resume(&menu);
    menu.show()
        .map_err(|e| format!("Nie udało się pokazać menu docka: {e}"))?;
    menu.set_focus()
        .map_err(|e| format!("Nie udało się ustawić fokusu na menu docka: {e}"))
}

/// Pokazuje menu kontekstowe kafla docka w osobnym oknie `dock-menu`.
///
/// `anchor_*` to prostokąt klikniętego kafla/przycisku w **logicznych**
/// pikselach okna docka, a `width`/`height` — rozmiar treści menu (też
/// logiczny). `payload` (gra) jest emitowany do okna menu eventem
/// `fl:dock-menu` dopiero po jego gotowości (`dock_popup_ready`) — żądanie
/// sprzed gotowości czeka w buforze (wygrywa ostatnie). Okno staje po
/// zewnętrznej stronie docka (ta sama logika co tooltip: wyśrodkowane na
/// kotwicy, przycięte do `work_area`), dostaje fokus (menu musi przyjmować
/// kliknięcia i `Esc`) i **nie** ignoruje kursora.
#[tauri::command]
async fn show_dock_menu(
    app: tauri::AppHandle,
    anchor_x: f64,
    anchor_y: f64,
    anchor_w: f64,
    anchor_h: f64,
    width: f64,
    height: f64,
    payload: serde_json::Value,
) -> Result<(), String> {
    let params = PendingMenu {
        anchor_x,
        anchor_y,
        anchor_w,
        anchor_h,
        width,
        height,
        payload,
    };
    if is_dock_popup_ready(&app, "dock-menu") {
        return show_dock_menu_now(&app, params);
    }
    set_pending_menu(Some(params));
    if let Err(e) = ensure_popup_window(&app, "dock-menu") {
        set_pending_menu(None);
        return Err(e);
    }
    Ok(())
}

/// Zmienia rozmiar widocznego menu docka po zgłoszeniu realnego rozmiaru treści
/// (np. po rozwinięciu podmenu Steam). Pozycja jest liczona od nowa z tą samą
/// kotwicą, więc okno rośnie w stronę przeciwną do docka i nie wychodzi za ekran.
/// Brak okna menu (jeszcze nieutworzony popup) to no-op.
#[tauri::command]
fn resize_dock_menu(app: tauri::AppHandle, width: f64, height: f64) -> Result<(), String> {
    let Some(dock) = app.get_webview_window("dock") else {
        return Ok(());
    };
    let Some(menu) = app.get_webview_window("dock-menu") else {
        return Ok(());
    };

    let anchor = dock_menu_anchor();
    dock::place_dock_menu(&dock, &menu, anchor, (width, height))
        .map_err(|e| format!("Nie udało się zmienić rozmiaru menu docka: {e}"))
}

/// Zamyka menu kontekstowe docka (m.in. po `Esc` obsłużonym we frontendzie):
/// ukrywa okno i planuje reaper (zniszczenie po 2 min bezczynności).
///
/// `async` — spójnie z resztą ścieżek popupów (hide/schedule poza wątkiem
/// głównym; komenda zostaje async).
#[tauri::command]
async fn hide_dock_menu(app: tauri::AppHandle) -> Result<(), String> {
    close_dock_menu(&app)
}

/// Frontend popupu docka zgłasza gotowość po zamontowaniu listenerów.
/// Oznacza okno jako gotowe do przyjęcia eventów i realizuje oczekujące
/// żądanie (`open_dock_search` / `show_dock_tooltip` / `show_dock_menu`).
#[tauri::command]
async fn dock_popup_ready(app: tauri::AppHandle, label: String) -> Result<(), String> {
    let action = mark_popup_ready_and_take_pending(&label)?;
    match action {
        DockPopupAction::None => Ok(()),
        DockPopupAction::ShowSearch => {
            if let Err(e) = show_dock_search_now(app).await {
                log::error!(
                    "[dock] Nie udało się pokazać okna wyszukiwania po gotowości: {e}"
                );
                return Err(e);
            }
            Ok(())
        }
        DockPopupAction::ShowTooltip(params) => {
            if let Err(e) = show_dock_tooltip_now(&app, params) {
                log::error!("[dock] Nie udało się pokazać tooltipa po gotowości: {e}");
                return Err(e);
            }
            Ok(())
        }
        DockPopupAction::ShowMenu(params) => {
            if let Err(e) = show_dock_menu_now(&app, params) {
                log::error!("[dock] Nie udało się pokazać menu docka po gotowości: {e}");
                return Err(e);
            }
            Ok(())
        }
    }
}

/// Zwraca tryb startu aplikacji: `"dock"` gdy `start_as_widget`, inaczej `"app"`.
#[tauri::command]
fn get_start_mode(app: tauri::AppHandle) -> String {
    if widget_config::read_start_as_widget(&app) {
        "dock".to_string()
    } else {
        "app".to_string()
    }
}

/// Ustawia tryb startu (`"app"` / `"dock"`), zapisuje config i natychmiast
/// przełącza widoczność okien.
#[tauri::command]
async fn set_start_mode(app: tauri::AppHandle, mode: String) -> Result<(), String> {
    let is_dock = match mode.as_str() {
        "dock" => true,
        "app" => false,
        _ => {
            return Err(format!(
                "Nieprawidłowy tryb: '{mode}' (oczekiwano \"app\" lub \"dock\")"
            ))
        }
    };
    widget_config::set_start_as_widget(&app, is_dock)?;
    // Autostart (jeśli włączony) musi wskazywać nową flagę `--dock`/`--app`,
    // inaczej po restarcie systemu aplikacja wstanie w starym trybie. Przy
    // wyłączonym autostarcie `refresh_if_enabled` nie tworzy wpisu.
    match tauri::async_runtime::spawn_blocking(autostart::refresh_if_enabled).await {
        Ok(Ok(())) => {}
        Ok(Err(e)) => log::error!("[autostart] Nie udało się odświeżyć wpisu autostartu: {e}"),
        Err(e) => log::error!("[autostart] Zadanie odświeżenia wpisu autostartu nie powiodło się: {e}"),
    }
    // Geometria docka (`SetWindowPos` + pętla samo-naprawy ze `sleep`) poza
    // wątkiem głównym — jak w `open_dock_search`.
    let start_app = app.clone();
    tauri::async_runtime::spawn_blocking(move || apply_start_mode(&start_app, is_dock))
        .await
        .map_err(|e| e.to_string())??;
    Ok(())
}

/// Zwraca, czy autostart jest włączony (rejestr HKCU Run — źródło prawdy).
///
/// Odczyt rejestru to wywołanie WinAPI — idzie na pulę `blocking`, żeby nie
/// blokować wątku UI. Kontrakt (nazwa, `bool`) bez zmian.
#[tauri::command]
async fn get_autostart() -> bool {
    match tauri::async_runtime::spawn_blocking(autostart::is_enabled).await {
        Ok(enabled) => enabled,
        Err(e) => {
            // `JoinError` (panic w zadaniu) nie może zniknąć po cichu.
            log::error!("[autostart] nie udało się odczytać stanu autostartu: {e}");
            false
        }
    }
}

/// Włącza lub wyłącza autostart aplikacji (rejestr + kopia stanu w configu).
///
/// Zapis rejestru i configu to I/O — `spawn_blocking`, żeby nie blokować wątku
/// UI. Komunikaty błędów po polsku wracają do frontendu bez zmian.
#[tauri::command]
async fn set_autostart(enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || autostart::set_enabled(enabled))
        .await
        .map_err(|e| format!("Nie udało się zapisać autostartu: {e}"))?
}

#[cfg(test)]
mod close_action_tests {
    use super::{close_action, CloseAction};

    #[test]
    fn close_with_dock_hides_to_dock() {
        assert_eq!(close_action(true), CloseAction::HideToDock);
    }

    #[test]
    fn close_without_dock_only_hides() {
        assert_eq!(close_action(false), CloseAction::HideOnly);
    }
}
