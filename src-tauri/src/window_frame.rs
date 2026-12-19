//! Ramka okna `main` bez dekoracji: przeciąganie **każdej** krawędzi i narożnika
//! oraz twarde minimum rozmiaru (`minWidth`/`minHeight` z `tauri.conf.json`).
//!
//! Okno `main` ma `decorations: false`, więc system nie rysuje ramki, ale
//! `WS_THICKFRAME` (od `resizable: true`) zostaje — dzięki temu wystarczy
//! podmienić wynik `WM_NCHITTEST`. Problem polega na tym, że WebView2 ma własne
//! okno-dziecko (`Chrome_WidgetWin_*`, `Chrome_RenderWidgetHostHWND`), które
//! przykrywa cały obszar klienta i to **ono** dostaje `WM_NCHITTEST`. Dlatego
//! podpinamy procedurę (`SetWindowLongPtrW(GWLP_WNDPROC)`) na oknie najwyższego
//! poziomu **i** na wszystkich potomkach. Dzieci WebView2 powstają etapami
//! (nawigacja), więc lista jest odświeżana timerem.
//!
//! Minimum rozmiaru wymuszamy w `WM_GETMINMAXINFO` (`ptMinTrackSize`),
//! przeliczając piksele logiczne na fizyczne przez DPI okna.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{LazyLock, Mutex, Once};

use crate::error::AppError;
use tauri::Window;

use windows_sys::Win32::Foundation::{SetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, ScreenToClient, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, EnumChildWindows, GetClassNameW, GetClientRect,
    GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsWindow, IsZoomed, KillTimer,
    LoadCursorW,
    SetCursor, SetTimer, SetWindowLongPtrW, GWLP_WNDPROC, GWL_STYLE, HTBOTTOM, HTBOTTOMLEFT,
    HTBOTTOMRIGHT, HTCLIENT, HTLEFT, HTRIGHT, HTTOP, HTTOPLEFT, HTTOPRIGHT, IDC_SIZENESW,
    IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, MINMAXINFO, WM_CREATE, WM_GETMINMAXINFO, WM_NCDESTROY,
    WM_NCHITTEST, WM_PARENTNOTIFY, WM_SETCURSOR, WM_TIMER, WNDPROC, WS_THICKFRAME,
};

/// Szerokość pasa chwytania krawędzi w pikselach **logicznych**.
const BORDER_LOGICAL_PX: f64 = 6.0;
/// Minimum szerokości okna w pikselach logicznych (`minWidth` w `tauri.conf.json`).
const MIN_WIDTH_LOGICAL: f64 = 1200.0;
/// Minimum wysokości okna w pikselach logicznych (`minHeight` w `tauri.conf.json`).
const MIN_HEIGHT_LOGICAL: f64 = 720.0;
/// Identyfikator timera odświeżającego listę okien-dzieci WebView2.
const RESCAN_TIMER_ID: usize = 0x464C; // "FL"
/// Co ile ms doszukujemy się nowych okien-dzieci WebView2.
const RESCAN_INTERVAL_MS: u32 = 500;

/// Wynik testu trafienia w ramkę — czysta decyzja, niezależna od WinAPI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    /// Środek okna: tytuł/`data-tauri-drag-region` i zawartość działają normalnie.
    Client,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Czysta funkcja decyzyjna hit-testu.
///
/// Wszystkie argumenty w tej samej jednostce (px fizyczne): `x`/`y` to punkt w
/// układzie klienta okna, `width`/`height` to rozmiar klienta, `border` to
/// szerokość pasa chwytania. Poza prostokątem okna, przy `border == 0`, oknie
/// zmaksymalizowanym albo nierozciągalnym wynikiem jest [`Hit::Client`].
pub fn hit_test(
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    border: i32,
    maximized: bool,
    resizable: bool,
) -> Hit {
    if maximized || !resizable || width <= 0 || height <= 0 {
        return Hit::Client;
    }
    // Punkt poza oknem (np. 1 px za krawędzią) nie jest ramką.
    if !inside_client(x, y, width, height) {
        return Hit::Client;
    }
    // Pas nie może zajmować połowy okna (hit-test na bardzo małym oknie).
    let border = border.clamp(0, width.min(height) / 2);
    if border == 0 {
        return Hit::Client;
    }
    let left = x < border;
    let right = x >= width - border;
    let top = y < border;
    let bottom = y >= height - border;
    match (left, right, top, bottom) {
        (true, _, true, _) => Hit::TopLeft,
        (_, true, true, _) => Hit::TopRight,
        (true, _, _, true) => Hit::BottomLeft,
        (_, true, _, true) => Hit::BottomRight,
        (true, _, _, _) => Hit::Left,
        (_, true, _, _) => Hit::Right,
        (_, _, true, _) => Hit::Top,
        (_, _, _, true) => Hit::Bottom,
        _ => Hit::Client,
    }
}

/// Mapowanie decyzji na kod `WM_NCHITTEST`.
fn hit_to_ht(hit: Hit) -> LRESULT {
    let ht = match hit {
        Hit::Client => HTCLIENT,
        Hit::Left => HTLEFT,
        Hit::Right => HTRIGHT,
        Hit::Top => HTTOP,
        Hit::Bottom => HTBOTTOM,
        Hit::TopLeft => HTTOPLEFT,
        Hit::TopRight => HTTOPRIGHT,
        Hit::BottomLeft => HTBOTTOMLEFT,
        Hit::BottomRight => HTBOTTOMRIGHT,
    };
    ht as LRESULT
}

/// Kursor dla kodu krawędzi (brak → kursor zostaje bez zmian).
fn border_cursor(ht: u32) -> Option<windows_sys::core::PCWSTR> {
    match ht {
        HTLEFT | HTRIGHT => Some(IDC_SIZEWE),
        HTTOP | HTBOTTOM => Some(IDC_SIZENS),
        HTTOPLEFT | HTBOTTOMRIGHT => Some(IDC_SIZENWSE),
        HTTOPRIGHT | HTBOTTOMLEFT => Some(IDC_SIZENESW),
        _ => None,
    }
}

/// Współdzielony stan ramki. `top` to uchwyt okna `main`; `originals` trzyma
/// oryginalne procedury podmienionych okien, żeby móc je wywołać dalej.
struct FrameState {
    top: isize,
    originals: HashMap<isize, isize>,
}

static STATE: LazyLock<Mutex<FrameState>> = LazyLock::new(|| {
    Mutex::new(FrameState {
        top: 0,
        originals: HashMap::new(),
    })
});

/// Blokada stanu odporna na zatrucie muteksu (panic w procedurze okna nie może
/// zablokować całej ramki).
fn state() -> std::sync::MutexGuard<'static, FrameState> {
    STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Jednorazowe logi diagnostyczne (PID/wątek/klasa) — żeby przy następnym
/// uruchomieniu dało się odczytać, dlaczego podmiana procedury się nie udała.
static DIAG_TOP: Once = Once::new();
static DIAG_FOREIGN: Once = Once::new();
static DIAG_THREAD: Once = Once::new();
/// Osobny licznik dla `subclass_one` — log zostaje na poziomie Warn, bo ciche
/// pominięcie okna-dziecka własnego procesu zostawia brak ramki bez śladu.
static DIAG_SUBCLASS_THREAD: Once = Once::new();

/// Opis okna do logu: uchwyt, klasa, PID, wątek właściciela i bieżący wątek.
fn describe_window(hwnd: HWND) -> String {
    unsafe {
        if IsWindow(hwnd) == 0 {
            return format!("HWND=0x{:X} nie jest oknem (IsWindow=0)", hwnd as isize);
        }
        let mut pid = 0u32;
        let owner_thread = GetWindowThreadProcessId(hwnd, &mut pid);
        let current_thread = GetCurrentThreadId();
        let mut buffer = [0u16; 128];
        let length = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
        let class = if length > 0 {
            String::from_utf16_lossy(&buffer[..length as usize])
        } else {
            String::from("<nieznana>")
        };
        format!(
            "HWND=0x{:X} klasa={class} PID={pid} (własny PID={}) wątek_okna={owner_thread} wątek_bieżący={current_thread}",
            hwnd as isize,
            std::process::id()
        )
    }
}

fn loword_i16(value: isize) -> i32 {
    (value as u16) as i16 as i32
}

fn hiword_i16(value: isize) -> i32 {
    ((value >> 16) as u16) as i16 as i32
}

fn wndproc_from_ptr(ptr: isize) -> WNDPROC {
    // SAFETY: wskaźnik pochodzi z `GWLP_WNDPROC` tego samego okna, a
    // `Option<extern fn>` jest tej samej wielkości co `isize`.
    unsafe { std::mem::transmute::<isize, WNDPROC>(ptr) }
}

/// Kolor 1-px obwódki rysowanej przez DWM wokół okna bez dekoracji
/// (`DWMWA_BORDER_COLOR`, Windows 11). Format `COLORREF` = `0x00BBGGRR`,
/// więc `#07090b` (lekko ciemniejszy od `#0a0c0f` z `.app-surface`) to
/// `0x000B_0907`.
const BORDER_COLORREF: u32 = 0x000B_0907;

/// Maluje obwódkę DWM okna `top` na ciemno. Porażka (np. Windows 10, gdzie
/// atrybutu `DWMWA_BORDER_COLOR` jeszcze nie ma) trafia tylko do `debug!` —
/// brak obwódki nie może przerwać instalacji ramki.
fn apply_dark_border(top: HWND) {
    // SAFETY: `top` jest sprawdzonym uchwytem okna głównego, a wskaźnik
    // wskazuje stałą `u32` żyjącą przez całe wywołanie; rozmiar zgadza się
    // z typem atrybutu (`COLORREF` to 32 bity). API DWM jest bezpieczne
    // wątkowo.
    let hresult = unsafe {
        DwmSetWindowAttribute(
            top,
            DWMWA_BORDER_COLOR as u32,
            &BORDER_COLORREF as *const u32 as *const c_void,
            std::mem::size_of::<u32>() as u32,
        )
    };
    if hresult < 0 {
        log::debug!(
            "Kolor obwódki DWM nieustawiony (HRESULT 0x{:08X}) — okno działa dalej bez zmiany ramki.",
            hresult
        );
    }
}

/// Podpina ramkę pod okno `main`. Idempotentne: ponowne wywołanie odświeża
/// listę okien-dzieci i zatrzymuje timer poprzedniego okna.
pub fn install(window: &Window) -> Result<(), AppError> {
    let hwnd = window
        .hwnd()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać uchwytu okna głównego: {e}")))?;
    let top = hwnd.0 as HWND;
    if top.is_null() {
        return Err(AppError::Msg(
            "Uchwyt okna głównego jest pusty — nie można włączyć ramki.".into(),
        ));
    }

    // Obwódka DWM (Windows 11): ustawiana zanim praca pójdzie na wątek główny,
    // bo API DWM jest bezpieczne wątkowo. Porażka nie przerywa instalacji ramki.
    apply_dark_border(top);

    // Ponowne podpięcie: zdejmij timer starego okna, ale `state.top` zapisz
    // dopiero po udanej podmianie — porażka nie może zostawić nieprawdziwego
    // stanu.
    let previous_top = state().top;
    if previous_top != 0
        && previous_top != top as isize
        && unsafe { IsWindow(previous_top as HWND) } != 0
    {
        unsafe {
            KillTimer(previous_top as HWND, RESCAN_TIMER_ID);
        }
    }

    // Jednorazowa diagnostyka: przy następnym uruchomieniu w logu będzie
    // widać, czy HWND/klasa/PID/wątek są takie, jakich oczekujemy.
    // Poziom Debug, bo plugin log domyślnie loguje od Info.
    DIAG_TOP.call_once(|| {
        log::debug!(
            "[window_frame] diagnostyka okna głównego: {}",
            describe_window(top)
        );
    });

    // `SetWindowLongPtrW(GWLP_WNDPROC)` wywołane z wątku, który nie jest
    // właścicielem okna, kończy się ERROR_ACCESS_DENIED (5). Jeśli tak jest,
    // zlecamy instalację wątkowi głównemu Tauri zamiast wołać WinAPI wprost.
    // Komunikat diagnostyczny niżej jest na poziomie Debug, bo plugin log
    // domyślnie loguje od Info.
    let mut owner_pid = 0u32;
    let owner_thread = unsafe { GetWindowThreadProcessId(top, &mut owner_pid) };
    let current_thread = unsafe { GetCurrentThreadId() };
    if owner_thread != 0 && owner_thread != current_thread && owner_pid == std::process::id() {
        DIAG_THREAD.call_once(|| {
            log::debug!(
                "[window_frame] instalacja poza wątkiem okna — przekazuję na wątek główny: {}",
                describe_window(top)
            );
        });
        let retry_top = top as isize;
        if let Err(e) = window.run_on_main_thread(move || {
            let hwnd = retry_top as HWND;
            match unsafe { subclass_one(hwnd) } {
                Ok(()) => state().top = retry_top,
                Err(err) => {
                    log::warn!("[window_frame] (ponowna próba na wątku głównym) {err}");
                }
            }
            subclass_descendants(hwnd);
        }) {
            log::error!("[window_frame] Nie udało się zlecić instalacji na wątek główny: {e}");
        }
    } else {
        // Porażka na oknie głównym nie może blokować dzieci ani timera —
        // `install` ma dalej wykonać resztę pracy.
        match unsafe { subclass_one(top) } {
            Ok(()) => state().top = top as isize,
            Err(e) => log::error!("[window_frame] okno główne: {e}"),
        }
    }
    subclass_descendants(top);

    // Dzieci WebView2 (render widget) powstają dopiero po pierwszej nawigacji,
    // więc doszukujemy się ich timerem — tylko dopóki render widget nie istnieje.
    if !has_render_widget(top) {
        unsafe {
            SetTimer(top, RESCAN_TIMER_ID, RESCAN_INTERVAL_MS, None);
        }
    }
    Ok(())
}

/// Podmienia procedurę okna `hwnd`. Do mapy trafia wartość zwrócona przez
/// `SetWindowLongPtrW` (poprzednia procedura), więc ponowne podpięcie nie
/// gubi oryginału. Okno już podmienione jest pomijane.
unsafe fn subclass_one(hwnd: HWND) -> Result<(), AppError> {
    if hwnd.is_null() || IsWindow(hwnd) == 0 {
        return Ok(());
    }
    let key = hwnd as isize;
    if state().originals.contains_key(&key) {
        return Ok(());
    }

    // Okno innego procesu (np. `Chrome_WidgetWin_0` / render widget WebView2
    // należy do msedgewebview2.exe): `SetWindowLongPtrW` zawsze zwróci
    // ERROR_ACCESS_DENIED, więc pomijamy je bez błędu (log raz).
    // Log na poziomie Debug, bo plugin log domyślnie loguje od Info.
    let mut pid = 0u32;
    let owner_thread = GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != 0 && pid != std::process::id() {
        DIAG_FOREIGN.call_once(|| {
            log::debug!(
                "[window_frame] Pomijam okno innego procesu (nie da się podmienić procedury): {}",
                describe_window(hwnd)
            );
        });
        return Ok(());
    }
    // Podmiana procedury z obcego wątku również kończy się ERROR_ACCESS_DENIED.
    // Log na poziomie Warn: pominięte okno-dziecko zostaje bez ramki i to jest
    // istotne diagnostycznie, więc nie chowamy tego pod Debug.
    let current_thread = GetCurrentThreadId();
    if owner_thread != 0 && owner_thread != current_thread {
        DIAG_SUBCLASS_THREAD.call_once(|| {
            log::warn!(
                "[window_frame] Pomijam podmianę procedury poza wątkiem okna: {}",
                describe_window(hwnd)
            );
        });
        return Ok(());
    }

    let new_proc: WNDPROC = Some(frame_proc);
    let new_proc_ptr = new_proc.map_or(0, |f| f as usize as isize);
    // `SetWindowLongPtrW` zwraca 0 zarówno przy błędzie, jak i gdy poprzednia
    // wartość to 0 — bez wyzerowania `SetLastError` wcześniejszy błąd wątku
    // (np. 5 z inicjalizacji WebView2) wyglądałby jak porażka podmiany.
    SetLastError(0);
    let previous = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, new_proc_ptr);
    if previous == 0 {
        let error = std::io::Error::last_os_error();
        if error.raw_os_error().unwrap_or(0) != 0 {
            return Err(AppError::Msg(format!(
                "Nie udało się podmienić procedury okna (SetWindowLongPtrW): {error} [{}]",
                describe_window(hwnd)
            )));
        }
    }

    // Gdyby `previous` było naszą własną procedurą (okno już podpięte), nie
    // nadpisujemy zapisanego oryginału — inaczej powstałaby rekurencja.
    if previous != new_proc_ptr {
        state().originals.insert(key, previous);
    }
    Ok(())
}

/// Podpina procedurę pod wszystkie okna-dzieci (rekurencyjnie) okna `top`.
fn subclass_descendants(top: HWND) {
    unsafe {
        EnumChildWindows(top, Some(enum_child_proc), 0);
    }
}

unsafe extern "system" fn enum_child_proc(hwnd: HWND, _lparam: LPARAM) -> windows_sys::core::BOOL {
    if let Err(e) = subclass_one(hwnd) {
        // Pojedyncze okno WebView2 może zniknąć w trakcie enumeracji — nie
        // przerywamy z tego powodu reszty.
        log::error!("[window_frame] {e}");
    }
    1
}

/// Czy w drzewie okna `top` jest już render widget WebView2 (klasa
/// `Chrome_RenderWidgetHostHWND`). Jego pojawienie się kończy odpytywanie timerem.
fn has_render_widget(top: HWND) -> bool {
    let mut found = false;
    unsafe {
        EnumChildWindows(
            top,
            Some(find_render_widget_proc),
            &mut found as *mut bool as LPARAM,
        );
    }
    found
}

unsafe extern "system" fn find_render_widget_proc(
    hwnd: HWND,
    lparam: LPARAM,
) -> windows_sys::core::BOOL {
    let mut buffer = [0u16; 64];
    let length = GetClassNameW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
    if length > 0 {
        let name = String::from_utf16_lossy(&buffer[..length as usize]);
        if name.contains("Chrome_RenderWidgetHost") {
            *(lparam as *mut bool) = true;
            return 0; // przerwij enumerację
        }
    }
    1
}

/// Czy komunikat przyszedł z okna `main` (a nie z jego dziecka)?
fn is_top_level(hwnd: HWND, top: isize) -> bool {
    top != 0 && hwnd as isize == top
}

/// Wywołuje zapamiętaną (oryginalną) procedurę okna.
fn call_original(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let original = state().originals.get(&(hwnd as isize)).copied();
    unsafe {
        match original {
            Some(original) => {
                CallWindowProcW(wndproc_from_ptr(original), hwnd, msg, wparam, lparam)
            }
            None => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

/// Procedura ramki — cienka otoczka `catch_unwind`.
///
/// Panic nie może przekroczyć granicy FFI (ubiłby proces): łapiemy go i wracamy
/// do oryginalnej procedury okna.
unsafe extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        frame_proc_inner(hwnd, msg, wparam, lparam)
    })) {
        Ok(result) => result,
        Err(_) => call_original(hwnd, msg, wparam, lparam),
    }
}

/// Procedura ramki: hit-test krawędzi, minimum rozmiaru, kursory, odświeżanie
/// listy dzieci. Wszystko inne trafia do oryginalnej procedury bez zmian.
unsafe fn frame_proc_inner(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => {
            if let Some(result) = hit_test_message(lparam) {
                return result;
            }
        }
        WM_GETMINMAXINFO => {
            // Tylko okno top-level ma `MINMAXINFO` — dzieci WebView2 nie mogą
            // dostawać minimum, bo ich geometrią steruje WebView2.
            let top = state().top;
            if is_top_level(hwnd, top) {
                // Najpierw oryginał (tao ustawia swoje minimum), potem twarde
                // minimum z konfiguracji — nigdy nie osłabiamy istniejącego.
                let _ = call_original(hwnd, msg, wparam, lparam);
                apply_min_track_size(hwnd, lparam);
                return 0;
            }
        }
        WM_SETCURSOR => {
            let ht = (lparam as u32) & 0xFFFF;
            if let Some(cursor_name) = border_cursor(ht) {
                let cursor = LoadCursorW(std::ptr::null_mut(), cursor_name);
                if !cursor.is_null() {
                    SetCursor(cursor);
                    return 1;
                }
            }
        }
        WM_TIMER if wparam == RESCAN_TIMER_ID => {
            let top = state().top as HWND;
            if !top.is_null() {
                subclass_descendants(top);
                // Render widget już jest — dalsze odpytywanie timerem zbędne.
                // Wznowi je `WM_PARENTNOTIFY`, jeśli WebView2 zbuduje nowe okno.
                if has_render_widget(top) {
                    KillTimer(top, RESCAN_TIMER_ID);
                }
            }
            return 0;
        }
        WM_PARENTNOTIFY => {
            // Nowe okno-dziecko (np. render widget po nawigacji): podpinamy od
            // razu i wznawiamy timer, dopóki render widget nie istnieje.
            let top = state().top as HWND;
            if !top.is_null() {
                if (wparam as u32) & 0xFFFF == WM_CREATE {
                    subclass_descendants(top);
                }
                if !has_render_widget(top) {
                    SetTimer(top, RESCAN_TIMER_ID, RESCAN_INTERVAL_MS, None);
                }
            }
        }
        WM_NCDESTROY => {
            // Okno znika: zatrzymujemy timer (dla top-level), przywracamy
            // oryginalną procedurę i czyścimy wpis, żeby mapa nie rosła przy
            // przebudowach WebView2.
            KillTimer(hwnd, RESCAN_TIMER_ID);
            let original = {
                let mut st = state();
                if st.top == hwnd as isize {
                    st.top = 0;
                }
                st.originals.remove(&(hwnd as isize))
            };
            if let Some(original) = original {
                SetWindowLongPtrW(hwnd, GWLP_WNDPROC, original);
                return CallWindowProcW(wndproc_from_ptr(original), hwnd, msg, wparam, lparam);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        _ => {}
    }

    call_original(hwnd, msg, wparam, lparam)
}

/// Oblicza `WM_NCHITTEST` względem okna `main`. `None` = oddaj sprawę
/// oryginalnej procedurze (punkt poza obszarem klienta, np. w systemowej
/// ramce `WS_THICKFRAME`, która sama obsługuje resize).
fn hit_test_message(lparam: LPARAM) -> Option<LRESULT> {
    let top = state().top as HWND;
    if top.is_null() {
        return None;
    }

    unsafe {
        let mut point = POINT {
            x: loword_i16(lparam),
            y: hiword_i16(lparam),
        };
        if ScreenToClient(top, &mut point) == 0 {
            return None;
        }

        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetClientRect(top, &mut rect) == 0 {
            return None;
        }
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;

        // Punkt poza klientem należy do systemowej ramki NC — decyduje
        // oryginalna procedura (DefWindowProc), nie my.
        if !inside_client(point.x, point.y, width, height) {
            return None;
        }

        // Okno zmaksymalizowane: bez własnego hit-testu krawędzi.
        if IsZoomed(top) != 0 {
            return Some(HTCLIENT as LRESULT);
        }

        // Rozciągalność czytana na żywo ze stylu okna (nie zapamiętana).
        let style = GetWindowLongPtrW(top, GWL_STYLE) as u32;
        let resizable = (style & WS_THICKFRAME) != 0;

        let dpi = GetDpiForWindow(top);
        let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
        let border = (BORDER_LOGICAL_PX * scale).round() as i32;
        let hit = hit_test(point.x, point.y, width, height, border, false, resizable);
        Some(hit_to_ht(hit))
    }
}

/// Czy punkt leży w prostokącie klienta `width`×`height` (granice: [0, w) i [0, h)).
fn inside_client(x: i32, y: i32, width: i32, height: i32) -> bool {
    x >= 0 && y >= 0 && x < width && y < height
}

/// Wymusza minimum rozmiaru w `MINMAXINFO` (px fizyczne, przeliczone przez DPI).
///
/// Minimum dotyczy **obszaru klienta** (to on mieści sztywny blok UI), a
/// `ptMinTrackSize` obejmuje całe okno z ramką DWM i ramką własną. Dlatego do
/// minimum dodajemy narzut zmierzony na `hwnd` (`GetWindowRect` − `GetClientRect`):
/// przy samym minimum 1200×720 klient miał tylko 1184×711 (16 px poziomo, 9 px
/// w pionie zjadała niewidzialna ramka).
///
/// Całość jest przycinana do obszaru roboczego monitora (`rcWork`): przy DPI
/// 125% konfiguracja 1200×720 daje 1500×900 fizycznych, a na ekranie
/// 1366×768 okno wyższe niż ekran byłoby nieużywalne.
unsafe fn apply_min_track_size(hwnd: HWND, lparam: LPARAM) {
    if lparam == 0 {
        return;
    }
    let info = lparam as *mut MINMAXINFO;
    if info.is_null() {
        return;
    }

    let dpi = GetDpiForWindow(hwnd);
    let scale = if dpi == 0 { 1.0 } else { dpi as f64 / 96.0 };
    let min_width = (MIN_WIDTH_LOGICAL * scale).round() as i32;
    let min_height = (MIN_HEIGHT_LOGICAL * scale).round() as i32;
    // Narzut ramki jest już w px fizycznych (GetWindowRect − GetClientRect).
    let (frame_width, frame_height) = frame_overhead(hwnd).unwrap_or((0, 0));
    let (min_width, min_height) = clamp_to_work_area(
        min_width.saturating_add(frame_width),
        min_height.saturating_add(frame_height),
        monitor_work_area(hwnd),
    );

    let current = (*info).ptMinTrackSize;
    (*info).ptMinTrackSize.x = current.x.max(min_width);
    (*info).ptMinTrackSize.y = current.y.max(min_height);
}

/// Narzut ramki (części nie-klienckiej) w px fizycznych: `GetWindowRect` minus
/// `GetClientRect`. `None` przed pierwszym pokazaniem okna (brak geometrii,
/// zerowy klient, ujemny narzut) — wtedy zostaje samo minimum.
unsafe fn frame_overhead(hwnd: HWND) -> Option<(i32, i32)> {
    let mut window_rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetWindowRect(hwnd, &mut window_rect) == 0 {
        return None;
    }
    let mut client_rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if GetClientRect(hwnd, &mut client_rect) == 0 {
        return None;
    }

    let client_width = client_rect.right - client_rect.left;
    let client_height = client_rect.bottom - client_rect.top;
    if client_width <= 0 || client_height <= 0 {
        return None;
    }

    let frame_width = (window_rect.right - window_rect.left) - client_width;
    let frame_height = (window_rect.bottom - window_rect.top) - client_height;
    if frame_width < 0 || frame_height < 0 {
        return None;
    }
    Some((frame_width, frame_height))
}

/// Przycina minimum do obszaru roboczego monitora. Obszar nieznany (0 / brak
/// monitora) → bez zmiany.
fn clamp_to_work_area(
    min_width: i32,
    min_height: i32,
    work_area: Option<(i32, i32)>,
) -> (i32, i32) {
    match work_area {
        Some((width, height)) if width > 0 && height > 0 => {
            (min_width.min(width), min_height.min(height))
        }
        _ => (min_width, min_height),
    }
}

/// Rozmiar obszaru roboczego monitora, na którym leży okno `hwnd`.
unsafe fn monitor_work_area(hwnd: HWND) -> Option<(i32, i32)> {
    let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
    if monitor.is_null() {
        return None;
    }
    let mut info = MONITORINFO {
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
    if GetMonitorInfoW(monitor, &mut info) == 0 {
        return None;
    }
    Some((
        info.rcWork.right - info.rcWork.left,
        info.rcWork.bottom - info.rcWork.top,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: i32 = 1024;
    const H: i32 = 617;
    const B: i32 = 6;

    fn hit(x: i32, y: i32) -> Hit {
        hit_test(x, y, W, H, B, false, true)
    }

    #[test]
    fn cztery_krawedzie() {
        assert_eq!(hit(0, H / 2), Hit::Left);
        assert_eq!(hit(B - 1, H / 2), Hit::Left);
        assert_eq!(hit(W - 1, H / 2), Hit::Right);
        assert_eq!(hit(W - B, H / 2), Hit::Right);
        assert_eq!(hit(W / 2, 0), Hit::Top);
        assert_eq!(hit(W / 2, B - 1), Hit::Top);
        assert_eq!(hit(W / 2, H - 1), Hit::Bottom);
        assert_eq!(hit(W / 2, H - B), Hit::Bottom);
    }

    #[test]
    fn cztery_narozniki() {
        assert_eq!(hit(0, 0), Hit::TopLeft);
        assert_eq!(hit(B - 1, B - 1), Hit::TopLeft);
        assert_eq!(hit(W - 1, 0), Hit::TopRight);
        assert_eq!(hit(W - B, B - 1), Hit::TopRight);
        assert_eq!(hit(0, H - 1), Hit::BottomLeft);
        assert_eq!(hit(B - 1, H - B), Hit::BottomLeft);
        assert_eq!(hit(W - 1, H - 1), Hit::BottomRight);
        assert_eq!(hit(W - B, H - B), Hit::BottomRight);
    }

    #[test]
    fn srodek_jest_klientem() {
        assert_eq!(hit(W / 2, H / 2), Hit::Client);
        // Dokładnie na granicy pasa — już nie ramka (pas jest wyłączny).
        assert_eq!(hit(B, B), Hit::Client);
        assert_eq!(hit(B, H / 2), Hit::Client);
        assert_eq!(hit(W - B - 1, H / 2), Hit::Client);
    }

    #[test]
    fn piksel_za_brzegiem_to_klient() {
        assert_eq!(hit(-1, H / 2), Hit::Client);
        assert_eq!(hit(W, H / 2), Hit::Client);
        assert_eq!(hit(W / 2, -1), Hit::Client);
        assert_eq!(hit(W / 2, H), Hit::Client);
    }

    #[test]
    fn zmaksymalizowane_to_klient() {
        assert_eq!(hit_test(0, 0, W, H, B, true, true), Hit::Client);
        assert_eq!(hit_test(W - 1, H - 1, W, H, B, true, true), Hit::Client);
    }

    #[test]
    fn nierozciagalne_to_klient() {
        assert_eq!(hit_test(0, 0, W, H, B, false, false), Hit::Client);
    }

    #[test]
    fn maly_obszar_nie_panikuje() {
        // Pas większy od okna jest przycinany do połowy krótszego boku —
        // wynik jest poprawny (bez paniki i przepełnień), choć pasy się stykają.
        assert_eq!(hit_test(1, 1, 4, 4, 6, false, true), Hit::TopLeft);
        assert_eq!(hit_test(0, 0, 0, 0, 6, false, true), Hit::Client);
        assert_eq!(hit_test(0, 0, W, H, 0, false, true), Hit::Client);
    }

    #[test]
    fn punkt_poza_klientem_oddany_systemowi() {
        // `hit_test_message` zwraca `None` (→ DefWindowProc), gdy punkt jest
        // poza klientem — także dla okna zmaksymalizowanego.
        assert!(!inside_client(-1, 300, W, H));
        assert!(!inside_client(W, 300, W, H));
        assert!(!inside_client(300, -1, W, H));
        assert!(!inside_client(300, H, W, H));
        assert!(inside_client(0, 0, W, H));
        assert!(inside_client(W - 1, H - 1, W, H));
    }

    #[test]
    fn minimum_tylko_dla_okna_top_level() {
        let top = 0x1234 as HWND;
        assert!(is_top_level(top, top as isize));
        assert!(!is_top_level(0x5678 as HWND, top as isize));
        assert!(!is_top_level(top, 0));
    }

    #[test]
    fn minimum_przyciete_do_obszaru_roboczego() {
        // DPI 125% na 1366×768: 1280×771 fizycznych mieści się w szerokości,
        // ale wysokość musi zejść do 768.
        assert_eq!(
            clamp_to_work_area(1280, 771, Some((1366, 768))),
            (1280, 768)
        );
        // Monitor mniejszy niż minimum → pełny obszar roboczy.
        assert_eq!(
            clamp_to_work_area(1536, 962, Some((1366, 728))),
            (1366, 728)
        );
        // Brak monitora / zerowy obszar → bez zmiany.
        assert_eq!(clamp_to_work_area(1280, 771, None), (1280, 771));
        assert_eq!(clamp_to_work_area(1280, 771, Some((0, 0))), (1280, 771));
    }
}
