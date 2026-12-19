//! Usypianie ukrytych webview (WebView2) w celu oddania pamięci.
//!
//! Po ukryciu okna (`main`, `dock-search`, `dock-menu`) wołamy
//! [`suspend`]: ustawia `MemoryUsageTargetLevel(Low)` i wywołuje `TrySuspend`
//! (zachowując stan strony). Przed ponownym pokazaniem wołamy [`resume`]:
//! `MemoryUsageTargetLevel(Normal)` + `Resume`. Wszystko best-effort —
//! błędy i brak wymaganych interfejsów (stary runtime WebView2) są tylko
//! logowane, nigdy nie przerywają działania aplikacji.
//!
//! Wywołania idą przez `with_webview` na wątek UI WebView2; handler
//! `TrySuspend` tylko loguje wynik, bez czekania na niego.

use tauri::WebviewWindow;

/// Loguj ostrzeżenie o braku interfejsu WebView2 najwyżej raz globalnie,
/// żeby stary runtime nie spamował logu przy każdym ukryciu/pokazaniu.
static WARNED_NO_INTERFACE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
fn note_missing_interface(label: &str, stage: &str, err: impl std::fmt::Display) {
    use std::sync::atomic::Ordering;
    if !WARNED_NO_INTERFACE.swap(true, Ordering::Relaxed) {
        log::warn!(
            "[webview-mem] {label}: {stage} niedostępne ({err}) — pomijam zwalnianie pamięci (stary runtime WebView2?)"
        );
    } else {
        log::debug!("[webview-mem] {label}: {stage} niedostępne ({err})");
    }
}

#[cfg(windows)]
fn fmt_err(e: &windows_core::Error) -> String {
    format!("{e} (HRESULT 0x{:08X})", e.code().0 as u32)
}

#[cfg(windows)]
fn read_is_visible(
    controller: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Controller,
) -> Option<bool> {
    let mut visible = windows_core::BOOL(0);
    match unsafe { controller.IsVisible(&mut visible) } {
        Ok(()) => Some(visible.as_bool()),
        Err(e) => {
            log::debug!("[webview-mem] IsVisible() nie powiodło się: {}", fmt_err(&e));
            None
        }
    }
}

#[cfg(windows)]
fn fmt_visible(v: Option<bool>) -> &'static str {
    match v {
        Some(true) => "true",
        Some(false) => "false",
        None => "?",
    }
}

/// Uśpij ukryte okno webview: `MemoryUsageTargetLevel(Low)` + `TrySuspend`.
/// Bezpieczne do wywołania na już zawieszonym oknie; błędy tylko w logu.
pub(crate) fn suspend(window: &WebviewWindow) {
    #[cfg(windows)]
    {
        let label = window.label().to_string();
        let label_dispatch = label.clone();
        if let Err(e) = window.with_webview(move |pw| suspend_inner(&pw, &label)) {
            log::debug!("[webview-mem] {label_dispatch}: nie udało się uśpić webview: {e}");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window;
    }
}

/// Obudź okno webview przed pokazaniem: `MemoryUsageTargetLevel(Normal)` +
/// `Resume`. Na nie-zawieszonym (świeżym) webview `Resume` jest no-opem.
pub(crate) fn resume(window: &WebviewWindow) {
    #[cfg(windows)]
    {
        let label = window.label().to_string();
        let label_dispatch = label.clone();
        if let Err(e) = window.with_webview(move |pw| resume_inner(&pw, &label)) {
            log::debug!("[webview-mem] {label_dispatch}: nie udało się obudzić webview: {e}");
        }
    }
    #[cfg(not(windows))]
    {
        let _ = window;
    }
}

#[cfg(windows)]
fn suspend_inner(pw: &tauri::webview::PlatformWebview, label: &str) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    };
    use webview2_com::TrySuspendCompletedHandler;
    use windows_core::Interface;

    let controller = pw.controller();
    // `window.hide()` Tauri nie woła `controller.SetIsVisible(false)` (wry
    // ukrywa tylko HWND), a `TrySuspend` wymaga niewidocznego kontrolera
    // (inaczej synchronicznie ERROR_INVALID_STATE 0x8007139F).
    let visible_before = read_is_visible(&controller);
    if let Err(e) = unsafe { controller.SetIsVisible(false) } {
        log::warn!(
            "[webview-mem] {label}: SetIsVisible(false) nie powiodło się: {}",
            fmt_err(&e)
        );
    }
    let visible_after = read_is_visible(&controller);

    let core = match unsafe { controller.CoreWebView2() } {
        Ok(core) => core,
        Err(e) => {
            note_missing_interface(label, "CoreWebView2", fmt_err(&e));
            return;
        }
    };

    match core.cast::<ICoreWebView2_19>() {
        Ok(wv19) => {
            if let Err(e) = unsafe {
                wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW)
            } {
                log::warn!(
                    "[webview-mem] {label}: SetMemoryUsageTargetLevel(Low) nie powiodło się: {}",
                    fmt_err(&e)
                );
            }
        }
        Err(e) => note_missing_interface(label, "ICoreWebView2_19", fmt_err(&e)),
    }

    match core.cast::<ICoreWebView2_3>() {
        Ok(wv3) => {
            let label_handler = label.to_string();
            let handler = TrySuspendCompletedHandler::create(Box::new(
                move |hr: windows_core::Result<()>, suspended: bool| {
                    match hr {
                        Ok(()) if suspended => {
                            log::info!("[webview-mem] {label_handler}: zawieszono");
                        }
                        Ok(()) => {
                            log::warn!(
                                "[webview-mem] {label_handler}: TrySuspend odrzucone (okno widoczne albo trwa operacja, np. pobieranie)"
                            );
                        }
                        Err(e) => {
                            log::warn!(
                                "[webview-mem] {label_handler}: TrySuspend zakończone błędem: {}",
                                fmt_err(&e)
                            );
                        }
                    }
                    Ok(())
                },
            ));
            if let Err(e) = unsafe { wv3.TrySuspend(&handler) } {
                log::warn!(
                    "[webview-mem] {label}: TrySuspend nie powiodło się: {} (IsVisible {}->{})",
                    fmt_err(&e),
                    fmt_visible(visible_before),
                    fmt_visible(visible_after)
                );
            }
        }
        Err(e) => note_missing_interface(label, "ICoreWebView2_3", fmt_err(&e)),
    }
}

#[cfg(windows)]
fn resume_inner(pw: &tauri::webview::PlatformWebview, label: &str) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, ICoreWebView2_3, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;

    let controller = pw.controller();
    // Kolejność: widoczność → Normal → Resume. Tauri `window.show()` nie
    // przywraca widoczności kontrolera WebView2, więc robimy to jawnie.
    if let Err(e) = unsafe { controller.SetIsVisible(true) } {
        log::warn!(
            "[webview-mem] {label}: SetIsVisible(true) nie powiodło się: {}",
            fmt_err(&e)
        );
    }

    let core = match unsafe { controller.CoreWebView2() } {
        Ok(core) => core,
        Err(e) => {
            note_missing_interface(label, "CoreWebView2", fmt_err(&e));
            return;
        }
    };

    match core.cast::<ICoreWebView2_19>() {
        Ok(wv19) => {
            if let Err(e) = unsafe {
                wv19.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL)
            } {
                log::warn!(
                    "[webview-mem] {label}: SetMemoryUsageTargetLevel(Normal) nie powiodło się: {}",
                    fmt_err(&e)
                );
            }
        }
        Err(e) => note_missing_interface(label, "ICoreWebView2_19", fmt_err(&e)),
    }

    match core.cast::<ICoreWebView2_3>() {
        Ok(wv3) => {
            if let Err(e) = unsafe { wv3.Resume() } {
                // Świeże okno (po reap) nigdy nie było zawieszone — traktuj
                // błąd Resume jako bezpieczny no-op, tylko w logu.
                log::warn!(
                    "[webview-mem] {label}: Resume nie powiodło się (możliwe, że okno nie było zawieszone): {}",
                    fmt_err(&e)
                );
            }
        }
        Err(e) => note_missing_interface(label, "ICoreWebView2_3", fmt_err(&e)),
    }
}
