//! Detekcja aplikacji pełnoekranowej — dock chowa się na czas gry.
//!
//! Okna docka (`dock`, `dock-search`, `dock-tooltip`, `dock-menu`) mają
//! `alwaysOnTop: true`, więc bez tej detekcji leżą na wierzchu gry uruchomionej
//! w trybie pełnoekranowym.
//!
//! Rozstrzygnięcie (dwa sygnały, decyzja OR):
//! 1. **exclusive fullscreen** — `SHQueryUserNotificationState` zwraca
//!    `QUNS_RUNNING_D3D_FULL_SCREEN`. Sygnał powłoki jest wtedy wiążący, bo gra
//!    przejmuje urządzenie wyświetlania i geometria okna bywa nieaktualna;
//! 2. **borderless fullscreen** — okno pierwszego planu należy do innego
//!    procesu, jest widoczne, niezminimalizowane, **bez ramki** (`WS_CAPTION`)
//!    i jego bryła pokrywa cały monitor (`GetWindowRect` vs `rcMonitor`).
//!
//! `QUNS_BUSY` sam **nie** wystarcza: przy zwykłym odtwarzaczu wideo albo
//! prezentacji powłoka też bywa „zajęta”, więc wymagamy wtedy dodatkowo warunku
//! borderless (okno bez ramki pokrywające monitor). Dzięki temu film w oknie
//! nie chowa docka, a film na pełnym ekranie — tak.
//!
//! Wywołania WinAPI idą z wątku tła, ale zmiana widoczności okien **tylko**
//! przez `run_on_main_thread` (żadnego `SetWindowPos` z wątku pollowego).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tauri::Manager;

/// Odstęp między odpytaniami o stan pierwszego planu (ms).
///
/// 700 ms to kompromis: wystarczająco szybko, żeby dock nie mignął nad grą,
/// i wystarczająco rzadko, żeby pollowanie nie obciążało CPU.
const POLL_INTERVAL_MS: u64 = 700;

/// Tolerancja (px) porównania bryły okna z monitorem.
///
/// Okno zmaksymalizowane i gra borderless mają w `GetWindowRect` czasem kilka
/// pikseli zapasu (ramka, zaokrąglenia DPI), a mimo to pokrywają ekran.
/// Zmniejszenie tej wartości groziłoby niechowaniem docka w prawdziwej grze.
const COVER_SLACK_PX: i32 = 4;

/// Czy watchdog uważa, że trwa pełny ekran (stan już zastosowany).
static FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Czy dock był widoczny w chwili wejścia w pełny ekran.
static DOCK_WAS_VISIBLE: AtomicBool = AtomicBool::new(false);

/// Czy dock ukryliśmy **my** — tylko wtedy wolno go przywrócić.
static DOCK_HIDDEN_BY_US: AtomicBool = AtomicBool::new(false);

/// Czy ostrzeżenie o niedziałającej detekcji już trafiło do logu.
static DETECT_WARNED: AtomicBool = AtomicBool::new(false);

/// Prostokąt w pikselach fizycznych: `(left, top, right, bottom)`.
pub(crate) type Rect = (i32, i32, i32, i32);

/// Stan powłoki z `SHQueryUserNotificationState`, sprowadzony do przypadków,
/// które mają znaczenie dla decyzji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShellState {
    /// `QUNS_RUNNING_D3D_FULL_SCREEN` — gra w exclusive fullscreen.
    D3dFullScreen,
    /// `QUNS_BUSY` — powłoka zajęta; wymaga potwierdzenia geometrią.
    Busy,
    /// Stan „normalny” (`QUNS_ACCEPTS_NOTIFICATIONS`, `QUNS_QUIET_TIME`, …).
    Normal,
    /// `SHQueryUserNotificationState` zawiodło — decyduje sama geometria.
    Unknown,
}

/// Migawka stanu pierwszego planu — wejście czystej decyzji.
///
/// Wszystkie pola wypełnia [`detect_foreground`]; testy jednostkowe budują tę
/// strukturę ręcznie, bez wywołań systemowych.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForegroundInfo {
    /// PID procesu FinalLauncher.
    pub own_pid: u32,
    /// PID procesu okna pierwszego planu (`0`, gdy nieznany).
    pub foreground_pid: u32,
    /// Czy okno pierwszego planu jest widoczne (`IsWindowVisible`).
    pub visible: bool,
    /// Czy okno pierwszego planu jest zminimalizowane (`IsIconic`).
    pub minimized: bool,
    /// Czy okno ma ramkę (`WS_CAPTION`).
    pub has_caption: bool,
    /// Czy okno pierwszego planu to pulpit powłoki (klasa `Progman`/`WorkerW`).
    ///
    /// Dwuklik w pulpit daje okno bez ramki pokrywające cały monitor, więc bez
    /// tego rozróżnienia geometria wygląda jak gra borderless.
    pub desktop: bool,
    /// Bryła okna pierwszego planu (piksele fizyczne).
    pub window: Rect,
    /// Pełny obszar monitora okna (`rcMonitor`, **nie** `rcWork`).
    pub monitor: Rect,
    /// Stan powiadomień powłoki.
    pub shell: ShellState,
}

/// Czy chować dock? Decyzja czysta — bez wywołań systemowych.
///
/// Kolejność ma znaczenie: własne okna i okna zminimalizowane/ukryte odpadają
/// **przed** sygnałem powłoki, bo klik w dock albo zminimalizowaną grę nie może
/// schować docka.
pub(crate) fn should_hide_for_fullscreen(info: &ForegroundInfo) -> bool {
    // Nasze własne okno (`main`, `dock`, popupy): fokus w docku nie może go
    // ukryć. PID 0 oznacza, że system nie podał procesu — nie zgadujemy.
    if info.foreground_pid == 0 || info.foreground_pid == info.own_pid {
        return false;
    }
    // Pulpit powłoki: bez ramki i „pokrywa” monitor, ale to nie gra. Wyłączamy
    // go przed sygnałem powłoki, bo dwuklik w pulpit bywa `QUNS_BUSY`, a przy
    // niektórych konfiguracjach nawet `QUNS_RUNNING_D3D_FULL_SCREEN`.
    if info.desktop {
        return false;
    }
    // Zminimalizowane albo ukryte okno nigdy nie jest pełnoekranowe.
    if info.minimized || !info.visible {
        return false;
    }
    // Exclusive fullscreen: powłoce wierzymy bez sprawdzania geometrii.
    if info.shell == ShellState::D3dFullScreen {
        return true;
    }
    // Borderless: bez ramki i bryła pokrywa cały monitor. Dotyczy to także
    // `Busy` (film/prezentacja na pełnym ekranie), ale nie okna z ramką.
    !info.has_caption && covers_monitor(info.window, info.monitor)
}

/// Czy bryła okna pokrywa cały monitor (z tolerancją [`COVER_SLACK_PX`]).
fn covers_monitor(window: Rect, monitor: Rect) -> bool {
    let (ml, mt, mr, mb) = monitor;
    if mr <= ml || mb <= mt {
        return false;
    }
    let (wl, wt, wr, wb) = window;
    if wr <= wl || wb <= wt {
        return false;
    }
    wl <= ml + COVER_SLACK_PX
        && wt <= mt + COVER_SLACK_PX
        && wr >= mr - COVER_SLACK_PX
        && wb >= mb - COVER_SLACK_PX
}

/// Stan powłoki z `SHQueryUserNotificationState`.
///
/// Błąd API nie jest błędem funkcji: wracamy `Unknown`, a decyzję podejmie
/// geometria okna.
fn shell_state() -> ShellState {
    use windows_sys::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
    };

    let mut raw: i32 = 0;
    let hr = unsafe { SHQueryUserNotificationState(&mut raw) };
    if hr < 0 {
        return ShellState::Unknown;
    }
    match raw {
        QUNS_RUNNING_D3D_FULL_SCREEN => ShellState::D3dFullScreen,
        QUNS_BUSY => ShellState::Busy,
        _ => ShellState::Normal,
    }
}

/// Migawka okna pierwszego planu. `Err` = nie da się teraz rozstrzygnąć
/// (brak okna, WinAPI odmówiło) — watchdog wtedy **nie zmienia** stanu docka.
fn detect_foreground() -> Result<ForegroundInfo, String> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, GWL_STYLE, WS_CAPTION,
    };

    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.is_null() {
        return Err("brak okna na pierwszym planie".to_string());
    }

    let mut foreground_pid: u32 = 0;
    unsafe { GetWindowThreadProcessId(hwnd, &mut foreground_pid) };

    let visible = unsafe { IsWindowVisible(hwnd) } != 0;
    let minimized = unsafe { IsIconic(hwnd) } != 0;
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let has_caption = (style & WS_CAPTION) == WS_CAPTION;

    // Klasa okna rozróżnia pulpit powłoki (`Progman`, `WorkerW`) od gry.
    // Błąd `GetClassNameW` nie jest błędem detekcji — traktujemy okno jako
    // zwykłe (`desktop = false`), żeby nie chować docka tylko na podstawie
    // nazwy klasy.
    let desktop = {
        let mut class_buf = [0u16; 256];
        let len = unsafe { GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32) };
        if len <= 0 {
            false
        } else {
            let class = String::from_utf16_lossy(&class_buf[..len as usize]);
            class.eq_ignore_ascii_case("Progman") || class.eq_ignore_ascii_case("WorkerW")
        }
    };

    let mut window_rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if unsafe { GetWindowRect(hwnd, &mut window_rect) } == 0 {
        return Err(format!(
            "GetWindowRect nie powiodło się: {}",
            std::io::Error::last_os_error()
        ));
    }

    let monitor_handle = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    if monitor_handle.is_null() {
        return Err("MonitorFromWindow nie zwróciło monitora".to_string());
    }
    let mut monitor_info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        rcMonitor: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        rcWork: RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        },
        dwFlags: 0,
    };
    if unsafe { GetMonitorInfoW(monitor_handle, &mut monitor_info) } == 0 {
        return Err(format!(
            "GetMonitorInfoW nie powiodło się: {}",
            std::io::Error::last_os_error()
        ));
    }

    Ok(ForegroundInfo {
        own_pid: unsafe { GetCurrentProcessId() },
        foreground_pid,
        visible,
        minimized,
        has_caption,
        desktop,
        window: (
            window_rect.left,
            window_rect.top,
            window_rect.right,
            window_rect.bottom,
        ),
        // `rcMonitor`, nie `rcWork`: pasek zadań nie może udawać „pełnego ekranu”
        // ani przeszkadzać w jego rozpoznaniu.
        monitor: (
            monitor_info.rcMonitor.left,
            monitor_info.rcMonitor.top,
            monitor_info.rcMonitor.right,
            monitor_info.rcMonitor.bottom,
        ),
        shell: shell_state(),
    })
}

/// Uruchamia wątek pollowy. Wołany raz z `setup` — wątek żyje do końca procesu.
pub fn start_watchdog(app: tauri::AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("fl-fullscreen-watchdog".to_string())
        .spawn(move || watchdog_loop(app));
    if let Err(e) = spawned {
        log::error!("[fullscreen] Nie udało się uruchomić wątku detekcji pełnego ekranu: {e}");
    }
}

/// Pętla detekcji: pyta o pierwszy plan i przy zmianie stanu zleca korektę
/// widoczności na wątek główny.
fn watchdog_loop(app: tauri::AppHandle) {
    loop {
        std::thread::sleep(Duration::from_millis(POLL_INTERVAL_MS));

        let fullscreen = match detect_foreground() {
            Ok(info) => should_hide_for_fullscreen(&info),
            Err(e) => {
                // Błąd pojedynczego odpytania nie może zmieniać stanu docka
                // (gra mogłaby zostać bez docka albo z dockiem na wierzchu).
                // Ostrzeżenie tylko raz — nie zaśmiecamy logu co 700 ms.
                if !DETECT_WARNED.swap(true, Ordering::SeqCst) {
                    log::warn!(
                        "[fullscreen] Detekcja pełnego ekranu nie działa ({e}); widoczność docka bez zmian."
                    );
                }
                continue;
            }
        };

        if fullscreen == FULLSCREEN.load(Ordering::SeqCst) {
            continue;
        }

        let app_handle = app.clone();
        let dispatched = app.run_on_main_thread(move || {
            if fullscreen {
                hide_dock_windows(&app_handle);
            } else {
                restore_dock_windows(&app_handle);
            }
        });

        match dispatched {
            Ok(()) => FULLSCREEN.store(fullscreen, Ordering::SeqCst),
            Err(e) => {
                // Najczęściej: aplikacja kończy działanie. Wątek nie ma po co
                // dalej pytać — kończymy pętlę (bez paniki).
                log::error!(
                    "[fullscreen] Nie udało się zlecić zmiany widoczności docka ({e}); koniec detekcji."
                );
                return;
            }
        }
    }
}

/// Ukrywa dock i jego popupy. **Tylko wątek główny** (wywoływane z
/// `run_on_main_thread`).
fn hide_dock_windows(app: &tauri::AppHandle) {
    // Popupy najpierw: dzielą krawędź z dockiem i nie mają zapamiętywanego stanu.
    // Zamykamy je wspólnymi ścieżkami z komend (`fl:dock-search-closed`), żeby
    // frontend nie został z mylnym „otwarte” po przywróceniu docka. Wywołujemy
    // bezwarunkowo — przy braku okna (leniwe tworzenie) to no-op, ale czyści
    // też bufor żądań sprzed `dock_popup_ready`, żeby popup nie wyskoczył w
    // trakcie fullscreen.
    if let Err(e) = crate::close_dock_search_popup(app) {
        log::error!("[fullscreen] Nie udało się ukryć wyszukiwania docka: {e}");
    }
    if let Err(e) = crate::close_dock_menu(app) {
        log::error!("[fullscreen] Nie udało się ukryć menu docka: {e}");
    }
    // Tooltip nie ma stanu w docku (pokazuje/ukrywa go najechanie kursorem) —
    // samo ukrycie + wyczyszczenie bufora wystarcza, a kolejne `mouseenter`
    // pokaże go od nowa.
    if let Err(e) = crate::close_dock_tooltip(app) {
        log::error!("[fullscreen] Nie udało się ukryć tooltipa docka: {e}");
    }

    match app.get_webview_window("dock") {
        Some(dock) => {
            // Stan zapamiętujemy **przed** ukryciem: dock schowany przez
            // użytkownika nie może wrócić po wyjściu z gry.
            let visible = dock.is_visible().unwrap_or(false);
            DOCK_WAS_VISIBLE.store(visible, Ordering::SeqCst);
            DOCK_HIDDEN_BY_US.store(visible, Ordering::SeqCst);
            if visible {
                if let Err(e) = dock.hide() {
                    log::error!("[fullscreen] Nie udało się ukryć docka: {e}");
                }
            }
        }
        None => {
            DOCK_WAS_VISIBLE.store(false, Ordering::SeqCst);
            DOCK_HIDDEN_BY_US.store(false, Ordering::SeqCst);
        }
    }
}

/// Przywraca dock, jeśli był widoczny przed wejściem w pełny ekran i to my go
/// ukryliśmy. **Tylko wątek główny.**
fn restore_dock_windows(app: &tauri::AppHandle) {
    if !DOCK_HIDDEN_BY_US.swap(false, Ordering::SeqCst) {
        return;
    }
    if !DOCK_WAS_VISIBLE.load(Ordering::SeqCst) {
        return;
    }
    match app.get_webview_window("dock") {
        Some(dock) => {
            // Geometria nie zmieniła się przez czas ukrycia, więc samo `show()`
            // wystarcza. `dock::show_dock` odpala `SetWindowPos` w pętli ze
            // `sleep` i blokowałoby wątek główny.
            if let Err(e) = dock.show() {
                log::error!("[fullscreen] Nie udało się przywrócić docka: {e}");
            }
        }
        None => log::warn!("[fullscreen] Brak okna 'dock' — nie ma czego przywrócić"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = (0, 0, 1920, 1080);
    const OWN_PID: u32 = 100;
    const GAME_PID: u32 = 200;

    /// Okno gry w borderless fullscreen — punkt wyjścia testów.
    fn borderless_fullscreen() -> ForegroundInfo {
        ForegroundInfo {
            own_pid: OWN_PID,
            foreground_pid: GAME_PID,
            visible: true,
            minimized: false,
            has_caption: false,
            desktop: false,
            window: MONITOR,
            monitor: MONITOR,
            shell: ShellState::Normal,
        }
    }

    #[test]
    fn borderless_covering_monitor_hides() {
        assert!(should_hide_for_fullscreen(&borderless_fullscreen()));
    }

    #[test]
    fn exclusive_d3d_hides_even_without_geometry() {
        let mut info = borderless_fullscreen();
        info.shell = ShellState::D3dFullScreen;
        // Geometria bywa nieaktualna w exclusive fullscreen — sygnał powłoki wystarcza.
        info.window = (100, 100, 900, 700);
        info.has_caption = true;
        assert!(should_hide_for_fullscreen(&info));
    }

    #[test]
    fn exclusive_d3d_never_hides_own_window() {
        let mut info = borderless_fullscreen();
        info.shell = ShellState::D3dFullScreen;
        info.foreground_pid = OWN_PID;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn own_process_is_never_hidden() {
        let mut info = borderless_fullscreen();
        info.foreground_pid = OWN_PID;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn unknown_process_is_not_hidden() {
        let mut info = borderless_fullscreen();
        info.foreground_pid = 0;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn minimized_window_is_not_hidden() {
        let mut info = borderless_fullscreen();
        info.minimized = true;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn invisible_window_is_not_hidden() {
        let mut info = borderless_fullscreen();
        info.visible = false;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn small_border_is_not_fullscreen() {
        let mut info = borderless_fullscreen();
        // 10 px zapasu z każdej strony — to nie jest pełny ekran.
        info.window = (10, 10, 1910, 1070);
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn work_area_coverage_is_not_fullscreen() {
        let mut info = borderless_fullscreen();
        // Pokrywa work area (1080 − pasek zadań), ale nie cały monitor.
        info.window = (0, 0, 1920, 1040);
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn tolerance_accepts_few_pixels_of_margin() {
        let mut info = borderless_fullscreen();
        // Ramka/zaokrąglenia DPI: 3 px zapasu mieści się w tolerancji.
        info.window = (3, 3, 1917, 1077);
        assert!(should_hide_for_fullscreen(&info));
        info.window = (-8, -8, 1928, 1088);
        assert!(should_hide_for_fullscreen(&info));
    }

    #[test]
    fn captioned_window_covering_monitor_is_not_fullscreen() {
        let mut info = borderless_fullscreen();
        // Zmaksymalizowane okno pulpitu: ramka + tytuł, więc to nie gra.
        info.has_caption = true;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn busy_with_caption_is_not_fullscreen() {
        let mut info = borderless_fullscreen();
        info.shell = ShellState::Busy;
        info.has_caption = true;
        info.window = (100, 100, 1700, 900);
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn busy_with_borderless_fullscreen_hides() {
        let mut info = borderless_fullscreen();
        info.shell = ShellState::Busy;
        assert!(should_hide_for_fullscreen(&info));
    }

    #[test]
    fn unknown_shell_state_falls_back_to_geometry() {
        let mut info = borderless_fullscreen();
        info.shell = ShellState::Unknown;
        assert!(should_hide_for_fullscreen(&info));
    }

    #[test]
    fn degenerate_rects_are_not_fullscreen() {
        let mut info = borderless_fullscreen();
        info.monitor = (0, 0, 0, 0);
        assert!(!should_hide_for_fullscreen(&info));

        let mut info = borderless_fullscreen();
        info.window = (500, 500, 500, 500);
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn second_monitor_is_compared_with_its_own_rect() {
        let mut info = borderless_fullscreen();
        info.monitor = (1920, 0, 3840, 1080);
        info.window = (1920, 0, 3840, 1080);
        assert!(should_hide_for_fullscreen(&info));
        // Okno na pierwszym monitorze nie pokrywa drugiego.
        info.window = MONITOR;
        assert!(!should_hide_for_fullscreen(&info));
    }

    #[test]
    fn desktop_never_hides() {
        // Dwuklik w pulpit: klasa `Progman`, okno widoczne, bez ramki, pokrywa
        // monitor, powłoka w stanie normalnym — geometria wygląda jak gra
        // borderless, ale to nie gra.
        let mut progman = borderless_fullscreen();
        progman.desktop = true;
        assert!(!should_hide_for_fullscreen(&progman));

        // Nawet `D3dFullScreen` nie przebija wyłączenia pulpitu.
        let mut exclusive = borderless_fullscreen();
        exclusive.desktop = true;
        exclusive.shell = ShellState::D3dFullScreen;
        exclusive.window = (100, 100, 900, 700);
        exclusive.has_caption = true;
        assert!(!should_hide_for_fullscreen(&exclusive));
    }

    #[test]
    fn desktop_workerw_busy_never_hides() {
        // `WorkerW` przy `QUNS_BUSY` (np. menu kontekstowe pulpitu, wysuwany
        // panel) też nie może schować docka.
        let mut workerw = borderless_fullscreen();
        workerw.desktop = true;
        workerw.shell = ShellState::Busy;
        assert!(!should_hide_for_fullscreen(&workerw));
    }
}
