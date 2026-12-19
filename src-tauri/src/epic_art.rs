//! Oficjalne grafiki gier Epic Games Store (bez klucza API).
//!
//! Zapytanie GraphQL `searchStore` po nazwie gry, dopasowanie tytułu
//! (normalizacja lowercase + znaki niealfanumeryczne → spacja) i pobranie
//! `OfferImageWide` (16:9) z `cdn1.epicgames.com`.

use crate::artwork::ArtKind;
use std::path::{Path, PathBuf};

const GRAPHQL_URL: &str = "https://store.epicgames.com/graphql";
/// Cloudflare odrzuca krótki/brak UA — musi być pełny UA przeglądarki.
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const EPIC_CDN_PREFIX: &str = "https://cdn1.epicgames.com/";

const SEARCH_QUERY: &str = "query searchStoreQuery($keywords: String, $country: String!, $locale: String, $allowCountries: String!, $count: Int!) { Catalog { searchStore(keywords: $keywords, country: $country, locale: $locale, allowCountries: $allowCountries, count: $count) { elements { title id namespace keyImages { type url } } } } }";
/// Kolejność prób locale: najpierw oryginalny tytuł (en-US), potem polski.
const SEARCH_LOCALES: [&str; 2] = ["en-US", "pl-PL"];

/// AppName z `id` (`epic:<AppName>`, prefiks case-insensitive).
pub(crate) fn app_name(id: &str) -> Option<String> {
    let trimmed = id.trim();
    let rest = match trimmed.get(..5) {
        Some(prefix) if prefix.eq_ignore_ascii_case("epic:") => &trimmed[5..],
        _ => trimmed,
    };
    let rest = rest.trim();
    if rest.is_empty() {
        return None;
    }
    Some(rest.to_string())
}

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

/// Wynik dopasowania tytułu: 3 = równość, 1 = tokeny szukanego jako ciągłe
/// okno w tokenach tytułu (kierunek tylko sought→candidate). Bez dopasowania
/// częściowego słowa i bez zawierania w drugą stronę.
fn match_score(name_norm: &str, title_norm: &str) -> Option<u8> {
    if name_norm.is_empty() || title_norm.is_empty() {
        return None;
    }
    if name_norm == title_norm {
        return Some(3);
    }
    let wanted: Vec<&str> = name_norm.split(' ').collect();
    let title: Vec<&str> = title_norm.split(' ').collect();
    if wanted.is_empty() || wanted.len() > title.len() {
        return None;
    }
    if title.windows(wanted.len()).any(|window| window == wanted.as_slice()) {
        Some(1)
    } else {
        None
    }
}

/// Tytuł skompaktowany: same znaki alfanumeryczne małymi literami.
fn compact_title(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// Najlepszy pasujący element z listy `elements`; brak dopasowania → `None`.
/// Równość skompaktowanego `app_name(id)` ze skompaktowanym tytułem elementu
/// (np. `epic:PanicRoomGhostsofthePast` ↔ „Panic Room: Ghosts of the Past”)
/// ma najwyższy priorytet (4) i działa niezależnie od tytułu w bibliotece
/// (np. polskiego). Bez takiej równości liczy się dopasowanie tokenowe tytułu
/// (3 = równość, 1 = okno tokenów).
fn best_match<'a>(
    elements: &'a [serde_json::Value],
    name: &str,
    id: &str,
) -> Option<&'a serde_json::Value> {
    let wanted = normalize_title(name);
    if wanted.is_empty() {
        return None;
    }
    let app_compact = app_name(id)
        .map(|app| compact_title(&app))
        .filter(|app| !app.is_empty());
    let mut best: Option<(u8, &'a serde_json::Value)> = None;
    for element in elements {
        let title = element
            .get("title")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let compact = compact_title(title);
        let matches_app = app_compact
            .as_deref()
            .is_some_and(|app| compact == app);
        let score = if matches_app {
            4
        } else {
            match match_score(&wanted, &normalize_title(title)) {
                Some(score) => score,
                None => continue,
            }
        };
        let better = match best {
            None => true,
            Some((best_score, _)) => score > best_score,
        };
        if better {
            best = Some((score, element));
        }
    }
    best.map(|(_, element)| element)
}

/// URL obrazu z `keyImages` dla rodzaju grafiki (tylko `Grid`/`Hero`/`Header`).
fn image_url(element: &serde_json::Value, kind: ArtKind) -> Option<String> {
    match kind {
        ArtKind::Logo | ArtKind::Icon => return None,
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
    }
    let images = element
        .get("keyImages")
        .and_then(serde_json::Value::as_array)?;
    for wanted in ["OfferImageWide", "DieselStoreFrontWide"] {
        for image in images {
            let image_type = image
                .get("type")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            if image_type != wanted {
                continue;
            }
            let url = image
                .get("url")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if url.starts_with(EPIC_CDN_PREFIX) {
                return Some(url.to_string());
            }
        }
    }
    None
}

/// Lista `elements` z odpowiedzi GraphQL.
fn elements_from_value(value: &serde_json::Value) -> Option<&[serde_json::Value]> {
    value
        .get("data")?
        .get("Catalog")?
        .get("searchStore")?
        .get("elements")?
        .as_array()
        .map(Vec::as_slice)
}

/// Czysta selekcja URL-a z odpowiedzi GraphQL (dopasowanie + wybór obrazu).
fn select_url(
    value: &serde_json::Value,
    name: &str,
    id: &str,
    kind: ArtKind,
) -> Option<String> {
    let elements = elements_from_value(value)?;
    let element = best_match(elements, name, id)?;
    image_url(element, kind)
}

/// Treść żądania GraphQL `searchStore` (czysta funkcja — testowalna offline).
fn graphql_body(keywords: &str, locale: &str) -> serde_json::Value {
    serde_json::json!({
        "query": SEARCH_QUERY,
        "variables": {
            "keywords": keywords,
            "country": "PL",
            "locale": locale,
            "allowCountries": "PL",
            "count": 10
        }
    })
}

/// Wynik `curl.exe`: ostatnia linia to kod HTTP (`-w "\n%{http_code}"`),
/// reszta (tylko przy HTTP 200) to JSON GraphQL.
fn parse_curl_output(stdout: &str) -> Option<serde_json::Value> {
    let (body, status) = stdout.rsplit_once('\n')?;
    if status.trim() != "200" {
        return None;
    }
    serde_json::from_str(body).ok()
}

/// Twarde limity procesu `curl.exe` po stronie Rusta (sam `--max-time` nie
/// wystarcza w patologicznych przypadkach zawieszenia procesu).
const CURL_MAX_TIME_SECS: u64 = 20;
const CURL_DEADLINE: std::time::Duration = std::time::Duration::from_secs(22);
const CURL_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(100);

/// Czy od `started` do `now` upłynął twardy limit `limit` (czysta funkcja).
fn deadline_passed(
    started: std::time::Instant,
    now: std::time::Instant,
    limit: std::time::Duration,
) -> bool {
    now.saturating_duration_since(started) >= limit
}

/// Synchroniczny POST GraphQL przez systemowy `curl.exe`.
///
/// `reqwest` z `rustls` (oraz WinHTTP/.NET) dostaje od Cloudflare na
/// `store.epicgames.com` 403 managed challenge niezależnie od nagłówków,
/// HTTP/1.1 i locale — systemowy `curl.exe` przechodzi (HTTP 200).
fn curl_graphql_blocking(body: &str) -> Result<serde_json::Value, String> {
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::time::Instant;

    let mut command = Command::new("curl.exe");
    command
        .arg("-sS")
        .arg("--max-time")
        .arg(CURL_MAX_TIME_SECS.to_string())
        .arg("-X")
        .arg("POST")
        .arg(GRAPHQL_URL)
        .arg("-H")
        .arg("Content-Type: application/json")
        .arg("-H")
        .arg(format!("User-Agent: {BROWSER_UA}"))
        .arg("--data-binary")
        .arg("@-")
        .arg("-w")
        .arg("\n%{http_code}")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("nie udało się uruchomić curl.exe: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        if let Err(e) = stdin.write_all(body.as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("zapis body do curl.exe nieudany: {e}"));
        }
        // `stdin` spada tutaj — curl dostaje EOF na `--data-binary @-`.
    }

    // Czytamy oba pipe'y równolegle w wątkach: proces piszący więcej niż
    // pojemność pipe'a nie zablokuje się, zanim wykryjemy deadline.
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe.as_mut() {
            let _ = pipe.read_to_end(&mut buf);
        }
        buf
    });

    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if deadline_passed(started, Instant::now(), CURL_DEADLINE) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_reader.join();
                    let _ = stderr_reader.join();
                    log::debug!(
                        "[epic] curl.exe przekroczył twardy limit {} s — proces zabity",
                        CURL_DEADLINE.as_secs()
                    );
                    return Err(format!(
                        "curl.exe przekroczył twardy limit {} s.",
                        CURL_DEADLINE.as_secs()
                    ));
                }
                std::thread::sleep(CURL_POLL_INTERVAL);
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_reader.join();
                let _ = stderr_reader.join();
                return Err(format!("błąd oczekiwania na curl.exe: {e}"));
            }
        }
    };
    let stdout_bytes = stdout_reader.join().unwrap_or_default();
    let stderr_bytes = stderr_reader.join().unwrap_or_default();
    let stderr = String::from_utf8_lossy(&stderr_bytes);
    if !status.success() {
        return Err(format!(
            "curl.exe zakończył się błędem ({}): {}",
            status,
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&stdout_bytes);
    parse_curl_output(&stdout).ok_or_else(|| match stderr.trim() {
        "" => "curl.exe: nieoczekiwana odpowiedź (status != 200 lub zły JSON).".to_string(),
        msg => format!("curl.exe: nieoczekiwana odpowiedź (status != 200 lub zły JSON): {msg}"),
    })
}

/// Asynchroniczny POST GraphQL przez `curl.exe` (nie blokuje runtime).
async fn graphql_curl(body_json: &str) -> Option<serde_json::Value> {
    let body = body_json.to_string();
    match tauri::async_runtime::spawn_blocking(move || curl_graphql_blocking(&body)).await {
        Ok(Ok(value)) => Some(value),
        Ok(Err(e)) => {
            log::debug!("[epic] zapytanie GraphQL przez curl.exe nieudane: {e}");
            None
        }
        Err(e) => {
            log::debug!("[epic] zadanie GraphQL przez curl.exe przerwane: {e}");
            None
        }
    }
}

/// Pojedyncze zapytanie GraphQL `searchStore` dla podanego locale.
async fn search_elements(keywords: &str, locale: &str) -> Option<serde_json::Value> {
    let body = graphql_body(keywords, locale).to_string();
    let value = graphql_curl(&body).await?;
    if elements_from_value(&value).is_none() {
        log::debug!(
            "[epic] GraphQL dla \"{keywords}\" (locale {locale}) bez listy elements"
        );
        return None;
    }
    Some(value)
}

/// Pobiera oficjalną grafikę Epic dla `id` (`epic:<AppName>`) i nazwy gry.
/// `Logo`/`Icon` → `None` bez sieci; brak pasującego elementu → `None`.
/// Próbuje kolejno locale z `SEARCH_LOCALES` (max 2 zapytania): dopiero gdy
/// `select_url` nie znajdzie dopasowania, ponawia zapytanie z kolejnym locale.
pub async fn resolve(id: &str, name: &str, kind: ArtKind, dir: &Path) -> Option<PathBuf> {
    match kind {
        ArtKind::Logo | ArtKind::Icon => return None,
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
    }
    app_name(id)?;
    let keywords = name.trim();
    if keywords.is_empty() {
        return None;
    }

    for locale in SEARCH_LOCALES {
        let Some(value) = search_elements(keywords, locale).await else {
            continue;
        };
        let Some(url) = select_url(&value, keywords, id, kind) else {
            log::debug!("[epic] brak pasującej grafiki dla \"{keywords}\" (locale {locale})");
            continue;
        };
        return crate::artwork::download_to(dir, kind, &url).await.ok();
    }
    log::debug!("[epic] brak pasującej grafiki dla \"{keywords}\" w żadnym locale");
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE_JSON: &str = r#"{
        "data": {
            "Catalog": {
                "searchStore": {
                    "elements": [
                        {
                            "title": "Panic Room 2: Hide and Seek",
                            "id": "aaa",
                            "namespace": "ns1",
                            "keyImages": [
                                {"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/wrong.png"}
                            ]
                        },
                        {
                            "title": "Panic Room: House of secrets",
                            "id": "bbb",
                            "namespace": "ns2",
                            "keyImages": [
                                {"type": "DieselStoreFrontWide", "url": "https://cdn1.epicgames.com/spt-assets/fallback.png"},
                                {"type": "OfferImageTall", "url": "https://cdn1.epicgames.com/spt-assets/tall.png"},
                                {"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/wide.png"},
                                {"type": "Thumbnail", "url": "https://cdn1.epicgames.com/spt-assets/thumb.png"},
                                {"type": "Video", "url": "https://cdn1.epicgames.com/spt-assets/video.mp4"}
                            ]
                        }
                    ]
                }
            }
        }
    }"#;

    #[test]
    fn app_name_parsuje_prefiks() {
        assert_eq!(app_name("epic:PanicRoom").as_deref(), Some("PanicRoom"));
        assert_eq!(app_name("EPIC:  Foo123  ").as_deref(), Some("Foo123"));
        assert_eq!(app_name("  epic:Bar  ").as_deref(), Some("Bar"));
        assert!(app_name("epic:").is_none());
        assert!(app_name("   ").is_none());
        assert!(app_name("").is_none());
    }

    #[test]
    fn normalizacja_tytulu() {
        assert_eq!(
            normalize_title("  Panic Room: House of secrets!!  "),
            "panic room house of secrets"
        );
        assert_eq!(normalize_title("LOTR™ — Gollum"), "lotr gollum");
        assert_eq!(normalize_title(""), "");
    }

    #[test]
    fn dopasowanie_tytulu_preferuje_rownosc() {
        let a = serde_json::json!({"title": "Panic Room 2"});
        let b = serde_json::json!({"title": "Panic Room"});
        let elements = [a.clone(), b.clone()];
        let chosen = best_match(&elements, "Panic Room", "").expect("dopasowanie");
        assert_eq!(chosen["title"], "Panic Room");
    }

    #[test]
    fn dopasowanie_tokenowe_okno_w_tytule() {
        let elements = [
            serde_json::json!({"title": "Zupełnie inna gra"}),
            serde_json::json!({"title": "Panic Room: House of secrets"}),
        ];
        let chosen = best_match(&elements, "Panic Room", "").expect("dopasowanie");
        assert_eq!(chosen["title"], "Panic Room: House of secrets");

        let elements = [
            serde_json::json!({"title": "The Great Panic Room Adventure"}),
        ];
        let chosen = best_match(&elements, "Panic Room", "").expect("okno tokenów");
        assert_eq!(chosen["title"], "The Great Panic Room Adventure");
    }

    #[test]
    fn dopasowanie_negatywne_brak_granic_slowa() {
        // „Moon” nie łapie „Moonlighter”.
        assert!(
            match_score(&normalize_title("Moon"), &normalize_title("Moonlighter")).is_none()
        );
        let elements = [serde_json::json!({"title": "Moonlighter"})];
        assert!(best_match(&elements, "Moon", "epic:Moon").is_none());

        // Szukane „Panic Room 2” nie łapie krótszego „Panic Room”.
        assert!(match_score(
            &normalize_title("Panic Room 2"),
            &normalize_title("Panic Room")
        )
        .is_none());
        let elements = [serde_json::json!({"title": "Panic Room"})];
        assert!(best_match(&elements, "Panic Room 2", "epic:PanicRoom2").is_none());
    }

    #[test]
    fn remis_preferuje_app_name() {
        let elements = [
            serde_json::json!({"title": "Panic Room: House of secrets"}),
            serde_json::json!({"title": "Panic Room: Deluxe"}),
        ];
        // Obie pozycje pasują oknem tokenów (ta sama ranga); app_name wskazuje drugą.
        let chosen = best_match(&elements, "Panic Room", "epic:PanicRoomDeluxe")
            .expect("dopasowanie z tie-breakiem");
        assert_eq!(chosen["title"], "Panic Room: Deluxe");

        // Bez pasującego app_name zostaje pierwszy element.
        let chosen = best_match(&elements, "Panic Room", "epic:InnyApp").expect("dopasowanie");
        assert_eq!(chosen["title"], "Panic Room: House of secrets");
    }

    #[test]
    fn app_name_wybiera_polska_gre_i_odrzuca_dlc() {
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "data": {"Catalog": {"searchStore": {"elements": [
                    {
                        "title": "Panic Room: House of secrets",
                        "keyImages": [{"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/house.png"}]
                    },
                    {
                        "title": "Bag with gold coins - Panic Room: Ghosts of the Past",
                        "keyImages": [{"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/dlc.png"}]
                    },
                    {
                        "title": "Panic Room: Ghosts of the Past",
                        "keyImages": [{"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/ghosts.png"}]
                    }
                ]}}}
            }"#,
        )
        .expect("JSON");
        let url = select_url(
            &value,
            "Panic Room Duchy Przeszłości",
            "epic:PanicRoomGhostsofthePast",
            ArtKind::Grid,
        )
        .expect("URL");
        assert_eq!(url, "https://cdn1.epicgames.com/spt-assets/ghosts.png");
    }

    #[test]
    fn polski_tytul_z_diakrytykami_dopasowuje_sie_do_szukanego() {
        assert_eq!(
            normalize_title("Panic Room: Duchy Przeszłości"),
            "panic room duchy przeszłości"
        );
        assert_eq!(
            normalize_title("Panic Room: Duchy Przeszłości"),
            normalize_title("Panic Room Duchy Przeszłości")
        );
        let value: serde_json::Value = serde_json::from_str(
            r#"{
                "data": {"Catalog": {"searchStore": {"elements": [
                    {
                        "title": "Bag with gold coins - Panic Room: Duchy Przeszłości",
                        "keyImages": [{"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/dlc-pl.png"}]
                    },
                    {
                        "title": "Panic Room: Duchy Przeszłości",
                        "keyImages": [{"type": "OfferImageWide", "url": "https://cdn1.epicgames.com/spt-assets/duchy.png"}]
                    }
                ]}}}
            }"#,
        )
        .expect("JSON");
        // Id z biblioteki to hex (nie AppName) — dopasowanie wyłącznie tokenowe.
        let url = select_url(
            &value,
            "Panic Room Duchy Przeszłości",
            "epic:626a7ac24e3949bd98c9cd01de9c9b17",
            ArtKind::Grid,
        )
        .expect("URL");
        assert_eq!(url, "https://cdn1.epicgames.com/spt-assets/duchy.png");
    }

    #[test]
    fn lista_lokale_en_us_przed_pl_pl() {
        assert_eq!(SEARCH_LOCALES, ["en-US", "pl-PL"]);
        let en = SEARCH_LOCALES.iter().position(|l| *l == "en-US");
        let pl = SEARCH_LOCALES.iter().position(|l| *l == "pl-PL");
        assert!(en.is_some() && pl.is_some() && en < pl);
    }

    #[test]
    fn app_name_bije_dopasowanie_tokenowe() {
        let elements = [
            serde_json::json!({"title": "Panic Room: House of secrets"}),
            serde_json::json!({"title": "Bag with gold coins - Panic Room: Ghosts of the Past"}),
            serde_json::json!({"title": "Panic Room: Ghosts of the Past"}),
        ];
        // „Panic Room” łapie tokenowo pozostałe elementy (score 1), ale równość
        // skompaktowanego app_name (score 4) wskazuje właściwą grę.
        let chosen = best_match(&elements, "Panic Room", "epic:PanicRoomGhostsofthePast")
            .expect("dopasowanie po app_name");
        assert_eq!(chosen["title"], "Panic Room: Ghosts of the Past");
    }

    #[test]
    fn brak_dopasowania_daje_none() {
        let elements = [
            serde_json::json!({"title": "Zupełnie inna gra"}),
            serde_json::json!({"title": "Another Title"}),
        ];
        assert!(best_match(&elements, "Panic Room", "").is_none());
        assert!(best_match(&elements, "   ", "").is_none());
        assert!(best_match(&[], "Panic Room", "").is_none());
    }

    #[test]
    fn wybor_offer_image_wide() {
        let value: serde_json::Value = serde_json::from_str(SAMPLE_JSON).expect("JSON");
        let url = select_url(&value, "House of secrets", "epic:PanicRoom", ArtKind::Grid)
            .expect("URL");
        assert_eq!(url, "https://cdn1.epicgames.com/spt-assets/wide.png");
        assert_eq!(
            select_url(&value, "House of secrets", "epic:PanicRoom", ArtKind::Hero).as_deref(),
            Some(url.as_str())
        );
        assert_eq!(
            select_url(&value, "House of secrets", "epic:PanicRoom", ArtKind::Header).as_deref(),
            Some(url.as_str())
        );
    }

    #[test]
    fn fallback_diesel_store_front_wide() {
        let value = serde_json::json!({
            "data": {"Catalog": {"searchStore": {"elements": [{
                "title": "Panic Room",
                "keyImages": [
                    {"type": "OfferImageTall", "url": "https://cdn1.epicgames.com/tall.png"},
                    {"type": "DieselStoreFrontWide", "url": "https://cdn1.epicgames.com/diesel.png"}
                ]
            }]}}}
        });
        assert_eq!(
            select_url(&value, "Panic Room", "epic:PanicRoom", ArtKind::Grid).as_deref(),
            Some("https://cdn1.epicgames.com/diesel.png")
        );
    }

    #[test]
    fn odrzuca_obcy_host_obrazu() {
        let value = serde_json::json!({
            "data": {"Catalog": {"searchStore": {"elements": [{
                "title": "Panic Room",
                "keyImages": [
                    {"type": "OfferImageWide", "url": "https://evil.example/wide.png"}
                ]
            }]}}}
        });
        assert!(select_url(&value, "Panic Room", "epic:PanicRoom", ArtKind::Grid).is_none());
    }

    #[test]
    fn resolve_logo_i_icon_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_epic_art_test");
        tauri::async_runtime::block_on(async {
            assert!(
                resolve("epic:PanicRoom", "Panic Room", ArtKind::Logo, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("epic:PanicRoom", "Panic Room", ArtKind::Icon, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("epic:", "Panic Room", ArtKind::Grid, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("epic:PanicRoom", "   ", ArtKind::Grid, &dir)
                    .await
                    .is_none()
            );
        });
    }

    #[test]
    fn parse_curl_output_zwraca_json_tylko_dla_200() {
        let ok = "{\"data\":{\"ok\":true}}\n200";
        let value = parse_curl_output(ok).expect("JSON dla 200");
        assert_eq!(value["data"]["ok"], true);

        // Body z wieloma liniami nie psuje podziału na ostatniej linii.
        let pretty = "{\n  \"a\": 1\n}\n200";
        assert_eq!(parse_curl_output(pretty).expect("JSON")["a"], 1);

        assert!(parse_curl_output("{\"error\":\"x\"}\n403").is_none());
        assert!(parse_curl_output("<html>challenge</html>\n503").is_none());
        assert!(parse_curl_output("<html>nie JSON</html>\n200").is_none());
        assert!(parse_curl_output("\n200").is_none());
        assert!(parse_curl_output("bez kodu statusu").is_none());
        assert!(parse_curl_output("").is_none());
    }

    #[test]
    fn deadline_passed_rozpoznaje_przekroczenie() {
        let start = std::time::Instant::now();
        let limit = std::time::Duration::from_secs(22);
        assert!(!deadline_passed(
            start,
            start + std::time::Duration::from_secs(21),
            limit
        ));
        assert!(deadline_passed(
            start,
            start + std::time::Duration::from_secs(22),
            limit
        ));
        assert!(deadline_passed(
            start,
            start + std::time::Duration::from_millis(22_001),
            limit
        ));
    }
}
