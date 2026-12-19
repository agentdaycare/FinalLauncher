//! Oficjalne grafiki gier EA z katalogu ea.com (bez klucza API).
//!
//! Strony `https://www.ea.com/games?page=N` zawierają `<script id="__NEXT_DATA__">`
//! z JSON-em: `props.pageProps.games[]` (`title`, `packArt.ar16X9`) oraz
//! `totalItems`. Obrazy leżą na `https://drop-assets.ea.com/` i można im dodać
//! parametry resize (`?im=Resize=(1280)&q=85`).

use crate::artwork::ArtKind;
use std::path::{Path, PathBuf};

const GAMES_URL: &str = "https://www.ea.com/games";
const EA_ASSETS_PREFIX: &str = "https://drop-assets.ea.com/";
const GAMES_PER_PAGE: usize = 12;
const MAX_PAGES_FROM_TOTAL: usize = 40;
const MAX_FALLBACK_PAGES: usize = 25;

/// Cache katalogu na czas życia procesu. `get_or_try_init` nie utrwala błędu
/// sieci — kolejne wywołanie ponawia pobranie, a równoległe czekają na jedno.
static CATALOG: tokio::sync::OnceCell<Vec<(String, String)>> =
    tokio::sync::OnceCell::const_new();

/// Normalizacja tytułu: lowercase, znaki niealfanumeryczne → spacja, zbite spacje.
pub(crate) fn normalize_title(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Usuwa końcowy rok w nawiasie, np. `Mass Effect™ (2007)` → `Mass Effect™`.
/// Lata bez nawiasów (np. „Cyberpunk 2077”) zostają nietknięte.
pub(crate) fn strip_trailing_year(raw: &str) -> &str {
    let trimmed = raw.trim();
    let Some(inner) = trimmed.strip_suffix(')') else {
        return trimmed;
    };
    let Some(open) = inner.rfind('(') else {
        return trimmed;
    };
    let inside = inner[open + 1..].trim();
    if inside.len() == 4 && inside.chars().all(|c| c.is_ascii_digit()) {
        trimmed[..open].trim_end()
    } else {
        trimmed
    }
}

/// Znormalizowany tytuł bez opcjonalnego końcowego roku w nawiasie.
pub(crate) fn normalize_without_year(raw: &str) -> String {
    normalize_title(strip_trailing_year(raw))
}

/// Akceptuje wyłącznie URL z `https://drop-assets.ea.com/` i niepustą ścieżką.
pub(crate) fn allowed_url(raw: &str) -> Option<String> {
    let url = raw.trim();
    if url.chars().any(char::is_whitespace) {
        return None;
    }
    if url.starts_with(EA_ASSETS_PREFIX) && url.len() > EA_ASSETS_PREFIX.len() {
        Some(url.to_string())
    } else {
        None
    }
}

/// Buduje URL z parametrami resize (`Grid`/`Header` → 1280, `Hero` → 1920).
/// Dokłada `?im=…` albo `&im=…`, gdy URL ma już query.
pub(crate) fn resized_url(raw: &str, kind: ArtKind) -> Option<String> {
    let url = allowed_url(raw)?;
    let width = match kind {
        ArtKind::Grid | ArtKind::Header => 1280,
        ArtKind::Hero => 1920,
        ArtKind::Logo | ArtKind::Icon => return None,
    };
    let sep = if url.contains('?') { '&' } else { '?' };
    Some(format!("{url}{sep}im=Resize=({width})&q=85"))
}

/// Wyciąga treść skryptu `<script id="__NEXT_DATA__" …>…</script>`.
pub(crate) fn extract_next_data(html: &str) -> Option<&str> {
    let lower = html.to_ascii_lowercase();
    let mut search_from = 0;
    while let Some(rel) = lower[search_from..].find("<script") {
        let start = search_from + rel;
        let Some(tag_rel) = lower[start..].find('>') else {
            return None;
        };
        let tag_end = start + tag_rel;
        let open_tag = &lower[start..=tag_end];
        if open_tag.contains("__next_data__") {
            let body_start = tag_end + 1;
            let Some(close_rel) = lower[body_start..].find("</script>") else {
                return None;
            };
            let body = html[body_start..body_start + close_rel].trim();
            return if body.is_empty() { None } else { Some(body) };
        }
        search_from = tag_end + 1;
    }
    None
}

/// Jedna strona katalogu: pary `(tytuł, URL)` oraz `totalItems` (jeśli jest).
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CatalogPage {
    pub games: Vec<(String, String)>,
    pub total_items: Option<u64>,
}

/// Parsuje HTML strony katalogu: `__NEXT_DATA__` → `props.pageProps`.
/// Wpisy z obcym hostem albo bez tytułu/`packArt.ar16X9` są pomijane.
pub(crate) fn parse_catalog_page(html: &str) -> Option<CatalogPage> {
    let raw = extract_next_data(html)?;
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let page_props = value.get("props")?.get("pageProps")?;
    let games_value = page_props.get("games")?.as_array()?;
    let mut games = Vec::new();
    for game in games_value {
        let Some(title) = game
            .get("title")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|t| !t.is_empty())
        else {
            continue;
        };
        let Some(url) = game
            .get("packArt")
            .and_then(|pack| pack.get("ar16X9"))
            .and_then(serde_json::Value::as_str)
            .and_then(allowed_url)
        else {
            continue;
        };
        games.push((title.to_string(), url));
    }
    let total_items = page_props.get("totalItems").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<u64>().ok()))
    });
    Some(CatalogPage { games, total_items })
}

/// Liczba stron z `totalItems` (ceil(totalItems/12), clamp 1..=40).
pub(crate) fn planned_page_count(total_items: Option<u64>) -> Option<usize> {
    total_items.map(|total| {
        let total = usize::try_from(total).unwrap_or(usize::MAX);
        let pages = total.saturating_add(GAMES_PER_PAGE - 1) / GAMES_PER_PAGE;
        pages.clamp(1, MAX_PAGES_FROM_TOTAL)
    })
}

async fn fetch_catalog_page(page: usize) -> Result<CatalogPage, String> {
    let client = crate::artwork::api_client()?;
    let url = format!("{GAMES_URL}?page={page}");
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("zapytanie EA (strona {page}) nieudane: {e}"))?;
    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("EA games?page={page} zwróciło HTTP {status}"));
    }
    let html = resp
        .text()
        .await
        .map_err(|e| format!("odczyt odpowiedzi EA (strona {page}) nieudany: {e}"))?;
    parse_catalog_page(&html)
        .ok_or_else(|| format!("brak __NEXT_DATA__ z grami na stronie {page}"))
}

async fn fetch_catalog() -> Result<Vec<(String, String)>, String> {
    let first = fetch_catalog_page(1).await?;
    let mut entries = first.games;
    match planned_page_count(first.total_items) {
        Some(total_pages) => {
            for page in 2..=total_pages {
                match fetch_catalog_page(page).await {
                    Ok(parsed) => {
                        if parsed.games.is_empty() {
                            break;
                        }
                        entries.extend(parsed.games);
                    }
                    Err(e) => {
                        log::debug!("[ea] strona {page} katalogu nieudana: {e}");
                        break;
                    }
                }
            }
        }
        None => {
            let mut last_count = entries.len();
            let mut page = 2;
            while page <= MAX_FALLBACK_PAGES && last_count >= GAMES_PER_PAGE {
                match fetch_catalog_page(page).await {
                    Ok(parsed) => {
                        last_count = parsed.games.len();
                        if parsed.games.is_empty() {
                            break;
                        }
                        entries.extend(parsed.games);
                    }
                    Err(e) => {
                        log::debug!("[ea] strona {page} katalogu nieudana: {e}");
                        break;
                    }
                }
                page += 1;
            }
        }
    }
    if entries.is_empty() {
        return Err("katalog EA nie zawiera żadnych gier".to_string());
    }
    Ok(entries)
}

async fn catalog() -> Result<&'static Vec<(String, String)>, String> {
    CATALOG.get_or_try_init(fetch_catalog).await
}

/// Dopasowuje grę po znormalizowanym tytule (najpierw równość pełna, potem
/// wariant bez końcowego roku w nawiasie) i zwraca URL z resize.
fn find_url(catalog: &[(String, String)], name: &str, kind: ArtKind) -> Option<String> {
    let wanted = normalize_title(name);
    if wanted.is_empty() {
        return None;
    }
    let exact = catalog
        .iter()
        .find(|(title, _)| normalize_title(title) == wanted);
    let entry = match exact {
        Some(entry) => entry,
        None => {
            let wanted_alt = normalize_without_year(name);
            if wanted_alt.is_empty() {
                return None;
            }
            catalog.iter().find(|(title, _)| {
                let alt = normalize_without_year(title);
                !alt.is_empty() && alt == wanted_alt
            })?
        }
    };
    resized_url(&entry.1, kind)
}

/// Pobiera oficjalną grafikę EA dla `name` i `kind`.
///
/// `Logo`/`Icon` → `None` bez sieci. Dla `Grid | Hero | Header`: katalog ea.com
/// (cache w pamięci procesu) → dopasowanie tytułu → URL z resize → `download_to`.
pub async fn resolve(name: &str, kind: ArtKind, dir: &Path) -> Option<PathBuf> {
    match kind {
        ArtKind::Logo | ArtKind::Icon => return None,
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
    }
    if normalize_title(name).is_empty() {
        return None;
    }
    let entries = match catalog().await {
        Ok(entries) => entries,
        Err(e) => {
            log::debug!("[ea] katalog niedostępny: {e}");
            return None;
        }
    };
    let Some(url) = find_url(entries, name, kind) else {
        log::debug!("[ea] brak pasującej grafiki dla \"{}\"", name.trim());
        return None;
    };
    match crate::artwork::download_to(dir, kind, &url).await {
        Ok(path) => Some(path),
        Err(e) => {
            log::debug!("[ea] pobranie {url} nieudane: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_HTML: &str = r#"<!DOCTYPE html><html><head><title>EA</title></head><body>
<div id="__next"><main>Katalog gier EA</main></div>
<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{"totalItems":207,"games":[
{"title":"skate.™","packArt":{"ar16X9":"https://drop-assets.ea.com/skate.jpg"}},
{"title":"Mass Effect™ (2007)","packArt":{"ar16X9":"https://drop-assets.ea.com/mass-effect.jpg?v=2"}},
{"title":"Obca gra","packArt":{"ar16X9":"https://evil.example/obca.jpg"}},
{"title":"Bez grafiki","packArt":{}},
{"title":"   "}
]}}}</script>
<script type="application/json">{"inny":"skrypt"}</script>
</body></html>"#;

    #[test]
    fn parser_next_data_wyciaga_gry_i_total_items() {
        let page = parse_catalog_page(SAMPLE_HTML).expect("strona katalogu");
        assert_eq!(page.total_items, Some(207));
        assert_eq!(
            page.games,
            vec![
                (
                    "skate.™".to_string(),
                    "https://drop-assets.ea.com/skate.jpg".to_string()
                ),
                (
                    "Mass Effect™ (2007)".to_string(),
                    "https://drop-assets.ea.com/mass-effect.jpg?v=2".to_string()
                ),
            ]
        );
    }

    #[test]
    fn parser_odrzuca_brak_next_data_i_uszkodzony_json() {
        assert!(parse_catalog_page("<html><body>bez skryptu</body></html>").is_none());
        assert!(parse_catalog_page(
            r#"<script id="__NEXT_DATA__" type="application/json">{nie-json}</script>"#
        )
        .is_none());
        assert!(parse_catalog_page(
            r#"<script id="__NEXT_DATA__" type="application/json">{"props":{"pageProps":{}}}</script>"#
        )
        .is_none());
    }

    #[test]
    fn liczba_stron_z_total_items_z_clampem() {
        assert_eq!(planned_page_count(Some(207)), Some(18));
        assert_eq!(planned_page_count(Some(12)), Some(1));
        assert_eq!(planned_page_count(Some(13)), Some(2));
        assert_eq!(planned_page_count(Some(0)), Some(1));
        assert_eq!(planned_page_count(Some(100_000)), Some(40));
        assert_eq!(planned_page_count(None), None);
    }

    #[test]
    fn normalizacja_i_rok_w_nawiasie() {
        assert_eq!(normalize_title("skate.™"), "skate");
        assert_eq!(normalize_title("skate."), "skate");
        assert_eq!(normalize_title("Mass Effect™ (2007)"), "mass effect 2007");
        assert_eq!(strip_trailing_year("Mass Effect™ (2007)"), "Mass Effect™");
        assert_eq!(normalize_without_year("Mass Effect™ (2007)"), "mass effect");
        // Roku bez nawiasu nie wolno uciąć.
        assert_eq!(strip_trailing_year("Cyberpunk 2077"), "Cyberpunk 2077");
        assert_eq!(normalize_without_year("Cyberpunk 2077"), "cyberpunk 2077");
        assert_eq!(strip_trailing_year("Gra (Deluxe)"), "Gra (Deluxe)");
    }

    #[test]
    fn dopasowanie_skate_i_mass_effect() {
        let page = parse_catalog_page(SAMPLE_HTML).expect("strona katalogu");
        assert_eq!(
            find_url(&page.games, "skate.", ArtKind::Grid).as_deref(),
            Some("https://drop-assets.ea.com/skate.jpg?im=Resize=(1280)&q=85")
        );
        assert_eq!(
            find_url(&page.games, "skate.™", ArtKind::Header).as_deref(),
            Some("https://drop-assets.ea.com/skate.jpg?im=Resize=(1280)&q=85")
        );
        assert_eq!(
            find_url(&page.games, "SKATE", ArtKind::Grid).as_deref(),
            Some("https://drop-assets.ea.com/skate.jpg?im=Resize=(1280)&q=85")
        );
        // Rok w nazwie biblioteki dopasowuje się do tytułu bez roku w katalogu.
        assert_eq!(
            find_url(&page.games, "Mass Effect (2007)", ArtKind::Grid).as_deref(),
            Some(
                "https://drop-assets.ea.com/mass-effect.jpg?v=2&im=Resize=(1280)&q=85"
            )
        );
        // Brak roku w nazwie biblioteki dopasowuje tytuł z rokiem w katalogu.
        assert_eq!(
            find_url(&page.games, "Mass Effect", ArtKind::Grid).as_deref(),
            Some(
                "https://drop-assets.ea.com/mass-effect.jpg?v=2&im=Resize=(1280)&q=85"
            )
        );
        assert!(find_url(&page.games, "Nie ma takiej gry", ArtKind::Grid).is_none());
        assert!(find_url(&page.games, "   ", ArtKind::Grid).is_none());
    }

    #[test]
    fn budowa_url_resize_dla_obu_wariantow_query() {
        assert_eq!(
            resized_url("https://drop-assets.ea.com/a.jpg", ArtKind::Grid).as_deref(),
            Some("https://drop-assets.ea.com/a.jpg?im=Resize=(1280)&q=85")
        );
        assert_eq!(
            resized_url("https://drop-assets.ea.com/a.jpg", ArtKind::Header).as_deref(),
            Some("https://drop-assets.ea.com/a.jpg?im=Resize=(1280)&q=85")
        );
        assert_eq!(
            resized_url("https://drop-assets.ea.com/a.jpg", ArtKind::Hero).as_deref(),
            Some("https://drop-assets.ea.com/a.jpg?im=Resize=(1920)&q=85")
        );
        assert_eq!(
            resized_url("https://drop-assets.ea.com/a.jpg?token=abc", ArtKind::Grid).as_deref(),
            Some("https://drop-assets.ea.com/a.jpg?token=abc&im=Resize=(1280)&q=85")
        );
        assert_eq!(
            resized_url("https://drop-assets.ea.com/a.jpg?token=abc", ArtKind::Hero).as_deref(),
            Some("https://drop-assets.ea.com/a.jpg?token=abc&im=Resize=(1920)&q=85")
        );
        assert!(resized_url("https://drop-assets.ea.com/a.jpg", ArtKind::Logo).is_none());
        assert!(resized_url("https://drop-assets.ea.com/a.jpg", ArtKind::Icon).is_none());
    }

    #[test]
    fn odrzuca_obcy_host_i_http() {
        assert!(allowed_url("https://evil.example/a.jpg").is_none());
        assert!(allowed_url("https://drop-assets.ea.com.evil.com/a.jpg").is_none());
        assert!(allowed_url("http://drop-assets.ea.com/a.jpg").is_none());
        assert!(allowed_url("https://drop-assets.ea.com/").is_none());
        assert!(allowed_url("https://drop-assets.ea.com/a b.jpg").is_none());
        assert!(resized_url("https://evil.example/a.jpg", ArtKind::Grid).is_none());
        assert!(resized_url("https://drop-assets.ea.com.evil.com/a.jpg", ArtKind::Hero).is_none());
        assert_eq!(
            allowed_url("  https://drop-assets.ea.com/ok.jpg  ").as_deref(),
            Some("https://drop-assets.ea.com/ok.jpg")
        );
    }

    #[test]
    fn resolve_logo_i_icon_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_ea_art_test");
        tauri::async_runtime::block_on(async {
            assert!(resolve("skate.", ArtKind::Logo, &dir).await.is_none());
            assert!(resolve("skate.", ArtKind::Icon, &dir).await.is_none());
            assert!(resolve("   ", ArtKind::Grid, &dir).await.is_none());
        });
    }
}
