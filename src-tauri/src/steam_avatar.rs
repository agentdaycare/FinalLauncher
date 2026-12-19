//! Awatary kont Steam — wyłącznie z **lokalnego** cache Steama, bez sieci.
//!
//! Steam trzyma pobrane awatary w `<instalacja>/config/avatarcache/`, a pliki
//! nazywa wprost SteamID64 konta (`76561190000000001.png`) — nazwa pliku jest
//! więc jedynym i wystarczającym mapowaniem, bez żadnego hasha czy indeksu.
//! `loginusers.vdf` nie zawiera pola awatara, dlatego nie da się (i nie trzeba)
//! mapować przez VDF.
//!
//! Brak pliku nie jest błędem: frontend rysuje wtedy inicjał persony.

use std::path::{Path, PathBuf};

use crate::launchers::steam;

/// Podkatalog instalacji Steam z cache awatarów.
const AVATAR_SUBDIR: [&str; 2] = ["config", "avatarcache"];

/// Możliwe rozszerzenia pliku awatara (kolejność = priorytet przy kolizji).
const AVATAR_EXTS: [&str; 3] = ["png", "jpg", "jpeg"];

/// Waliduje SteamID64: dokładnie 17 cyfr.
///
/// Walidacja jest też barierą path-traversal: `steam_id64` przychodzi z
/// frontendu, więc separatorem ani `..` nie może wyjść poza `avatarcache`.
fn is_valid_steam_id64(s: &str) -> bool {
    s.len() == 17 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Rozpoznaje typ obrazu po sygnaturze pliku (rozszerzenie bywa mylące).
///
/// Zwraca wyłącznie formaty obsługiwane przez przeglądarkę w `data:` URL;
/// cokolwiek innego (albo plik pusty/uszkodzony) → `None`.
fn image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else {
        None
    }
}

/// Katalog cache awatarów dla danej instalacji Steam.
fn avatar_dir(steam_root: &Path) -> PathBuf {
    AVATAR_SUBDIR
        .iter()
        .fold(steam_root.to_path_buf(), |dir, seg| dir.join(seg))
}

/// Czyta awatar z cache i zwraca go jako `data:` URL albo `None`.
///
/// Rozdzielone od [`steam_avatar`], żeby dało się testować bez Steama na dysku.
pub fn avatar_data_url(steam_root: &Path, steam_id64: &str) -> Option<String> {
    if !is_valid_steam_id64(steam_id64) {
        return None;
    }
    let dir = avatar_dir(steam_root);
    for ext in AVATAR_EXTS {
        let path = dir.join(format!("{steam_id64}.{ext}"));
        // Brak pliku / brak dostępu to normalna sytuacja — próbujemy kolejne
        // rozszerzenie i ostatecznie zwracamy `None`, nie błąd.
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        if let Some(mime) = image_mime(&bytes) {
            return Some(format!(
                "data:{mime};base64,{}",
                crate::media::base64_encode(&bytes)
            ));
        }
    }
    None
}

/// Komenda Tauri: awatar konta Steam jako `data:` URL z lokalnego cache.
///
/// `Ok(None)` gdy Steam nie istnieje, plik nie jest zapisany lokalnie, jest
/// nieczytelny albo nie jest PNG/JPEG — awatar jest opcjonalny, więc to nie
/// błąd (frontend pokazuje inicjał). `Err` zarezerwowane na przyszłość.
#[tauri::command]
pub fn steam_avatar(steam_id64: String) -> Result<Option<String>, String> {
    let Some(steam_root) = steam::detect_steam_path() else {
        return Ok(None);
    };
    Ok(avatar_data_url(&steam_root, &steam_id64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const PNG_HEAD: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    const JPEG_HEAD: [u8; 3] = [0xFF, 0xD8, 0xFF];

    fn temp_root(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!(
            "fl_steam_avatar_{}_{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(avatar_dir(&base)).expect("katalog awatarów");
        base
    }

    #[test]
    fn mime_recognizes_header_not_extension() {
        let mut png = PNG_HEAD.to_vec();
        png.extend_from_slice(b"rest");
        assert_eq!(image_mime(&png), Some("image/png"));

        let mut jpeg = JPEG_HEAD.to_vec();
        jpeg.extend_from_slice(b"rest");
        assert_eq!(image_mime(&jpeg), Some("image/jpeg"));

        assert_eq!(image_mime(b""), None);
        assert_eq!(image_mime(b"<html>nie obraz</html>"), None);
    }

    #[test]
    fn missing_file_returns_none() {
        let root = temp_root("missing");
        assert!(avatar_data_url(&root, "76561190000000001").is_none());
    }

    #[test]
    fn png_file_becomes_data_url() {
        let root = temp_root("png");
        let mut bytes = PNG_HEAD.to_vec();
        bytes.extend_from_slice(b"payload");
        fs::write(avatar_dir(&root).join("76561190000000001.png"), &bytes).expect("zapis png");

        let url = avatar_data_url(&root, "76561190000000001").expect("awatar znaleziony");
        let expected = format!("data:image/png;base64,{}", crate::media::base64_encode(&bytes));
        assert_eq!(url, expected);
    }

    #[test]
    fn jpeg_content_in_png_file_is_served_as_jpeg() {
        let root = temp_root("jpeg");
        let mut bytes = JPEG_HEAD.to_vec();
        bytes.extend_from_slice(b"payload");
        fs::write(avatar_dir(&root).join("76561190000000002.png"), &bytes).expect("zapis jpeg");

        let url = avatar_data_url(&root, "76561190000000002").expect("awatar znaleziony");
        assert!(url.starts_with("data:image/jpeg;base64,"), "{url}");
    }

    #[test]
    fn garbage_file_returns_none() {
        let root = temp_root("garbage");
        fs::write(avatar_dir(&root).join("76561190000000003.png"), b"nie obraz")
            .expect("zapis smieci");
        assert!(avatar_data_url(&root, "76561190000000003").is_none());
    }

    #[test]
    fn invalid_ids_are_rejected_without_touching_disk() {
        let root = temp_root("invalid");
        // Za krótkie, niecyfrowe, path-traversal i próba wyjścia z katalogu.
        for id in [
            "7656119802763831",
            "76561190000000001 ",
            "../7656119802763831",
            "..\\..\\76561198027638",
            "76561190000000001/../x",
            "",
        ] {
            assert!(avatar_data_url(&root, id).is_none(), "id={id:?}");
        }
    }
}
