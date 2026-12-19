//! Ekstrakcja ikon z plików `.exe` do PNG (z cache w `%LOCALAPPDATA%`).
//!
//! Moduł jest podpięty w `lib.rs` (`pub mod icons;` w linii 8, komenda
//! `get_game_icon` w linii 39, użycie w 454 i 457) oraz w `artwork.rs`.
//!
//! Ograniczenia:
//! - Obsługiwane są wyłącznie ikony kolorowe 32 bpp (`hbmColor`). Ikony
//!   monochromatyczne (`hbmColor == NULL`) zwracają błąd.
//! - `SHGetFileInfoW` z `SHGFI_LARGEICON` zwraca ikonę o rozmiarze systemowym
//!   (zwykle 32×32, na ekranach HiDPI często 48×48). Parametr `size` jest
//!   używany jedynie do zaokrąglenia i jako klucz cache — nie skalujemy wyniku.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::mem::size_of;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

use crate::error::AppError;
use image::RgbaImage;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
};
use windows_sys::Win32::UI::Shell::{
    ExtractIconExW, SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};

/// Dostępne rozmiary, do których zaokrąglany jest żądany `size`.
const ICON_SIZES: [u32; 4] = [16, 32, 48, 256];

/// Serializuje `SHGetFileInfoW` w obrębie procesu.
///
/// Powłoka/loader trzymają wspólny enumerator zasobów, więc równoległe
/// wywołania z kilku wątków (`spawn_blocking`, jedno `invoke` na launcher)
/// przerywają enumerację: `ret == 0`, `GetLastError` = 15106
/// (`ERROR_RESOURCE_ENUM_USER_STOP`). Z 5 równoległych ekstrakcji kończy się
/// wtedy jedna, losowo — dokładnie jeden plik w cache. Inicjalizacja COM tego
/// nie zmienia (zmierzone: sam `CoInitializeEx` → nadal 4/5 błędów), a mutex
/// sprowadza dostęp do jednego wątku naraz i daje 5/5 `Ok`.
static ICON_LOCK: Mutex<()> = Mutex::new(());

/// Klucz memoizacji ekstrakcji ikony: ścieżka EXE małymi literami (Windows nie
/// rozróżnia wielkości liter) + rozmiar po [`round_size`] (klucz cache na dysku).
#[derive(Clone, PartialEq, Eq, Hash)]
struct IconMemoKey {
    exe_path: String,
    size: u32,
}

/// Tożsamość pliku EXE — zmiana `mtime` lub rozmiaru unieważnia wpis memo,
/// więc podmieniony plik gry nie serwuje starej ikony.
#[derive(Clone, Copy, PartialEq, Eq)]
struct IconIdentity {
    /// `mtime` w nanosekundach od epoki UNIX; `None`, gdy system go nie podał.
    modified: Option<u128>,
    /// Rozmiar pliku w bajtach.
    len: u64,
}

impl IconIdentity {
    fn from_metadata(metadata: &std::fs::Metadata) -> Self {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos());
        Self {
            modified,
            len: metadata.len(),
        }
    }
}

/// Górny limit wpisów memo (data URL 256×256 to dziesiątki kB). Po przekroczeniu
/// usuwamy najstarszy wpis (FIFO wg kolejności zapisu), a nie całość — hot ikony
/// zostają w pamięci, a pamięć nie rośnie bez końca.
const ICON_MEMO_MAX_ENTRIES: usize = 192;

/// Rosnący licznik kolejności zapisu wpisów memo (najstarszy = najmniejszy).
static ICON_MEMO_SEQ: AtomicU64 = AtomicU64::new(0);

/// Memo wyników ekstrakcji: klucz → (tożsamość EXE, data URL, numer kolejności).
fn icon_memo_cell() -> &'static Mutex<HashMap<IconMemoKey, (IconIdentity, String, u64)>> {
    static CELL: OnceLock<Mutex<HashMap<IconMemoKey, (IconIdentity, String, u64)>>> =
        OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Trafienie w memo — wyłącznie dla niezmienionego pliku EXE.
fn icon_memo_get(key: &IconMemoKey, identity: IconIdentity) -> Option<String> {
    let cell = icon_memo_cell().lock().ok()?;
    let (stored, data_url, _seq) = cell.get(key)?;
    (*stored == identity).then(|| data_url.clone())
}

/// Zapisuje wynik pozytywny w memo.
///
/// Wynik negatywny nie jest cache'owany: chwilowy błąd `SHGetFileInfoW`
/// (np. przerwana enumeracja zasobów) nie może blokować ikony do końca procesu.
fn icon_memo_store(key: IconMemoKey, identity: IconIdentity, data_url: &str) {
    let Ok(mut cell) = icon_memo_cell().lock() else {
        return;
    };
    if !cell.contains_key(&key) && cell.len() >= ICON_MEMO_MAX_ENTRIES {
        if let Some(oldest) = cell
            .iter()
            .min_by_key(|(_, (_, _, seq))| *seq)
            .map(|(k, _)| k.clone())
        {
            cell.remove(&oldest);
        }
    }
    let seq = ICON_MEMO_SEQ.fetch_add(1, Ordering::Relaxed);
    cell.insert(key, (identity, data_url.to_string(), seq));
}

/// Wyodrębnia ikonę z pliku `.exe` i zwraca data URL PNG (cache):
/// `data:image/png;base64,<base64>`. Nie zwraca ścieżki do pliku.
pub fn extract_exe_icon(exe_path: &str, size: u32) -> Result<String, AppError> {
    let path = Path::new(exe_path);

    let metadata = match path.metadata() {
        Ok(metadata) if metadata.is_file() => metadata,
        _ => {
            return Err(AppError::Msg(format!(
                "Plik ikony nie istnieje: {exe_path}"
            )))
        }
    };
    let is_exe = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe {
        return Err(AppError::Msg(format!(
            "Plik nie jest wykonywalnym .exe: {exe_path}"
        )));
    }

    let size = round_size(size);
    let key = IconMemoKey {
        exe_path: exe_path.to_lowercase(),
        size,
    };
    let identity = IconIdentity::from_metadata(&metadata);

    // Memo w pamięci — kolejny skan tej samej gry nie czyta nawet pliku PNG.
    if let Some(data_url) = icon_memo_get(&key, identity) {
        return Ok(data_url);
    }

    let cache_file = cache_path(exe_path, size);

    // Trafienie w cache — nie wywołujemy WinAPI. Wpis starszy niż sam EXE
    // (podmieniony plik gry) jest ignorowany i nadpisywany poniżej.
    if cache_file.is_file() && cache_png_is_current(&cache_file, metadata.modified().ok()) {
        let data_url = data_url_from_png(&cache_file)?;
        icon_memo_store(key, identity, &data_url);
        return Ok(data_url);
    }

    let png = render_icon(exe_path)?;

    let bytes = crate::artwork::encode_png(&png)
        .map_err(|e| AppError::Msg(format!("Nie udało się zakodować PNG: {e}")))?;
    crate::artwork::write_bytes_atomic(&cache_file, &bytes).map_err(AppError::Msg)?;

    let data_url = data_url_from_png(&cache_file)?;
    icon_memo_store(key, identity, &data_url);
    Ok(data_url)
}

/// Czy PNG z cache jest co najmniej tak nowy jak plik EXE?
///
/// Podmieniony EXE ma nowszy `mtime`, więc stara ikona nie może wracać z dysku.
/// Brak `mtime` EXE → zachowujemy poprzednie zachowanie (cache bezwarunkowo).
fn cache_png_is_current(cache_file: &Path, exe_modified: Option<SystemTime>) -> bool {
    let Some(exe_modified) = exe_modified else {
        return true;
    };
    match std::fs::metadata(cache_file).and_then(|m| m.modified()) {
        Ok(png_modified) => png_modified >= exe_modified,
        Err(_) => false,
    }
}


/// Wczytuje plik PNG z cache i zwraca go jako data URL (`data:image/png;base64,...`).
fn data_url_from_png(cache_file: &Path) -> Result<String, AppError> {
    let bytes = std::fs::read(cache_file)
        .map_err(|e| AppError::Msg(format!("Nie udało się odczytać PNG z cache: {e}")))?;
    Ok(format!("data:image/png;base64,{}", base64_encode(&bytes)))
}

/// Koduje `data` do standardowego Base64 (alfabet RFC 4648, padding `=`).
///
/// Implementacja mieszka w [`crate::media::base64_encode`] (wspólna z
/// `covers` i `artwork`); re-export utrzymuje dotychczasowe ścieżki wywołań.
pub(crate) use crate::media::base64_encode;

/// Normalizuje tekst do porównań: małe litery, wyłącznie znaki `[a-z0-9]`.
fn normalize(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Szuka gotowej ikony gry w lokalnym cache `cache_icons/` w katalogu danych
/// aplikacji (`%LOCALAPPDATA%\FinalLauncher\cache_icons`, patrz
/// [`crate::config::data_dir`]) i zwraca data URL PNG
/// (`data:image/png;base64,...`).
///
/// Dopasowanie po nazwie pliku (bez rozszerzenia): znormalizowana nazwa musi
/// zawierać znormalizowaną platformę oraz znormalizowaną nazwę gry. Preferuje
/// pliki `_v8` (wyższa jakość). Zwraca `None`, gdy brak dopasowania.
pub fn icon_from_cache(platform: &str, name: &str) -> Option<String> {
    let dir = crate::config::data_dir().join("cache_icons");
    let entries = std::fs::read_dir(&dir).ok()?;

    let norm_platform = normalize(platform);
    let norm_name = normalize(name);
    if norm_platform.is_empty() || norm_name.is_empty() {
        return None;
    }

    let mut best: Option<(PathBuf, bool)> = None;
    for entry in entries.flatten() {
        let path = entry.path();
        let is_png = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("png"))
            .unwrap_or(false);
        if !is_png {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let norm_file = normalize(stem);
        if !norm_file.contains(&norm_platform) || !norm_file.contains(&norm_name) {
            continue;
        }
        let is_v8 = stem.to_ascii_lowercase().ends_with("_v8");
        match &best {
            None => best = Some((path, is_v8)),
            Some((_, prev_v8)) => {
                if is_v8 && !prev_v8 {
                    best = Some((path, is_v8));
                }
            }
        }
    }

    let (path, _) = best?;
    let bytes = std::fs::read(&path).ok()?;
    Some(format!("data:image/png;base64,{}", base64_encode(&bytes)))
}

/// Zaokrągla `size` do najbliższej wartości z `ICON_SIZES` (remisy → mniejsza).
fn round_size(size: u32) -> u32 {
    ICON_SIZES
        .into_iter()
        .min_by_key(|&s| s.abs_diff(size))
        .unwrap_or(256)
}

/// Ścieżka pliku cache: `<data_dir>\icon_cache\<hash>.png`
/// (`data_dir` = [`crate::config::data_dir`], domyślnie `%LOCALAPPDATA%\FinalLauncher`).
fn cache_path(exe_path: &str, size: u32) -> PathBuf {
    let mut hasher = DefaultHasher::new();
    exe_path.to_lowercase().hash(&mut hasher);
    size.hash(&mut hasher);
    let hash = hasher.finish();

    crate::config::data_dir()
        .join("icon_cache")
        .join(format!("{hash:016x}.png"))
}

/// Ekstrakcja bitmapy ikony z `.exe` do `RgbaImage` (BGRA → RGBA).
///
/// `pub(crate)`: reużywane przez `artwork::resolve_art` (kaskada grafiki),
/// bez zmiany zachowania komendy `get_game_icon`.
pub(crate) fn render_icon(exe_path: &str) -> Result<RgbaImage, AppError> {
    // Enumerator zasobów powłoki nie jest współdzielony bezpiecznie między
    // wątkami — serializacja jest warunkiem poprawności (patrz `ICON_LOCK`).
    let _lock = ICON_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    // Powłoka Windows (`SHGetFileInfoW`) nie akceptuje ścieżek z ukośnikami `/`
    // — rejestr zwraca je np. dla Steam (`C:\Steam\`) i Epic
    // (`C:/EpicGames/…`). Normalizacja do `\` jest wymagana, inaczej zwraca 0
    // (kod Win32 1008). Ścieżki już z `\` pozostają bez zmian.
    let exe_path = exe_path.replace('/', "\\");
    let wide: Vec<u16> = exe_path.encode_utf16().chain(std::iter::once(0)).collect();

    let mut sfi = SHFILEINFOW::default();
    let ret = unsafe {
        SHGetFileInfoW(
            wide.as_ptr(),
            0,
            &mut sfi,
            size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ret == 0 || sfi.hIcon.is_null() {
        return Err(win32_error("SHGetFileInfoW"));
    }
    let _icon = IconGuard(sfi.hIcon);

    hicon_to_rgba(sfi.hIcon)
}

/// Ekstrakcja ikony o wskazanym indeksie zasobu z `.exe`/`.dll`.
///
/// `index == None` → zachowanie [`render_icon`] (główna ikona pliku, bez zmiany).
/// `Some(i)` → konkretny zasób ikony przez `ExtractIconExW`; ujemne `i` oznacza
/// identyfikator zasobu (semantyka Windows). Brak zasobu to błąd — fallback do
/// ikony domyślnej wykonuje wołający (`artwork::load_display_icon`).
pub(crate) fn render_icon_indexed(path: &str, index: Option<i32>) -> Result<RgbaImage, AppError> {
    let Some(index) = index else {
        return render_icon(path);
    };

    // `ExtractIconExW` korzysta z tego samego enumeratora zasobów co
    // `SHGetFileInfoW` — serializacja przez `ICON_LOCK` obowiązuje tak samo.
    let _lock = ICON_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let path = path.replace('/', "\\");
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();

    let mut large: HICON = std::ptr::null_mut();
    let count = unsafe {
        ExtractIconExW(
            wide.as_ptr(),
            index,
            &mut large,
            std::ptr::null_mut(),
            1,
        )
    };
    // Brak zasobu: `0`, a dla nieistniejącego pliku `0xFFFF_FFFF` z pustym
    // uchwytem — oba przypadki muszą kończyć się błędem, nie pustą ikoną.
    if count == 0 || large.is_null() {
        return Err(win32_error("ExtractIconExW"));
    }
    let _icon = IconGuard(large);

    hicon_to_rgba(large)
}

/// Konwersja `HICON` do `RgbaImage` (BGRA → RGBA, alfa z maski, gdy bitmapa
/// kolorowa nie ma kanału alfa). Nie niszczy `hicon` — właścicielem pozostaje
/// wołający.
fn hicon_to_rgba(hicon: HICON) -> Result<RgbaImage, AppError> {
    let mut ii = ICONINFO::default();
    if unsafe { GetIconInfo(hicon, &mut ii) } == 0 {
        return Err(win32_error("GetIconInfo"));
    }
    let _mask = BitmapGuard(ii.hbmMask);
    let _color = BitmapGuard(ii.hbmColor);

    if ii.hbmColor.is_null() {
        return Err(AppError::Msg(
            "Ikona jest monochromatyczna (brak bitmapy kolorowej) — nieobsługiwane".to_string(),
        ));
    }

    let mut bmp = BITMAP::default();
    let got = unsafe {
        GetObjectW(
            ii.hbmColor,
            size_of::<BITMAP>() as i32,
            &mut bmp as *mut BITMAP as *mut _,
        )
    };
    if got == 0 {
        return Err(win32_error("GetObjectW"));
    }
    if bmp.bmBitsPixel != 32 {
        return Err(AppError::Msg(format!(
            "Nieobsługiwana głębia kolorów ikony: {} bpp",
            bmp.bmBitsPixel
        )));
    }
    if bmp.bmWidth <= 0 || bmp.bmHeight <= 0 {
        return Err(AppError::Msg("Nieprawidłowe wymiary ikony".to_string()));
    }
    let width = bmp.bmWidth as u32;
    let height = bmp.bmHeight as u32;

    let hdc = unsafe { GetDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return Err(win32_error("GetDC"));
    }
    let _dc = DcGuard(hdc);

    // Kolorowa bitmapa 32 bpp, top-down (ujemna wysokość) → BGRA.
    let mut color_buf = vec![0u8; (width * height * 4) as usize];
    let mut color_info = bitmap_info_32(width, height);
    let lines = unsafe {
        GetDIBits(
            hdc,
            ii.hbmColor,
            0,
            height,
            color_buf.as_mut_ptr() as *mut _,
            &mut color_info,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(win32_error("GetDIBits"));
    }

    // Alfa kanału 32 bpp jest poprawna tylko, gdy choć jeden piksel ma alfa ≠ 0.
    let has_alpha = color_buf.as_chunks::<4>().0.iter().any(|px| px[3] != 0);

    // Gdy brak alfy: alfa z maski monochromatycznej (bit 1 = przezroczysty).
    let mask_alphas = if has_alpha {
        Vec::new()
    } else {
        read_mask_alphas(hdc, ii.hbmMask, width, height)?
    };

    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for (i, (dst, src)) in rgba
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(color_buf.as_chunks::<4>().0.iter())
        .enumerate()
    {
        dst[0] = src[2]; // R
        dst[1] = src[1]; // G
        dst[2] = src[0]; // B
        dst[3] = if has_alpha { src[3] } else { mask_alphas[i] };
    }

    RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| AppError::Msg("Nie udało się zbudować obrazu PNG".to_string()))
}

/// Buduje `BITMAPINFO` dla 32 bpp `BI_RGB`, top-down (ujemna wysokość).
fn bitmap_info_32(width: u32, height: u32) -> BITMAPINFO {
    BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Odczytuje maskę monochromatyczną jako alfy pikseli.
///
/// Maska 1 bpp jest rozwijana przez `GetDIBits` do 32 bpp: bit 1 → biały
/// (255), bit 0 → czarny (0). W masce AND ikony biały oznacza przezroczysty
/// (alfa 0), a czarny — kryjący (alfa 255).
fn read_mask_alphas(
    hdc: HDC,
    hbm_mask: HBITMAP,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, AppError> {
    if hbm_mask.is_null() {
        return Ok(vec![255u8; (width * height) as usize]);
    }

    let mut info = bitmap_info_32(width, height);
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbm_mask,
            0,
            height,
            buf.as_mut_ptr() as *mut _,
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(win32_error("GetDIBits (maska)"));
    }

    Ok(buf
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| if px[0] != 0 { 0 } else { 255 })
        .collect())
}

/// Błąd Win32 z kodem `GetLastError`.
fn win32_error(op: &str) -> AppError {
    let code = unsafe { GetLastError() };
    AppError::Msg(format!("{op} nie powiodło się (kod Win32: {code})"))
}

/// RAII: niszczy ikonę z `SHGetFileInfoW`.
struct IconGuard(HICON);
impl Drop for IconGuard {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

/// RAII: usuwa bitmapę (maskę lub kolor) z `GetIconInfo`.
struct BitmapGuard(HBITMAP);
impl Drop for BitmapGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }
}

/// RAII: zwalnia DC z `GetDC`.
struct DcGuard(HDC);
impl Drop for DcGuard {
    fn drop(&mut self) {
        unsafe {
            ReleaseDC(std::ptr::null_mut(), self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{base64_encode, icon_from_cache};

    #[test]
    fn base64_standard_vectors() {
        assert_eq!(base64_encode(b"Man"), "TWFu");
        assert_eq!(base64_encode(b"Ma"), "TWE=");
        assert_eq!(base64_encode(b"M"), "TQ==");
    }

    /// Memo ikon musi unieważniać się przy zmianie `mtime` lub rozmiaru EXE,
    /// inaczej podmieniony plik gry serwowałby starą ikonę.
    #[test]
    fn icon_memo_is_invalidated_by_exe_identity_change() {
        use super::{icon_memo_get, icon_memo_store, IconIdentity, IconMemoKey};

        let key = IconMemoKey {
            exe_path: "c:\\test\\memo\\unikalna_nazwa_testowa.exe".to_string(),
            size: 48,
        };
        let original = IconIdentity {
            modified: Some(1_000),
            len: 10,
        };
        icon_memo_store(key.clone(), original, "data:image/png;base64,AA==");
        assert_eq!(
            icon_memo_get(&key, original).as_deref(),
            Some("data:image/png;base64,AA==")
        );

        let touched = IconIdentity {
            modified: Some(2_000),
            len: 10,
        };
        assert!(icon_memo_get(&key, touched).is_none(), "zmiana mtime");

        let resized = IconIdentity {
            modified: Some(1_000),
            len: 11,
        };
        assert!(icon_memo_get(&key, resized).is_none(), "zmiana rozmiaru");
    }

    #[test]
    fn fortnite_icon_falls_back_to_cache_icons() {
        const FIXTURE: &str = "epic_fortnite_v8_tester.png";

        /// Usuwa katalog tymczasowy testu po zakończeniu (także przy panice).
        struct TempRoot(std::path::PathBuf);
        impl Drop for TempRoot {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        // `icon_from_cache` czyta `cache_icons/` w katalogu danych aplikacji;
        // izolujemy go na czas testu, żeby nie zależeć od globalnego
        // `FINALLAUNCHER_DATA_DIR` ustawianego przez inne testy.
        let root = std::env::temp_dir().join(format!(
            "finallauncher-test-icons-fortnite-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("katalog tymczasowy testu");
        let _root = TempRoot(root.clone());

        crate::config::with_data_dir(&root, || {
            let dir = root.join("cache_icons");
            std::fs::create_dir_all(&dir).expect("katalog cache_icons dla testu");
            std::fs::write(dir.join(FIXTURE), b"\x89PNG\r\n\x1a\n")
                .expect("zapis fixture'u ikony");

            let url = icon_from_cache("epic", "Fortnite").expect("ikona Fortnite w cache_icons");
            assert!(
                url.starts_with("data:image/png;base64,"),
                "nie-data-URL: {url}"
            );
        });
    }

    /// Regresja: rejestr zwraca ścieżki Steam/Epic z ukośnikami `/`
    /// (np. `C:\Steam\steam.exe`), których `SHGetFileInfoW` nie
    /// akceptuje (kod Win32 1008). `render_icon` normalizuje je do `\`.
    /// Test nie asercjuje na brakujących launcherach — tylko wypisuje stan.
    #[test]
    fn launcher_icons_render_for_installed_exes() {
        use crate::launchers::registry::{detect_launcher, LauncherTarget};
        for key in ["steam", "epic", "gog", "ea", "paradox"] {
            let Some(target) = detect_launcher(key) else {
                println!("[{key}] DETEKCJA: None (brak launchera)");
                continue;
            };
            let path = match target {
                LauncherTarget::Exe(p) => p,
                LauncherTarget::Appx(a) => {
                    println!("[{key}] APPX: {a}");
                    continue;
                }
            };
            let p = path.to_string_lossy().into_owned();
            println!("[{key}] PATH: {p}  exists={}", path.is_file());
            match super::render_icon(&p) {
                Ok(img) => println!(
                    "[{key}] OK: {}x{} ({} bajtów raw)",
                    img.width(),
                    img.height(),
                    img.as_raw().len()
                ),
                Err(e) => println!("[{key}] BŁĄD: {e}"),
            }
            // Pełna ścieżka frontendu: cache → ekstrakcja → kodowanie PNG.
            match crate::launchers::launcher_icons::launcher_icon_png(key) {
                Some(png) => println!(
                    "[{key}] PNG-CAŁOŚĆ: {} bajtów (niepusty={})",
                    png.len(),
                    !png.is_empty()
                ),
                None => println!("[{key}] PNG-CAŁOŚĆ: None"),
            }
        }
    }

    /// Diagnoza wyścigu: 5 ekstrakcji `render_icon` puszczonych **współbieżnie**
    /// (każda na własnym wątku, start zsynchronizowany barierą). Sekwencyjny
    /// test powyżej daje 5× `Ok`; tutaj sprawdzamy, czy równoległe wywołania
    /// `SHGetFileInfoW` bez inicjalizacji COM psują wynik (tylko jeden OK).
    ///
    /// Test tylko wypisuje wyniki (nie asercjuje) — uruchom z `--nocapture`.
    #[test]
    fn concurrent_render_icon_for_5_launchers() {
        use crate::launchers::registry::{detect_launcher, LauncherTarget};
        use std::sync::{Arc, Barrier};

        let keys = ["steam", "epic", "gog", "ea", "paradox"];
        let mut paths: Vec<(String, String)> = Vec::new();
        for key in keys {
            match detect_launcher(key) {
                Some(LauncherTarget::Exe(p)) => {
                    paths.push((key.to_string(), p.to_string_lossy().into_owned()));
                }
                Some(LauncherTarget::Appx(_)) | None => {
                    println!("[{key}] POMINIĘTO (brak exe)");
                }
            }
        }
        if paths.is_empty() {
            println!("Brak zainstalowanych launcherów do testu — pomijam");
            return;
        }

        let barrier = Arc::new(Barrier::new(paths.len()));
        std::thread::scope(|s| {
            let handles: Vec<_> = paths
                .into_iter()
                .map(|(key, path)| {
                    let barrier = Arc::clone(&barrier);
                    s.spawn(move || {
                        barrier.wait();
                        let r = super::render_icon(&path);
                        (
                            key,
                            r.map(|img| (img.width(), img.height()))
                                .map_err(|e| e.to_string()),
                        )
                    })
                })
                .collect();
            for h in handles {
                match h.join().unwrap() {
                    (key, Ok((w, h))) => println!("[CONCURRENT][{key}] OK: {w}x{h}"),
                    (key, Err(e)) => println!("[CONCURRENT][{key}] BŁĄD: {e}"),
                }
            }
        });
    }

    /// `Some(index)` bierze konkretny zasób, nie ikonę domyślną pliku.
    ///
    /// Zasób #3 w `shell32.dll` sprawdzony empirycznie na tej maszynie:
    /// `ExtractIconExW` → 1 uchwyt, bitmapa kolorowa 32×32 32bpp.
    #[test]
    fn render_icon_indexed_extracts_resource_from_shell32() {
        let img = super::render_icon_indexed("C:\\Windows\\System32\\shell32.dll", Some(3))
            .expect("zasób #3 w shell32.dll");
        assert!(
            img.width() > 0 && img.height() > 0,
            "puste wymiary: {}x{}",
            img.width(),
            img.height()
        );
    }

    /// `None` deleguje do `render_icon` — identyczne wymiary i niepusty obraz.
    #[test]
    fn render_icon_indexed_none_matches_render_icon() {
        let path = "C:\\Windows\\System32\\shell32.dll";
        let base = super::render_icon(path).expect("render_icon shell32");
        let same = super::render_icon_indexed(path, None).expect("render_icon_indexed(None)");
        assert_eq!(
            (base.width(), base.height()),
            (same.width(), same.height()),
            "None musi dać ten sam obraz co render_icon"
        );
        assert!(!same.as_raw().is_empty(), "pusty obraz");
    }

    /// Nieistniejący zasób → `Err`, bez paniki. `-32000` to ID zasobu, którego
    /// `shell32.dll` nie ma (sprawdzone: `ExtractIconExW` zwraca 0 ikon).
    #[test]
    fn render_icon_indexed_missing_resource_errors() {
        let result = super::render_icon_indexed("C:\\Windows\\System32\\shell32.dll", Some(-32000));
        assert!(result.is_err(), "brak zasobu musi zwrócić błąd");
    }
}
