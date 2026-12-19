//! Oficjalne grafiki gier itch.io z receipt gry (bez klucza API).
//!
//! Receipt `<install_dir>\.itch\receipt.json.gz` zawiera `game.coverUrl`
//! (często GIF) i `game.stillCoverUrl` (statyczny PNG). Pobieramy wyłącznie
//! z `img.itch.zone` / `static.itch.io`.

use crate::artwork::ArtKind;
use flate2::read::GzDecoder;
use serde::Deserialize;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// Limit rozpakowanej treści `receipt.json.gz` (jak w `launchers/itch.rs`).
const MAX_RECEIPT_BYTES: usize = 2 * 1024 * 1024;
const ALLOWED_URL_PREFIXES: [&str; 2] = ["https://img.itch.zone/", "https://static.itch.io/"];

#[derive(Debug, Deserialize)]
struct Receipt {
    #[serde(default)]
    game: Option<ReceiptGame>,
}

#[derive(Debug, Deserialize)]
struct ReceiptGame {
    #[serde(default, rename = "coverUrl", alias = "cover_url")]
    cover_url: Option<String>,
    #[serde(default, rename = "stillCoverUrl", alias = "still_cover_url")]
    still_cover_url: Option<String>,
}

/// Akceptuje wyłącznie URL z allowlisty hostów itch (z niepustą ścieżką).
fn allowed_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    ALLOWED_URL_PREFIXES
        .iter()
        .any(|prefix| url.starts_with(prefix) && url.len() > prefix.len())
        .then(|| url.to_string())
}

/// Czysta funkcja parsująca JSON receipt → `(cover, still)`.
/// `None` = nieprawidłowy JSON albo brak obiektu `game`; brak pól = `(None, None)`.
pub(crate) fn parse_receipt(json: &str) -> Option<(Option<String>, Option<String>)> {
    let receipt: Receipt = serde_json::from_str(json).ok()?;
    let game = receipt.game?;
    let cover = game.cover_url.as_deref().and_then(allowed_url);
    let still = game.still_cover_url.as_deref().and_then(allowed_url);
    Some((cover, still))
}

/// Odczytuje i rozpakowuje `.itch\receipt.json.gz` z katalogu instalacji gry.
fn read_receipt_json(dir: &Path) -> Option<String> {
    let path = dir.join(".itch").join("receipt.json.gz");
    let file = File::open(path).ok()?;
    let decoder = GzDecoder::new(file);
    let mut limited = decoder.take(MAX_RECEIPT_BYTES as u64);
    let mut bytes = Vec::new();
    limited.read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

/// Pobiera oficjalną grafikę itch.io dla gry (`id`/`name` z biblioteki).
///
/// `Logo`/`Icon` → `None` bez sieci. Dla `Grid | Hero | Header`: receipt →
/// `coverUrl` (GIF) → `stillCoverUrl` (PNG) jako zapas.
pub async fn resolve(id: &str, name: &str, kind: ArtKind, dir: &Path) -> Option<PathBuf> {
    match kind {
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
        ArtKind::Logo | ArtKind::Icon => return None,
    }
    let paths = crate::artwork::exe_path_for("itch", id, name)?;
    let install_dir = paths.install_dir?;
    let install_dir = install_dir.trim();
    if install_dir.is_empty() {
        return None;
    }
    let json = match read_receipt_json(Path::new(install_dir)) {
        Some(json) => json,
        None => {
            log::debug!("[itch] brak czytelnego receipt w {install_dir}");
            return None;
        }
    };
    let (cover, still) = match parse_receipt(&json) {
        Some(pair) => pair,
        None => {
            log::debug!("[itch] receipt bez obiektu game w {install_dir}");
            return None;
        }
    };
    for url in [cover, still].into_iter().flatten() {
        match crate::artwork::download_to(dir, kind, &url).await {
            Ok(path) => return Some(path),
            Err(e) => log::debug!("[itch] pobranie {url} nieudane: {e}"),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::fs;
    use std::io::Write;

    const MINATO_RECEIPT: &str = r#"{
        "game": {
            "id": 2854008,
            "title": "Minato",
            "url": "https://noshuio.itch.io/minato",
            "coverUrl": "https://img.itch.zone/aW1nLzI0MjgyMDY3LmdpZg==/original/PLD0Li.gif",
            "stillCoverUrl": "https://img.itch.zone/aW1nLzI0MjgyMDY3LmdpZg==/315x250%23c/vo8mXC.gif"
        }
    }"#;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let path = std::env::temp_dir().join(format!(
                "fl_itch_art_test_{tag}_{}_{unique}",
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("katalog tymczasowy");
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn parsowanie_receipt_camelcase_minato() {
        let (cover, still) = parse_receipt(MINATO_RECEIPT).expect("receipt");
        assert_eq!(
            cover.as_deref(),
            Some("https://img.itch.zone/aW1nLzI0MjgyMDY3LmdpZg==/original/PLD0Li.gif")
        );
        assert_eq!(
            still.as_deref(),
            Some("https://img.itch.zone/aW1nLzI0MjgyMDY3LmdpZg==/315x250%23c/vo8mXC.gif")
        );
    }

    #[test]
    fn parsowanie_receipt_snake_case_aliasy() {
        let json = r#"{"game":{
            "cover_url":"https://img.itch.zone/a.gif",
            "still_cover_url":"https://static.itch.io/b.png"
        }}"#;
        let (cover, still) = parse_receipt(json).expect("receipt");
        assert_eq!(cover.as_deref(), Some("https://img.itch.zone/a.gif"));
        assert_eq!(still.as_deref(), Some("https://static.itch.io/b.png"));
    }

    #[test]
    fn odrzuca_obcy_host_i_http() {
        let json = r#"{"game":{
            "coverUrl":"https://evil.example/cover.gif",
            "stillCoverUrl":"http://img.itch.zone/still.png"
        }}"#;
        let (cover, still) = parse_receipt(json).expect("receipt");
        assert!(cover.is_none());
        assert!(still.is_none());

        let json = r#"{"game":{
            "coverUrl":"https://img.itch.zone.evil.com/cover.gif",
            "stillCoverUrl":"https://static.itch.io.evil.com/still.png"
        }}"#;
        let (cover, still) = parse_receipt(json).expect("receipt");
        assert!(cover.is_none());
        assert!(still.is_none());
    }

    #[test]
    fn brak_pol_daje_pare_none() {
        let (cover, still) = parse_receipt(r#"{"game":{"id":1,"title":"Gra"}}"#).expect("receipt");
        assert!(cover.is_none());
        assert!(still.is_none());
        assert!(parse_receipt(r#"{"upload":{}}"#).is_none());
    }

    #[test]
    fn tylko_still_gdy_brak_cover() {
        let json = r#"{"game":{"stillCoverUrl":"https://img.itch.zone/still.png"}}"#;
        let (cover, still) = parse_receipt(json).expect("receipt");
        assert!(cover.is_none());
        assert_eq!(still.as_deref(), Some("https://img.itch.zone/still.png"));
    }

    #[test]
    fn uszkodzony_json_daje_none() {
        assert!(parse_receipt("{nie-json").is_none());
        assert!(parse_receipt("").is_none());
    }

    #[test]
    fn odczyt_receipt_gz_i_uszkodzony_gzip() {
        let tmp = TempDir::new("gz");
        let game_dir = tmp.0.join("minato");
        fs::create_dir_all(game_dir.join(".itch")).unwrap();
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(MINATO_RECEIPT.as_bytes()).unwrap();
        fs::write(
            game_dir.join(".itch").join("receipt.json.gz"),
            encoder.finish().unwrap(),
        )
        .unwrap();
        let json = read_receipt_json(&game_dir).expect("odczyt gzip");
        assert!(parse_receipt(&json).is_some());

        // Uszkodzony gzip.
        fs::write(
            game_dir.join(".itch").join("receipt.json.gz"),
            b"to nie jest gzip",
        )
        .unwrap();
        assert!(read_receipt_json(&game_dir).is_none());

        // Poprawny gzip z uszkodzonym JSON-em.
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"{nie-json").unwrap();
        fs::write(
            game_dir.join(".itch").join("receipt.json.gz"),
            encoder.finish().unwrap(),
        )
        .unwrap();
        let json = read_receipt_json(&game_dir).expect("odczyt gzip");
        assert!(parse_receipt(&json).is_none());
    }

    #[test]
    fn resolve_logo_i_icon_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_itch_art_test");
        tauri::async_runtime::block_on(async {
            assert!(
                resolve("itch:2854008", "Minato", ArtKind::Logo, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("itch:2854008", "Minato", ArtKind::Icon, &dir)
                    .await
                    .is_none()
            );
        });
    }
}
