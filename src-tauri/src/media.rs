//! Wspólne helpery mediów dla modułów `covers` (okładki kafelków) i `artwork`
//! (grafiki biblioteki).
//!
//! Jedno źródło prawdy dla: User-Agenta pobrań (CDN Steam go wymaga), polityki
//! TTL cache (`cover_ttl_days`), rozpoznawania formatu po sygnaturze bajtów,
//! kodowania Base64 (data URL) oraz parsowania wymiarów obrazu z nagłówka —
//! bez dekodowania pikseli. Callerzy zachowują własne warunki brzegowe
//! (obsługa braku pliku, brak rozpoznania formatu), bo te różnią się między
//! modułami.

use std::path::Path;
use std::time::{Duration, SystemTime};

/// User-Agent wymagany przez CDN Steam (puste UA kończy się odrzuceniem).
pub(crate) const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64)";

/// Klucz w `widget_config.json` z TTL cache okładek w dniach.
pub(crate) const COVER_TTL_CONFIG_KEY: &str = "cover_ttl_days";

/// Domyślny TTL cache (dni), gdy klucz `cover_ttl_days` jest nieobecny,
/// nie jest liczbą albo ma wartość ujemną.
pub(crate) const DEFAULT_CACHE_MAX_AGE_DAYS: i64 = 30;

/// Konwersja wartości `cover_ttl_days` na TTL:
/// brak klucza / nie-liczba / wartość ujemna → 30 dni, `0` → `None` (bez
/// wygasania), wartość > 0 → tyle dni.
pub(crate) fn ttl_from_value(v: Option<&serde_json::Value>) -> Option<Duration> {
    match v.and_then(serde_json::Value::as_i64) {
        Some(0) => None,
        Some(days) if days > 0 => Some(Duration::from_secs(days.saturating_mul(86_400) as u64)),
        _ => Some(Duration::from_secs(
            DEFAULT_CACHE_MAX_AGE_DAYS.saturating_mul(86_400) as u64,
        )),
    }
}

/// TTL cache okładek odczytany z configu przy każdym wywołaniu (bez
/// cache'owania wartości — zmiana `cover_ttl_days` działa bez restartu).
/// `None` = wpisy nigdy nie wygasają.
pub(crate) fn cover_cache_max_age() -> Option<Duration> {
    ttl_from_value(crate::config::config_value(COVER_TTL_CONFIG_KEY).as_ref())
}

/// Czy plik istnieje i jest młodszy niż `max_age`?
pub(crate) fn is_fresh_within(path: &Path, max_age: Duration) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    let Ok(modified) = metadata.modified() else {
        return false;
    };
    let Ok(age) = SystemTime::now().duration_since(modified) else {
        return false;
    };
    age <= max_age
}

/// Koduje `data` do standardowego Base64 (alfabet RFC 4648, padding `=`).
///
/// Jedna implementacja dla `icons`, `covers` i `artwork` — bez nowej
/// zależności w `Cargo.toml` (data URL-e ikon, okładek i podglądów grafik).
pub(crate) fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        let n = ((b0 as u32) << 16) | ((b1 as u32) << 8) | (b2 as u32);

        out.push(TABLE[((n >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Wymiary obrazu (szerokość, wysokość) z nagłówka pliku, bez dekodowania
/// pikseli. Czyta pierwsze 64 KB (nagłówki wszystkich obsługiwanych formatów
/// mieszczą się w tym buforze).
///
/// Crate ma `image` wyłącznie z kodekiem PNG (`default-features = false`), więc
/// JPEG i WebP parsujemy ręcznie: JPEG po markerach SOF, PNG z `IHDR`, WebP
/// z nagłówka `VP8 `/`VP8L`/`VP8X`. BMP i ICO (`.ico` bywa w cache ikony oraz
/// w folderze gry) czytamy z nagłówka kontenera.
pub(crate) fn image_dimensions_file(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;

    let mut file = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 65_536];
    let read = file.read(&mut head).ok()?;
    head.truncate(read);

    image_dimensions(&head)
}

/// Wymiary obrazu z bajtów: PNG, JPEG, WebP, GIF, BMP, ICO. Wymiary zerowe
/// (uszkodzony nagłówek) traktowane jak brak rozpoznania.
pub(crate) fn image_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    png_dimensions(data)
        .or_else(|| jpeg_dimensions(data))
        .or_else(|| webp_dimensions(data))
        .or_else(|| gif_dimensions(data))
        .or_else(|| bmp_dimensions(data))
        .or_else(|| ico_dimensions(data))
        .filter(|(w, h)| *w > 0 && *h > 0)
}

/// GIF: sygnatura `GIF87a`/`GIF89a`, szerokość i wysokość little-endian na
/// bajtach 6–7 i 8–9. Wymiary zerowe traktowane jak uszkodzony nagłówek.
pub(crate) fn gif_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 10
        || &data[0..3] != b"GIF"
        || data[3] != b'8'
        || (data[4] != b'7' && data[4] != b'9')
        || data[5] != b'a'
    {
        return None;
    }
    let width = u16::from_le_bytes([data[6], data[7]]) as u32;
    let height = u16::from_le_bytes([data[8], data[9]]) as u32;
    if width == 0 || height == 0 {
        return None;
    }
    Some((width, height))
}

/// Sygnatura PNG: `\x89PNG\r\n\x1a\n`. Rozpoznanie typu po bajtach — bez
/// parsowania wymiarów (uszkodzony `IHDR` nadal jest PNG dla MIME data URL).
pub(crate) fn is_png(data: &[u8]) -> bool {
    const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    data.len() >= 8 && data[..8] == SIGNATURE
}

/// Sygnatura JPEG/JFIF: `FF D8 FF`.
pub(crate) fn is_jpeg(data: &[u8]) -> bool {
    data.len() >= 3 && data[..3] == [0xFF, 0xD8, 0xFF]
}

/// PNG: sygnatura + `IHDR` (szerokość/wysokość big-endian na 16 i 20 bajcie).
pub(crate) fn png_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 24 || !is_png(data) || &data[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(data[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(data[20..24].try_into().ok()?);
    Some((width, height))
}

/// JPEG: przejście po segmentach do pierwszego markera SOF (`0xC0`–`0xCF`
/// bez `0xC4`/`0xC8`/`0xCC`), gdzie wysokość i szerokość leżą na offsetach 5 i 7.
pub(crate) fn jpeg_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        // Markery bez długości: SOI, RSTn, TEM.
        if marker == 0xD8 || (0xD0..=0xD7).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        // SOS — dalej są już dane entropijne, SOF powinien być wcześniej.
        if marker == 0xDA {
            return None;
        }
        let length = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if length < 2 {
            return None;
        }
        let is_sof =
            (0xC0..=0xCF).contains(&marker) && marker != 0xC4 && marker != 0xC8 && marker != 0xCC;
        if is_sof {
            if i + 9 > data.len() {
                return None;
            }
            let height = u16::from_be_bytes([data[i + 5], data[i + 6]]) as u32;
            let width = u16::from_be_bytes([data[i + 7], data[i + 8]]) as u32;
            return Some((width, height));
        }
        i += 2 + length;
    }
    None
}

/// WebP: warianty `VP8 ` (stratny), `VP8L` (bezstratny) i `VP8X` (rozszerzony).
fn webp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 30 || &data[0..4] != b"RIFF" || &data[8..12] != b"WEBP" {
        return None;
    }
    let chunk = &data[12..16];
    if chunk == b"VP8 " {
        if data[23] != 0x9D || data[24] != 0x01 || data[25] != 0x2A {
            return None;
        }
        let width = u16::from_le_bytes([data[26], data[27]]) as u32 & 0x3FFF;
        let height = u16::from_le_bytes([data[28], data[29]]) as u32 & 0x3FFF;
        Some((width, height))
    } else if chunk == b"VP8L" {
        if data[20] != 0x2F {
            return None;
        }
        let bits = u32::from_le_bytes(data[21..25].try_into().ok()?);
        Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
    } else if chunk == b"VP8X" {
        let width = u32::from_le_bytes([data[24], data[25], data[26], 0]) + 1;
        let height = u32::from_le_bytes([data[27], data[28], data[29], 0]) + 1;
        Some((width, height))
    } else {
        None
    }
}

/// BMP: `BM` + `BITMAPINFOHEADER` (wysokość i szerokość jako `i32`; ujemna
/// wysokość = obraz zapisany od góry) albo stary `BITMAPCOREHEADER` (12 B, `u16`).
fn bmp_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 26 || &data[0..2] != b"BM" {
        return None;
    }
    let header_size = u32::from_le_bytes(data[14..18].try_into().ok()?);
    if header_size != 12 && header_size < 40 {
        return None;
    }
    if header_size == 12 {
        let width = u16::from_le_bytes(data[18..20].try_into().ok()?) as u32;
        let height = u16::from_le_bytes(data[20..22].try_into().ok()?) as u32;
        return Some((width, height));
    }
    let width = i32::from_le_bytes(data[18..22].try_into().ok()?);
    let height = i32::from_le_bytes(data[22..26].try_into().ok()?);
    Some((u32::try_from(width).ok()?, height.unsigned_abs()))
}

/// ICO: nagłówek `ICONDIR` + wpisy `ICONDIRENTRY`; 0 w polu rozmiaru oznacza
/// 256 px. Zwracamy największy wpis — pierwszy bywa 16 px i jest odrzucany
/// przez `LOCAL_ART_MIN_SIDE`, mimo że plik ma wariant 256 px.
fn ico_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 8 {
        return None;
    }
    let reserved = u16::from_le_bytes([data[0], data[1]]);
    let kind = u16::from_le_bytes([data[2], data[3]]);
    let count = u16::from_le_bytes([data[4], data[5]]);
    if reserved != 0 || kind != 1 || count == 0 {
        return None;
    }
    let side = |raw: u8| if raw == 0 { 256u32 } else { u32::from(raw) };
    let entries = count as usize;
    if data.len() < 6 + 16 * entries {
        return None;
    }
    let mut best = 0u32;
    for i in 0..entries {
        let e = &data[6 + 16 * i..6 + 16 * i + 2];
        best = best.max(side(e[0]).max(side(e[1])));
    }
    Some((best, best))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn days(n: u64) -> Duration {
        Duration::from_secs(n * 86_400)
    }

    #[test]
    fn ttl_from_value_positive_days() {
        assert_eq!(ttl_from_value(Some(&serde_json::json!(7))), Some(days(7)));
        assert_eq!(ttl_from_value(Some(&serde_json::json!(1))), Some(days(1)));
    }

    #[test]
    fn ttl_from_value_zero_means_no_expiry() {
        assert_eq!(ttl_from_value(Some(&serde_json::json!(0))), None);
    }

    #[test]
    fn ttl_from_value_missing_or_invalid_defaults_to_30_days() {
        assert_eq!(ttl_from_value(None), Some(days(30)));
        assert_eq!(
            ttl_from_value(Some(&serde_json::json!("abc"))),
            Some(days(30))
        );
        assert_eq!(ttl_from_value(Some(&serde_json::json!(-5))), Some(days(30)));
        assert_eq!(
            ttl_from_value(Some(&serde_json::json!({ "x": 1 }))),
            Some(days(30))
        );
    }

    #[test]
    fn is_fresh_within_rejects_missing_file() {
        assert!(!is_fresh_within(Path::new("nie-istnieje.jpg"), days(1)));
    }

    /// Buduje minimalny PNG (sygnatura + chunk IHDR) o zadanych wymiarach.
    fn build_png(width: u32, height: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        v.extend_from_slice(&13u32.to_be_bytes()); // długość IHDR
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&height.to_be_bytes());
        v.extend_from_slice(&[8, 2, 0, 0, 0]); // głębia 8 b, kolor RGB, reszta 0
        v
    }

    /// Buduje minimalny JPEG (SOI + APP0 + SOF0 + EOI) o zadanych wymiarach.
    fn build_jpeg(width: u16, height: u16) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&[0xFF, 0xD8]); // SOI
        v.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]); // APP0, długość 16
        v.extend_from_slice(b"JFIF\0");
        v.extend_from_slice(&[0x01, 0x01, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00]);
        v.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]); // SOF0, długość 17, precyzja 8
        v.extend_from_slice(&height.to_be_bytes());
        v.extend_from_slice(&width.to_be_bytes());
        v.extend_from_slice(&[0x03]); // 3 składowe
        v.extend_from_slice(&[0x01, 0x11, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
        v.extend_from_slice(&[0xFF, 0xD9]); // EOI
        v
    }

    #[test]
    fn png_dimensions_600x900_portrait() {
        assert_eq!(png_dimensions(&build_png(600, 900)), Some((600, 900)));
    }

    #[test]
    fn jpeg_dimensions_460x215_landscape() {
        assert_eq!(jpeg_dimensions(&build_jpeg(460, 215)), Some((460, 215)));
    }

    #[test]
    fn image_dimensions_empty_and_garbage_none() {
        assert_eq!(image_dimensions(&[]), None);
        assert_eq!(image_dimensions(&[0x00, 0x01, 0x02, 0x03]), None);
    }

    #[test]
    fn gif_dimensions_920x430_i_obciety_naglowek() {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&920u16.to_le_bytes());
        gif.extend_from_slice(&430u16.to_le_bytes());
        assert_eq!(gif_dimensions(&gif), Some((920, 430)));
        assert_eq!(image_dimensions(&gif), Some((920, 430)));

        let mut gif87 = b"GIF87a".to_vec();
        gif87.extend_from_slice(&600u16.to_le_bytes());
        gif87.extend_from_slice(&900u16.to_le_bytes());
        assert_eq!(gif_dimensions(&gif87), Some((600, 900)));

        // Nagłówek ucięty przed wysokością — brak paniki, None.
        assert_eq!(gif_dimensions(&gif[..9]), None);
        assert_eq!(image_dimensions(&gif[..9]), None);
        // Zera w wymiarach = uszkodzony nagłówek.
        assert_eq!(gif_dimensions(b"GIF89a\x00\x00\x00\x00"), None);
    }

    #[test]
    fn png_truncated_returns_none() {
        // Poprawna sygnatura PNG, ale ucięte dane IHDR — brak paniki, None.
        let bytes = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00];
        assert_eq!(png_dimensions(&bytes), None);
        assert_eq!(image_dimensions(&bytes), None);
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("finallauncher_media_{}", std::process::id()))
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("katalog testowy mediów");
        dir
    }

    #[test]
    fn wymiary_bmp_i_ico_czytane_z_naglowka() {
        let dir = temp_dir("bmp_ico");

        // BITMAPINFOHEADER: 40 B, szerokość 600, wysokość 900.
        let mut bmp = b"BM".to_vec();
        bmp.extend_from_slice(&[0u8; 12]);
        bmp.extend_from_slice(&40u32.to_le_bytes());
        bmp.extend_from_slice(&600i32.to_le_bytes());
        bmp.extend_from_slice(&900i32.to_le_bytes());
        bmp.extend_from_slice(&[0u8; 8]);
        let bmp_path = dir.join("cover.bmp");
        std::fs::write(&bmp_path, &bmp).unwrap();
        assert_eq!(image_dimensions_file(&bmp_path), Some((600, 900)));

        // ICO: ICONDIR + jeden 16-bajtowy wpis 32×32 (reszta pól zerowa).
        let mut ico = Vec::new();
        ico.extend_from_slice(&0u16.to_le_bytes());
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&[32, 32, 0, 0]);
        ico.extend_from_slice(&[0u8; 12]);
        let ico_path = dir.join("game.ico");
        std::fs::write(&ico_path, &ico).unwrap();
        assert_eq!(image_dimensions_file(&ico_path), Some((32, 32)));

        // 0 w polu rozmiaru = 256 px (standard ICO).
        ico[6] = 0;
        ico[7] = 0;
        std::fs::write(&ico_path, &ico).unwrap();
        assert_eq!(image_dimensions_file(&ico_path), Some((256, 256)));
    }

    #[test]
    fn bmp_dimensions_rejects_invalid_header_size() {
        let bmp_with_header = |header_size: u32, width: &[u8], height: &[u8]| {
            let mut bmp = b"BM".to_vec();
            bmp.extend_from_slice(&[0u8; 12]);
            bmp.extend_from_slice(&header_size.to_le_bytes());
            bmp.extend_from_slice(width);
            bmp.extend_from_slice(height);
            bmp.extend_from_slice(&[0u8; 8]);
            bmp
        };

        assert_eq!(
            bmp_dimensions(&bmp_with_header(
                8,
                &600i32.to_le_bytes(),
                &900i32.to_le_bytes()
            )),
            None,
            "8 B nie jest nagłówkiem BMP (ani core, ani info)"
        );
        assert_eq!(
            bmp_dimensions(&bmp_with_header(
                12,
                &600u16.to_le_bytes(),
                &900u16.to_le_bytes()
            )),
            Some((600, 900)),
            "BITMAPCOREHEADER: wymiary jako u16"
        );
        assert_eq!(
            bmp_dimensions(&bmp_with_header(
                40,
                &600i32.to_le_bytes(),
                &900i32.to_le_bytes()
            )),
            Some((600, 900)),
            "BITMAPINFOHEADER: wymiary jako i32"
        );
    }

    #[test]
    fn ico_dimensions_reports_largest_entry() {
        let mut ico = Vec::new();
        ico.extend_from_slice(&0u16.to_le_bytes());
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&2u16.to_le_bytes());
        // Pierwszy wpis 16 px, drugi 256 px (0 w polu rozmiaru).
        ico.extend_from_slice(&[16, 16, 0, 0]);
        ico.extend_from_slice(&[0u8; 12]);
        ico.extend_from_slice(&[0, 0, 0, 0]);
        ico.extend_from_slice(&[0u8; 12]);

        assert_eq!(
            ico_dimensions(&ico),
            Some((256, 256)),
            "pierwszy wpis 16 px nie może przesłaniać wariantu 256 px"
        );
    }
}
