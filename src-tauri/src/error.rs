//! Centralny typ błędu aplikacji.
//!
//! `AppError` jest serializowany do `String`, dzięki czemu komendy Tauri mogą
//! zwracać `Result<T, AppError>` (tauri wymaga, by typ błędu implementował
//! `serde::Serialize`). Wiadomości są po polsku, gotowe do pokazania w UI.

use serde::{Serialize, Serializer};

/// Błąd operacji backendu.
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// Błąd odczytu/zapisu rejestru Windows (`winreg` zwraca `std::io::Error`).
    #[error("Błąd rejestru systemowego: {0}")]
    Registry(String),

    /// Błąd wejścia/wyjścia (plik, katalog).
    #[error("Błąd wejścia/wyjścia: {0}")]
    Io(#[from] std::io::Error),

    /// Błąd logiczny / komunikat ogólny.
    #[error("{0}")]
    Msg(String),
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}
