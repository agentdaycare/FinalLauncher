//! Ikona w zasobniku systemowym (tray) i jej menu kontekstowe.
//!
//! Menu (polskie etykiety):
//! - **Pokaż dock** → przełącza na tryb dock,
//! - **Pokaż bibliotekę** → przełącza na tryb aplikacji (okno główne),
//! - separator,
//! - **Zakończ** → zamyka aplikację.
//!
//! Lewy klik na ikonie pokazuje bibliotekę; menu kontekstowe otwiera się
//! prawym klikiem (`show_menu_on_left_click(false)`).

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

/// Tworzy ikonę tray z menu kontekstowym. Błędy zwracane jako `tauri::Result`
/// — wywołujący decyduje, czy są krytyczne (w `lib.rs` jedynie logujemy).
pub fn setup(app: &tauri::AppHandle) -> tauri::Result<()> {
    let show_dock = MenuItem::with_id(app, "show_dock", "Pokaż dock", true, None::<&str>)?;
    let show_library =
        MenuItem::with_id(app, "show_library", "Pokaż bibliotekę", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Zakończ", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;

    let menu = Menu::with_items(app, &[&show_dock, &show_library, &separator, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main-tray")
        .tooltip("FinalLauncher")
        .menu(&menu)
        // Lewy klik ma pokazywać bibliotekę (obsłużone w `on_tray_icon_event`),
        // a nie otwierać menu — to robi prawy klik.
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show_dock" => {
                if let Err(e) = crate::apply_start_mode(app, true) {
                    log::error!("[tray] nie udało się przełączyć na dock: {e}");
                }
            }
            "show_library" => {
                if let Err(e) = crate::apply_start_mode(app, false) {
                    log::error!("[tray] nie udało się pokazać biblioteki: {e}");
                }
            }
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Err(e) = crate::apply_start_mode(app, false) {
                    log::error!("[tray] nie udało się pokazać biblioteki (klik w ikonę): {e}");
                }
            }
        });

    // Ikona z zasobów aplikacji; gdy jej brak (np. nie skonfigurowano),
    // pomijamy `icon()` — system użyje domyślnej.
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}
