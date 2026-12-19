//! Oficjalne grafiki gier GOG z gamesdb (bez klucza API).
//!
//! Endpoint `https://gamesdb.gog.com/platforms/gog/external_releases/{productId}`
//! zwraca JSON z obiektami `{url_format, url_format_2x}`. `url_format` zawiera
//! placeholdery `{formatter}` i `{ext}`; po podmianie na `""` i `jpg` daje
//! bezpośredni obraz na `images.gog.com`.

use crate::artwork::ArtKind;
use std::path::{Path, PathBuf};

const GAMESDB_BASE: &str = "https://gamesdb.gog.com/platforms/gog/external_releases/";
const IMAGES_HOST_PREFIX: &str = "https://images.gog.com/";

/// Numer produktu GOG z `id` (`gog:<numeric>`, prefiks case-insensitive).
pub(crate) fn product_id(id: &str) -> Option<String> {
    let trimmed = id.trim();
    let rest = match trimmed.get(..4) {
        Some(prefix) if prefix.eq_ignore_ascii_case("gog:") => &trimmed[4..],
        _ => trimmed,
    };
    let rest = rest.trim();
    if rest.is_empty() || !rest.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(rest.to_string())
}

/// Formatuje `url_format` z gamesdb na konkretny URL obrazu.
///
/// Odrzuca wszystko spoza `https://images.gog.com/` oraz wpisy bez wymaganych
/// placeholderów `{formatter}`/`{ext}`.
pub(crate) fn format_image_url(url_format: &str) -> Option<String> {
    let raw = url_format.trim();
    if !raw.starts_with(IMAGES_HOST_PREFIX) {
        return None;
    }
    if !raw.contains("{formatter}") || !raw.contains("{ext}") {
        return None;
    }
    let url = raw.replace("{formatter}", "").replace("{ext}", "jpg");
    if !url.starts_with(IMAGES_HOST_PREFIX) {
        return None;
    }
    Some(url)
}

/// Pola JSON w kolejności prób dla danego rodzaju grafiki.
fn asset_fields(kind: ArtKind) -> &'static [&'static str] {
    match kind {
        ArtKind::Grid | ArtKind::Header | ArtKind::Hero => &["background", "horizontal_artwork"],
        ArtKind::Logo => &["logo"],
        ArtKind::Icon => &["icon", "square_icon"],
    }
}

/// URL jednego assetu: preferuje `url_format_2x`, a gdy puste/niepoprawne —
/// fallback na `url_format`.
fn asset_url(asset: &serde_json::Value) -> Option<String> {
    ["url_format_2x", "url_format"]
        .iter()
        .filter_map(|key| asset.get(*key).and_then(serde_json::Value::as_str))
        .find_map(format_image_url)
}

/// Kandydaci URL dla `kind` wyciągnięci z obiektu `game` (elastycznie, bez
/// sztywnych struktur pól opcjonalnych).
fn candidate_urls(game: &serde_json::Value, kind: ArtKind) -> Vec<String> {
    asset_fields(kind)
        .iter()
        .filter_map(|field| game.get(*field))
        .filter_map(asset_url)
        .collect()
}

/// Pobiera oficjalną grafikę GOG dla `id` i `kind`. `None`, gdy brak danych,
/// brak pasującego assetu albo pobranie się nie powiodło.
pub async fn resolve(id: &str, kind: ArtKind, dir: &Path) -> Option<PathBuf> {
    let product = product_id(id)?;
    let url = format!("{GAMESDB_BASE}{product}");

    let client = match crate::artwork::api_client() {
        Ok(client) => client,
        Err(e) => {
            log::warn!("[gog] klient HTTP API niedostępny: {e}");
            return None;
        }
    };
    let resp = match client.get(&url).send().await {
        Ok(resp) => resp,
        Err(e) => {
            log::debug!("[gog] zapytanie gamesdb dla {product} nieudane: {e}");
            return None;
        }
    };
    if resp.status().as_u16() != 200 {
        log::debug!(
            "[gog] gamesdb dla {product} zwróciło HTTP {}",
            resp.status().as_u16()
        );
        return None;
    }
    let value = match resp.json::<serde_json::Value>().await {
        Ok(value) => value,
        Err(e) => {
            log::debug!("[gog] nieparsowalny JSON dla {product}: {e}");
            return None;
        }
    };
    let Some(game) = value.get("game") else {
        return None;
    };
    let urls = candidate_urls(game, kind);
    if urls.is_empty() {
        log::debug!(
            "[gog] brak pasującego assetu dla {product} (rodzaj {})",
            kind.as_str()
        );
        return None;
    }
    for url in urls {
        match crate::artwork::download_to(dir, kind, &url).await {
            Ok(path) => return Some(path),
            Err(e) => log::debug!("[gog] pobranie {url} nieudane: {e}"),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "game": {
            "background": {
                "url_format": "https://images.gog.com/bg0001{formatter}.{ext}?namespace=gamesdb",
                "url_format_2x": ""
            },
            "horizontal_artwork": {
                "url_format": "https://images.gog.com/horiz0002{formatter}.{ext}?namespace=gamesdb",
                "url_format_2x": ""
            },
            "vertical_cover": {
                "url_format": "https://images.gog.com/vert{formatter}.{ext}",
                "url_format_2x": ""
            },
            "cover": {
                "url_format": "https://images.gog.com/cover{formatter}.{ext}",
                "url_format_2x": ""
            },
            "logo": {
                "url_format": "https://images.gog.com/logo0003{formatter}.{ext}",
                "url_format_2x": ""
            },
            "icon": {
                "url_format": "https://images.gog.com/icon0004{formatter}.{ext}",
                "url_format_2x": ""
            },
            "square_icon": {
                "url_format": "https://images.gog.com/square0005{formatter}.{ext}",
                "url_format_2x": ""
            }
        }
    }"#;

    #[test]
    fn product_id_parsuje_prefiks_i_cyfry() {
        assert_eq!(product_id("gog:1423049311").as_deref(), Some("1423049311"));
        assert_eq!(product_id("GOG:12345").as_deref(), Some("12345"));
        assert_eq!(product_id("  Gog:  42  ").as_deref(), Some("42"));
        assert_eq!(product_id("1200").as_deref(), Some("1200"));
        assert!(product_id("gog:").is_none());
        assert!(product_id("gog:abc").is_none());
        assert!(product_id("gog:12a3").is_none());
        assert!(product_id("steam:123").is_none());
        assert!(product_id("").is_none());
    }

    #[test]
    fn format_image_url_podmienia_placeholdery() {
        assert_eq!(
            format_image_url("https://images.gog.com/abc{formatter}.{ext}?namespace=gamesdb")
                .as_deref(),
            Some("https://images.gog.com/abc.jpg?namespace=gamesdb")
        );
    }

    #[test]
    fn format_image_url_odrzuca_obcy_host_i_brak_placeholderow() {
        assert!(format_image_url("https://evil.example/abc{formatter}.{ext}").is_none());
        assert!(format_image_url("http://images.gog.com/abc{formatter}.{ext}").is_none());
        assert!(format_image_url("https://images.gog.com/abc.jpg").is_none());
        assert!(format_image_url("https://images.gog.com/abc{formatter}.jpg").is_none());
        assert!(format_image_url("https://images.gog.com/abc.{ext}").is_none());
        assert!(format_image_url("").is_none());
    }

    #[test]
    fn mapowanie_rodzajow_z_przykladowego_json() {
        let value: serde_json::Value = serde_json::from_str(SAMPLE_JSON).expect("JSON");
        let game = value.get("game").expect("game");

        for kind in [ArtKind::Grid, ArtKind::Header, ArtKind::Hero] {
            let urls = candidate_urls(game, kind);
            assert_eq!(
                urls,
                vec![
                    "https://images.gog.com/bg0001.jpg?namespace=gamesdb".to_string(),
                    "https://images.gog.com/horiz0002.jpg?namespace=gamesdb".to_string(),
                ]
            );
        }

        assert_eq!(
            candidate_urls(game, ArtKind::Logo),
            vec!["https://images.gog.com/logo0003.jpg".to_string()]
        );
        assert_eq!(
            candidate_urls(game, ArtKind::Icon),
            vec![
                "https://images.gog.com/icon0004.jpg".to_string(),
                "https://images.gog.com/square0005.jpg".to_string(),
            ]
        );
    }

    #[test]
    fn preferuje_url_format_2x_z_fallbackiem() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"game":{
                "background":{
                    "url_format":"https://images.gog.com/bg1x{formatter}.{ext}",
                    "url_format_2x":"https://images.gog.com/bg2x{formatter}.{ext}"
                },
                "horizontal_artwork":{
                    "url_format":"https://images.gog.com/horiz1x{formatter}.{ext}",
                    "url_format_2x":""
                },
                "logo":{
                    "url_format":"https://images.gog.com/logo1x{formatter}.{ext}",
                    "url_format_2x":"https://evil.example/logo2x{formatter}.{ext}"
                }
            }}"#,
        )
        .expect("JSON");
        let game = value.get("game").expect("game");
        assert_eq!(
            candidate_urls(game, ArtKind::Grid),
            vec![
                "https://images.gog.com/bg2x.jpg".to_string(),
                "https://images.gog.com/horiz1x.jpg".to_string(),
            ]
        );
        assert_eq!(
            candidate_urls(game, ArtKind::Logo),
            vec!["https://images.gog.com/logo1x.jpg".to_string()]
        );
    }

    #[test]
    fn brak_ikon_na_icon_spada_na_square_icon() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{"game":{"square_icon":{"url_format":"https://images.gog.com/sq{formatter}.{ext}"}}}"#,
        )
        .expect("JSON");
        let urls = candidate_urls(value.get("game").unwrap(), ArtKind::Icon);
        assert_eq!(urls, vec!["https://images.gog.com/sq.jpg".to_string()]);
    }

    #[test]
    fn resolve_zly_id_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_gog_art_test");
        tauri::async_runtime::block_on(async {
            assert!(resolve("gog:abc", ArtKind::Grid, &dir).await.is_none());
            assert!(resolve("", ArtKind::Grid, &dir).await.is_none());
        });
    }
}
