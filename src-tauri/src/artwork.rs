//! Kaskadowy resolver grafik gry (artwork): okładki, hero, logo, header, ikony.
//!
//! Etap 1: trzy pierwsze źródła kaskady; etap 2 dokłada SteamGridDB oraz
//! offline-first (powrót do nieświeżego cache, gdy sieć zawiedzie):
//! 1. nadpisanie użytkownika z `library.json` (`Library::covers` / `Library::art`),
//! 2. własny cache `%LOCALAPPDATA%\FinalLauncher\covers\{platform}\{id}\{kind}.{ext}`,
//! 3. Steam Store CDN (tylko gry Steam z cyfrowym appid),
//! 4. SteamGridDB (klucz `steamgriddb_api_key`; brak klucza = ciche pominięcie).
//!
//! Etap 3 dokłada IGDB (para `igdb_client_id` + `igdb_client_secret`, token
//! client-credentials trzymany w pamięci procesu) jako fallback po SteamGridDB
//! — wyłącznie okładki pionowe (`grid`).
//!
//! Etap 4 dokłada dwa ostatnie szczeble: ikonę z `.exe` (tylko `icon`,
//! skalowaną do 256×256) oraz placeholder SVG dla `grid`/`hero`/`header`
//! (osobny plik `placeholder.svg`, poza cache).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::error::AppError;
use crate::media::base64_encode;

/// Minimalny rozmiar poprawnego obrazu (bajty); mniejsze = strona błędu.
const MIN_IMAGE_BYTES: usize = 2000;
/// Twardy limit pobieranej grafiki (bajty) — chroni przed absurdalnie dużym
/// plikiem lub odpowiedzią bez końca (20 MB).
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
/// Maksymalna liczba jednoczesnych transferów grafiki w całym procesie.
///
/// Kaskada okładek startuje z wielu kafli naraz; bez limitu kilkadziesiąt
/// równoległych pobrań dławiło łącze i wydłużało pierwszą klatkę siatki.
const MAX_CONCURRENT_DOWNLOADS: usize = 4;
/// Limit czasu samego nawiązania połączenia TCP/TLS (całe żądanie ma 10 s).
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Górny limit wpisów pamięciowego cache metadanych `appdetails`.
const APPDETAILS_CACHE_MAX: usize = 128;
/// Czas życia wpisu `appdetails` — po nim metadane są pobierane ponownie.
const APPDETAILS_CACHE_TTL: Duration = Duration::from_secs(30 * 60);
/// Rozszerzenia plików cache sprawdzane przez [`cached_file`].
const CACHE_EXTENSIONS: [&str; 5] = ["jpg", "png", "webp", "gif", "ico"];
/// Minimalna szerokość kafla `Grid` w cache (px).
///
/// Kafel 208×97 przy DPI 200% potrzebuje ≈416 px fizycznych; `header.jpg`
/// (460×215) daje zapas tylko 1.1× i wygląda na rozmyty. Wpisy węższe niż ten
/// próg są traktowane jak brak cache i pobierane ponownie (`header_2x.jpg`,
/// 920×430) do tego samego pliku `grid_wide.*`.
pub(crate) const GRID_MIN_WIDTH: u32 = 800;
/// Najdłuższy bok miniatury okładki (`Grid`) — kafel siatki 16:9.
const THUMB_GRID_MAX_SIDE: u32 = 640;
/// Najdłuższy bok miniatury `Hero` — oryginał `library_hero.jpg` ma 3840×1240;
/// 960 px to ~1/4 szerokości oryginału (ok. 16× mniej pikseli), dość na tło
/// okna/siatki, a przy tym wyraźnie mniejsze niż pełny obraz w RAM.
const THUMB_HERO_MAX_SIDE: u32 = 960;
/// Najdłuższy bok miniatury `Header` — `header_2x.jpg` (920×430) skaluje się do
/// 640×299, a `header.jpg` (460×215) mieści się w limicie i zostaje bez zmian.
const THUMB_HEADER_MAX_SIDE: u32 = 640;
/// Najdłuższy bok miniatury ikony (`Icon`) — ikona docka.
const THUMB_ICON_MAX_SIDE: u32 = 192;
/// Tło pod przezroczyste piksele przy komponowaniu miniatury JPEG — `#14161A`
/// (`TILE_SURFACE` z `src/lib/dominantColor.ts`).
const THUMB_JPEG_BG: [u8; 3] = [0x14, 0x16, 0x1A];
/// Górny limit wpisów pamięciowego cache walidacji miniatur (ścieżka →
/// `mtime` + rozmiar pliku); po przekroczeniu cache jest czyszczony.
const THUMB_VALID_CACHE_MAX: usize = 4096;
/// Jakość JPEG miniatury okładki.
const THUMB_JPEG_QUALITY: u8 = 82;
/// Limit równoległych generacji miniatur w procesie (pierwszy backfill nie
/// może zamrozić UI dziesiątkami dekodowań pełnych okładek).
const MAX_CONCURRENT_THUMBS: usize = 2;

/// Rodzaj grafiki. Wymiary docelowe: Grid 920×430 (kafel 16:9; minimum
/// akceptowane w cache to [`GRID_MIN_WIDTH`]), Hero 1920×620,
/// Logo (PNG z przezroczystością), Header 460×215, Icon (kwadrat).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtKind {
    Grid,
    Hero,
    Logo,
    Header,
    Icon,
}

impl ArtKind {
    /// Nazwa rodzaju używana w nazwach plików i w API (frontend/`invoke`).
    pub fn as_str(&self) -> &'static str {
        match self {
            ArtKind::Grid => "grid",
            ArtKind::Hero => "hero",
            ArtKind::Logo => "logo",
            ArtKind::Header => "header",
            ArtKind::Icon => "icon",
        }
    }

    /// Parsuje rodzaj grafiki (bez rozróżniania wielkości liter).
    pub fn parse(s: &str) -> Result<ArtKind, String> {
        let v = s.trim().to_lowercase();
        match v.as_str() {
            "grid" => Ok(ArtKind::Grid),
            "hero" => Ok(ArtKind::Hero),
            "logo" => Ok(ArtKind::Logo),
            "header" => Ok(ArtKind::Header),
            "icon" => Ok(ArtKind::Icon),
            "" => Err("Nie podano rodzaju grafiki (grid, hero, logo, header, icon)".to_string()),
            other => Err(format!(
                "Nieznany rodzaj grafiki: \"{other}\" (dozwolone: grid, hero, logo, header, icon)"
            )),
        }
    }
}

/// Źródła kaskady w kolejności stosowania.
///
/// Etap 1: `UserOverride`, `Cache`, `SteamCdn`. Warianty `SteamGridDb`, `Igdb`,
/// `ExeIcon` i `Placeholder` są zarezerwowane — implementacja w kolejnych etapach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArtSource {
    /// Ścieżka ustawiona ręcznie przez użytkownika w bibliotece.
    UserOverride,
    /// Plik z cache lokalnego (świeży wg TTL).
    Cache,
    /// Steam Store CDN (`cdn.akamai.steamstatic.com`).
    SteamCdn,
    /// SteamGridDB (klucz API w `steamgriddb_api_key`).
    SteamGridDb,
    /// IGDB (para `igdb_client_id` + `igdb_client_secret`; tylko okładki).
    Igdb,
    /// Ikona wyciągnięta z pliku `.exe` gry (tylko rodzaj `icon`).
    ExeIcon,
    /// Grafika zastępcza SVG — ostatni szczebel kaskady (`grid`/`hero`/`header`).
    Placeholder,
}

impl ArtSource {
    /// Stabilna nazwa źródła (diagnostyka/logi).
    pub fn as_str(&self) -> &'static str {
        match self {
            ArtSource::UserOverride => "user_override",
            ArtSource::Cache => "cache",
            ArtSource::SteamCdn => "steam_cdn",
            ArtSource::SteamGridDb => "steamgriddb",
            ArtSource::Igdb => "igdb",
            ArtSource::ExeIcon => "exe_icon",
            ArtSource::Placeholder => "placeholder",
        }
    }
}

/// Katalog główny grafiki: `<data_dir>\covers`.
/// `data_dir` = [`crate::config::data_dir`] (domyślnie `%LOCALAPPDATA%\FinalLauncher`,
/// z nadpisaniem `FINALLAUNCHER_DATA_DIR` i fallbackiem na katalog tymczasowy).
pub fn artwork_root() -> PathBuf {
    crate::config::data_dir().join("covers")
}

/// Stan katalogu cache grafik — dla panelu ustawień (D2).
#[derive(Debug, Clone, Serialize)]
pub struct ArtCacheInfo {
    /// Ścieżka katalogu głównego cache (`covers`).
    pub path: String,
    /// Liczba plików w cache, rekurencyjnie.
    pub files: u64,
    /// Łączny rozmiar plików cache w bajtach.
    pub bytes: u64,
}

/// Wynik czyszczenia cache grafik.
#[derive(Debug, Clone, Serialize)]
pub struct ArtCacheClear {
    /// Liczba usuniętych plików.
    pub files: u64,
    /// Łączny rozmiar usuniętych plików w bajtach.
    pub bytes: u64,
}

/// Liczy pliki i bajty w katalogu `dir` (rekurencyjnie, bez podążania za
/// symlinkami). Brak katalogu i błędy odczytu dają 0 — to stan, nie awaria.
fn cache_stats(dir: &Path) -> (u64, u64) {
    let mut files = 0u64;
    let mut bytes = 0u64;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(entry.path());
            } else if file_type.is_file() {
                files += 1;
                if let Ok(meta) = entry.metadata() {
                    bytes += meta.len();
                }
            }
        }
    }
    (files, bytes)
}

/// Usuwa zawartość katalogu `dir` (sam katalog zostaje; przy braku katalogu
/// zwraca 0/0). Zwraca licznik tego, co naprawdę udało się usunąć — błąd
/// pojedynczego pliku nie przerywa czyszczenia reszty cache.
fn clear_cache_dir(dir: &Path) -> (u64, u64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let mut files = 0u64;
    let mut bytes = 0u64;
    for entry in entries.flatten() {
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if file_type.is_dir() {
            let (child_files, child_bytes) = clear_cache_dir(&path);
            files += child_files;
            bytes += child_bytes;
            // Pusty podkatalog też znika; porażka (np. plik w użyciu) nie
            // przerywa czyszczenia — kolejne wywołanie dokończy robotę.
            let _ = std::fs::remove_dir(&path);
        } else if file_type.is_file() {
            let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
            if std::fs::remove_file(&path).is_ok() {
                files += 1;
                bytes += size;
            }
        }
    }
    (files, bytes)
}

/// Komenda: stan cache grafik (`covers`) — ścieżka, liczba plików, bajty.
///
/// Rekurencyjny spacer po cache idzie na pulę `blocking` (async command +
/// `spawn_blocking`), żeby duży katalog nie zamroził wątku głównego (pętli
/// zdarzeń Tauri). Ścieżka liczy się na wątku głównym — jest tania.
#[tauri::command]
pub async fn art_cache_info() -> ArtCacheInfo {
    let dir = artwork_root();
    let path = dir.display().to_string();
    match tauri::async_runtime::spawn_blocking(move || cache_stats(&dir)).await {
        Ok((files, bytes)) => ArtCacheInfo { path, files, bytes },
        Err(e) => {
            log::error!("[artwork] Nie udało się policzyć cache grafik: {e}");
            ArtCacheInfo {
                path,
                files: 0,
                bytes: 0,
            }
        }
    }
}

/// Komenda: czyści cache grafik i zwraca licznik usuniętych wpisów.
///
/// Jak `art_cache_info`: kasowanie rekurencyjne wykonuje `spawn_blocking`, więc
/// duży cache nie blokuje wątku głównego.
#[tauri::command]
pub async fn art_cache_clear() -> ArtCacheClear {
    // Czyszczenie cache grafik odblokowuje też ponowne pytania do SGDB.
    clear_sgdb_misses();
    let dir = artwork_root();
    match tauri::async_runtime::spawn_blocking(move || clear_cache_dir(&dir)).await {
        Ok((files, bytes)) => {
            log::info!("[artwork] cache grafik wyczyszczony: {files} plików, {bytes} B");
            ArtCacheClear { files, bytes }
        }
        Err(e) => {
            log::error!("[artwork] Nie udało się wyczyścić cache grafik: {e}");
            ArtCacheClear { files: 0, bytes: 0 }
        }
    }
}

/// Zamienia dowolny fragment ścieżki na bezpieczną nazwę katalogu:
/// dozwolone `a-z`, `A-Z`, `0-9`, `-` i `_`; pozostałe znaki → `_`.
fn sanitize_segment(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unknown".to_string()
    } else {
        cleaned
    }
}

/// Katalog cache jednej gry: `{root}\{platform}\{id}`.
pub(crate) fn game_dir(platform: &str, id: &str) -> PathBuf {
    artwork_root()
        .join(sanitize_segment(&platform.to_lowercase()))
        .join(sanitize_segment(id))
}

/// Nazwa bazowa pliku cache dla rodzaju grafiki.
///
/// `Grid` jest grafiką 16:9 kafla — kafel 208×97 przy DPI 200% wymaga ~416×194 px,
/// więc źródłem jest `header_2x` (920×430) zapisywany **do tej samej nazwy**
/// `grid_wide.*`; stary plik 460×215 jest nadpisywany przy odczycie, gdy nie
/// spełnia [`GRID_MIN_WIDTH`]. Nadpisania użytkownika (`import_override`) dalej
/// trafiają do `grid.{ext}` i są czytane wyłącznie przez `library.json`.
fn cache_stem(kind: ArtKind) -> &'static str {
    match kind {
        ArtKind::Grid => "grid_wide",
        other => other.as_str(),
    }
}

/// Pierwszy istniejący plik `{stem}.jpg` / `{stem}.png` / `{stem}.webp` / `{stem}.gif` w `dir`.
///
/// Placeholder (`placeholder.svg`) nie jest wpisem cache — nigdy nie może
/// zablokować pobrania prawdziwej grafiki.
pub(crate) fn cached_file(dir: &Path, kind: ArtKind) -> Option<PathBuf> {
    CACHE_EXTENSIONS.iter().find_map(|ext| {
        let path = dir.join(format!("{}.{ext}", cache_stem(kind)));
        if is_placeholder_path(&path) || !path.is_file() {
            return None;
        }
        // Uszkodzony/pusty wpis kasujemy: zostawiony na dysku blokowałby
        // pobranie prawdziwej grafiki do końca życia katalogu.
        if !cache_entry_valid(&path, kind) {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        // `Grid`: plik za wąski (stary `header.jpg` 460×215) = brak cache,
        // żeby kaskada pobrała wariant 920×430 do tej samej nazwy.
        if kind == ArtKind::Grid && !grid_cache_usable(&path) {
            return None;
        }
        Some(path)
    })
}

/// Czy wpis cache jest prawdziwą grafiką? Pusty/obcięty plik (0 B, poniżej
/// [`MIN_IMAGE_BYTES`] albo bez poprawnego nagłówka obrazu) → `false`.
///
/// Ikony z `.exe` bywają mniejsze niż [`MIN_IMAGE_BYTES`], więc dla `Icon`
/// wystarcza sam nagłówek.
fn cache_entry_valid(path: &Path, kind: ArtKind) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() == 0 {
        return false;
    }
    if kind != ArtKind::Icon && meta.len() <= MIN_IMAGE_BYTES as u64 {
        return false;
    }
    image_dimensions(path).is_some()
}

/// Unikalna końcówka pliku tymczasowego (PID + licznik procesu).
fn tmp_suffix() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{}.{seq}", std::process::id())
}

/// Atomowy zapis bajtów grafiki: plik tymczasowy w katalogu docelowym + `rename`.
///
/// Przerwany zapis (brak miejsca, zabicie procesu) nie zostawia okrojonego
/// wpisu cache, który [`cached_file`] musiałby odrzucać. Wspólny dla wszystkich
/// zapisów obrazów w crate (`artwork`, `icons`, `launcher_icons`, `covers`).
pub(crate) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let dir = path
        .parent()
        .ok_or_else(|| format!("Nieprawidłowa ścieżka cache grafiki: {}", path.display()))?;
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Nie udało się utworzyć katalogu cache grafiki: {e}"))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "art".to_string());
    let tmp = dir.join(format!(".{name}.{}.tmp", tmp_suffix()));
    std::fs::write(&tmp, bytes).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Nie udało się zapisać grafiki do cache: {e}")
    })?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("Nie udało się zapisać grafiki do cache: {e}")
    })
}

/// Koduje obraz RGBA do PNG w pamięci (bez pliku tymczasowego).
///
/// Para z [`write_bytes_atomic`]: razem dają atomowy zapis obrazu w dowolnym
/// miejscu cache (`icon.png`, `icon-local.png`, ikony launcherów, okładki).
pub(crate) fn encode_png(image: &image::RgbaImage) -> Result<Vec<u8>, String> {
    use image::ImageEncoder;

    let mut bytes: Vec<u8> = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| format!("Nie udało się zakodować PNG: {e}"))?;
    Ok(bytes)
}

/// Pierwszy istniejący plik cache bez walidacji rozdzielczości — wyłącznie jako
/// zapas offline dla `Grid`, gdy pobranie wersji 2× jest niemożliwe.
fn cached_file_any(dir: &Path, kind: ArtKind) -> Option<PathBuf> {
    CACHE_EXTENSIONS.iter().find_map(|ext| {
        let path = dir.join(format!("{}.{ext}", cache_stem(kind)));
        if is_placeholder_path(&path) || !path.is_file() {
            return None;
        }
        Some(path)
    })
}

/// Czy plik cache `Grid` ma wystarczającą rozdzielczość?
///
/// Brak odczytu nagłówka (nietypowy/uszkodzony plik) → `true`, czyli stare
/// zachowanie: nie blokujemy kafelka i nie pętlimy pobierania w nieskończoność.
/// Pionowa okładka (`height > width`) to świadoma deska ratunku z
/// [`portrait_steam_urls`] — też akceptowana.
fn grid_cache_usable(path: &Path) -> bool {
    let Some((width, height)) = image_dimensions(path) else {
        return true;
    };
    if height > width || width >= GRID_MIN_WIDTH {
        return true;
    }
    // Ten plik został już raz podmieniony w tym procesie, a CDN nie ma
    // szerszego wariantu — drugie pobieranie nic nie da.
    grid_upgrade_attempted(path)
}

/// Ścieżki `Grid`, dla których w tym procesie podjęto już próbę podmiany na
/// wersję ≥ [`GRID_MIN_WIDTH`]. Zapobiega pobieraniu tego samego pliku przy
/// każdym odświeżeniu kafelka, gdy gra ma w CDN tylko `header.jpg`.
fn grid_upgrade_cell() -> &'static Mutex<HashSet<PathBuf>> {
    static CELL: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Czy dla tej ścieżki podjęto już próbę podmiany na wersję 2×.
fn grid_upgrade_attempted(path: &Path) -> bool {
    grid_upgrade_cell()
        .lock()
        .map(|set| set.contains(path))
        .unwrap_or(true)
}

/// Zapisuje fakt próby podmiany pliku `Grid` na wersję o większej szerokości.
fn mark_grid_upgrade_attempted(path: &Path) {
    if let Ok(mut set) = grid_upgrade_cell().lock() {
        set.insert(path.to_path_buf());
    }
}

/// Wymiary obrazu (szerokość, wysokość) odczytane z nagłówka pliku, bez
/// dekodowania pikseli — implementacja wspólna w [`crate::media`]
/// (PNG/JPEG/WebP/BMP/ICO).
fn image_dimensions(path: &Path) -> Option<(u32, u32)> {
    crate::media::image_dimensions_file(path)
}

/// Czy plik jest świeży wg `cover_ttl_days`? `0` = wpis wieczny (wtedy liczy
/// się tylko istnienie pliku), brak/nieprawidłowa wartość = 30 dni.
/// Politykę TTL trzyma [`crate::media`] (jedno miejsce dla wszystkich grafik).
fn is_fresh(path: &Path) -> bool {
    let Some(max_age) = crate::media::cover_cache_max_age() else {
        return path.is_file();
    };
    crate::media::is_fresh_within(path, max_age)
}

/// Klucz map w bibliotece: `"{platform}:{id}"` bez dublowania prefiksu
/// (spójny z `config::art_key`).
fn library_key(platform: &str, id: &str) -> String {
    crate::config::art_key(platform, id)
}

/// Czy plik leży już w katalogu cache `%LOCALAPPDATA%\FinalLauncher\covers`?
fn is_in_artwork_root(path: &Path) -> bool {
    let root = artwork_root();
    let root = root.canonicalize().unwrap_or(root);
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    path.starts_with(&root)
}

/// Rozszerzenie docelowego pliku cache na podstawie pliku źródłowego.
/// Nieznane/brak rozszerzenia → `png`; `jpeg` normalizowane do `jpg`.
fn override_ext(path: &Path) -> String {
    let raw = path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.trim().to_lowercase())
        .unwrap_or_default();
    match raw.as_str() {
        "jpg" | "png" | "webp" | "gif" | "bmp" | "avif" => raw,
        "jpeg" => "jpg".to_string(),
        _ => "png".to_string(),
    }
}

/// Zwraca ścieżkę nadpisania **wewnątrz cache**; plik spoza
/// `%LOCALAPPDATA%\FinalLauncher\covers` jest kopiowany do
/// `covers\{platform}\{id}\{kind}.{ext}` (idempotentnie — istniejący, nie starszy
/// plik docelowy nie jest nadpisywany). Błąd zwraca komunikat po polsku.
fn import_override(platform: &str, id: &str, kind: ArtKind, raw: &str) -> Result<PathBuf, String> {
    let source = PathBuf::from(raw.trim());
    if !source.is_file() {
        return Err(format!("Plik grafiki nie istnieje: {raw}"));
    }
    if is_in_artwork_root(&source) {
        return Ok(source);
    }

    let dir = game_dir(platform, id);
    let dest = dir.join(format!("{}.{}", kind.as_str(), override_ext(&source)));
    let needs_copy = match (dest.is_file(), dest.metadata(), source.metadata()) {
        (false, _, _) => true,
        (true, Ok(dest_meta), Ok(src_meta)) => match (dest_meta.modified(), src_meta.modified()) {
            (Ok(dest_time), Ok(src_time)) => src_time > dest_time,
            _ => false,
        },
        (true, _, _) => false,
    };

    if needs_copy {
        let bytes = std::fs::read(&source).map_err(|e| {
            format!(
                "Nie udało się odczytać grafiki {}: {e}",
                source.display()
            )
        })?;
        write_bytes_atomic(&dest, &bytes)?;
    }

    // Ten sam rodzaj grafiki mógł już istnieć z innym rozszerzeniem (np. stary
    // `grid.jpg` przy wyborze pliku `.png`). `resolve_art` przegląda
    // rozszerzenia w kolejności [`CACHE_EXTENSIONS`], więc stary plik wygrałby
    // z nowym — kasujemy pozostałe warianty, zostawiając świeżo zapisany.
    remove_other_override_variants(&dir, kind, &dest);

    Ok(dest)
}

/// Kasuje warianty `{kind}.{jpg,jpeg,png,webp,gif}` w katalogu gry poza `keep`
/// (świeżo zapisanym plikiem). Brak pliku ani błąd usunięcia nie jest błędem
/// importu — najwyżej trafia do logu.
fn remove_other_override_variants(dir: &Path, kind: ArtKind, keep: &Path) {
    for ext in ["jpg", "jpeg", "png", "webp", "gif"] {
        let candidate = dir.join(format!("{}.{ext}", kind.as_str()));
        if candidate == keep || !candidate.is_file() {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&candidate) {
            log::warn!(
                "[artwork] Nie udało się usunąć starego wariantu grafiki {}: {e}",
                candidate.display()
            );
        }
    }
}

/// Zapisuje (`Some`) lub usuwa (`None`) ścieżkę nadpisania w `library.json`.
/// `Grid` trafia dodatkowo do `Library::covers` (spójnie z `set_game_art`).
///
/// Odczyt i zapis idą pod jedną blokadą RMW (`config::update_library`), więc
/// równoległe zmiany grafiki nie nadpisują się nawzajem.
fn store_override(key: &str, kind: ArtKind, path: Option<&str>) {
    let result = crate::config::update_library(|library| {
        match path {
            Some(path) => {
                library
                    .art
                    .entry(key.to_string())
                    .or_default()
                    .insert(kind.as_str().to_string(), path.to_string());
                if kind == ArtKind::Grid {
                    library.covers.insert(key.to_string(), path.to_string());
                }
            }
            None => {
                let mut drop_map = false;
                if let Some(kinds) = library.art.get_mut(key) {
                    kinds.remove(kind.as_str());
                    drop_map = kinds.is_empty();
                }
                if drop_map {
                    library.art.remove(key);
                }
                if kind == ArtKind::Grid {
                    library.covers.remove(key);
                }
            }
        }
        Ok(())
    });
    if let Err(message) = result {
        log::error!("[artwork] Nie udało się utrwalić zmian grafiki w library.json: {message}");
    }
}

/// Ścieżka nadpisania użytkownika z `library.json`.
/// `Grid` korzysta z `Library::covers`, pozostałe rodzaje z `Library::art`.
///
/// Plik spoza cache jest kopiowany do `covers\{platform}\{id}\{kind}.{ext}`,
/// a nowa ścieżka utrwalana w `library.json`. Martwy wpis (plik nie istnieje)
/// jest usuwany, żeby nie blokował dalszych źródeł kaskady.
fn user_override(platform: &str, id: &str, kind: ArtKind) -> Option<PathBuf> {
    // Biblioteka nieczytelna → brak nadpisania (odczyt tylko do odczytu).
    let library = crate::config::get_library().ok()?;
    let key = library_key(platform, id);

    let raw = if kind == ArtKind::Grid {
        crate::config::art_lookup(&library.covers, platform, id).cloned()
    } else {
        crate::config::art_lookup(&library.art, platform, id)
            .and_then(|kinds| kinds.get(kind.as_str()))
            .cloned()
    }?;

    let raw = raw.trim().to_string();
    if raw.is_empty() {
        store_override(&key, kind, None);
        return None;
    }

    match import_override(platform, id, kind, &raw) {
        Ok(path) => {
            let stored = path_string(&path);
            if !stored.is_empty() && stored != raw {
                store_override(&key, kind, Some(&stored));
            }
            Some(path)
        }
        Err(message) => {
            log::error!("[artwork] {message}");
            if !Path::new(&raw).is_file() {
                store_override(&key, kind, None);
            }
            None
        }
    }
}

/// Współdzielony klient HTTP (timeout 10 s całego żądania, 5 s na samo
/// połączenie, UA wymagany przez CDN Steam).
///
/// Przekierowania są pod kontrolą: maksymalnie 3 skoki, a **każdy** nowy URL
/// przechodzi tę samą walidację co adres wejściowy ([`ensure_remote_url`]).
/// Sama allowlista sprawdzona przed `send()` nie chroni przed redirectem na
/// obcy host, bo `reqwest` domyślnie podąża za `Location` samodzielnie.
pub(crate) fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .connect_timeout(CONNECT_TIMEOUT)
                .user_agent(crate::media::USER_AGENT)
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 3 {
                        return attempt.error("Przekroczono limit 3 przekierowań grafiki.");
                    }
                    match ensure_remote_url(attempt.url().as_str()) {
                        Ok(_) => attempt.follow(),
                        Err(e) => attempt.error(e),
                    }
                }))
                .build()
                .map_err(|e| format!("Nie udało się utworzyć klienta HTTP: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// Współdzielony klient HTTP dla API (GOG gamesdb, Epic GraphQL).
///
/// Timeouty i UA jak w [`client`], ale redirecty dopuszcza wyłącznie w obrębie
/// tego samego hosta co pierwotne żądanie API (np. kanonizacja ścieżki/locale).
/// Endpointy API nie są na allowliście obrazów [`ensure_remote_url`], więc
/// używanie `client()` ucinałoby ich redirecty.
pub(crate) fn api_client() -> Result<&'static reqwest::Client, String> {
    static API_CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    API_CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(10))
                .connect_timeout(CONNECT_TIMEOUT)
                .user_agent(crate::media::USER_AGENT)
                .redirect(reqwest::redirect::Policy::custom(|attempt| {
                    if attempt.previous().len() >= 3 {
                        return attempt.error("Przekroczono limit 3 przekierowań API.");
                    }
                    let original_host = attempt
                        .previous()
                        .first()
                        .and_then(reqwest::Url::host_str)
                        .map(str::to_ascii_lowercase);
                    let next_host = attempt.url().host_str().map(str::to_ascii_lowercase);
                    if original_host.is_some() && original_host == next_host {
                        attempt.follow()
                    } else {
                        attempt.error("Przekierowanie API na inny host.")
                    }
                }))
                .build()
                .map_err(|e| format!("Nie udało się utworzyć klienta HTTP API: {e}"))
        })
        .as_ref()
        .map_err(|e| e.clone())
}

/// Czy `id` to cyfrowy appid Steam (CDN wymaga samej liczby).
fn is_steam_appid(id: &str) -> bool {
    let id = id.trim();
    !id.is_empty() && id.chars().all(|c| c.is_ascii_digit())
}

/// URL-e Steam Store CDN dla danego rodzaju grafiki, w kolejności prób.
///
/// `Grid` to kafelek poziomy 16:9 — najpierw `header_2x.jpg` (920×430, czytelny
/// także przy DPI 200%), potem `header.jpg` (460×215) jako zapas, na końcu
/// `capsule_616x353.jpg`. Pionowe `library_600x900` są wyłącznie ostatnią
/// deską ratunku (patrz [`portrait_steam_urls`]).
fn steam_cdn_urls(id: &str, kind: ArtKind) -> Vec<String> {
    let files: &[&str] = match kind {
        ArtKind::Grid => &["header_2x.jpg", "header.jpg", "capsule_616x353.jpg"],
        ArtKind::Hero => &["library_hero.jpg"],
        ArtKind::Logo => &["logo.png"],
        ArtKind::Header => &["header.jpg"],
        ArtKind::Icon => &[],
    };
    let id = id.trim();
    files
        .iter()
        .map(|file| format!("https://cdn.akamai.steamstatic.com/steam/apps/{id}/{file}"))
        .collect()
}

/// Pionowe okładki Steam — ostatnia deska ratunku dla `Grid`, gdy żadne źródło
/// poziome (16:9) nie odpowiedziało. Kolejność: `library_600x900` → `library_capsule`.
fn portrait_steam_urls(id: &str) -> Vec<String> {
    let id = id.trim();
    ["library_600x900.jpg", "library_capsule.jpg"]
        .iter()
        .map(|file| format!("https://cdn.akamai.steamstatic.com/steam/apps/{id}/{file}"))
        .collect()
}

/// Rozszerzenie pliku na podstawie `Content-Type`; `None` dla nieobsługiwanych typów.
fn ext_from_content_type(content_type: &str) -> Option<&'static str> {
    let ct = content_type.to_ascii_lowercase();
    let ct = ct.split(';').next().unwrap_or("").trim();
    match ct {
        "image/jpeg" | "image/jpg" => Some("jpg"),
        "image/png" => Some("png"),
        "image/webp" => Some("webp"),
        "image/gif" => Some("gif"),
        // Ikony SGDB bywają serwowane jako `.ico`; webview czyta ten format.
        "image/x-icon" | "image/vnd.microsoft.icon" | "image/ico" => Some("ico"),
        _ => None,
    }
}

/// Rozszerzenie na podstawie realnych bajtów (magic bytes) — ważniejsze niż
/// `Content-Type`/końcówka URL, bo serwery potrafią deklarować PNG dla JPEG.
fn ext_from_magic(bytes: &[u8]) -> Option<&'static str> {
    if crate::media::is_jpeg(bytes) {
        return Some("jpg");
    }
    if crate::media::is_png(bytes) {
        return Some("png");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("gif");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("webp");
    }
    if bytes.len() >= 4 && bytes[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some("ico");
    }
    None
}

/// Rozszerzenie do zapisu: realne bajty mają pierwszeństwo, w razie
/// nierozpoznanego nagłówka zostaje dotychczasowe (`Content-Type`/URL).
fn choose_ext(hint_ext: &'static str, bytes: &[u8]) -> &'static str {
    ext_from_magic(bytes).unwrap_or(hint_ext)
}

/// Rozszerzenie wyłącznie z końcówki URL — zapas, gdy `Content-Type` jest
/// ogólny (`application/octet-stream`) albo nieznany.
fn ext_from_url(url: &str) -> Option<&'static str> {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    ["png", "jpg", "jpeg", "webp", "gif", "ico"]
        .iter()
        .find(|ext| path.ends_with(&format!(".{ext}")))
        .map(|ext| if *ext == "jpeg" { "jpg" } else { *ext })
}

/// Pobiera obraz z CDN i zapisuje jako `{kind}.{ext}` w `dir`.
/// Akceptuje wyłącznie HTTP 200, `Content-Type: image/*` i > 2000 bajtów.
pub(crate) async fn download_to(dir: &Path, kind: ArtKind, url: &str) -> Result<PathBuf, String> {
    download_to_inner(dir, kind, url, None).await
}

/// Wariant [`download_to`] z opcjonalnym tokenem `Authorization: Bearer`.
/// SteamGridDB wymaga klucza przy zapytaniach do API (grafiki na CDN są publiczne).
pub(crate) async fn download_to_inner(
    dir: &Path,
    kind: ArtKind,
    url: &str,
    bearer: Option<&str>,
) -> Result<PathBuf, String> {
    // Jedno miejsce walidacji URL dla wszystkich wejść (API, CDN, użytkownik):
    // wyłącznie https + allowlista hostów (ochrona przed SSRF).
    let safe_url = ensure_remote_url(url)?;
    // Dedupe: dwa równoległe żądania tego samego pliku czekają na jeden
    // transfer (drugie nie pobiera grafiki ponownie, tylko dostaje ten wynik).
    let key = transfer_key(dir, kind, safe_url.as_str());
    single_flight(&key, || {
        download_once(dir, kind, safe_url.as_str(), bearer)
    })
    .await
}

/// Klucz dedupe: ten sam URL do **innego pliku** (inna gra, inny rodzaj grafiki)
/// to osobny transfer, bo wynikiem jest ścieżka docelowa, nie bajty.
fn transfer_key(dir: &Path, kind: ArtKind, url: &str) -> String {
    format!("{}|{}|{url}", dir.display(), kind.as_str())
}

/// Slot jednego trwającego transferu, współdzielony przez oczekujących.
type TransferSlot = Arc<tokio::sync::OnceCell<Result<PathBuf, String>>>;

/// Trwające transfery: klucz [`transfer_key`] → slot wyniku. Wpis żyje tylko
/// tyle, ile transfer (sprzątanie w [`single_flight`]), więc mapa nie rośnie
/// w czasie życia procesu.
fn inflight_downloads() -> &'static Mutex<HashMap<String, TransferSlot>> {
    static INFLIGHT: OnceLock<Mutex<HashMap<String, TransferSlot>>> = OnceLock::new();
    INFLIGHT.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Czy trwa transfer danego klucza? Wykorzystywane wyłącznie w testach.
#[cfg(test)]
fn inflight_contains(key: &str) -> bool {
    match inflight_downloads().lock() {
        Ok(map) => map.contains_key(key),
        Err(_) => false,
    }
}

/// Semafor limitujący liczbę równoczesnych transferów grafiki.
fn download_semaphore() -> &'static tokio::sync::Semaphore {
    static LIMIT: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    LIMIT.get_or_init(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_DOWNLOADS))
}

/// Wykonuje `fetch` najwyżej raz dla danego klucza, także przy równoległych
/// wywołaniach: wszyscy czekający dostają klon wyniku pierwszego transferu.
///
/// Klucz trzyma mapę **tylko podczas pracy**; po zakończeniu (także błędem)
/// wpis znika, więc kolejne żądanie po fakcie ponawia transfer, a nie zwraca
/// nieświeżego wyniku.
async fn single_flight<F, Fut>(key: &str, fetch: F) -> Result<PathBuf, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<PathBuf, String>>,
{
    let slot: Option<TransferSlot> = match inflight_downloads().lock() {
        Ok(mut map) => Some(
            map.entry(key.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::OnceCell::new()))
                .clone(),
        ),
        // Zatruty mutex (panika innego wątku): pomijamy dedupe zamiast
        // blokować pobieranie grafiki.
        Err(_) => None,
    };
    // Strażnik mutexa nie żyje już w tym miejscu — future zostaje `Send`.
    let Some(slot) = slot else {
        return fetch().await;
    };
    let result = slot.get_or_init(fetch).await.clone();
    if let Ok(mut map) = inflight_downloads().lock() {
        if map.get(key).is_some_and(|current| Arc::ptr_eq(current, &slot)) {
            map.remove(key);
        }
    }
    result
}

/// Zapisuje pobrane bajty do `{cache_stem}.{ext}` i usuwa inne warianty
/// rozszerzeń tego samego stemu w katalogu (`grid_wide.jpg` vs świeży
/// `grid_wide.png`). Pliki nadpisań użytkownika (`grid.*`) mają inny stem
/// (`cache_stem(Grid) == "grid_wide"`), więc zostają nietknięte.
fn save_downloaded_cache_file(
    dir: &Path,
    kind: ArtKind,
    ext: &str,
    bytes: &[u8],
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("Nie udało się utworzyć katalogu cache grafiki: {e}"))?;
    let path = dir.join(format!("{}.{ext}", cache_stem(kind)));
    write_bytes_atomic(&path, bytes)?;
    remove_other_cache_variants(dir, kind, &path);
    // `Grid`: zapisujemy to, co dał CDN, ale zapamiętujemy, że wersja 2× była
    // już próbowana — inaczej każdy odczyt ponawiałby pobieranie wąskiego pliku.
    if kind == ArtKind::Grid && !grid_cache_usable(&path) {
        mark_grid_upgrade_attempted(&path);
    }
    Ok(path)
}

/// Kasuje inne rozszerzenia `{cache_stem}.{jpg,png,webp,gif,ico}` poza `keep`.
/// Błąd usunięcia jest tylko logowany — nowy plik już jest zapisany.
fn remove_other_cache_variants(dir: &Path, kind: ArtKind, keep: &Path) {
    let stem = cache_stem(kind);
    for ext in CACHE_EXTENSIONS {
        let candidate = dir.join(format!("{stem}.{ext}"));
        if candidate == keep || !candidate.is_file() {
            continue;
        }
        if let Err(e) = std::fs::remove_file(&candidate) {
            log::warn!(
                "[artwork] Nie udało się usunąć starego wariantu cache {}: {e}",
                candidate.display()
            );
        }
    }
}

/// Pojedynczy transfer: semafor współbieżności + pobranie i zapis do `dir`.
async fn download_once(
    dir: &Path,
    kind: ArtKind,
    url: &str,
    bearer: Option<&str>,
) -> Result<PathBuf, String> {
    // Limit współbieżności: maks. [`MAX_CONCURRENT_DOWNLOADS`] transferów naraz.
    // Permit trzymany do końca zapisu pliku; zwalniany także przy błędzie.
    let _permit = download_semaphore()
        .acquire()
        .await
        .map_err(|_| "Limit pobrań grafiki został zamknięty.".to_string())?;
    let mut request = client()?.get(url);
    if let Some(token) = bearer {
        request = request.header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {}", token.trim()),
        );
    }
    let mut resp = request
        .send()
        .await
        .map_err(|e| format!("Błąd pobierania grafiki: {e}"))?;

    if resp.status().as_u16() != 200 {
        return Err(format!(
            "Serwer grafiki zwrócił HTTP {} ({}).",
            resp.status(),
            kind.as_str()
        ));
    }

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if !content_type.to_ascii_lowercase().starts_with("image/") {
        return Err(format!(
            "Odpowiedź nie jest obrazem (Content-Type: \"{content_type}\")."
        ));
    }
    // Nieznany podtyp `image/*` → rozszerzenie z końcówki URL jako zabezpieczenie.
    let ext = ext_from_content_type(content_type)
        .or_else(|| ext_from_url(url))
        .ok_or_else(|| format!("Nieobsługiwany format grafiki: \"{content_type}\"."))?;

    // Twardy limit rozmiaru: nagłówek `Content-Length` (gdy jest) odrzuca od
    // razu, a odczyt strumieniowy przerywa pobieranie po przekroczeniu limitu
    // także dla odpowiedzi chunked.
    if let Some(len) = resp.content_length() {
        if len > MAX_IMAGE_BYTES as u64 {
            return Err(format!(
                "Grafika jest za duża ({len} B) — limit to {MAX_IMAGE_BYTES} B."
            ));
        }
    }
    let mut bytes: Vec<u8> = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("Błąd odczytu odpowiedzi z CDN: {e}"))?
    {
        if bytes.len() + chunk.len() > MAX_IMAGE_BYTES {
            return Err(format!(
                "Grafika przekracza limit {MAX_IMAGE_BYTES} B — pobieranie przerwane."
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() <= MIN_IMAGE_BYTES {
        return Err(format!(
            "Pobrana grafika jest zbyt mała ({} B).",
            bytes.len()
        ));
    }

    let ext = choose_ext(ext, &bytes);

    save_downloaded_cache_file(dir, kind, ext, &bytes)
}

/// Rozwiązuje ścieżkę grafiki w kaskadzie: nadpisanie → ikona z `.exe`
/// (tylko `icon`) → cache → Steam CDN → SteamGridDB → IGDB → stary cache
/// → placeholder SVG.
///
/// Ikona z `.exe` jest pierwsza, bo tylko ona jest jednoznacznie „nasza”:
/// zdalne katalogi (SteamGridDB) zwracają dla części gier grafikę innej gry.
///
/// Zwraca absolutną ścieżkę do pliku. Placeholder trafia do osobnego pliku
/// `placeholder.svg` (nigdy do cache jako „prawdziwa” grafika), więc nie
/// blokuje późniejszego pobrania okładki. `accent` = kolor akcentu placeholdera
/// (`#RRGGBB`), walidowany; nieprawidłowy → `#7c9cff`.
pub async fn resolve_art(
    platform: &str,
    id: &str,
    name: &str,
    kind: ArtKind,
    accent: Option<&str>,
) -> Result<PathBuf, String> {
    // 1. Nadpisanie użytkownika z biblioteki.
    if let Some(path) = user_override(platform, id, kind) {
        return Ok(path);
    }

    let dir = game_dir(platform, id);

    // 2. Ikona wyciągnięta z pliku `.exe` gry (tylko rodzaj `icon`). Świadomie
    //    przed cache: `icon.png` w katalogu może pochodzić z odległego katalogu
    //    (SteamGridDB zwracał dla Cyberpunka grafikę innej gry). Ekstrakcja
    //    pisze do `icon-local.png`, więc nie koliduje z cache ani z nadpisaniem.
    //    Brak ustalonego `.exe` (np. GOG/Epic bez lokalnej instalacji) → błąd
    //    zapisany w `icon_error`, kaskada leci dalej do źródeł zdalnych.
    let mut icon_error: Option<String> = None;
    if kind == ArtKind::Icon {
        match exe_icon_resolve(platform, id, name, &dir).await {
            Ok(path) => return Ok(path),
            Err(e) => icon_error = Some(e),
        }
    }

    // 3. Cache lokalny: świeży wpis zwracany od razu, stary zostaje jako zapas offline.
    let stale: Option<PathBuf> = cached_file(&dir, kind);
    if let Some(path) = &stale {
        if is_fresh(path) {
            return Ok(path.clone());
        }
    }

    // 3b. Oficjalny CDN Blizzarda dla gier Battle.net (grafiki poziome).
    if platform.trim().eq_ignore_ascii_case("battlenet") {
        if let Some(path) = crate::battlenet_art::resolve(id, name, kind, &dir).await {
            return Ok(path);
        }
    }

    // 3c. Oficjalne grafiki GOG (gamesdb) i Epic Games Store.
    if platform.trim().eq_ignore_ascii_case("gog") {
        if let Some(path) = crate::gog_art::resolve(id, kind, &dir).await {
            return Ok(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("epic") {
        if let Some(path) = crate::epic_art::resolve(id, name, kind, &dir).await {
            return Ok(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("itch") {
        if let Some(path) = crate::itch_art::resolve(id, name, kind, &dir).await {
            return Ok(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("ea") {
        if let Some(path) = crate::ea_art::resolve(name, kind, &dir).await {
            return Ok(path);
        }
    }

    // 3d. Oficjalne grafiki Minecrafta (CDN Mojang) dla Java i Bedrock.
    if platform.trim().eq_ignore_ascii_case("minecraft") {
        if let Some(path) = crate::minecraft_art::resolve(id, kind, &dir).await {
            return Ok(path);
        }
    }

    // 4. Steam Store CDN (wyłącznie gry Steam z cyfrowym appid).
    //    `Grid` (16:9): `header_2x.jpg` (920×430) → `header.jpg` → `capsule_616x353.jpg`.
    let mut cdn_error: Option<String> = None;
    if platform.trim().eq_ignore_ascii_case("steam") && is_steam_appid(id) {
        // 4a. `Grid`: `header_2x` z nowego API Steam — obsługuje też ścieżki
        //     z hashem (`{hash}/header_2x.jpg`), których stały CDN nie serwuje
        //     (tam `header_2x.jpg` daje 404, a `header.jpg` ma tylko 460×215).
        if kind == ArtKind::Grid {
            if let Some(url) = steam_header_2x_url(id).await {
                if let Ok(path) = download_to(&dir, kind, &url).await {
                    return Ok(path);
                }
            }
        }
        let urls = steam_cdn_urls(id, kind);
        if urls.is_empty() {
            cdn_error = Some(format!(
                "Steam CDN nie udostępnia grafiki typu \"{}\".",
                kind.as_str()
            ));
        }
        for url in urls {
            match download_to(&dir, kind, &url).await {
                Ok(path) => return Ok(path),
                Err(e) => cdn_error = Some(e),
            }
        }
    }

    // 4b. `Grid`: najpierw `header_2x` (920×430) z nowego API Steam (dla
    //     platform innych niż Steam), potem gotowe URL-e z `appdetails`
    //     (m.in. poziomy `header_image` pod hashem w `shared.akamai.steamstatic.com`).
    if kind == ArtKind::Grid {
        if let Some(appid) = steam_appid(platform, id, name).await {
            if let Some(url) = steam_header_2x_url(&appid).await {
                if let Ok(path) = download_to(&dir, kind, &url).await {
                    return Ok(path);
                }
            }
            if let Some(assets) = steam_appdetails_assets(&appid).await {
                if let Some(raw) = assets.url_for(kind) {
                    if let Some(path) = try_steam_art(&dir, kind, raw).await {
                        return Ok(path);
                    }
                }
            }
        }
    }

    // 5. SteamGridDB — brak klucza API oznacza ciche pominięcie źródła.
    let mut sgdb_error: Option<String> = None;
    if let Some(key) = sgdb_key() {
        match sgdb_resolve(&key, platform, id, name, kind, &dir).await {
            Ok(path) => return Ok(path),
            Err(e) => sgdb_error = Some(e),
        }
    }

    // 6. IGDB — fallback po SteamGridDB; brak pary kluczy = ciche pominięcie.
    let mut igdb_error: Option<String> = None;
    if igdb_credentials().is_some() {
        match igdb_resolve(name, kind, &dir).await {
            Ok(path) => return Ok(path),
            Err(e) => igdb_error = Some(e),
        }
    }

    // 7. `Grid`: ostatnia deska ratunku — pionowa okładka Steam (gdy żadne
    //      źródło 16:9 nie odpowiedziało). Zapisywana jako `grid_wide.*`.
    if kind == ArtKind::Grid {
        if let Some(appid) = steam_appid(platform, id, name).await {
            for url in portrait_steam_urls(&appid) {
                if let Some(path) = try_steam_art(&dir, kind, &url).await {
                    return Ok(path);
                }
            }
        }
    }

    // 8. Offline-first: wszystkie źródła sieciowe zawiodły → zwróć nieświeży cache.
    if let Some(path) = stale {
        return Ok(path);
    }
    // 8b. `Grid`: za wąski (460×215) plik jest lepszy niż placeholder, gdy
    //     pobranie wersji 2× nie jest możliwe (brak sieci).
    if kind == ArtKind::Grid {
        if let Some(path) = cached_file_any(&dir, kind) {
            return Ok(path);
        }
    }

    // 9. Placeholder SVG (grid/hero/header). Dla `logo`/`icon` brak placeholdera
    //    — frontend ma własny fallback ikony, tu zwracamy błąd.
    let placeholder_error = match placeholder_resolve(kind, name, platform, accent, &dir) {
        Ok(path) => return Ok(path),
        Err(e) => e,
    };

    let mut msg = format!(
        "Brak grafiki \"{}\" dla gry {} (platforma: {}, id: {}).",
        kind.as_str(),
        name.trim(),
        platform.trim(),
        id.trim()
    );
    if let Some(e) = cdn_error {
        msg.push(' ');
        msg.push_str(&format!("Steam CDN: {e}"));
    }
    if let Some(e) = sgdb_error {
        msg.push(' ');
        msg.push_str(&format!("SteamGridDB: {e}"));
    }
    if let Some(e) = igdb_error {
        msg.push(' ');
        msg.push_str(&format!("IGDB: {e}"));
    }
    if let Some(e) = icon_error {
        msg.push(' ');
        msg.push_str(&format!("Ikona .exe: {e}"));
    }
    msg.push(' ');
    msg.push_str(&format!("Placeholder: {placeholder_error}"));
    Err(msg)
}

/// Semafor limitujący równoległe generacje miniatur grafiki.
fn thumb_semaphore() -> &'static tokio::sync::Semaphore {
    static LIMIT: OnceLock<tokio::sync::Semaphore> = OnceLock::new();
    LIMIT.get_or_init(|| tokio::sync::Semaphore::new(MAX_CONCURRENT_THUMBS))
}

/// Najdłuższy bok miniatury dla rodzaju grafiki (`None` = bez miniatur).
fn thumb_max_side(kind: ArtKind) -> Option<u32> {
    match kind {
        ArtKind::Grid => Some(THUMB_GRID_MAX_SIDE),
        ArtKind::Hero => Some(THUMB_HERO_MAX_SIDE),
        ArtKind::Header => Some(THUMB_HEADER_MAX_SIDE),
        ArtKind::Icon => Some(THUMB_ICON_MAX_SIDE),
        ArtKind::Logo => None,
    }
}

/// Ścieżka miniatury obok oryginału: `{stem}_thumb.jpg` (`Grid`, `Hero`,
/// `Header`) albo `{stem}_thumb.png` (`Icon`). Nazwa z sufiksem `_thumb` nigdy
/// nie koliduje z [`cached_file`] (szuka wyłącznie `{cache_stem}.{ext}`), więc
/// miniatura nie zostanie wybrana jako oryginał ani przez kaskadę
/// `resolve_art`.
fn thumb_path(orig: &Path, kind: ArtKind) -> Option<PathBuf> {
    let ext = match kind {
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => "jpg",
        ArtKind::Icon => "png",
        ArtKind::Logo => return None,
    };
    let stem = orig.file_stem()?.to_str()?;
    let parent = orig.parent()?;
    Some(parent.join(format!("{stem}_thumb.{ext}")))
}

/// `mtime` pliku (brak odczytu → `None`).
fn modified_time(path: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
}

/// Cache pozytywnych wyników pełnej walidacji miniatur: ścieżka pliku →
/// `(mtime, rozmiar)` pliku, dla którego pełny dekod zakończył się sukcesem.
type ThumbValidCache = HashMap<PathBuf, (std::time::SystemTime, u64)>;

fn thumb_valid_cache() -> &'static Mutex<ThumbValidCache> {
    static CACHE: OnceLock<Mutex<ThumbValidCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Pełny dekod miniatury (zamiast samego nagłówka) — wykrywa obciętą/uszkodzoną
/// miniaturę, której nagłówek wymiarów jest poprawny. Dla JPEG dodatkowo
/// wymagany jest znacznik EOI (`FF D9`) w pliku (tolerujemy śmieci/trailer po
/// EOI), bo dekoder bywa łagodny i zwraca częściowy obraz zamiast błędu przy
/// obciętym strumieniu.
fn thumb_fully_decodes(thumb: &Path) -> bool {
    let Ok(bytes) = std::fs::read(thumb) else {
        return false;
    };
    if bytes.starts_with(&[0xFF, 0xD8])
        && bytes.windows(2).rposition(|w| w == [0xFF, 0xD9]).is_none()
    {
        return false;
    }
    matches!(image::load_from_memory(&bytes), Ok(img) if img.width() > 0 && img.height() > 0)
}

/// Zapisuje pozytywny wynik walidacji miniatury w [`thumb_valid_cache`]
/// (ew. czyści cache po przekroczeniu limitu wpisów).
fn thumb_cache_remember(thumb: &Path, stamp: (std::time::SystemTime, u64)) {
    if let Ok(mut cache) = thumb_valid_cache().lock() {
        if cache.len() >= THUMB_VALID_CACHE_MAX {
            cache.clear();
        }
        cache.insert(thumb.to_path_buf(), stamp);
    }
}

/// Czy istniejąca miniatura jest niepusta, ma poprawny obraz i nie jest
/// starsza od oryginału? Uszkodzony albo przestarzały plik → `false`
/// (regeneracja).
///
/// Walidacja robi **pełny dekod** (samo `image_dimensions` przepuszczało
/// obcięty JPEG z poprawnym nagłówkiem). Żeby nie płacić za to przy każdym
/// `get_game_art(thumb=true)`, wynik pozytywny trafia do [`thumb_valid_cache`]
/// per `(ścieżka, mtime, rozmiar)` — pełny dekod idzie tylko raz na plik
/// w procesie, a kolejne odczyty to jeden wpis w mapie (tanio jak dawny
/// nagłówek). Wynik negatywny nie jest cache'owany (i tak kończy się
/// regeneracją, która zmienia plik).
fn thumb_usable(thumb: &Path, orig_mtime: std::time::SystemTime) -> bool {
    let Ok(meta) = std::fs::metadata(thumb) else {
        return false;
    };
    if !meta.is_file() || meta.len() == 0 {
        return false;
    }
    let Ok(thumb_mtime) = meta.modified() else {
        return false;
    };
    if thumb_mtime < orig_mtime {
        return false;
    }
    let stamp = (thumb_mtime, meta.len());
    if let Ok(cache) = thumb_valid_cache().lock() {
        if cache.get(thumb) == Some(&stamp) {
            return true;
        }
    }
    if !thumb_fully_decodes(thumb) {
        return false;
    }
    thumb_cache_remember(thumb, stamp);
    true
}

/// Synchroniczna próba miniatury: zwraca ścieżkę miniatury albo oryginał.
///
/// Każdy błąd (dekodowanie, kodowanie, zapis, brak `mtime`) kończy się
/// `log::warn!` i zwrotem oryginału — miniatura nigdy nie jest wymagana.
fn thumb_generate_or_reuse(orig: &Path, kind: ArtKind, thumb: &Path) -> PathBuf {
    let Some(orig_mtime) = modified_time(orig) else {
        log::warn!(
            "Miniatura grafiki pominięta — brak daty modyfikacji oryginału: {}",
            orig.display()
        );
        return orig.to_path_buf();
    };
    if thumb_usable(thumb, orig_mtime) {
        return thumb.to_path_buf();
    }
    let Some(max_side) = thumb_max_side(kind) else {
        return orig.to_path_buf();
    };
    let img = match image::open(orig) {
        Ok(img) => img,
        Err(e) => {
            log::warn!(
                "Nie udało się zdekodować grafiki {} do miniatury: {e}",
                orig.display()
            );
            return orig.to_path_buf();
        }
    };
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return orig.to_path_buf();
    }
    // Oryginał już mieści się w limicie — bez upscalingu, zwracamy oryginał.
    if w <= max_side && h <= max_side {
        return orig.to_path_buf();
    }
    let (nw, nh) = if w >= h {
        (
            max_side,
            ((h as u64 * max_side as u64) / w as u64).max(1) as u32,
        )
    } else {
        (
            ((w as u64 * max_side as u64) / h as u64).max(1) as u32,
            max_side,
        )
    };
    let bytes = match kind {
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {
            use image::ImageEncoder;
            // Przezroczystość komponujemy na tle `THUMB_JPEG_BG` jeszcze przed
            // RGB: `to_rgb8()` zrzucał alfę (przezroczysty PNG → czarne tło).
            // Najpierw premultiply (R,G,B * a / 255) — resize na straight
            // alfie dawał ciemną obwódkę na krawędziach przezroczystych PNG.
            // Po premultiply wzór upraszcza się do
            // out = src_premul + (bg * (255-a) + 127) / 255.
            let mut premul = img.to_rgba8();
            for px in premul.pixels_mut() {
                let a = u32::from(px[3]);
                for ch in &mut px.0[..3] {
                    *ch = ((u32::from(*ch) * a + 127) / 255) as u8;
                }
            }
            let resized =
                image::imageops::resize(&premul, nw, nh, image::imageops::FilterType::Lanczos3);
            let mut rgb = image::RgbImage::new(nw, nh);
            for (dst, src) in rgb.pixels_mut().zip(resized.pixels()) {
                let inv = 255 - u32::from(src[3]);
                let blend = |c: u8, bg: u8| -> u8 {
                    (u32::from(c) + (u32::from(bg) * inv + 127) / 255).min(255) as u8
                };
                *dst = image::Rgb([
                    blend(src[0], THUMB_JPEG_BG[0]),
                    blend(src[1], THUMB_JPEG_BG[1]),
                    blend(src[2], THUMB_JPEG_BG[2]),
                ]);
            }
            let mut out: Vec<u8> = Vec::new();
            let encoder =
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, THUMB_JPEG_QUALITY);
            if let Err(e) = encoder.write_image(
                rgb.as_raw(),
                nw,
                nh,
                image::ExtendedColorType::Rgb8,
            ) {
                log::warn!(
                    "Nie udało się zakodować miniatury JPEG {}: {e}",
                    thumb.display()
                );
                return orig.to_path_buf();
            }
            out
        }
        ArtKind::Icon => {
            let rgba = img.to_rgba8();
            let resized =
                image::imageops::resize(&rgba, nw, nh, image::imageops::FilterType::Lanczos3);
            match encode_png(&resized) {
                Ok(bytes) => bytes,
                Err(e) => {
                    log::warn!(
                        "Nie udało się zakodować miniatury PNG {}: {e}",
                        thumb.display()
                    );
                    return orig.to_path_buf();
                }
            }
        }
        _ => return orig.to_path_buf(),
    };
    if let Err(e) = write_bytes_atomic(thumb, &bytes) {
        log::warn!("Nie udało się zapisać miniatury {}: {e}", thumb.display());
        return orig.to_path_buf();
    }
    // Oryginał podmieniony w trakcie dekodowania/generowania? Zapisana
    // miniatura ma świeższy `mtime` niż nowy oryginał, więc `thumb_usable`
    // uznałby ją za aktualną na stałe — trzeba ją usunąć i zwrócić oryginał.
    if modified_time(orig) != Some(orig_mtime) {
        if let Err(e) = std::fs::remove_file(thumb) {
            log::warn!(
                "Nie udało się usunąć nieaktualnej miniatury {}: {e}",
                thumb.display()
            );
        }
        log::warn!(
            "Oryginał grafiki zmienił się w trakcie generowania miniatury — pomijam: {}",
            orig.display()
        );
        return orig.to_path_buf();
    }
    // Zapisana miniatura od razu trafia do cache walidacji — pierwszy odczyt
    // po generacji nie płaci pełnego dekodu w `thumb_usable`.
    if let (Some(mtime), Ok(meta)) = (modified_time(thumb), std::fs::metadata(thumb)) {
        if meta.is_file() && meta.len() > 0 {
            thumb_cache_remember(thumb, (mtime, meta.len()));
        }
    }
    thumb.to_path_buf()
}

/// Zwraca miniaturę `orig` albo sam oryginał (brak potrzeby, GIF, błąd).
///
/// Generacja idzie w `spawn_blocking` pod semaforem [`thumb_semaphore`], żeby
/// nie blokować wątku async. Funkcja nigdy nie zwraca `Err`.
async fn thumb_or_original(orig: PathBuf, kind: ArtKind) -> PathBuf {
    if thumb_max_side(kind).is_none() || is_placeholder_path(&orig) {
        return orig;
    }
    let is_gif = orig
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("gif"))
        .unwrap_or(false);
    if is_gif {
        return orig;
    }
    let Some(thumb) = thumb_path(&orig, kind) else {
        return orig;
    };
    let fallback = orig.clone();
    let _permit = match thumb_semaphore().acquire().await {
        Ok(permit) => permit,
        Err(e) => {
            log::warn!("Semafor miniatur grafiki niedostępny: {e}");
            return orig;
        }
    };
    match tauri::async_runtime::spawn_blocking(move || {
        thumb_generate_or_reuse(&orig, kind, &thumb)
    })
    .await
    {
        Ok(path) => path,
        Err(e) => {
            log::warn!("Generowanie miniatury grafiki przerwane: {e}");
            fallback
        }
    }
}

/// Komenda Tauri: zwraca absolutną ścieżkę grafiki (front robi `convertFileSrc`).
///
/// `thumb = Some(true)` → pochodna miniatura (`{stem}_thumb.jpg` dla
/// `grid`/`hero`/`header`, `{stem}_thumb.png` dla `icon`) albo oryginał, gdy
/// miniatura nie ma zastosowania lub nie udało się jej wygenerować.
#[tauri::command]
pub async fn get_game_art(
    platform: String,
    id: String,
    name: String,
    kind: String,
    accent: Option<String>,
    thumb: Option<bool>,
) -> Result<String, String> {
    let art_kind = ArtKind::parse(&kind)?;
    let mut path = resolve_art(&platform, &id, &name, art_kind, accent.as_deref()).await?;
    if thumb == Some(true) {
        path = thumb_or_original(path, art_kind).await;
    }
    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Ścieżka grafiki zawiera znaki nieobsługiwane przez Windows".to_string())
}

/// Komenda Tauri: ustawia (`Some`) lub usuwa (`None`) własną grafikę gry
/// w `library.json`. `kind` ∈ `grid|hero|logo|header|icon`.
///
/// Klucz mapy `art`: `"{platform}:{id}"` (jak w `user_override`). Dla `grid`
/// wpis trafia dodatkowo do `Library::covers` (zgodność z etapem B4E), a przy
/// `None` czyszczone są oba miejsca. Zapis atomowy i idempotentny.
#[tauri::command]
pub fn set_game_art(
    platform: String,
    id: String,
    kind: String,
    path: Option<String>,
) -> Result<(), String> {
    if platform.trim().is_empty() || id.trim().is_empty() {
        return Err("Nie podano gry, dla której ustawić grafikę".to_string());
    }

    let art_kind = ArtKind::parse(&kind)?;
    let kind_name = art_kind.as_str().to_string();
    let key = library_key(&platform, &id);

    // Praca na plikach (walidacja + kopiowanie nadpisania) poza blokadą
    // biblioteki — lock trzymamy tylko przez sam odczyt–modyfikacja–zapis.
    let stored = match path.as_deref().map(str::trim).filter(|p| !p.is_empty()) {
        Some(raw) => {
            // Ta sama walidacja co `inspect_art_file`: błędy blokują zapis,
            // zanim cokolwiek trafi do `library.json` lub cache.
            let inspect_kind = if art_kind == ArtKind::Icon {
                InspectKind::Icon
            } else {
                InspectKind::Cover
            };
            let inspection = validate_art_file(
                Path::new(raw),
                inspect_kind,
                crate::config::art_max_bytes(),
            );
            if !inspection.errors.is_empty() {
                return Err(inspection.errors.join("\n"));
            }
            // Plik spoza cache jest kopiowany do
            // `covers\{platform}\{id}\{kind}.{ext}` — assetProtocol ma zakres
            // tylko na `%LOCALAPPDATA%\FinalLauncher`.
            let stored = path_string(&import_override(&platform, &id, art_kind, raw)?);
            if stored.is_empty() {
                return Err(format!(
                    "Ścieżka grafiki zawiera znaki nieobsługiwane przez Windows: {raw}"
                ));
            }
            stored
        }
        None => {
            // Reset = „wróć do domyślnej”: znika wyłącznie nadpisanie tego
            // rodzaju (wpis + jego plik). Cache domyślny (m.in. `grid_wide.*`,
            // czyli baner) zostaje, więc `resolve_art` od razu serwuje grafikę
            // bazową, a nie placeholder.
            return reset_game_art(&platform, &id, art_kind);
        }
    };

    crate::config::update_library(move |library| {
        library
            .art
            .entry(key.clone())
            .or_default()
            .insert(kind_name.clone(), stored.clone());
        if art_kind == ArtKind::Grid {
            library.covers.insert(key, stored);
        }
        Ok(())
    })
}

/// Ścieżka nadpisania użytkownika zapisana w bibliotece (bez mutacji map).
///
/// `Grid` czyta `Library::covers`, pozostałe rodzaje `Library::art`.
fn stored_override_path(
    library: &crate::config::Library,
    key: &str,
    kind: ArtKind,
) -> Option<PathBuf> {
    let art_path = || {
        library
            .art
            .get(key)
            .and_then(|kinds| kinds.get(kind.as_str()))
            .cloned()
    };
    let raw = if kind == ArtKind::Grid {
        // `covers` jest źródłem prawdy dla okładki; `art.grid` to zapas przy
        // niespójnym starym `library.json`.
        library.covers.get(key).cloned().or_else(art_path)
    } else {
        art_path()
    }?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(PathBuf::from(trimmed))
    }
}

/// Czy `path` to plik nadpisania użytkownika (`{kind}.{ext}`) w katalogu gry?
///
/// Cache domyślny (`grid_wide.*` dla `Grid`, pliki pobrane z CDN/SGDB) oraz
/// pliki spoza katalogu gry nie są nadpisaniem — reset ich nie kasuje.
fn is_override_file(path: &Path, dir: &Path, kind: ArtKind) -> bool {
    let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let in_dir = path
        .parent()
        .map(|parent| canonical(parent) == canonical(dir))
        .unwrap_or(false);
    if !in_dir {
        return false;
    }
    let stem_ok = path
        .file_stem()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case(kind.as_str()))
        .unwrap_or(false);
    let ext_ok = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| CACHE_EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
        .unwrap_or(false);
    stem_ok && ext_ok
}

/// Usuwa wpisy nadpisania danego rodzaju grafiki z biblioteki (w pamięci).
///
/// `Grid` czyści też `covers`, bo frontend czyta okładkę właśnie stamtąd.
fn drop_art_entries(library: &mut crate::config::Library, key: &str, kind: ArtKind) {
    if kind == ArtKind::Grid {
        library.covers.remove(key);
    }
    let mut drop_art = false;
    if let Some(kinds) = library.art.get_mut(key) {
        kinds.remove(kind.as_str());
        drop_art = kinds.is_empty();
    }
    if drop_art {
        library.art.remove(key);
    }
}

/// Kasuje plik nadpisania `{kind}.{ext}` w katalogu gry, jeśli biblioteka na
/// niego wskazuje (a nie jest to plik cache domyślny). Wyłącznie I/O dyskowe —
/// **nie** modyfikuje biblioteki, więc można ją wołać poza blokadą RMW.
fn remove_override_file(
    library: &crate::config::Library,
    key: &str,
    kind: ArtKind,
    dir: &Path,
) -> Result<(), String> {
    if let Some(path) = stored_override_path(library, key, kind) {
        if is_override_file(&path, dir, kind) && path.is_file() {
            std::fs::remove_file(&path).map_err(|e| {
                format!(
                    "Nie udało się usunąć pliku nadpisania grafiki {}: {e}",
                    path.display()
                )
            })?;
        }
    }
    Ok(())
}

/// Pełny reset jednego rodzaju grafiki do stanu bazowego: usuwa wpisy
/// `art`/`covers` w `library.json` i plik nadpisania użytkownika. Idempotentny.
///
/// Pliki kasujemy **przed** wejściem w `update_library` — I/O dyskowe nie może
/// trzymać globalnej blokady RMW. Ścieżki bierzemy z migawki biblioteki
/// (`get_library`), a domknięcie tylko czyści pola struktury.
fn reset_game_art(platform: &str, id: &str, kind: ArtKind) -> Result<(), String> {
    let key = library_key(platform, id);
    let dir = game_dir(platform, id);
    // Wpisy legacy (podwójny prefiks) też znikają, żeby nadpisanie nie wróciło.
    let legacy = crate::config::legacy_art_key(platform, id).filter(|legacy| *legacy != key);

    let library = crate::config::get_library()?;
    remove_override_file(&library, &key, kind, &dir)?;
    if let Some(legacy) = legacy.as_deref() {
        remove_override_file(&library, legacy, kind, &dir)?;
    }

    crate::config::update_library(|library| {
        drop_art_entries(library, &key, kind);
        if let Some(legacy) = legacy.as_deref() {
            drop_art_entries(library, legacy, kind);
        }
        Ok(())
    })
}

/// Komenda Tauri: usuwa ręczne nadpisanie grafiki `grid` (okładka kafelka) dla
/// gry Steam o podanym `app_id` — czyści wpisy `covers["steam:{app_id}"]` oraz
/// `art["steam:{app_id}"]["grid"]` w `library.json` i kasuje plik nadpisania
/// `grid.{jpg|png|webp}` z katalogu cache gry. Cache domyślny (`grid_wide.*`,
/// czyli baner) zostaje nietknięty, więc kolejne `ensure_game_art` serwuje go
/// bez sieci.
///
/// Operacja jest idempotentna: brak wpisu/pliku nie jest błędem.
#[tauri::command]
pub fn clear_game_art(app_id: String) -> Result<(), String> {
    let id = app_id.trim().to_string();
    if id.is_empty() {
        return Err("Nie podano appid gry, dla której usunąć grafikę".to_string());
    }

    reset_game_art("steam", &id, ArtKind::Grid)
}

// ---------------------------------------------------------------------------
// Ikona z `.exe` (etap 4)
//
// Reużywa `icons::render_icon` (ta sama ekstrakcja co `get_game_icon`), ale
// wynik jest skalowany do 256×256 i zapisywany w katalogu gry jako
// `icon-local.png` (osobno od cache `icon.png`, żeby nie mylić źródeł).
// ---------------------------------------------------------------------------

/// Wynik jednego przebiegu skanu: ścieżka `.exe` gry (jeśli istnieje) oraz
/// katalog instalacji z tego samego wpisu [`crate::models::Game`].
pub(crate) struct LocalGamePaths {
    pub(crate) exe: Option<String>,
    pub(crate) install_dir: Option<String>,
}

/// Ścieżka `.exe` i katalog instalacji gry: najpierw własne gry z `library.json`,
/// potem skan platformy.
///
/// Battle.net jest skanowany z rejestru i nie wymaga katalogu platformy —
/// `resolve_platform_path("battlenet")` może zwrócić `None`, gdy klient nie
/// został wykryty w standardowych lokalizacjach.
pub(crate) fn exe_path_for(platform: &str, id: &str, name: &str) -> Option<LocalGamePaths> {
    let target_id = id.trim();
    let target_name = name.trim();
    // Biblioteka nieczytelna → brak ścieżki `.exe`; kaskada przechodzi do skanu platformy.
    let library = crate::config::get_library().ok()?;

    if let Some(game) = library.custom_games.iter().find(|g| {
        (!target_id.is_empty() && g.id.trim() == target_id)
            || (!target_name.is_empty() && g.name.trim().eq_ignore_ascii_case(target_name))
    }) {
        let raw = game.exe_path.trim();
        if !raw.is_empty() && Path::new(raw).is_file() {
            // Własna gra nie niesie katalogu instalacji — tylko ścieżkę `.exe`.
            return Some(LocalGamePaths {
                exe: Some(raw.to_string()),
                install_dir: None,
            });
        }
    }

    let (key, games) = scan_platform_games(platform)?;
    resolve_scanned_paths(key, &games, target_id, target_name)
}

/// Klucz platformy dla artworku — te same aliasy co `launchers::canonical_platform`,
/// ograniczone do platform, które artwork umie skanować.
fn canonical_artwork_platform(platform: &str) -> Option<&'static str> {
    match platform.trim().to_lowercase().as_str() {
        "steam" => Some("steam"),
        "epic" | "epic games" => Some("epic"),
        "gog" | "gog galaxy" => Some("gog"),
        "ea" | "ea app" | "ea games" | "origin" => Some("ea"),
        "ubisoft" | "uplay" | "ubisoft connect" => Some("ubisoft"),
        "battlenet" | "battle.net" | "blizzard" => Some("battlenet"),
        "itch" | "itch.io" => Some("itch"),
        _ => None,
    }
}

/// Skanuje platformę tym samym skanerem co główny skan (`scan_all_games`).
///
/// Epic, EA i Battle.net skanują także źródła niezależne od katalogu platformy
/// (`.egstore`, wpisy Uninstall, rejestr Battle.net), więc działają również,
/// gdy `resolve_platform_path` zwróci `None`. Pozostałe platformy wymagają
/// katalogu (brak → `None`, równoważne pustej liście w głównym skanie).
fn scan_platform_games(platform: &str) -> Option<(&'static str, Vec<crate::models::Game>)> {
    let key = canonical_artwork_platform(platform)?;
    let games = match key {
        // Epic w głównym skanie: `.item` manifesty + katalogi `.egstore`.
        "epic" => {
            let root = crate::launchers::resolve_platform_path(platform);
            crate::launchers::epic::scan_installed(root.as_deref())
        }
        // EA w głównym skanie: Uninstall + `installerdata.xml` bez wymaganego roota.
        "ea" => {
            let root = crate::launchers::resolve_platform_path(platform);
            crate::launchers::ea::scan_games_any(root.as_deref())
        }
        "battlenet" => crate::launchers::battlenet::scan_installed(),
        _ => {
            let root = crate::launchers::resolve_platform_path(platform)?;
            match key {
                "steam" => crate::launchers::steam::scan_games(&root),
                "gog" => crate::launchers::gog::scan_games(&root),
                "ubisoft" => crate::launchers::ubisoft::scan_games(&root),
                "itch" => crate::launchers::itch::scan_games(&root),
                _ => return None,
            }
        }
    };
    Some((key, games))
}

/// Wybiera ścieżki `.exe` i katalog instalacji z wpisu skanu platformy.
///
/// Dla Epic: gdy cel ma `install_dir`, ale brak `exe_path` (content-only wpisy
/// z pustym `LaunchExecutable`, np. LEGO Fortnite dzielące katalog z główną
/// grą), fallback wybiera `.exe` rodzeństwa z tego samego katalogu instalacji.
/// Nie zmienia to skanu/launchowania — dotyczy tylko rozwiązywania ikony.
fn resolve_scanned_paths(
    platform_key: &str,
    games: &[crate::models::Game],
    target_id: &str,
    target_name: &str,
) -> Option<LocalGamePaths> {
    let matches_target = |g: &crate::models::Game| {
        (!target_id.is_empty() && g.id.trim() == target_id)
            || (!target_name.is_empty() && g.name.trim().eq_ignore_ascii_case(target_name))
    };
    let game = games.iter().find(|g| matches_target(g))?;
    let exe = game
        .exe_path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty() && Path::new(p).is_file())
        .map(str::to_string);
    let install_dir = game
        .install_dir
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string);

    let exe = if exe.is_none() && platform_key == "epic" {
        install_dir.as_deref().and_then(|dir| {
            let siblings: Vec<(Option<String>, Option<String>)> = games
                .iter()
                .map(|g| (g.exe_path.clone(), g.install_dir.clone()))
                .collect();
            pick_epic_sibling_exe(dir, &siblings, |p| Path::new(p).is_file())
        })
    } else {
        exe
    };

    Some(LocalGamePaths { exe, install_dir })
}

/// Normalizuje katalog instalacji do porównania: białe znaki, ukośniki jak
/// w Windows, końcowe separatory usunięte, małe litery.
fn normalize_install_dir(raw: &str) -> String {
    let replaced = raw.trim().replace('/', "\\");
    replaced.trim_end_matches('\\').to_lowercase()
}

/// Wybiera `.exe` z innego wpisu Epic o tym samym katalogu instalacji.
///
/// `target_dir` — katalog instalacji wpisu bez własnego `exe_path`; `siblings` —
/// pary `(exe_path, install_dir)` ze skanu Epic; `exists` — test istnienia
/// pliku (wstrzykiwany, żeby funkcja była czysta i testowalna bez dysku).
///
/// Deterministycznie: przy wielu pasujących plikach wybierany jest pierwszy
/// leksykograficznie `.exe` (kolejność `read_dir` nie jest gwarantowana).
fn pick_epic_sibling_exe<F>(
    target_dir: &str,
    siblings: &[(Option<String>, Option<String>)],
    exists: F,
) -> Option<String>
where
    F: Fn(&str) -> bool,
{
    let wanted = normalize_install_dir(target_dir);
    if wanted.is_empty() {
        return None;
    }
    let mut candidates: Vec<String> = siblings
        .iter()
        .filter_map(|(exe, dir)| {
            let dir = dir.as_deref()?;
            if normalize_install_dir(dir) != wanted {
                return None;
            }
            let exe = exe.as_deref()?.trim();
            if exe.is_empty() || !exists(exe) {
                return None;
            }
            let is_exe = Path::new(exe)
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("exe"))
                .unwrap_or(false);
            is_exe.then(|| exe.to_string())
        })
        .collect();
    candidates.sort();
    candidates.dedup();
    candidates.into_iter().next()
}

/// `appid` z identyfikatora GOG: `gog:` jest prefiksem platformy, nie częścią id
/// (`gog:1423049311` → `1423049311`). Porównanie prefiksu bez względu na wielkość liter.
fn gog_app_id(id: &str) -> &str {
    let raw = id.trim();
    raw.get(..4)
        .filter(|prefix| prefix.eq_ignore_ascii_case("gog:"))
        .map(|_| &raw[4..])
        .unwrap_or(raw)
}

/// Oficjalna ikona GOG w katalogu gry: `<install_dir>\goggame-<appid>.ico`.
///
/// GOG zapisuje akwizycję ikony obok plików gry, a `exe_path` w bibliotece bywa
/// launcherem (`REDprelauncher.exe` dla Cyberpunk 2077), nie samą grą.
fn gog_icon_file(id: &str, install_dir: Option<&str>) -> Option<PathBuf> {
    let dir = install_dir.map(str::trim).filter(|d| !d.is_empty())?;
    let appid = gog_app_id(id);
    if appid.is_empty() {
        return None;
    }
    let path = Path::new(dir).join(format!("goggame-{appid}.ico"));
    path.is_file().then_some(path)
}

/// Dekoduje plik `.ico` wybierając największą ramkę (256×256) — `image` robi to
/// sam, więc resize Lanczos3 w kaskadzie pracuje już na właściwej rozdzielczości.
fn decode_ico_file(path: &Path) -> Option<image::RgbaImage> {
    image::open(path).ok().map(|img| img.to_rgba8())
}

/// Katalogi pomijane przy szukaniu `.ico` w podkatalogach gry (instalatory,
/// narzędzia, silniki — ich ikony nie są ikonami gry).
fn is_ignored_ico_dir(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const IGNORED: [&str; 10] = [
        "uninstall",
        "uninst",
        "redist",
        "vcredist",
        "directx",
        "support",
        "engine",
        "prereq",
        "backup",
        "crash",
    ];
    IGNORED.iter().any(|part| lower.contains(part))
}

/// Zbiera pliki `.ico` z jednego katalogu (bez rekurencji) wraz z rozmiarem.
fn collect_ico_files(dir: &Path, out: &mut Vec<(PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_ico = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("ico"))
            .unwrap_or(false);
        if !is_ico {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or(0);
        out.push((path, size));
    }
}

/// Zbiera `.ico` z podkatalogów do `depth` poziomów (posortowane katalogi —
/// deterministycznie), pomijając katalogi narzędziowe.
fn collect_nested_icos(dir: &Path, depth: u8, out: &mut Vec<(PathBuf, u64)>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for sub in subdirs {
        let Some(name) = sub.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if is_ignored_ico_dir(name) {
            continue;
        }
        collect_ico_files(&sub, out);
        if depth > 1 {
            collect_nested_icos(&sub, depth - 1, out);
        }
    }
}

/// Największy `.ico`; remis rozstrzyga leksykograficznie niższa ścieżka
/// (wielkość liter bez znaczenia) — wynik niezależny od kolejności wejścia.
fn pick_best_ico(candidates: &[(PathBuf, u64)]) -> Option<PathBuf> {
    candidates
        .iter()
        .min_by(|(path_a, size_a), (path_b, size_b)| {
            size_b.cmp(size_a).then_with(|| {
                path_a
                    .to_string_lossy()
                    .to_lowercase()
                    .cmp(&path_b.to_string_lossy().to_lowercase())
            })
        })
        .map(|(path, _)| path.clone())
}

/// Szuka `.ico` gry w katalogu instalacji: najpierw root (płasko), dopiero gdy
/// tam brak — podkatalogi do 2 poziomów (np. `gmxp-cfg\setup\MainIcon.ico`).
fn find_install_dir_ico(install_dir: &Path) -> Option<PathBuf> {
    let mut root_candidates = Vec::new();
    collect_ico_files(install_dir, &mut root_candidates);
    if let Some(best) = pick_best_ico(&root_candidates) {
        return Some(best);
    }
    let mut nested = Vec::new();
    collect_nested_icos(install_dir, 2, &mut nested);
    pick_best_ico(&nested)
}

/// Identyfikator źródła ikony lokalnej zapisywany w markerze obok PNG.
fn icon_source_marker(kind: &str, source: &Path) -> String {
    format!(
        "{LOCAL_ICON_SOURCE_TAG}|{kind}|{}",
        source.to_string_lossy()
    )
}

/// Czy istniejący `icon-local.png` jest aktualny? Wymaga świeżego pliku,
/// markera źródła w bieżącej wersji reguł i istniejącego pliku źródłowego.
/// Brak markera (ikona sprzed wprowadzenia markera) lub niezgodność → `false`
/// (regeneracja z aktualnie preferowanego źródła).
fn local_icon_is_current(icon: &Path, marker: &Path) -> bool {
    if !is_fresh(icon) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(marker) else {
        return false;
    };
    let text = text.trim();
    let mut parts = text.split('|');
    let tag = parts.next().unwrap_or("");
    let kind = parts.next().unwrap_or("");
    let source = parts.next().unwrap_or("");
    if tag != LOCAL_ICON_SOURCE_TAG || kind.is_empty() || source.is_empty() {
        return false;
    }
    // Ścieżka źródła nie może zawierać `|` (niedozwolony w ścieżkach Windows).
    if parts.next().is_some() {
        return false;
    }
    Path::new(source).is_file()
}

/// Wybiera ikonę lokalną spośród dostępnych źródeł i zwraca obraz wraz z
/// identyfikatorem źródła (markerem). Kolejność: GOG `.ico` → Epic `.ico` z
/// katalogu instalacji → `DisplayIcon` z rejestru → ekstrakcja z `.exe`.
fn build_local_icon(
    platform: &str,
    id: &str,
    paths: &LocalGamePaths,
) -> Result<(image::RgbaImage, String), String> {
    // 1. GOG zapisuje oficjalną ikonę `goggame-<appid>.ico` w katalogu gry,
    //    a `.exe` z wpisu biblioteki bywa launcherem (`REDprelauncher.exe`
    //    dla Cyberpunk 2077), nie samą grą — dlatego `.ico` ma pierwszeństwo.
    if platform.trim().eq_ignore_ascii_case("gog") {
        if let Some(ico) = gog_icon_file(id, paths.install_dir.as_deref()) {
            if let Some(icon) = decode_ico_file(&ico) {
                return Ok((icon, icon_source_marker("gog-ico", &ico)));
            }
        }
    }

    // 1b. Epic: `.ico` z katalogu gry (`launchpoint.ico` / `gmxp-cfg\setup\MainIcon.ico`)
    //     ma pierwszeństwo przed ikoną wrappera/launchera z `.exe`.
    if canonical_artwork_platform(platform) == Some("epic") {
        if let Some(ico) = paths
            .install_dir
            .as_deref()
            .and_then(|d| find_install_dir_ico(Path::new(d)))
        {
            if let Some(icon) = decode_ico_file(&ico) {
                return Ok((icon, icon_source_marker("epic-ico", &ico)));
            }
        }
    }

    // 2. `DisplayIcon` wpisu deinstalacji w rejestrze — oficjalny zasób
    //    instalatora (dokładnie stamtąd Windows bierze ikony „Zainstalowane
    //    aplikacje”). Dopasowanie po katalogu instalacji, bo nazwy gier
    //    kolidują („Cyberpunk 2077”, „…REDmod”, „…Phantom Liberty”).
    //    Brak `install_dir` w bibliotece → katalog pliku `.exe`.
    let install_dir = paths
        .install_dir
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| {
            paths
                .exe
                .as_deref()
                .and_then(|exe| Path::new(exe).parent())
                .map(Path::to_path_buf)
        });
    if let Some(entry) = install_dir
        .as_deref()
        .and_then(crate::uninstall_icons::display_icon_for_install_dir)
    {
        if let Some(icon) = load_display_icon(&entry) {
            return Ok((icon, icon_source_marker("display-icon", &entry.path)));
        }
    }

    // 3. Ostatnia deska: ekstrakcja ikony z `.exe` gry.
    let exe = paths
        .exe
        .as_deref()
        .ok_or_else(|| "Nie udało się ustalić ikony gry (brak .ico i .exe).".to_string())?;
    let icon = crate::icons::render_icon(exe)
        .map_err(|e| format!("ekstrakcja z {exe} nie powiodła się: {e}"))?;
    Ok((icon, icon_source_marker("exe", Path::new(exe))))
}

/// Ładuje ikonę wskazaną przez `DisplayIcon` wpisu deinstalacji: `.ico` przez
/// [`decode_ico_file`], `.exe`/`.dll` przez [`crate::icons::render_icon_indexed`]
/// (konkretny zasób `index`, np. `shell32.dll,-123`). Gdy zasób nie istnieje,
/// schodzimy do głównej ikony pliku, żeby jeden zepsuty wpis nie zabił kaskady.
fn load_display_icon(entry: &crate::uninstall_icons::DisplayIcon) -> Option<image::RgbaImage> {
    let ext = entry
        .path
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase());
    match ext.as_deref() {
        Some("ico") => decode_ico_file(&entry.path),
        Some("exe") | Some("dll") => {
            let path = entry.path.to_str()?;
            crate::icons::render_icon_indexed(path, entry.index)
                .or_else(|_| crate::icons::render_icon(path))
                .ok()
        }
        _ => None,
    }
}

/// Krok kaskady: ikona lokalna zapisana jako `icon-local.png` 256×256.
///
/// Kolejność źródeł: oficjalna ikona GOG `goggame-<appid>.ico` → ikona Epic
/// z katalogu instalacji (`.ico`) → `DisplayIcon` wpisu deinstalacji (rejestr,
/// dopasowanie po katalogu instalacji) → ekstrakcja z `.exe` gry. Pisze do
/// [`LOCAL_ICON_FILE`] (nie do `icon.png`, który jest wpisem cache dla źródeł
/// zdalnych) i zapisuje obok marker źródła ([`LOCAL_ICON_MARKER_FILE`]).
/// Świeży wynik z aktualnym markerem zwracany od razu; brak/stary marker
/// wymusza regenerację.
async fn exe_icon_resolve(
    platform: &str,
    id: &str,
    name: &str,
    dir: &Path,
) -> Result<PathBuf, String> {
    let existing = dir.join(LOCAL_ICON_FILE);
    if local_icon_is_current(&existing, &dir.join(LOCAL_ICON_MARKER_FILE)) {
        return Ok(existing);
    }

    let platform = platform.to_string();
    let id = id.to_string();
    let name = name.to_string();
    let dir = dir.to_path_buf();

    tauri::async_runtime::spawn_blocking(move || {
        let paths = exe_path_for(&platform, &id, &name)
            .ok_or_else(|| "Nie udało się ustalić ścieżki .exe gry.".to_string())?;
        let (icon, marker) = build_local_icon(&platform, &id, &paths)?;
        let resized =
            image::imageops::resize(&icon, 256, 256, image::imageops::FilterType::Lanczos3);
        let bytes = encode_png(&resized)?;
        let path = dir.join(LOCAL_ICON_FILE);
        write_bytes_atomic(&path, &bytes)?;
        // Marker niekrytyczny: gdy zapis się nie uda, następny odczyt po prostu
        // zregeneruje ikonę (brak markera = nieaktualna).
        let _ = write_bytes_atomic(&dir.join(LOCAL_ICON_MARKER_FILE), marker.as_bytes());
        Ok(path)
    })
    .await
    .map_err(|e| format!("Zadanie ekstrakcji ikony zostało przerwane: {e}"))?
}

// ---------------------------------------------------------------------------
// Placeholder SVG (etap 4)
//
// Ostatni szczebel kaskady. Plik `placeholder.svg` nie jest wpisem cache:
// `cached_file` go pomija, więc późniejsze pobranie prawdziwej grafiki nadal działa.
// ---------------------------------------------------------------------------

/// Nazwa pliku placeholdera w katalogu gry (nie jest wpisem cache).
const PLACEHOLDER_FILE: &str = "placeholder.svg";
/// Domyślny kolor akcentu placeholdera.
const PLACEHOLDER_DEFAULT_ACCENT: &str = "#7c9cff";
/// Przybliżona szerokość zawijania tytułu (znaki).
const PLACEHOLDER_WRAP: usize = 18;

/// Czy ścieżka wskazuje plik placeholdera (nie wolno go traktować jako cache).
fn is_placeholder_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case(PLACEHOLDER_FILE))
        .unwrap_or(false)
}

/// Wymiary placeholdera dla rodzaju grafiki; `None` = placeholder nieobsługiwany.
fn placeholder_dimensions(kind: ArtKind) -> Option<(u32, u32)> {
    match kind {
        ArtKind::Grid => Some((600, 900)),
        ArtKind::Hero => Some((1920, 620)),
        ArtKind::Header => Some((460, 215)),
        ArtKind::Logo | ArtKind::Icon => None,
    }
}

/// Waliduje kolor akcentu (`#RRGGBB`), inaczej zwraca domyślny.
fn normalize_accent(accent: Option<&str>) -> String {
    let Some(raw) = accent else {
        return PLACEHOLDER_DEFAULT_ACCENT.to_string();
    };
    let value = raw.trim();
    let ok = value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|c| c.is_ascii_hexdigit());
    if ok {
        value.to_string()
    } else {
        PLACEHOLDER_DEFAULT_ACCENT.to_string()
    }
}

/// Escapuje znaki specjalne XML (`& < > " '`).
fn xml_escape(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Zawija tytuł do maksymalnie 3 linii po ~18 znaków (bez dzielenia słów,
/// o ile się mieszczą).
fn wrap_title(name: &str) -> Vec<String> {
    let cleaned = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() {
        return vec!["Nieznana gra".to_string()];
    }

    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();

    for word in cleaned.split(' ') {
        let word_len = word.chars().count();
        if word_len > PLACEHOLDER_WRAP {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            let mut chunk = String::new();
            for ch in word.chars() {
                if chunk.chars().count() == PLACEHOLDER_WRAP {
                    lines.push(std::mem::take(&mut chunk));
                }
                chunk.push(ch);
            }
            current = chunk;
            continue;
        }

        if current.is_empty() {
            current.push_str(word);
        } else if current.chars().count() + 1 + word_len <= PLACEHOLDER_WRAP {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.push_str(word);
        }
    }
    if !current.is_empty() {
        lines.push(current);
    }

    if lines.len() > 3 {
        let rest = lines.split_off(2);
        let mut tail = rest.join(" ");
        if tail.chars().count() > PLACEHOLDER_WRAP {
            tail = tail
                .chars()
                .take(PLACEHOLDER_WRAP.saturating_sub(1))
                .collect::<String>();
            tail.push('…');
        }
        lines.push(tail);
    }
    lines
}

/// Buduje treść SVG placeholdera. `None`/błędne wymiary = błąd (logo/icon).
fn placeholder_svg(
    kind: ArtKind,
    name: &str,
    platform: &str,
    accent: Option<&str>,
) -> Result<String, String> {
    let (width, height) = placeholder_dimensions(kind).ok_or_else(|| {
        format!(
            "placeholder nie jest generowany dla typu \"{}\" (frontend ma własną ikonę).",
            kind.as_str()
        )
    })?;

    let accent = normalize_accent(accent);
    let lines = wrap_title(name);
    let longest = lines
        .iter()
        .map(|l| l.chars().count())
        .max()
        .unwrap_or(1)
        .max(1);

    let (min_font, max_font) = match kind {
        ArtKind::Hero => (44.0_f32, 104.0_f32),
        ArtKind::Header => (18.0, 34.0),
        _ => (34.0, 72.0),
    };
    let font = (max_font * (PLACEHOLDER_WRAP as f32 / longest as f32))
        .clamp(min_font, max_font)
        .round();
    let line_height = font * 1.18;
    let center_x = width as f32 / 2.0;
    let title_top = height as f32 * 0.46 - (lines.len() as f32 - 1.0) * line_height / 2.0;

    let mut title = String::new();
    for (index, line) in lines.iter().enumerate() {
        let y = title_top + index as f32 * line_height;
        title.push_str(&format!(
            "<tspan x=\"{:.1}\" y=\"{:.1}\">{}</tspan>",
            center_x,
            y,
            xml_escape(line)
        ));
    }

    let label_text = platform.trim().to_uppercase();
    let mut label = String::new();
    if !label_text.is_empty() {
        let label_size = (font * 0.32).clamp(11.0, 26.0).round();
        let label_y = (title_top + lines.len() as f32 * line_height + font * 0.55)
            .min(height as f32 - label_size * 0.6);
        label = format!(
            "<text x=\"{center_x:.1}\" y=\"{label_y:.1}\" text-anchor=\"middle\" \
font-family=\"Segoe UI, sans-serif\" font-size=\"{label_size:.1}\" \
letter-spacing=\"{tracking:.1}\" fill=\"{accent}\" opacity=\"0.75\">{text}</text>",
            tracking = font * 0.12,
            text = xml_escape(&label_text)
        );
    }

    Ok(format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
viewBox=\"0 0 {width} {height}\" role=\"img\" aria-label=\"{aria}\">\n\
<defs><linearGradient id=\"flBg\" x1=\"0\" y1=\"0\" x2=\"1\" y2=\"1\">\
<stop offset=\"0%\" stop-color=\"#14161c\"/>\
<stop offset=\"55%\" stop-color=\"#171a22\"/>\
<stop offset=\"100%\" stop-color=\"#1d2130\"/>\
</linearGradient></defs>\n\
<rect width=\"{width}\" height=\"{height}\" fill=\"url(#flBg)\"/>\n\
<rect x=\"0.5\" y=\"0.5\" width=\"{inner_w}\" height=\"{inner_h}\" fill=\"none\" \
stroke=\"#ffffff\" stroke-opacity=\"0.08\" stroke-width=\"1\"/>\n\
<text text-anchor=\"middle\" font-family=\"Segoe UI, sans-serif\" font-size=\"{font:.1}\" \
font-weight=\"600\" fill=\"#e8eaf0\">{title}</text>\n{label}\n</svg>\n",
        inner_w = width.saturating_sub(1),
        inner_h = height.saturating_sub(1),
        aria = xml_escape(name.trim()),
    ))
}

/// Zapisuje placeholder do `{dir}/placeholder.svg` i zwraca jego ścieżkę.
fn placeholder_resolve(
    kind: ArtKind,
    name: &str,
    platform: &str,
    accent: Option<&str>,
    dir: &Path,
) -> Result<PathBuf, String> {
    let svg = placeholder_svg(kind, name, platform, accent)?;
    let path = dir.join(PLACEHOLDER_FILE);
    write_bytes_atomic(&path, svg.as_bytes())?;
    Ok(path)
}

// ---------------------------------------------------------------------------
// SteamGridDB (etap 2)
//
// Klucz API to zwykły wpis `widget_config.json` (`steamgriddb_api_key`), zapisywany
// przez front istniejącym `set_config` — nie ma go w strukturze `Settings`.
// Brak klucza = źródło pomijane po cichu (kaskada idzie dalej).
// ---------------------------------------------------------------------------

/// Bazowy adres API SteamGridDB.
const SGDB_BASE: &str = "https://www.steamgriddb.com/api/v2";
/// Klucz configu z tokenem API SteamGridDB.
const SGDB_KEY_CONFIG: &str = "steamgriddb_api_key";
/// Maksymalna liczba propozycji zwracana do pickera.
const SGDB_CANDIDATE_LIMIT: usize = 9;
/// Ile kandydatów z autocomplete sprawdzamy, gdy appid nie dał żadnej grafiki.
const SGDB_NAME_CANDIDATES: usize = 3;

/// Górny limit wpisów negatywnego cache SGDB.
const SGDB_MISS_MAX: usize = 256;
/// Czas życia wpisu negatywnego cache SGDB (po nim API może zostać zapytane ponownie).
const SGDB_MISS_TTL: Duration = Duration::from_secs(60 * 60);

/// Negatywny cache wyszukiwań SGDB — jeden na proces, bez zapisu na dysk.
///
/// Klucz zawiera platformę, appid i oczyszczoną nazwę gry, więc zmiana nazwy
/// w edycji gry automatycznie daje nowe zapytanie (bez dodatkowych hooków).
/// Wartość to czas zapisu wpisu (TTL liczony od niego).
fn sgdb_misses() -> &'static Mutex<HashMap<String, Instant>> {
    static SGDB_MISSES: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    SGDB_MISSES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Klucz negatywnego cache: platforma + identyfikator + oczyszczona nazwa.
fn sgdb_miss_key(platform: &str, id: &str, name: &str) -> String {
    format!(
        "{}:{}:{}",
        platform.trim().to_lowercase(),
        id.trim(),
        sgdb_clean_name(name).to_lowercase()
    )
}

/// Czy gry nie ma już w SGDB (wynik zapisany przez [`sgdb_miss_record`]).
/// Wpis starszy niż [`SGDB_MISS_TTL`] jest traktowany jak brak wpisu.
fn sgdb_miss_cached(key: &str) -> bool {
    let set = sgdb_misses()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    set.get(key)
        .is_some_and(|at| at.elapsed() < SGDB_MISS_TTL)
}

/// Zapisuje brak trafienia w SGDB, by kolejne próby nie pytały API.
/// Przy zapisie usuwa wygasłe wpisy i pilnuje limitu [`SGDB_MISS_MAX`].
fn sgdb_miss_record(key: &str) {
    let mut set = sgdb_misses()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    set.retain(|_, at| at.elapsed() < SGDB_MISS_TTL);
    if !set.contains_key(key) && set.len() >= SGDB_MISS_MAX {
        if let Some(oldest) = set
            .iter()
            .min_by_key(|(_, at)| **at)
            .map(|(k, _)| k.clone())
        {
            set.remove(&oldest);
        }
    }
    set.insert(key.to_string(), Instant::now());
}

/// Czyści negatywny cache SGDB (wywoływane przez `art_cache_clear` i autofetch).
pub(crate) fn clear_sgdb_misses() {
    let mut set = sgdb_misses()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let count = set.len();
    set.clear();
    drop(set);
    if count > 0 {
        log::info!("[sgdb] negatywny cache wyczyszczony: {count} wpisów");
    }
}

/// Propozycja grafiki ze SteamGridDB (picker w menu kontekstowym PPM).
#[derive(Debug, Clone, Serialize)]
pub struct SgdbCandidate {
    /// Identyfikator grafiki w SteamGridDB.
    pub id: u64,
    /// Pełnowymiarowy URL obrazu.
    pub url: String,
    /// URL miniatury (gdy brak, równy `url`).
    pub thumb: String,
    /// Szerokość w pikselach (0 = nieznana).
    pub width: u32,
    /// Wysokość w pikselach (0 = nieznana).
    pub height: u32,
    /// Typ MIME deklarowany przez API.
    pub mime: String,
    /// Ścieżka trafienia w `sgdb_candidates`: `appid` | `name` (diagnostyka UI).
    /// `None` w kaskadzie `resolve_art`; brak pola = starszy backend.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Wynik `sgdb_candidates`: lista propozycji + przyczyna pustki dla podpowiedzi UI.
///
/// `reason`: `None` gdy lista niepusta, `"no_results"` gdy SGDB nie zwrócił
/// żadnej pozycji (appid i nazwa dały 0), `"name_mismatch"` gdy pozycje były,
/// ale wszystkie odpadły na dopasowaniu nazwy.
#[derive(Debug, Clone, Serialize)]
pub struct SgdbCandidates {
    /// Propozycje grafik (max `SGDB_CANDIDATE_LIMIT`).
    pub candidates: Vec<SgdbCandidate>,
    /// `"no_results"` | `"name_mismatch"` | `None` (lista niepusta).
    pub reason: Option<String>,
}

impl SgdbCandidates {
    /// Lista trafień — `reason` zawsze `None`.
    fn found(candidates: Vec<SgdbCandidate>) -> Self {
        Self {
            candidates,
            reason: None,
        }
    }

    /// Pusty wynik z podaną przyczyną (`"no_results"` / `"name_mismatch"`).
    fn empty(reason: &str) -> Self {
        Self {
            candidates: Vec::new(),
            reason: Some(reason.to_string()),
        }
    }
}

/// Klucz API z configu; `None` gdy brak wpisu lub jest pusty.
pub(crate) fn sgdb_key() -> Option<String> {
    crate::config::config_value(SGDB_KEY_CONFIG)
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Czyści nazwę gry do zapytania: usuwa `™®©`, segmenty w nawiasach ze słowem
/// „Edition”/„Edycja”, zbędne separatory i wielokrotne spacje.
fn sgdb_clean_name(name: &str) -> String {
    let mut out = String::new();
    let mut buffered = String::new();
    let mut depth = 0usize;

    for c in name.chars() {
        if matches!(c, '™' | '®' | '©') {
            continue;
        }
        match c {
            '[' | '(' | '{' => {
                depth += 1;
                buffered.push(c);
            }
            ']' | ')' | '}' => {
                buffered.push(c);
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let low = buffered.to_lowercase();
                    if !(low.contains("edition") || low.contains("edycja")) {
                        out.push_str(&buffered);
                    }
                    buffered.clear();
                }
            }
            _ if depth > 0 => buffered.push(c),
            _ => out.push(c),
        }
    }
    // Niedomknięty nawias — dopisz resztę bez filtrowania.
    if !buffered.is_empty() {
        out.push_str(&buffered);
    }

    let collapsed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = collapsed
        .trim_matches(|c: char| matches!(c, '-' | ':' | '|' | ',' | '–' | '—'))
        .trim();
    if trimmed.is_empty() {
        name.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        trimmed.to_string()
    }
}

/// Normalizacja nazwy do porównań: małe litery, tylko znaki alfanumeryczne,
/// pojedyncze spacje (cyfry zostają — „Aion 2” ≠ „Aion”).
fn sgdb_norm(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Czy nazwa zwrócona przez SGDB odpowiada szukanej.
///
/// `true` gdy po normalizacji nazwy są identyczne albo gdy szukana występuje
/// w kandydacie jako osobny token/fraza. Dzięki temu „Aion 2” nie łapie
/// „Aion”, ale „Aion” nadal łapie „Aion: The Tower of Eternity”.
fn name_matches(sought: &str, candidate: &str) -> bool {
    let want = sgdb_norm(sought);
    let have = sgdb_norm(candidate);
    if want.is_empty() || have.is_empty() {
        return false;
    }
    if want == have {
        return true;
    }
    let want: Vec<&str> = want.split(' ').collect();
    let have: Vec<&str> = have.split(' ').collect();
    if want.len() > have.len() {
        return false;
    }
    have.windows(want.len())
        .any(|window| window == want.as_slice())
}

/// Pierwszy kandydat pasujący nazwą; dokładna nazwa ma pierwszeństwo nad frazą.
fn pick_name_match<'a>(sought: &str, items: &'a [(u64, String)]) -> Option<&'a (u64, String)> {
    let exact = sgdb_norm(sought);
    items
        .iter()
        .find(|(_, title)| sgdb_norm(title) == exact)
        .or_else(|| items.iter().find(|(_, title)| name_matches(sought, title)))
}

/// Log `[sgdb]` dla kandydatów odrzuconych przez [`name_matches`] (id, nazwa, powód).
fn log_sgdb_rejected(sought: &str, found: &[(u64, String)]) {
    for (game_id, title) in found {
        if name_matches(sought, title) {
            continue;
        }
        let shown = if title.trim().is_empty() {
            "<bez nazwy>"
        } else {
            title.trim()
        };
        log::debug!(
            "[sgdb] odrzucono grę {game_id} \"{shown}\" — nazwa nie pasuje do \"{}\"",
            sought.trim()
        );
    }
}

/// Endpoint SGDB dla rodzaju grafiki: (segment ścieżki, filtr zapytania).
/// `Grid` (kafelek 16:9) korzysta z tych samych wymiarów co `Header`, ale
/// preferuje 920×430 (patrz sortowanie w [`sgdb_fetch_candidates`]).
fn sgdb_endpoint(kind: ArtKind) -> (&'static str, &'static str) {
    match kind {
        ArtKind::Grid => ("grids", "?dimensions=460x215,920x430&types=static"),
        ArtKind::Header => ("grids", "?dimensions=460x215,920x430&types=static"),
        ArtKind::Hero => ("heroes", "?types=static"),
        ArtKind::Logo => ("logos", "?types=static"),
        ArtKind::Icon => ("icons", "?types=static"),
    }
}

/// GET do API z nagłówkiem `Authorization: Bearer`, zwraca sparsowany JSON.
pub(crate) async fn sgdb_get(key: &str, url: &str) -> Result<serde_json::Value, String> {
    let resp = client()?
        .get(url)
        .header(
            reqwest::header::AUTHORIZATION,
            format!("Bearer {}", key.trim()),
        )
        .send()
        .await
        .map_err(|e| format!("Błąd połączenia ze SteamGridDB: {e}"))?;

    let status = resp.status().as_u16();
    match status {
        200 => {}
        401 | 403 => return Err("SteamGridDB odrzucił klucz API (HTTP 401/403).".to_string()),
        other => return Err(format!("SteamGridDB zwrócił HTTP {other}.")),
    }

    let value = resp
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("Nie udało się odczytać odpowiedzi SteamGridDB: {e}"))?;

    if value.get("success").and_then(serde_json::Value::as_bool) == Some(false) {
        let detail = value
            .get("errors")
            .map(|e| e.to_string())
            .unwrap_or_else(|| "brak szczegółów".to_string());
        return Err(format!("SteamGridDB zwrócił błąd: {detail}."));
    }
    Ok(value)
}

/// Adres wyszukiwania po nazwie (segment kodowany przez `reqwest::Url`).
pub(crate) fn sgdb_search_url(name: &str) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(&format!("{SGDB_BASE}/search/autocomplete"))
        .map_err(|e| format!("Nieprawidłowy adres API SteamGridDB: {e}"))?;
    url.path_segments_mut()
        .map_err(|_| "Nie udało się zbudować adresu wyszukiwania SteamGridDB.".to_string())?
        .push(name.trim());
    Ok(url)
}

/// Identyfikator gry w SGDB: appid Steam, a przy braku trafienia — wyszukiwanie po nazwie.
pub(crate) async fn sgdb_game_id(
    key: &str,
    platform: &str,
    id: &str,
    name: &str,
) -> Result<u64, String> {
    let clean = sgdb_clean_name(name);
    let miss_key = sgdb_miss_key(platform, id, name);
    // Gra już raz odrzucona przez SGDB — nie pytamy API ponownie w tej sesji.
    if sgdb_miss_cached(&miss_key) {
        log::debug!("[sgdb] pominięto \"{clean}\" — brak trafienia zapisany wcześniej");
        return Err(format!("SteamGridDB nie zna gry \"{clean}\"."));
    }

    if platform.trim().eq_ignore_ascii_case("steam") && is_steam_appid(id) {
        let url = format!("{SGDB_BASE}/games/steam/{}", id.trim());
        if let Ok(value) = sgdb_get(key, &url).await {
            if let Some(game_id) = value
                .get("data")
                .and_then(|data| appid_game_id(data, &clean))
            {
                return Ok(game_id);
            }
        }
    }

    let url = sgdb_search_url(&clean)?;
    let value = sgdb_get(key, url.as_str()).await?;
    let found = collect_search_matches(&value);
    log_sgdb_rejected(&clean, &found);
    if let Some((game_id, _)) = pick_name_match(&clean, &found) {
        return Ok(*game_id);
    }
    // Trwałe "nie znam gry" — zapisujemy, by nie pytać API przy każdej grafice.
    sgdb_miss_record(&miss_key);
    Err(format!("SteamGridDB nie zna gry \"{clean}\"."))
}

/// Pojedynczy wpis `data[]` → kandydat; `None` gdy brak `id` lub `url`.
fn candidate_from(value: &serde_json::Value) -> Option<SgdbCandidate> {
    let id = value.get("id").and_then(serde_json::Value::as_u64)?;
    let url = value
        .get("url")
        .and_then(serde_json::Value::as_str)?
        .trim()
        .to_string();
    if url.is_empty() {
        return None;
    }
    let thumb = value
        .get("thumb")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| url.clone());
    let width = value
        .get("width")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u32;
    let height = value
        .get("height")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0) as u32;
    let mime = value
        .get("mime")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "image/png".to_string());

    Some(SgdbCandidate {
        id,
        url,
        thumb,
        width,
        height,
        mime,
        source: None,
    })
}

/// Czy grafika jest panoramiczna (proporcja ≥ 2.0) — preferencja dla Hero.
fn is_wide(candidate: &SgdbCandidate) -> bool {
    candidate.height > 0 && (candidate.width as f64 / candidate.height as f64) >= 2.0
}

/// Pobiera listę propozycji dla gry (max 9), z preferencjami per rodzaj grafiki.
pub(crate) async fn sgdb_fetch_candidates(
    key: &str,
    game_id: u64,
    kind: ArtKind,
) -> Result<Vec<SgdbCandidate>, String> {
    let (segment, query) = sgdb_endpoint(kind);
    let url = format!("{SGDB_BASE}/{segment}/game/{game_id}{query}");
    let value = sgdb_get(key, &url).await?;

    let mut list: Vec<SgdbCandidate> = value
        .get("data")
        .and_then(serde_json::Value::as_array)
        .map(|arr| arr.iter().filter_map(candidate_from).collect())
        .unwrap_or_default();

    // Sortowanie stabilne: preferowane wpisy na początku, kolejność API zachowana.
    match kind {
        ArtKind::Hero => list.sort_by_key(|c| if is_wide(c) { 0 } else { 1 }),
        // `Grid`: najpierw warianty ≥ 800 px szerokości (920×430 przed 460×215).
        ArtKind::Grid => list.sort_by_key(|c| if c.width >= GRID_MIN_WIDTH { 0 } else { 1 }),
        ArtKind::Icon => list.sort_by_key(|c| {
            if c.width > 0 && c.width == c.height {
                0
            } else {
                1
            }
        }),
        _ => {}
    }

    list.truncate(SGDB_CANDIDATE_LIMIT);
    Ok(list)
}

/// Krok kaskady: pierwszy kandydat z SGDB pobrany do cache gry.
async fn sgdb_resolve(
    key: &str,
    platform: &str,
    id: &str,
    name: &str,
    kind: ArtKind,
    dir: &Path,
) -> Result<PathBuf, String> {
    let game_id = sgdb_game_id(key, platform, id, name).await?;
    let candidates = sgdb_fetch_candidates(key, game_id, kind).await?;
    let best = candidates.first().ok_or_else(|| {
        format!(
            "brak grafiki \"{}\" dla tej gry w SteamGridDB",
            kind.as_str()
        )
    })?;
    download_to(dir, kind, &best.url).await
}

// ---------------------------------------------------------------------------
// IGDB (etap 3)
//
// Wymaga pary kluczy aplikacji Twitch w `widget_config.json`:
// `igdb_client_id` + `igdb_client_secret`. Brak któregokolwiek = źródło
// pomijane po cichu. Token (client credentials) żyje w pamięci procesu
// i jest odświeżany, gdy zostało mniej niż 300 s.
// IGDB zwraca wyłącznie okładki pionowe → obsługiwany jest tylko `ArtKind::Grid`.
// ---------------------------------------------------------------------------

/// Endpoint tokenu Twitch (client credentials).
const IGDB_TOKEN_URL: &str = "https://id.twitch.tv/oauth2/token";
/// Endpoint wyszukiwania gier.
const IGDB_GAMES_URL: &str = "https://api.igdb.com/v4/games";
/// Baza obrazów IGDB (rozmiar doklejany w URL).
const IGDB_IMAGES_BASE: &str = "https://images.igdb.com/igdb/image/upload";
/// Klucz configu z identyfikatorem klienta IGDB/Twitch.
const IGDB_CLIENT_ID_CONFIG: &str = "igdb_client_id";
/// Klucz configu z sekretem klienta IGDB/Twitch.
const IGDB_CLIENT_SECRET_CONFIG: &str = "igdb_client_secret";
/// Zapas przed wygaśnięciem tokenu, po którym wymuszamy odświeżenie (sekundy).
const IGDB_TOKEN_MARGIN_SECS: u64 = 300;

/// Token IGDB wraz z terminem ważności.
struct IgdbToken {
    value: String,
    expires_at: Instant,
}

/// Współdzielony cache tokenu — jeden na proces, bez zapisu na dysk.
fn igdb_token_cell() -> &'static Mutex<Option<IgdbToken>> {
    static IGDB_TOKEN: OnceLock<Mutex<Option<IgdbToken>>> = OnceLock::new();
    IGDB_TOKEN.get_or_init(|| Mutex::new(None))
}

/// Wpis configu jako niepusty `String`; `None` gdy brak lub pusty.
fn igdb_config_str(key: &str) -> Option<String> {
    crate::config::config_value(key)
        .as_ref()
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Para kluczy IGDB; `None` gdy brakuje któregokolwiek (źródło pomijane).
fn igdb_credentials() -> Option<(String, String)> {
    let client_id = igdb_config_str(IGDB_CLIENT_ID_CONFIG)?;
    let client_secret = igdb_config_str(IGDB_CLIENT_SECRET_CONFIG)?;
    Some((client_id, client_secret))
}

/// Zwraca ważny token IGDB, pobierając nowy tylko gdy cache wygasł lub go brak.
async fn igdb_token(client_id: &str, client_secret: &str) -> Result<String, String> {
    // Blokada trzymana wyłącznie synchronicznie — guard nie może przeżyć `.await`.
    {
        let guard = igdb_token_cell()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cached) = guard.as_ref() {
            if cached.expires_at > Instant::now() {
                return Ok(cached.value.clone());
            }
        }
    }

    let resp = client()?
        .post(IGDB_TOKEN_URL)
        .query(&[
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("grant_type", "client_credentials"),
        ])
        .send()
        .await
        .map_err(|e| format!("Błąd połączenia z Twitch (token IGDB): {e}"))?;

    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!(
            "IGDB/Twitch odrzucił dane aplikacji (HTTP {status}) — sprawdź `igdb_client_id` i `igdb_client_secret`."
        ));
    }

    let value = resp
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("Nie udało się odczytać odpowiedzi Twitch: {e}"))?;

    let token = value
        .get("access_token")
        .and_then(serde_json::Value::as_str)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "Odpowiedź Twitch nie zawiera `access_token`.".to_string())?;

    let ttl = value
        .get("expires_in")
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(3_600);
    // Zapas odejmowany przy zapisie: token uznajemy za wygasły 300 s przed czasem.
    let lifetime = ttl.saturating_sub(IGDB_TOKEN_MARGIN_SECS).max(60);

    {
        let mut guard = igdb_token_cell()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(IgdbToken {
            value: token.clone(),
            expires_at: Instant::now() + Duration::from_secs(lifetime),
        });
    }
    Ok(token)
}

/// Czyści nazwę do zapytania IGDB: usuwa `"`, backslashe i znaki sterujące.
fn igdb_safe_name(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '"' | '\\') && !c.is_control())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Szuka pierwszej gry z okładką i zwraca URL obrazu `t_cover_big` (JPEG).
async fn igdb_search_cover(client_id: &str, token: &str, name: &str) -> Result<String, String> {
    let query = igdb_safe_name(name);
    if query.is_empty() {
        return Err("nazwa gry jest pusta — IGDB pominięte".to_string());
    }
    let body = format!("search \"{query}\"; fields name,cover.image_id; limit 5;");

    let resp = client()?
        .post(IGDB_GAMES_URL)
        .header("Client-ID", client_id)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"))
        .header(reqwest::header::CONTENT_TYPE, "text/plain")
        .body(body)
        .send()
        .await
        .map_err(|e| format!("Błąd połączenia z IGDB: {e}"))?;

    match resp.status().as_u16() {
        200 => {}
        401 | 403 => return Err("IGDB odrzucił token (HTTP 401/403).".to_string()),
        other => return Err(format!("IGDB zwrócił HTTP {other}.")),
    }

    let value = resp
        .json::<serde_json::Value>()
        .await
        .map_err(|e| format!("Nie udało się odczytać odpowiedzi IGDB: {e}"))?;

    let games = value.as_array().cloned().unwrap_or_default();
    for game in games {
        let image_id = game
            .get("cover")
            .and_then(|cover| cover.get("image_id"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        // `image_id` trafia do URL — dopuszczamy tylko bezpieczny zbiór znaków.
        if image_id.is_empty()
            || !image_id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        return Ok(format!("{IGDB_IMAGES_BASE}/t_cover_big/{image_id}.jpg"));
    }

    Err(format!("brak okładki gry \"{query}\" w IGDB"))
}

/// Krok kaskady: okładka z IGDB pobrana do cache gry.
/// Inne rodzaje grafiki niż `grid` nie mają odpowiednika w IGDB.
async fn igdb_resolve(name: &str, kind: ArtKind, dir: &Path) -> Result<PathBuf, String> {
    if kind != ArtKind::Grid {
        return Err(format!(
            "IGDB udostępnia tylko okładki (grid), nie \"{}\".",
            kind.as_str()
        ));
    }
    let (client_id, client_secret) = igdb_credentials()
        .ok_or_else(|| "brak pary `igdb_client_id`/`igdb_client_secret`".to_string())?;
    let token = igdb_token(&client_id, &client_secret).await?;
    let url = igdb_search_cover(&client_id, &token, name).await?;
    download_to(dir, kind, &url).await
}

/// Hosty dozwolone dla zdalnych grafik (ochrona przed SSRF). Wyłącznie `https://`.
const REMOTE_ART_HOSTS: [&str; 15] = [
    "cdn.cloudflare.steamstatic.com",
    "cdn.akamai.steamstatic.com",
    "shared.akamai.steamstatic.com",
    "store.akamai.steamstatic.com",
    "shared.fastly.steamstatic.com",
    "store.steampowered.com",
    // Okładki z IGDB (`igdb_search_cover`); CDN publiczny, wyłącznie https.
    "images.igdb.com",
    // Oficjalne grafiki gier Battle.net (`battlenet_art`).
    "blz-contentstack-images.akamaized.net",
    "catalog.blzstatic.com",
    // Oficjalne grafiki gier GOG (`gog_art`) i Epic Games Store (`epic_art`).
    "images.gog.com",
    "cdn1.epicgames.com",
    // Okładki z receipt gry itch.io (`itch_art`).
    "img.itch.zone",
    "static.itch.io",
    // Oficjalne grafiki gier EA z katalogu ea.com (`ea_art`).
    "drop-assets.ea.com",
    // Oficjalne grafiki Minecrafta (CDN Mojang, `minecraft_art`).
    "launchercontent.mojang.com",
];

/// Dozwolony wyłącznie `https://` na hostach z allowlisty (Steam CDN/Store,
/// IGDB CDN, CDN Blizzarda dla Battle.net, GOG, Epic Games Store oraz
/// SteamGridDB wraz z subdomenami).
fn ensure_remote_url(raw: &str) -> Result<reqwest::Url, String> {
    let url =
        reqwest::Url::parse(raw.trim()).map_err(|e| format!("Nieprawidłowy adres grafiki: {e}"))?;
    if url.scheme() != "https" {
        return Err("Adres grafiki musi zaczynać się od https://.".to_string());
    }
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    let allowed = host == "steamgriddb.com"
        || host.ends_with(".steamgriddb.com")
        || REMOTE_ART_HOSTS.iter().any(|h| host == *h);
    if !allowed {
        return Err(format!(
            "Niedozwolony host grafiki: \"{host}\" (dozwolone: steamgriddb.com i subdomeny, cdn.cloudflare.steamstatic.com, cdn.akamai.steamstatic.com, shared.akamai.steamstatic.com, store.akamai.steamstatic.com, shared.fastly.steamstatic.com, store.steampowered.com, images.igdb.com, blz-contentstack-images.akamaized.net, catalog.blzstatic.com, images.gog.com, cdn1.epicgames.com, img.itch.zone, static.itch.io, drop-assets.ea.com, launchercontent.mojang.com)."
        ));
    }
    Ok(url)
}

/// Wpis `data` z `/games/steam/{appid}` → id gry, wyłącznie gdy nazwa pasuje.
///
/// Brak pola `name` = brak możliwości weryfikacji: id wraca, ale z ostrzeżeniem
/// w logu. Niepasująca nazwa → `None` i log `[sgdb] odrzucono…` (wywołujący
/// schodzi do szukania po nazwie).
fn appid_game_id(data: &serde_json::Value, sought: &str) -> Option<u64> {
    let id = data.get("id").and_then(serde_json::Value::as_u64)?;
    let found = data
        .get("name")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if found.is_empty() {
        log::warn!("[sgdb] appid: gra {id} bez pola name — brak weryfikacji nazwy");
        return Some(id);
    }
    if name_matches(sought, found) {
        return Some(id);
    }
    log::warn!(
        "[sgdb] odrzucono grę {id} \"{found}\" — nazwa nie pasuje do \"{}\"",
        sought.trim()
    );
    None
}

/// Identyfikator SGDB wyłącznie po appid Steam (bez fallbacku po nazwie).
///
/// Brak trafienia, niepasująca nazwa lub błąd API → `None` (wywołujący
/// przechodzi do szukania po nazwie).
async fn sgdb_appid_game_id(key: &str, appid: &str, name: &str) -> Option<u64> {
    let url = format!("{SGDB_BASE}/games/steam/{}", appid.trim());
    let value = sgdb_get(key, &url).await.ok()?;
    appid_game_id(value.get("data")?, &sgdb_clean_name(name))
}

/// Wpisy `data[]` autocomplete → `(id, nazwa)` w kolejności API, bez duplikatów
/// id. Nazwa jest zachowana, bo po niej wybieramy trafienie.
fn collect_search_matches(value: &serde_json::Value) -> Vec<(u64, String)> {
    let mut found: Vec<(u64, String)> = Vec::new();
    if let Some(arr) = value.get("data").and_then(serde_json::Value::as_array) {
        for item in arr {
            let id = match item.get("id").and_then(serde_json::Value::as_u64) {
                Some(id) => id,
                None => continue,
            };
            let title = item
                .get("name")
                .and_then(serde_json::Value::as_str)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if found.iter().any(|(known, _)| *known == id) {
                continue;
            }
            found.push((id, title));
        }
    }
    found
}

/// Id-y i nazwy gier z autocomplete SGDB po oczyszczonej nazwie. Pusta lista =
/// SGDB nie zna tytułu.
async fn sgdb_search_ids(key: &str, name: &str) -> Result<Vec<(u64, String)>, String> {
    let clean = sgdb_clean_name(name);
    let url = sgdb_search_url(&clean)?;
    let value = sgdb_get(key, url.as_str()).await?;

    let found = collect_search_matches(&value);
    if found.is_empty() {
        return Err(format!("SteamGridDB nie zna gry \"{clean}\"."));
    }
    Ok(found)
}

/// Log diagnostyczny `[sgdb]` — id gry w SGDB i liczba wyników.
fn log_sgdb(source: &str, game_id: u64, count: usize) {
    log::warn!("[sgdb] {source}: gra {game_id}, wyników {count}");
}

/// Oznacza wszystkie propozycje ścieżką trafienia (`appid` | `name`).
fn tag_source(mut list: Vec<SgdbCandidate>, source: &str) -> Vec<SgdbCandidate> {
    for candidate in &mut list {
        candidate.source = Some(source.to_string());
    }
    list
}

/// Komenda Tauri: propozycje grafik z SteamGridDB dla pickera w PPM (max 9).
///
/// Kolejność źródeł: appid Steam → autocomplete po oczyszczonej nazwie (do 3
/// kandydatów). Trafienie z appid musi mieć zgodną nazwę — inaczej (np. „Aion”
/// dla „Aion 2”) szukanie idzie po tytule i wygrywa pierwszy kandydat, którego
/// nazwa pasuje (dokładna nazwa przed frazą).
/// Każda propozycja ma pole `source` (`appid` | `name`), a każda próba trafia
/// do logu `[sgdb]` z id gry i liczbą wyników.
#[tauri::command]
pub async fn sgdb_candidates(
    platform: String,
    id: String,
    name: String,
    kind: String,
) -> Result<SgdbCandidates, String> {
    let art_kind = ArtKind::parse(&kind)?;
    let key = sgdb_key()
        .ok_or_else(|| "Brak klucza SteamGridDB — dodaj go w Ustawieniach".to_string())?;

    // 1. Appid Steam: gra znana po id, ale może nie mieć grafik danego rodzaju
    //    albo wskazywać inną grę serii (np. „Aion” dla „Aion 2”) — wtedy nazwa
    //    nie pasuje i schodzimy do wyszukiwania po tytule.
    let mut tried: Vec<u64> = Vec::new();
    if platform.trim().eq_ignore_ascii_case("steam") && is_steam_appid(&id) {
        if let Some(game_id) = sgdb_appid_game_id(&key, &id, &name).await {
            tried.push(game_id);
            match sgdb_fetch_candidates(&key, game_id, art_kind).await {
                Ok(list) if !list.is_empty() => {
                    log_sgdb("appid", game_id, list.len());
                    return Ok(SgdbCandidates::found(tag_source(list, "appid")));
                }
                Ok(list) => log_sgdb("appid", game_id, list.len()),
                Err(e) => log::error!("[sgdb] appid: gra {game_id}, błąd: {e}"),
            }
        }
    }

    // 2. Nazwa: kandydaci z autocomplete przefiltrowani dopasowaniem nazwy
    //    (dokładna nazwa przed frazą), max 3 próby pobrania grafik.
    let found = match sgdb_search_ids(&key, &name).await {
        Ok(found) => found,
        // Appid był znany — brak grafik to „brak propozycji”, nie błąd tytułu.
        Err(e) if !tried.is_empty() => {
            log::error!("[sgdb] nazwa: {e}");
            return Ok(SgdbCandidates::empty("no_results"));
        }
        Err(e) => return Err(e),
    };

    let clean = sgdb_clean_name(&name);
    log_sgdb_rejected(&clean, &found);
    let found_empty = found.is_empty();
    let mut pool: Vec<(u64, String)> = found
        .into_iter()
        .filter(|(game_id, title)| !tried.contains(game_id) && name_matches(&clean, title))
        .collect();
    // Stabilnie: najpierw dokładna nazwa, potem fraza (kolejność API w obrębie rangi).
    pool.sort_by_key(|(_, title)| {
        if sgdb_norm(title) == sgdb_norm(&clean) {
            0u8
        } else {
            1u8
        }
    });
    if pool.is_empty() {
        log::warn!("[sgdb] nazwa: brak dopasowania dla \"{clean}\"");
    }
    let pool_empty = pool.is_empty();

    for (game_id, title) in pool.into_iter().take(SGDB_NAME_CANDIDATES) {
        match sgdb_fetch_candidates(&key, game_id, art_kind).await {
            Ok(list) if !list.is_empty() => {
                log_sgdb("name", game_id, list.len());
                return Ok(SgdbCandidates::found(tag_source(list, "name")));
            }
            Ok(list) => log_sgdb("name", game_id, list.len()),
            Err(e) => log::error!(
                "[sgdb] nazwa: gra {game_id} \"{}\", błąd: {e}",
                title.trim()
            ),
        }
    }

    log::warn!(
        "[sgdb] brak propozycji \"{}\" (rodzaj: {})",
        name.trim(),
        art_kind.as_str()
    );
    // Pozycje z API były, ale wszystkie odpadły na nazwie → `name_mismatch`.
    // Brak pozycji albo brak grafik tego rodzaju dla dopasowanych gier → `no_results`.
    let reason = if !found_empty && pool_empty {
        "name_mismatch"
    } else {
        "no_results"
    };
    Ok(SgdbCandidates::empty(reason))
}

/// Komenda Tauri: pobiera wskazany przez użytkownika URL i zapisuje jako `{kind}.{ext}`.
#[tauri::command]
pub async fn download_art_url(
    platform: String,
    id: String,
    url: String,
    kind: String,
) -> Result<String, String> {
    let art_kind = ArtKind::parse(&kind)?;
    let safe_url = ensure_remote_url(&url)?;
    let dir = game_dir(&platform, &id);
    let path = download_to(&dir, art_kind, safe_url.as_str()).await?;
    path.to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| "Ścieżka grafiki zawiera znaki nieobsługiwane przez Windows".to_string())
}

// ---------------------------------------------------------------------------
// Źródła sieciowe grafiki (etap 4) — wyłącznie `steam_store`
//
// Funkcja jest za flagą `art_web_sources` (domyślnie wyłączona). Kandydat z
// sieci nigdy nie trafia do `library.json` bez etapowania: pobranie do
// `web_stage` → `validate_art_file` → dopiero `set_game_art` (front).
// `bing_images` świadomie nie istnieje (scraping bez klucza = SSRF/hotlink).
// ---------------------------------------------------------------------------

/// Maksymalna liczba kandydatów zwracana do pickera (spójnie z SGDB).
const WEB_ART_CANDIDATE_LIMIT: usize = 9;
/// Etykieta źródła w polu `source` kandydata.
const WEB_ART_SOURCE_STEAM_STORE: &str = "steam_store";
/// Podkatalog gry na plik pobrany do etapowania (poza `grid_wide.*` cache).
const WEB_ART_STAGE_DIR: &str = "web_stage";

/// Propozycja grafiki ze źródła sieciowego (picker „grafiki z sieci”).
#[derive(Debug, Clone, Serialize)]
pub struct WebArtCandidate {
    /// Pełnowymiarowy URL obrazu (przeszedł [`ensure_remote_url`]).
    pub url: String,
    /// Miniatura z CDN Steam (`*.steamstatic.com`, dopuszczone w CSP `img-src`);
    /// `None` tylko gdy URL nie ma sensownego wariantu renderowalnego w oknie —
    /// wtedy podgląd idzie przez backend (`stageWebArt` → `previewArtFile`).
    pub thumb: Option<String>,
    /// Szerokość w pikselach (0 = nieznana).
    pub width: u32,
    /// Wysokość w pikselach (0 = nieznana).
    pub height: u32,
    /// Źródło kandydata (`steam_store`).
    pub source: String,
}

/// Wynik `stage_web_art`: plik pobrany do cache + inspekcja przed zapisem.
#[derive(Debug, Clone, Serialize)]
pub struct StagedWebArt {
    /// Absolutna ścieżka pliku etapowania (do `set_game_art`).
    pub path: String,
    /// Wynik [`validate_art_file`] (`errors` puste = zapis dozwolony).
    pub inspection: ArtInspection,
}

/// Bramka flagi `art_web_sources`; wywoływana **przed** jakimkolwiek żądaniem.
fn ensure_web_art_enabled() -> Result<(), String> {
    if crate::config::art_web_sources_enabled() {
        Ok(())
    } else {
        Err("Źródła sieciowe grafiki są wyłączone.".to_string())
    }
}

/// Znane wymiary plików Steam Store CDN (0×0 = nieznane, bez pobierania).
fn steam_art_dimensions(url: &str) -> (u32, u32) {
    let path = url
        .split(['?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if path.ends_with("/header_2x.jpg") {
        (920, 430)
    } else if path.ends_with("/header.jpg") {
        (460, 215)
    } else if path.ends_with("/capsule_616x353.jpg") {
        (616, 353)
    } else if path.ends_with("/library_600x900.jpg") || path.ends_with("/library_capsule.jpg") {
        (600, 900)
    } else {
        (0, 0)
    }
}

/// Host renderowalny w `img-src`; CSP dopuszcza wyłącznie `https://*.steamstatic.com`.
fn thumb_host_ok(url: &reqwest::Url) -> bool {
    let host = url
        .host_str()
        .unwrap_or("")
        .trim_end_matches('.')
        .to_ascii_lowercase();
    host == "steamstatic.com" || host.ends_with(".steamstatic.com")
}

/// Miniatura podglądu kandydata (bez pobierania pliku).
///
/// Dla `*_2x.jpg` schodzi do mniejszego wariantu `*.jpg` w tej samej ścieżce;
/// poza tym zwraca własny URL (przeglądarka skaluje). `None` wyłącznie gdy URL
/// nie przechodzi [`ensure_remote_url`] albo jego host wypada z CSP `img-src`.
fn web_art_thumb(raw: &str) -> Option<String> {
    let url = ensure_remote_url(raw).ok()?;
    if !thumb_host_ok(&url) {
        return None;
    }
    let full = url.to_string();
    let candidate = full
        .strip_suffix("_2x.jpg")
        .map(|base| format!("{base}.jpg"))
        .unwrap_or(full);
    ensure_remote_url(&candidate).ok().map(|u| u.to_string())
}

/// Dopisuje kandydata po walidacji URL i dedupe; poza limitem nic nie robi.
fn push_web_candidate(list: &mut Vec<WebArtCandidate>, seen: &mut HashSet<String>, raw: &str) {
    if list.len() >= WEB_ART_CANDIDATE_LIMIT {
        return;
    }
    let Ok(url) = ensure_remote_url(raw) else {
        return;
    };
    let url = url.to_string();
    if !seen.insert(url.clone()) {
        return;
    }
    let (width, height) = steam_art_dimensions(&url);
    let thumb = web_art_thumb(&url);
    list.push(WebArtCandidate {
        url,
        thumb,
        width,
        height,
        source: WEB_ART_SOURCE_STEAM_STORE.to_string(),
    });
}

/// Zbiera kandydatów `steam_store` (max [`WEB_ART_CANDIDATE_LIMIT`]).
///
/// Reużywa istniejących ścieżek: [`steam_appid`], [`steam_header_2x_url`]
/// (tylko `Grid`), [`steam_appdetails_assets`], [`legacy_steam_urls`] oraz
/// [`portrait_steam_urls`] (zapas `Grid`). Każdy URL przechodzi
/// [`ensure_remote_url`]; nowych hostów brak. `Icon` nie ma źródła w sklepie.
async fn steam_store_candidates(
    platform: &str,
    id: &str,
    name: &str,
    kind: ArtKind,
) -> Vec<WebArtCandidate> {
    if kind == ArtKind::Icon {
        return Vec::new();
    }

    let mut list = Vec::new();
    let mut seen = HashSet::new();
    let Some(appid) = steam_appid(platform, id, name).await else {
        return list;
    };

    if kind == ArtKind::Grid {
        if let Some(url) = steam_header_2x_url(&appid).await {
            push_web_candidate(&mut list, &mut seen, &url);
        }
    }
    if let Some(assets) = steam_appdetails_assets(&appid).await {
        if let Some(url) = assets.url_for(kind) {
            push_web_candidate(&mut list, &mut seen, url);
        }
    }
    for url in legacy_steam_urls(&appid, kind) {
        push_web_candidate(&mut list, &mut seen, &url);
    }
    if kind == ArtKind::Grid {
        for url in portrait_steam_urls(&appid) {
            push_web_candidate(&mut list, &mut seen, &url);
        }
    }
    list
}

/// Komenda Tauri: kandydaci grafiki z sieci (dziś wyłącznie `steam_store`).
///
/// Przy `art_web_sources != true` zwraca `Err` **bez żadnego żądania HTTP**.
/// Przy `true` zwraca max 9 URL-i przefiltrowanych przez [`ensure_remote_url`].
#[tauri::command]
pub async fn web_art_candidates(
    platform: String,
    id: String,
    name: String,
    kind: String,
) -> Result<Vec<WebArtCandidate>, String> {
    ensure_web_art_enabled()?;
    let art_kind = parse_local_art_kind(&kind)?;
    Ok(steam_store_candidates(&platform, &id, &name, art_kind).await)
}

/// Komenda Tauri: pobiera kandydata z sieci do etapowania i waliduje plik.
///
/// Plik po nieudanej walidacji jest **usuwany** (bez śmieci w cache), a błąd
/// zawiera komunikaty inspekcji. Sukces zwraca ścieżkę + `ArtInspection`; zapis
/// do `library.json` robi dopiero `set_game_art` (ponowna walidacja).
#[tauri::command]
pub async fn stage_web_art(
    platform: String,
    id: String,
    url: String,
    kind: String,
) -> Result<StagedWebArt, String> {
    ensure_web_art_enabled()?;
    let art_kind = parse_local_art_kind(&kind)?;
    let safe_url = ensure_remote_url(&url)?;
    let dir = game_dir(&platform, &id).join(WEB_ART_STAGE_DIR);
    let path = download_to(&dir, art_kind, safe_url.as_str()).await?;
    finalize_staged_web_art(&path, art_kind)
}

/// Waliduje pobrany plik i usuwa go przy błędach (jedna ścieżka dla komendy
/// i testów z lokalnym plikiem jako wejściem).
fn finalize_staged_web_art(path: &Path, kind: ArtKind) -> Result<StagedWebArt, String> {
    let inspect_kind = if kind == ArtKind::Icon {
        InspectKind::Icon
    } else {
        InspectKind::Cover
    };
    let inspection = validate_art_file(path, inspect_kind, crate::config::art_max_bytes());
    if !inspection.errors.is_empty() {
        discard_staged_web_art(path);
        return Err(inspection.errors.join("\n"));
    }
    let stored = path_string(path);
    if stored.is_empty() {
        discard_staged_web_art(path);
        return Err("Ścieżka grafiki zawiera znaki nieobsługiwane przez Windows".to_string());
    }
    Ok(StagedWebArt {
        path: stored,
        inspection,
    })
}

/// Usuwa odrzucony plik etapowania (i pusty katalog `web_stage`).
fn discard_staged_web_art(path: &Path) {
    let _ = std::fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir(parent);
    }
}

// ---------------------------------------------------------------------------
// Automatyczne grafiki bez klucza API (etap 5)
//
// Domyślne źródło: publiczny Steam CDN po `app_id`. Dla gier spoza Steama
// `app_id` ustalamy po tytule przez publiczne API wyszukiwarki sklepu Steam
// (bez klucza). Gdy CDN nie ma danego rodzaju grafiki, zostaje SGDB (jeśli
// użytkownik ma klucz), a na końcu pusty string — bez błędu dla UI.
// ---------------------------------------------------------------------------

/// Publiczne wyszukiwanie w sklepie Steam (bez klucza API).
const STEAM_STORE_SEARCH_URL: &str = "https://store.steampowered.com/api/storesearch/";
/// Baza publicznego CDN Steam z grafikami biblioteki.
const STEAM_CDN_BASE: &str = "https://cdn.cloudflare.steamstatic.com/steam/apps";

/// Ustala `app_id` Steam: wprost dla gier Steam, po tytule dla pozostałych.
/// Brak sieci, brak trafień i błędy → `None` (bez paniki).
pub(crate) async fn steam_appid(platform: &str, id: &str, name: &str) -> Option<String> {
    // Tytuł „Minecraft" w sklepie Steam łapie Minecraft Dungeons/Legends —
    // nie zgadujemy appid po tytule dla platformy Minecraft.
    if platform.trim().eq_ignore_ascii_case("minecraft") {
        return None;
    }
    if platform.trim().eq_ignore_ascii_case("steam") && is_steam_appid(id) {
        return Some(id.trim().to_string());
    }

    let term = name.trim();
    if term.is_empty() {
        return None;
    }

    let mut url = reqwest::Url::parse(STEAM_STORE_SEARCH_URL).ok()?;
    url.query_pairs_mut()
        .append_pair("term", term)
        .append_pair("l", "polish")
        .append_pair("cc", "US");

    let resp = client().ok()?.get(url).send().await.ok()?;
    if resp.status().as_u16() != 200 {
        return None;
    }
    let value = resp.json::<serde_json::Value>().await.ok()?;

    pick_store_search_appid(&value, term)
}

/// Wybiera `app_id` z odpowiedzi `storesearch` po nazwie, nie na ślepo pierwszy.
///
/// Kolejność: dokładna nazwa po normalizacji ([`sgdb_norm`]), potem dopasowanie
/// oknem tokenów wg [`store_search_match_rank`] (bez sequeli z cyfrą po oknie,
/// najmniej dodatkowych tokenów, remis → kolejność API); brak dopasowania → `None`.
fn pick_store_search_appid(json: &serde_json::Value, sought: &str) -> Option<String> {
    let items = json.get("items").and_then(serde_json::Value::as_array)?;

    let candidates: Vec<(String, String)> = items
        .iter()
        .filter_map(|item| {
            let title = item.get("name").and_then(serde_json::Value::as_str)?;
            let id = match item.get("id")? {
                serde_json::Value::Number(n) => n.to_string(),
                serde_json::Value::String(s) => s.trim().to_string(),
                _ => return None,
            };
            if is_steam_appid(&id) {
                Some((id, title.to_string()))
            } else {
                None
            }
        })
        .collect();

    let exact = sgdb_norm(sought);
    if exact.is_empty() {
        return None;
    }
    if let Some((id, _)) = candidates.iter().find(|(_, title)| sgdb_norm(title) == exact) {
        return Some(id.clone());
    }
    candidates
        .iter()
        .filter_map(|(id, title)| store_search_match_rank(sought, title).map(|rank| (rank, id)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, id)| id.clone())
}

/// Ranga dopasowania oknem tokenów: `(czy_token_po_oknie_jest_liczbowy, liczba_dodatkowych_tokenów)`.
///
/// Mniejsza ranga = lepszy kandydat. `None`, gdy brak dopasowania oknem.
fn store_search_match_rank(sought: &str, candidate: &str) -> Option<(bool, usize)> {
    let want = sgdb_norm(sought);
    let have = sgdb_norm(candidate);
    let want: Vec<&str> = want.split(' ').filter(|t| !t.is_empty()).collect();
    let have: Vec<&str> = have.split(' ').filter(|t| !t.is_empty()).collect();
    if want.is_empty() || want.len() > have.len() {
        return None;
    }
    let mut best: Option<(bool, usize)> = None;
    for start in 0..=have.len() - want.len() {
        if have[start..start + want.len()] != want[..] {
            continue;
        }
        let next_numeric = have
            .get(start + want.len())
            .map(|t| t.chars().all(|c| c.is_numeric()))
            .unwrap_or(false);
        let rank = (next_numeric, have.len() - want.len());
        if best.map_or(true, |b| rank < b) {
            best = Some(rank);
        }
    }
    best
}

/// Bazowy host dla assetów `store_item_assets` (nowy schemat Steam).
const STORE_ITEM_ASSETS_BASE: &str = "https://shared.akamai.steamstatic.com/store_item_assets/";

/// Zasoby okładki Steam zwrócone przez `IStoreBrowseService/GetItems/v1`.
///
/// Trzymamy wyłącznie pola potrzebne do zbudowania URL-a poziomej okładki
/// `header_2x` — reszta zasobów z odpowiedzi API nie jest tu używana.
#[derive(Debug)]
struct StoreItemAssets {
    /// Szablon ścieżki z miejscem `${FILENAME}` do podmiany.
    asset_url_format: String,
    /// Pozioma okładka 920x430.
    header_2x: Option<String>,
}

/// Buduje pełny URL asseta podmieniając `${FILENAME}` w `asset_url_format`.
fn build_store_asset_url(asset_url_format: &str, filename: &str) -> String {
    let path = asset_url_format.replace("${FILENAME}", filename);
    format!("{STORE_ITEM_ASSETS_BASE}{path}")
}

/// Parsuje surową odpowiedź JSON `GetItems/v1` do `StoreItemAssets`.
///
/// Odporność: brak `response.store_items` / `success=0` / brak `assets` /
/// `asset_url_format` → `Err`.
fn parse_assets(body: &str) -> Result<StoreItemAssets, String> {
    let json: serde_json::Value = serde_json::from_str(body)
        .map_err(|e| format!("Nieprawidłowa odpowiedź zasobów Steam: {e}"))?;

    let item = json
        .get("response")
        .and_then(|v| v.get("store_items"))
        .and_then(|v| v.as_array())
        .and_then(|items| items.first())
        .ok_or_else(|| "Steam: brak store_items".to_string())?;

    if item.get("success").and_then(|v| v.as_i64()).unwrap_or(0) == 0 {
        return Err("Steam: brak zasobów okładki (success=0)".to_string());
    }

    let assets = item
        .get("assets")
        .ok_or_else(|| "Steam: brak zasobów okładki".to_string())?;

    let asset_url_format = assets
        .get("asset_url_format")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Steam: brak asset_url_format".to_string())?
        .to_string();

    let header_2x = assets
        .get("header_2x")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    Ok(StoreItemAssets {
        asset_url_format,
        header_2x,
    })
}

/// Pobiera zasoby okładki Steam z `IStoreBrowseService/GetItems/v1`.
async fn fetch_steam_assets(appid: &str) -> Result<StoreItemAssets, String> {
    let appid_u64: u64 = appid
        .parse()
        .map_err(|_| "Nieprawidłowy appid Steam".to_string())?;
    let input = serde_json::json!({
        "ids": [{"appid": appid_u64}],
        "context": {"language": "english", "country_code": "US", "steam_realm": 1},
        "data_request": {"include_assets": true}
    });

    let client = client()?;
    let resp = client
        .get("https://api.steampowered.com/IStoreBrowseService/GetItems/v1/")
        .query(&[("input_json", input.to_string())])
        .send()
        .await
        .map_err(|e| format!("Błąd pobierania zasobów Steam: {e}"))?;

    if !resp.status().is_success() {
        return Err(format!("Błąd HTTP {} dla zasobów Steam", resp.status()));
    }

    let text = resp
        .text()
        .await
        .map_err(|e| format!("Błąd odczytu odpowiedzi Steam: {e}"))?;
    parse_assets(&text)
}

/// URL poziomej okładki `header_2x` (920×430) z nowego API Steam.
///
/// `None`, gdy gra nie ma tego zasobu (starsze appid) albo API nie odpowiedziało.
pub(crate) async fn steam_header_2x_url(appid: &str) -> Option<String> {
    let assets = fetch_steam_assets(appid).await.ok()?;
    let filename = assets.header_2x?;
    Some(build_store_asset_url(&assets.asset_url_format, &filename))
}

/// Grafiki zwracane przez publiczne `appdetails` (bez klucza API).
///
/// Nowe gry (np. AION 2, appid 3393110) nie mają plików pod stałymi nazwami
/// w CDN — assety leżą pod losowym hashem w `shared.akamai.steamstatic.com`.
/// `appdetails` podaje gotowe URL-e, więc hashów nie trzeba zgadywać.
#[derive(Debug, Clone, Default)]
struct SteamAssets {
    header: Option<String>,
    background: Option<String>,
    capsule: Option<String>,
}

impl SteamAssets {
    /// URL dla rodzaju grafiki; `None` gdy API nie podało tego pola.
    fn url_for(&self, kind: ArtKind) -> Option<&str> {
        let value = match kind {
            ArtKind::Header | ArtKind::Grid => &self.header,
            ArtKind::Hero => &self.background,
            ArtKind::Logo => &self.capsule,
            ArtKind::Icon => return None,
        };
        value.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
}

const STEAM_APPDETAILS_URL: &str = "https://store.steampowered.com/api/appdetails";

/// Cache `appdetails` na czas życia procesu: jeden kafelek siatki + dock pytają
/// o ten sam appid kilka razy. `None` cache'ujemy tylko, gdy serwer dowiódł
/// braku gry — błędy sieci nie są utrwalane. Wartość: (czas zapisu, wynik),
/// wpis wygasa po [`APPDETAILS_CACHE_TTL`].
fn appdetails_cell() -> &'static Mutex<HashMap<String, (Instant, Option<SteamAssets>)>> {
    static APPDETAILS: OnceLock<Mutex<HashMap<String, (Instant, Option<SteamAssets>)>>> =
        OnceLock::new();
    APPDETAILS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Wpis do pamięciowego cache `appdetails` z górnym limitem rozmiaru.
///
/// Przy zapisie najpierw usuwa wygasłe wpisy (TTL), a gdy nadal jest pełno
/// ([`APPDETAILS_CACHE_MAX`]) — czyści cache w całości. To metadane (kilkaset
/// bajtów na grę), a odbudowa to jedno zapytanie HTTP — ważniejsze, by mapa
/// nie rosła bez końca.
fn appdetails_insert(
    cache: &mut HashMap<String, (Instant, Option<SteamAssets>)>,
    appid: &str,
    value: Option<SteamAssets>,
) {
    cache.retain(|_, (fetched_at, _)| fetched_at.elapsed() < APPDETAILS_CACHE_TTL);
    if cache.len() >= APPDETAILS_CACHE_MAX && !cache.contains_key(appid) {
        cache.clear();
    }
    cache.insert(appid.to_string(), (Instant::now(), value));
}

/// Wynik zapytania `appdetails`.
///
/// Tylko odpowiedzi dowodzące braku gry (`success:false` albo `success:true`
/// bez żadnego URL-a) trafiają do cache negatywnego. Błąd transportu, timeout,
/// HTTP≠200 i nieparsowalny JSON → `Unavailable`: nie są cache'owane, więc
/// następne wywołanie ponawia zapytanie zamiast blokować do restartu.
enum AppdetailsLookup {
    Found(SteamAssets),
    NoGame,
    Unavailable,
}

/// Assety z `appdetails` dla `appid`; wynik (także dowiedziony brak) trafia do cache.
async fn steam_appdetails_assets(appid: &str) -> Option<SteamAssets> {
    let appid = appid.trim();
    if !is_steam_appid(appid) {
        return None;
    }

    if let Ok(cache) = appdetails_cell().lock() {
        if let Some((fetched_at, hit)) = cache.get(appid) {
            // Wygasły wpis (TTL) traktujemy jak brak — zostanie pobrany ponownie.
            if fetched_at.elapsed() < APPDETAILS_CACHE_TTL {
                return hit.clone();
            }
        }
    }

    let fetched = match fetch_appdetails_assets(appid).await {
        AppdetailsLookup::Found(assets) => Some(assets),
        AppdetailsLookup::NoGame => None,
        // Przejściowy błąd sieci: bez zapisu do cache — kolejna próba ponowi.
        AppdetailsLookup::Unavailable => return None,
    };

    if let Ok(mut cache) = appdetails_cell().lock() {
        appdetails_insert(&mut cache, appid, fetched.clone());
    }
    fetched
}

/// Pole tekstowe JSON-a jako `Option<String>` (puste/puści inne typy → `None`).
fn json_url(value: Option<&serde_json::Value>) -> Option<String> {
    let raw = value?.as_str()?.trim();
    if raw.is_empty() {
        None
    } else {
        Some(raw.to_string())
    }
}

/// Pojedyncze zapytanie do `appdetails`; transport/HTTP/JSON inny niż poprawny
/// → [`AppdetailsLookup::Unavailable`] (bez cache negatywnego).
async fn fetch_appdetails_assets(appid: &str) -> AppdetailsLookup {
    let Ok(mut url) = reqwest::Url::parse(STEAM_APPDETAILS_URL) else {
        return AppdetailsLookup::Unavailable;
    };
    url.query_pairs_mut()
        .append_pair("appids", appid)
        .append_pair("cc", "us")
        .append_pair("l", "english");

    let Ok(http) = client() else {
        return AppdetailsLookup::Unavailable;
    };
    let resp = match http.get(url).send().await {
        Ok(resp) => resp,
        Err(_) => return AppdetailsLookup::Unavailable,
    };
    if resp.status().as_u16() != 200 {
        return AppdetailsLookup::Unavailable;
    }
    let value = match resp.json::<serde_json::Value>().await {
        Ok(value) => value,
        Err(_) => return AppdetailsLookup::Unavailable,
    };

    // Brak wpisu dla appid = odpowiedź niepełna/nieoczekiwana → ponów później.
    let Some(entry) = value.get(appid) else {
        return AppdetailsLookup::Unavailable;
    };
    // `success:false` to jedyny dowód braku gry.
    if entry.get("success").and_then(serde_json::Value::as_bool) == Some(false) {
        return AppdetailsLookup::NoGame;
    }
    if entry.get("success").and_then(serde_json::Value::as_bool) != Some(true) {
        return AppdetailsLookup::Unavailable;
    }
    let Some(data) = entry.get("data") else {
        return AppdetailsLookup::Unavailable;
    };

    let assets = SteamAssets {
        header: json_url(data.get("header_image")),
        background: json_url(data.get("background_raw")),
        capsule: json_url(data.get("capsule_image")),
    };
    if assets.header.is_none() && assets.background.is_none() && assets.capsule.is_none() {
        // Odpowiedź definitywna: gra istnieje, ale nie ma grafik w `appdetails`.
        return AppdetailsLookup::NoGame;
    }
    AppdetailsLookup::Found(assets)
}

/// Stare (stałe) ścieżki CDN Steam w kolejności prób. Dla nowych gier zwracają
/// 404 — wtedy ratunkiem jest `appdetails`. `Grid` jest poziomy (16:9):
/// `header_2x.jpg` (920×430) → `header.jpg` → `capsule_616x353.jpg`.
fn legacy_steam_urls(appid: &str, kind: ArtKind) -> Vec<String> {
    let files: &[&str] = match kind {
        ArtKind::Grid => &["header_2x.jpg", "header.jpg", "capsule_616x353.jpg"],
        ArtKind::Hero => &["library_hero.jpg"],
        ArtKind::Logo => &["logo.png"],
        ArtKind::Header => &["header.jpg"],
        ArtKind::Icon => &[],
    };
    let appid = appid.trim();
    files
        .iter()
        .map(|file| format!("{STEAM_CDN_BASE}/{appid}/{file}"))
        .collect()
}

/// Jedna próba pobrania grafiki Steam; 404/błąd/nieznany host → `None`.
async fn try_steam_art(dir: &Path, kind: ArtKind, raw: &str) -> Option<PathBuf> {
    let url = ensure_remote_url(raw).ok()?;
    download_to(dir, kind, url.as_str()).await.ok()
}

/// Ścieżka pliku jako `String`; nieobsługiwane znaki → pusty string.
fn path_string(path: &Path) -> String {
    path.to_str().map(|s| s.to_string()).unwrap_or_default()
}

/// Komenda Tauri: zapewnia lokalny plik grafiki bez udziału użytkownika.
///
/// Kolejność: istniejący plik lokalny → ręczne nadpisanie z biblioteki →
/// Steam CDN (po `app_id`, także wyszukanym po tytule) → SteamGridDB (jeśli
/// jest klucz). Zwraca ścieżkę pliku albo pusty string, gdy nic nie znaleziono;
/// błędy sieci/IO nie są zwracane jako `Err` (tylko zły `kind`).
#[tauri::command]
pub async fn ensure_game_art(
    platform: String,
    id: String,
    name: String,
    kind: String,
) -> Result<String, String> {
    let art_kind = ArtKind::parse(&kind)?;

    let platform = platform.trim().to_string();
    let id = id.trim().to_string();
    if platform.is_empty() || id.is_empty() {
        return Ok(String::new());
    }

    let dir = game_dir(&platform, &id);

    // 1. Plik już jest w cache — bez sieci.
    if let Some(path) = cached_file(&dir, art_kind) {
        return Ok(path_string(&path));
    }

    // 2. Ręczne nadpisanie użytkownika (grid → `Library::covers`, reszta → `Library::art`).
    if let Some(path) = user_override(&platform, &id, art_kind) {
        return Ok(path_string(&path));
    }

    let downloaded = fetch_remote_art(&platform, &id, &name, art_kind, &dir).await;
    Ok(downloaded
        .as_deref()
        .map(path_string)
        .unwrap_or_default())
}

/// Kroki 3–5 kaskady [`ensure_game_art`]: Steam CDN → SteamGridDB → pionowa
/// okładka jako deska ratunku dla `Grid`. `None` = nic nie znaleziono.
async fn fetch_remote_art(
    platform: &str,
    id: &str,
    name: &str,
    art_kind: ArtKind,
    dir: &Path,
) -> Option<PathBuf> {
    // 2b. Oficjalny CDN Blizzarda dla gier Battle.net.
    if platform.trim().eq_ignore_ascii_case("battlenet") {
        if let Some(path) = crate::battlenet_art::resolve(id, name, art_kind, dir).await {
            return Some(path);
        }
    }

    // 2c. Oficjalne grafiki GOG (gamesdb) i Epic Games Store.
    if platform.trim().eq_ignore_ascii_case("gog") {
        if let Some(path) = crate::gog_art::resolve(id, art_kind, dir).await {
            return Some(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("epic") {
        if let Some(path) = crate::epic_art::resolve(id, name, art_kind, dir).await {
            return Some(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("itch") {
        if let Some(path) = crate::itch_art::resolve(id, name, art_kind, dir).await {
            return Some(path);
        }
    }
    if platform.trim().eq_ignore_ascii_case("ea") {
        if let Some(path) = crate::ea_art::resolve(name, art_kind, dir).await {
            return Some(path);
        }
    }
    // 3d. Oficjalne grafiki Minecrafta (CDN Mojang) dla Java i Bedrock.
    if platform.trim().eq_ignore_ascii_case("minecraft") {
        if let Some(path) = crate::minecraft_art::resolve(id, art_kind, dir).await {
            return Some(path);
        }
    }

    // 3. Publiczny Steam CDN (appid wprost lub wyszukany po tytule).
    //    Najpierw stare stałe ścieżki (najszybsze, komplet dla starszych gier),
    //    a gdy zwrócą 404 — jedno zapytanie `appdetails` na całe wywołanie.
    //    Dla `Grid` oba kroki dają grafikę poziomą 16:9 (`header`).
    let appid = steam_appid(platform, id, name).await;
    if let Some(appid) = &appid {
        // `Grid`: najpierw `header_2x` (920×430) z nowego API Steam, bo stały
        // CDN serwuje je tylko dla części appid (reszta ma ścieżkę z hashem).
        if art_kind == ArtKind::Grid {
            if let Some(url) = steam_header_2x_url(appid).await {
                if let Some(path) = try_steam_art(dir, art_kind, &url).await {
                    return Some(path);
                }
            }
        }
        for raw in legacy_steam_urls(appid, art_kind) {
            if let Some(path) = try_steam_art(dir, art_kind, &raw).await {
                return Some(path);
            }
        }
        if art_kind != ArtKind::Icon {
            if let Some(assets) = steam_appdetails_assets(appid).await {
                if let Some(raw) = assets.url_for(art_kind) {
                    if let Some(path) = try_steam_art(dir, art_kind, raw).await {
                        return Some(path);
                    }
                }
            }
        }
    }

    // 4. SteamGridDB — tylko gdy użytkownik ma klucz; brak klucza = ciche pominięcie.
    //    `Grid` pyta o wymiary 460x215/920x430 (16:9).
    if let Some(key) = sgdb_key() {
        if let Ok(path) = sgdb_resolve(&key, platform, id, name, art_kind, dir).await {
            return Some(path);
        }
    }

    // 5. `Grid`: ostatnia deska ratunku — pionowa okładka Steam, gdy żadne
    //    źródło 16:9 nie odpowiedziało. Trafia do `grid_wide.*`, więc nie myli
    //    się ze starym cache `grid.*`.
    if art_kind == ArtKind::Grid {
        if let Some(appid) = &appid {
            for raw in portrait_steam_urls(appid) {
                if let Some(path) = try_steam_art(dir, art_kind, &raw).await {
                    return Some(path);
                }
            }
        }
    }

    None
}

// ---------------------------------------------------------------------------
// Walidacja pliku grafiki przed zapisem (etap 2, podzadanie 2.2)
//
// Jedno źródło prawdy dla limitu rozmiaru (`config::art_max_bytes`, klucz
// `art_max_bytes`, domyślnie 20 MB), allowlisty formatów (magic bytes), minimalnego
// boku oraz proporcji obrazu. Proporcje są wyłącznie ostrzeżeniem: `errors` niepuste
// = zapis zabroniony, `warnings` niepuste = zapis dozwolony. Funkcja nie zapisuje
// pliku docelowego. Wołana przez `inspect_art_file` i `set_game_art`.
// ---------------------------------------------------------------------------

/// Tolerancja proporcji obrazu (±10% od wartości oczekiwanej).
const RATIO_TOLERANCE: f64 = 0.10;

/// Dozwolone formaty grafiki użytkownika (allowlista magic bytes).
const ALLOWED_ART_FORMATS: &str = "PNG, JPEG, WebP";

/// Rozszerzenia plików, których format przechodzi [`validate_art_file`] — jedyna
/// lista dla skanera `local_art_variants`, żeby picker nie proponował plików,
/// których `set_game_art` nie przyjmie (BMP/ICO odrzucone).
const ALLOWED_ART_EXTS: [&str; 4] = ["png", "jpg", "jpeg", "webp"];

/// Rodzaj pliku grafiki sprawdzany przy imporcie (`cover` | `icon`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InspectKind {
    /// Okładka pionowa 2:3.
    Cover,
    /// Ikona kwadratowa 1:1.
    Icon,
}

impl InspectKind {
    /// Parsuje rodzaj pliku (bez rozróżniania wielkości liter).
    pub fn parse(raw: &str) -> Result<InspectKind, String> {
        match raw.trim().to_lowercase().as_str() {
            "cover" => Ok(InspectKind::Cover),
            "icon" => Ok(InspectKind::Icon),
            "" => Err("Nie podano rodzaju pliku grafiki (cover, icon)".to_string()),
            other => Err(format!(
                "Nieznany rodzaj pliku grafiki: \"{other}\" (dozwolone: cover, icon)"
            )),
        }
    }

    /// Etykieta oczekiwanej proporcji (ostrzeżenie dla użytkownika).
    fn expected_label(&self) -> &'static str {
        match self {
            InspectKind::Cover => "2:3",
            InspectKind::Icon => "1:1",
        }
    }

    /// Oczekiwana proporcja szerokość/wysokość.
    fn expected_ratio(&self) -> f64 {
        match self {
            InspectKind::Cover => 2.0 / 3.0,
            InspectKind::Icon => 1.0,
        }
    }
}

/// Wynik sprawdzenia pliku grafiki. `errors` niepuste = zapis zabroniony.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtInspection {
    /// Ścieżka sprawdzanego pliku (bez modyfikacji).
    pub path: String,
    /// Szerokość w pikselach (0 = nie rozpoznano).
    pub width: u32,
    /// Wysokość w pikselach (0 = nie rozpoznano).
    pub height: u32,
    /// Rozmiar pliku w bajtach (0 = plik nieczytelny).
    pub bytes: u64,
    /// Czy proporcje mieszczą się w [`RATIO_TOLERANCE`].
    pub ratio_ok: bool,
    /// Ostrzeżenia (nie blokują zapisu).
    pub warnings: Vec<String>,
    /// Błędy blokujące zapis.
    pub errors: Vec<String>,
}

/// Komenda Tauri: sprawdza plik grafiki **przed** zapisem i zwraca metadane
/// oraz problemy. Nie zapisuje ani nie modyfikuje pliku docelowego.
///
/// `errors` wypełniane dla: brak pliku, plik nieczytelny, przekroczony limit
/// bajtów (`art_max_bytes`, domyślnie 20 MB), format spoza allowlisty
/// (PNG/JPEG/WebP po magic bytes), nierozpoznane wymiary oraz bok krótszy niż
/// [`LOCAL_ART_MIN_SIDE`]. Zła proporcja (`cover` 2:3, `icon` 1:1, ±10%)
/// trafia tylko do `warnings` z `ratioOk = false`.
#[tauri::command]
pub fn inspect_art_file(path: String, kind: String) -> Result<ArtInspection, String> {
    let inspect_kind = InspectKind::parse(&kind)?;
    let raw = path.trim().to_string();
    if raw.is_empty() {
        return Err("Nie podano ścieżki pliku grafiki".to_string());
    }
    Ok(validate_art_file(
        Path::new(&raw),
        inspect_kind,
        crate::config::art_max_bytes(),
    ))
}

/// Rozmiar pliku grafiki w bajtach albo komunikat błędu. Wspólne dla
/// [`inspect_art_file`] i [`preview_art_file`] — jeden tekst komunikatów.
fn art_file_bytes(path: &Path) -> Result<u64, String> {
    if !path.is_file() {
        return Err(format!("Plik grafiki nie istnieje: {}", path.display()));
    }
    std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .map_err(|e| format!("Nie można odczytać pliku grafiki {}: {e}", path.display()))
}

/// Komunikat przekroczenia limitu bajtów (identyczny w inspekcji i podglądzie).
fn art_too_large_error(bytes: u64, max_bytes: u64) -> String {
    format!("Plik grafiki jest za duży: {bytes} B (limit {max_bytes} B).")
}

/// Czy proporcja mieści się w tolerancji? Zwraca `(ok, etykieta oczekiwanej)`.
fn ratio_within_tolerance(width: u32, height: u32, kind: InspectKind) -> (bool, &'static str) {
    let label = kind.expected_label();
    if width == 0 || height == 0 {
        return (false, label);
    }
    let expected = kind.expected_ratio();
    let actual = width as f64 / height as f64;
    let ok = actual >= expected * (1.0 - RATIO_TOLERANCE)
        && actual <= expected * (1.0 + RATIO_TOLERANCE);
    (ok, label)
}

/// Nagłówek pliku wystarczający do rozpoznania formatu po magic bytes
/// (WebP potrzebuje 12 bajtów).
fn read_art_head(path: &Path) -> Result<Vec<u8>, String> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)
        .map_err(|e| format!("Nie można odczytać pliku grafiki {}: {e}", path.display()))?;
    let mut head = vec![0u8; 32];
    let read = file
        .read(&mut head)
        .map_err(|e| format!("Nie można odczytać pliku grafiki {}: {e}", path.display()))?;
    head.truncate(read);
    Ok(head)
}

/// Format grafiki z magic bytes (rozszerzenie nie jest dowodem).
/// `None` = nierozpoznany nagłówek.
fn detect_art_format(head: &[u8]) -> Option<&'static str> {
    if crate::media::is_png(head) {
        return Some("PNG");
    }
    if crate::media::is_jpeg(head) {
        return Some("JPEG");
    }
    if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        return Some("WebP");
    }
    if head.len() >= 2 && &head[..2] == b"BM" {
        return Some("BMP");
    }
    if head.len() >= 4 && head[..4] == [0x00, 0x00, 0x01, 0x00] {
        return Some("ICO");
    }
    None
}

/// Fallback wymiarów, gdy szybkie parsowanie nagłówka (pierwsze 64 KB) nie
/// znajdzie markera (np. duże ICC/EXIF przed SOF w JPEG). Dekoduje tylko
/// wymiary — bez pikseli; wyłącznie w walidacji, nie w skanie cache.
fn fallback_image_dimensions(path: &Path) -> Option<(u32, u32)> {
    image::ImageReader::open(path)
        .ok()?
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .filter(|(width, height)| *width > 0 && *height > 0)
}

/// Sprawdzenie pliku grafiki z jawnym limitem bajtów (testowalne bez pliku
/// configu). Jedyne źródło prawdy dla `inspect_art_file` i `set_game_art`.
fn validate_art_file(path: &Path, kind: InspectKind, max_bytes: u64) -> ArtInspection {
    let mut result = ArtInspection {
        path: path.to_string_lossy().into_owned(),
        width: 0,
        height: 0,
        bytes: 0,
        ratio_ok: false,
        warnings: Vec::new(),
        errors: Vec::new(),
    };

    result.bytes = match art_file_bytes(path) {
        Ok(bytes) => bytes,
        Err(message) => {
            result.errors.push(message);
            return result;
        }
    };
    if result.bytes > max_bytes {
        result
            .errors
            .push(art_too_large_error(result.bytes, max_bytes));
    }

    // Rozszerzenie nie jest dowodem — format wyłącznie z magic bytes.
    let head = match read_art_head(path) {
        Ok(head) => head,
        Err(message) => {
            result.errors.push(message);
            return result;
        }
    };
    match detect_art_format(&head) {
        Some("PNG") | Some("JPEG") | Some("WebP") => {}
        Some(format) => {
            result.errors.push(format!(
                "Format {format} nieobsługiwany (dozwolone: {ALLOWED_ART_FORMATS})"
            ));
            return result;
        }
        None => {
            result.errors.push(format!(
                "Nierozpoznany format grafiki (dozwolone: {ALLOWED_ART_FORMATS})"
            ));
            return result;
        }
    }

    match image_dimensions(path).or_else(|| fallback_image_dimensions(path)) {
        Some((width, height)) => {
            result.width = width;
            result.height = height;
            if width < LOCAL_ART_MIN_SIDE || height < LOCAL_ART_MIN_SIDE {
                result.errors.push(format!(
                    "Grafika jest za mała: {width}×{height} px (minimum \
                     {LOCAL_ART_MIN_SIDE}×{LOCAL_ART_MIN_SIDE} px)."
                ));
            }
            let (ok, label) = ratio_within_tolerance(width, height, kind);
            result.ratio_ok = ok;
            if !ok {
                // Tylko ostrzeżenie — zapis pozostaje dozwolony.
                result.warnings.push(format!(
                    "Proporcje {width}×{height} ({:.2}:1) odbiegają od zalecanych {label} (±10%).",
                    width as f64 / height as f64
                ));
            }
        }
        None => result.errors.push(
            "Nie udało się rozpoznać wymiarów grafiki (nieobsługiwany lub uszkodzony plik)."
                .to_string(),
        ),
    }

    result
}

// ---------------------------------------------------------------------------
// Podgląd pliku grafiki (etap 2, domknięcie): data URL PNG bez rozszerzania
// `assetProtocol.scope`. Walidacja pozostaje w `inspect_art_file` — ta ścieżka
// tylko czyta plik, zmniejsza go i koduje do base64 (bez zapisu na dysk).
// ---------------------------------------------------------------------------

/// Najdłuższy bok podglądu w pikselach (okładka 2:3 → ok. 427×640).
const PREVIEW_MAX_EDGE: u32 = 640;
/// Formaty wejściowe podglądu — muszą odpowiadać feature'om `image` w `Cargo.toml`.
const PREVIEW_FORMATS: &str = "PNG, JPEG, WebP";

/// Komenda Tauri: zwraca podgląd pliku grafiki jako `data:image/png;base64,…`.
///
/// `kind` jest tylko walidowany (musi być `cover` lub `icon`) — proporcje są
/// domeną `inspect_art_file`. Plik większy niż `art_max_bytes` jest odrzucany
/// tym samym komunikatem co w inspekcji.
#[tauri::command]
pub async fn preview_art_file(path: String, kind: String) -> Result<String, String> {
    // Walidacja argumentów jest tania — zostaje na wątku wywołania (async).
    let target = preview_target_path(&path, &kind)?;
    // Dekodowanie + resize Lanczos3 to praca CPU: poza wątkiem UI.
    tauri::async_runtime::spawn_blocking(move || {
        preview_art_path(&target, crate::config::art_max_bytes())
    })
    .await
    .map_err(|e| format!("Przygotowanie podglądu grafiki zostało przerwane: {e}"))?
}

/// Waliduje argumenty [`preview_art_file`] i zwraca ścieżkę pliku do odczytu.
fn preview_target_path(path: &str, kind: &str) -> Result<PathBuf, String> {
    InspectKind::parse(kind)?;
    let raw = path.trim();
    if raw.is_empty() {
        return Err("Nie podano ścieżki pliku grafiki".to_string());
    }
    Ok(PathBuf::from(raw))
}

/// Renderuje podgląd jako data URL (limit bajtów jawny — testowalne).
fn preview_art_path(path: &Path, max_bytes: u64) -> Result<String, String> {
    let png = render_preview_png(path, max_bytes)?;
    Ok(format!("data:image/png;base64,{}", base64_encode(&png)))
}

/// Czyta plik, zmniejsza do [`PREVIEW_MAX_EDGE`] (bez upscalingu) i zwraca PNG.
fn render_preview_png(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let bytes = art_file_bytes(path)?;
    if bytes > max_bytes {
        return Err(art_too_large_error(bytes, max_bytes));
    }

    let data = std::fs::read(path)
        .map_err(|e| format!("Nie można odczytać pliku grafiki {}: {e}", path.display()))?;
    // Dekodowanie: kodeki włączone w `Cargo.toml` (`png`, `jpeg`, `webp`).
    let img = image::load_from_memory(&data).map_err(|_| {
        format!(
            "Nie udało się zdekodować grafiki do podglądu (obsługiwane formaty: {PREVIEW_FORMATS})."
        )
    })?;

    let (width, height) = (img.width(), img.height());
    if width == 0 || height == 0 {
        return Err("Grafika ma nieprawidłowe wymiary (0 px).".to_string());
    }

    let longest = width.max(height);
    let scaled = if longest > PREVIEW_MAX_EDGE {
        // Zachowanie proporcji: mniejszy bok skalowany tym samym współczynnikiem.
        let factor = PREVIEW_MAX_EDGE as f64 / longest as f64;
        let new_width = ((width as f64 * factor).round() as u32).max(1);
        let new_height = ((height as f64 * factor).round() as u32).max(1);
        img.resize_exact(new_width, new_height, image::imageops::FilterType::Lanczos3)
    } else {
        // Bez upscalingu — mały plik zostaje mały.
        img
    };

    let mut png = Vec::new();
    scaled
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| format!("Nie udało się zapisać podglądu grafiki: {e}"))?;
    Ok(png)
}

// ---------------------------------------------------------------------------
// Lokalne warianty grafiki (etap 3 — picker „wybierz z dysku”)
//
// Port `collect_local_media_variants` z legacy `multi_launcher_manager.pyw`.
// Tylko odczyt dysku; jedyny zapis to wyciągnięta ikona lokalna w katalogu gry
// (`covers\{platform}\{id}\icon-local.png`). Błędy I/O pojedynczych plików są
// połykane — komenda zwraca `Err` wyłącznie przy nieprawidłowym `kind`.
// ---------------------------------------------------------------------------

/// Maksymalna liczba wariantów zwracana do pickera.
const LOCAL_ART_LIMIT: usize = 60;
/// Ile najlepszych kandydatów z folderów gry wchodzi do walidacji.
const LOCAL_ART_FOLDER_TAKE: usize = 120;
/// Budżet plików odwiedzanych podczas spaceru po katalogu instalacji.
const LOCAL_ART_FOLDER_BUDGET: usize = 4000;
/// Maksymalna głębokość spaceru (pliki na tym poziomie są jeszcze brane).
const LOCAL_ART_FOLDER_DEPTH: usize = 4;
/// Maksymalna liczba plików z podfolderu `{appid}` Steam librarycache.
const LOCAL_ART_STEAM_SUBFOLDER_MAX: usize = 80;
/// Głębokość spaceru w podfolderze `{appid}` (0 = pliki w `{appid}`,
/// 1 = `{appid}\{hash}`, 2 = jeszcze poziom niżej).
const LOCAL_ART_STEAM_SUBFOLDER_DEPTH: usize = 2;
/// Budżet wpisów odwiedzanych w podfolderze `{appid}` (ochrona przed zawieszaniem
/// na nietypowo dużym cache).
const LOCAL_ART_STEAM_SUBFOLDER_BUDGET: usize = 400;
/// Znane nazwy oficjalnej grafiki Steam (małe litery, dopasowanie po fragmencie);
/// kolejność = priorytet przy obcinaniu do [`LOCAL_ART_STEAM_SUBFOLDER_MAX`].
const LOCAL_ART_STEAM_ART_NAMES: [&str; 6] = [
    "library_600x900",
    "library_capsule",
    "library_hero",
    "library_header",
    "capsule",
    "logo",
];
/// Fragmenty nazw akceptowane wyłącznie dla rodzaju `icon` (małe litery,
/// dopasowanie po fragmencie): kwadratowe/small logo zamiast pionowych kafli.
/// Kolejność = priorytet (`logo.png` przed `app_icon`).
const LOCAL_ART_STEAM_ICON_NAMES: [&str; 4] = ["logo", "icon", "small", "app_icon"];
/// Fragmenty nazw odrzucanych dla rodzaju `icon` — pionowe (`library_capsule`,
/// `library_600x900`) i szerokie (`library_hero`, `library_header`) assety
/// biblioteki nie nadają się na ikonę kwadratową.
const LOCAL_ART_STEAM_ICON_REJECT: [&str; 5] = [
    "library_capsule",
    "library_600x900",
    "library_hero",
    "library_header",
    "capsule",
];
/// Minimalny bok obrazka akceptowany przez picker (px).
const LOCAL_ART_MIN_SIDE: u32 = 48;
/// Znane sufiksy plików Steam librarycache (`{appid}_{sufiks}`) — pełna lista
/// `PICKER_STEAM_SUFFIXES` z legacy plus `library_header`/`library_capsule`,
/// które nowsze klienty Steam zapisują w podfolderze `{appid}`.
const LOCAL_ART_STEAM_SUFFIXES: [&str; 9] = [
    "header.jpg",
    "library_600x900_2x.jpg",
    "capsule_616x353.jpg",
    "library_header.jpg",
    "library_600x900.jpg",
    "library_hero.jpg",
    "logo.png",
    "capsule_231x87.jpg",
    "library_capsule.jpg",
];
/// Katalogi pomijane w spacerze (dopasowanie po fragmencie nazwy, małe litery).
const LOCAL_ART_SKIP_DIRS: [&str; 12] = [
    "battleye",
    "easyanticheat",
    "redist",
    "directx",
    "installer",
    "crash",
    "support",
    "_commonredist",
    "docs",
    "locales",
    "shaders",
    "logs",
];
/// Pliki pomijane w spacerze (dopasowanie po fragmencie nazwy, małe litery).
const LOCAL_ART_SKIP_FILES: [&str; 7] = [
    "uninstall",
    "splashscreen",
    "cursor",
    "arrow",
    "star_empty",
    "btn_",
    "logo_small",
];
/// Słowa w nazwie pliku sugerujące grafikę (bonus w scoringu folderu).
const LOCAL_ART_ART_WORDS: [&str; 6] = ["cover", "poster", "banner", "art", "logo", "icon"];
/// Nazwa pliku z ikoną lokalną (`goggame-<appid>.ico` → `DisplayIcon` z rejestru
/// → ekstrakcja z `.exe`). Zmiana nazwy = unieważnienie cache po zmianie reguł
/// źródeł; stary `exe-icon.png` nie jest już czytany (pliki zostają na dysku).
const LOCAL_ICON_FILE: &str = "icon-local.png";
/// Marker źródła obok `icon-local.png`: `v2|<rodzaj>|<ścieżka źródła>`.
/// Brak markera lub niezgodna wersja = ikona nieaktualna (regeneracja).
const LOCAL_ICON_MARKER_FILE: &str = "icon-local.src";
/// Wersja reguł wyboru źródła ikony lokalnej. Podbicie unieważnia istniejące
/// `icon-local.png` bez czyszczenia całego cache.
const LOCAL_ICON_SOURCE_TAG: &str = "v2";

/// Jedna lokalna propozycja grafiki dla pickera
/// (`source` ∈ `current|default|steam|folder|exe`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalArtVariant {
    /// Absolutna ścieżka pliku obrazu.
    pub path: String,
    /// Szerokość w pikselach (odczyt z nagłówka pliku).
    pub width: u32,
    /// Wysokość w pikselach (odczyt z nagłówka pliku).
    pub height: u32,
    /// Rozmiar pliku w bajtach.
    pub bytes: u64,
    /// Źródło: `current`, `default`, `steam`, `folder` lub `exe`.
    pub source: String,
}

/// Zbiera i waliduje kandydatów; deduplikuje po znormalizowanej ścieżce.
struct VariantCollector {
    seen: HashSet<String>,
    items: Vec<LocalArtVariant>,
}

impl VariantCollector {
    fn new() -> Self {
        Self {
            seen: HashSet::new(),
            items: Vec::new(),
        }
    }

    /// Dodaje plik jako kandydata. Każdy błąd I/O, brak wymiarów, zbyt mały
    /// obraz albo duplikat ścieżki kończy się cichym pominięciem.
    fn add(&mut self, path: &Path, source: &str) {
        let Some(path_str) = path.to_str() else {
            return;
        };
        let Ok(meta) = std::fs::metadata(path) else {
            return;
        };
        if !meta.is_file() || meta.len() == 0 {
            return;
        }
        let key = normalized_path_key(path);
        if key.is_empty() || self.seen.contains(&key) {
            return;
        }
        let Some((width, height)) = image_dimensions(path) else {
            return;
        };
        if width < LOCAL_ART_MIN_SIDE || height < LOCAL_ART_MIN_SIDE {
            return;
        }
        self.seen.insert(key);

        self.items.push(LocalArtVariant {
            path: path_str.to_string(),
            width,
            height,
            bytes: meta.len(),
            source: source.to_string(),
        });
    }
}

/// Klucz deduplikacji: kanoniczna ścieżka małymi literami (Windows nie
/// rozróżnia wielkości liter, więc porównanie jest zawsze case-insensitive).
fn normalized_path_key(path: &Path) -> String {
    std::fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_lowercase()
}

/// Czy nazwa pliku ma rozszerzenie obrazu, które przechodzi
/// [`validate_art_file`] (wspólna [`ALLOWED_ART_EXTS`] — picker nie proponuje
/// BMP/ICO, których zapis zostałby odrzucony).
fn has_local_image_ext(name: &str) -> bool {
    let Some(ext) = Path::new(name)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_lowercase())
    else {
        return false;
    };
    ALLOWED_ART_EXTS.iter().any(|ok| ext == *ok)
}

/// Słowa tytułu gry (≥ 3 znaki, małe litery) — bonus w scoringu folderu.
fn local_title_words(title: &str) -> Vec<String> {
    title
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .map(|word| word.to_lowercase())
        .filter(|word| word.chars().count() > 2)
        .collect()
}

/// Nadpisanie użytkownika z `library.json` jako ścieżka (bez kopiowania pliku).
/// `Grid` dodatkowo czyta `Library::covers` (tam trafiają nadpisania kafelka).
fn current_override_path(platform: &str, id: &str, kind: ArtKind) -> Option<PathBuf> {
    // Biblioteka nieczytelna → brak nadpisania (funkcja tylko czyta, nic nie zapisuje).
    let library = crate::config::get_library().ok()?;
    let mut raw = crate::config::art_lookup(&library.art, platform, id)
        .and_then(|kinds| kinds.get(kind.as_str()))
        .cloned();
    if raw.is_none() && kind == ArtKind::Grid {
        raw = crate::config::art_lookup(&library.covers, platform, id).cloned();
    }
    let path = PathBuf::from(raw?.trim());
    if path.is_file() {
        Some(path)
    } else {
        None
    }
}

/// Pliki z `appcache\librarycache` Steam: `{appid}_*` (znane sufiksy i tolerantnie
/// po prefiksie) oraz podfolder `{appid}` wraz z podkatalogami `{hash}` (do 80
/// obrazów) — dopiero tam leżą `library_hero.jpg`, `library_capsule.jpg`,
/// `library_header.jpg` i `logo.png`.
///
/// Zestaw nazw zależy od `kind` (patrz [`steam_art_name_rank_for`]): dla `icon`
/// pionowe/szerokie assety biblioteki są pomijane, zostają kwadratowe logo.
fn collect_steam_candidates(collector: &mut VariantCollector, appid: &str, kind: ArtKind) {
    let Some(steam) = crate::launchers::steam::detect_steam_path() else {
        return;
    };
    let lib_cache = steam.join("appcache").join("librarycache");
    if !lib_cache.is_dir() {
        return;
    }

    for suffix in steam_selected_suffixes(kind) {
        collector.add(&lib_cache.join(format!("{appid}_{suffix}")), "steam");
    }

    // Tolerancyjnie po prefiksie: nowsze klienty Steam dopisują własne warianty.
    let prefix = format!("{appid}_");
    if let Ok(entries) = std::fs::read_dir(&lib_cache) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) || !has_local_image_ext(&name) {
                continue;
            }
            if steam_art_name_rank_for(kind, &name.to_lowercase()).is_none() {
                continue;
            }
            collector.add(&entry.path(), "steam");
        }
    }

    // Podfolder `{appid}` — pliki bezpośrednio oraz podkatalogi `{hash}` z
    // oficjalną grafiką. Spacer ograniczony głębokością i budżetem wpisów.
    let sub = lib_cache.join(appid);
    let mut visited = 0usize;
    let mut found: Vec<PathBuf> = Vec::new();
    walk_steam_art_dir(&sub, 0, &mut visited, &mut found);
    found.retain(|path| {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase();
        steam_art_name_rank_for(kind, &name).is_some()
    });
    found.sort_by_key(|path| {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_lowercase();
        (
            steam_art_name_rank_for(kind, &name).unwrap_or(usize::MAX),
            name,
        )
    });
    for path in found.into_iter().take(LOCAL_ART_STEAM_SUBFOLDER_MAX) {
        collector.add(&path, "steam");
    }
}

/// Ranking nazwy pliku z cache Steam (mniejszy = lepszy): znane warianty
/// oficjalnej grafiki przed resztą obrazów. Nieznana nazwa → koniec listy.
fn steam_art_name_rank(low_name: &str) -> usize {
    LOCAL_ART_STEAM_ART_NAMES
        .iter()
        .position(|known| low_name.contains(known))
        .unwrap_or(LOCAL_ART_STEAM_ART_NAMES.len())
}

/// Ranking nazwy pliku z cache Steam **dla danego rodzaju grafiki**
/// (mniejszy = lepszy). `None` = plik nie kwalifikuje się do tego rodzaju.
///
/// Poza `icon` zachowanie jest identyczne z [`steam_art_name_rank`] (żadna nazwa
/// nie jest odrzucana) — kontrakt `cover`/`hero`/`logo`/`header` bez zmian.
/// Dla `icon` odrzucane są pionowe i szerokie assety biblioteki
/// ([`LOCAL_ART_STEAM_ICON_REJECT`]), a ranga liczy się tylko w obrębie
/// kwadratowych/small nazw ([`LOCAL_ART_STEAM_ICON_NAMES`]). Brak dopasowania
/// (albo pusta lista) oznacza po prostu brak kandydatów z tego źródła — bez
/// fallbacku do `cover`.
fn steam_art_name_rank_for(kind: ArtKind, low_name: &str) -> Option<usize> {
    if kind != ArtKind::Icon {
        return Some(steam_art_name_rank(low_name));
    }
    if LOCAL_ART_STEAM_ICON_REJECT
        .iter()
        .any(|bad| low_name.contains(bad))
    {
        return None;
    }
    LOCAL_ART_STEAM_ICON_NAMES
        .iter()
        .position(|known| low_name.contains(known))
}

/// Sufiksy `{appid}_{sufiks}` kwalifikujące się do danego rodzaju grafiki.
fn steam_selected_suffixes(kind: ArtKind) -> Vec<&'static str> {
    LOCAL_ART_STEAM_SUFFIXES
        .iter()
        .copied()
        .filter(|suffix| steam_art_name_rank_for(kind, suffix).is_some())
        .collect()
}

/// Rekurencyjny spacer po `{appid}` i jego podkatalogach `{hash}` (maks.
/// [`LOCAL_ART_STEAM_SUBFOLDER_DEPTH`] poziomów pod `{appid}`). Zbiera ścieżki
/// obrazów o dozwolonym rozszerzeniu, pomija [`LOCAL_ART_SKIP_FILES`] i przerywa
/// po wyczerpaniu [`LOCAL_ART_STEAM_SUBFOLDER_BUDGET`] wpisów. Błędy I/O
/// pojedynczych katalogów są połykane.
fn walk_steam_art_dir(
    dir: &Path,
    depth: usize,
    visited: &mut usize,
    found: &mut Vec<PathBuf>,
) {
    if depth > LOCAL_ART_STEAM_SUBFOLDER_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if *visited >= LOCAL_ART_STEAM_SUBFOLDER_BUDGET {
            return;
        }
        *visited += 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            walk_steam_art_dir(&entry.path(), depth + 1, visited, found);
            continue;
        }
        if !file_type.is_file() || !has_local_image_ext(&name) {
            continue;
        }
        let low = name.to_lowercase();
        if LOCAL_ART_SKIP_FILES.iter().any(|skip| low.contains(*skip)) {
            continue;
        }
        found.push(entry.path());
    }
}

/// Informacje o grze potrzebne do źródeł `folder` i `exe`.
struct LocalGameInfo {
    name: String,
    exe_path: Option<String>,
    install_dir: Option<String>,
}

/// Gra z `library.json` (własna) albo ze skanera platformy, po `id`.
fn local_game_info(platform: &str, id: &str) -> Option<LocalGameInfo> {
    // Biblioteka nieczytelna → brak danych lokalnych; kaskada korzysta ze skanu platformy.
    let library = crate::config::get_library().ok()?;
    if let Some(game) = library.custom_games.iter().find(|g| g.id.trim() == id) {
        let exe = game.exe_path.trim();
        let exe_path = if !exe.is_empty() && Path::new(exe).is_file() {
            Some(exe.to_string())
        } else {
            None
        };
        let install_dir = exe_path
            .as_deref()
            .and_then(|p| Path::new(p).parent())
            .map(|p| p.to_string_lossy().into_owned());
        return Some(LocalGameInfo {
            name: game.name.trim().to_string(),
            exe_path,
            install_dir,
        });
    }

    let (_, games) = scan_platform_games(platform)?;
    let game = games.into_iter().find(|g| g.id.trim() == id)?;
    let exe_path = game.exe_path.filter(|p| Path::new(p).is_file());
    let install_dir = game.install_dir.filter(|p| Path::new(p).is_dir());
    Some(LocalGameInfo {
        name: game.name.trim().to_string(),
        exe_path,
        install_dir,
    })
}

/// Katalog bazowy spaceru: `install_dir` gry, a gdy go brak/nie istnieje —
/// katalog `.exe`.
fn local_folder_base(info: &LocalGameInfo) -> Option<PathBuf> {
    let install = info
        .install_dir
        .as_deref()
        .map(PathBuf::from)
        .filter(|p| p.is_dir());
    install.or_else(|| {
        info.exe_path
            .as_deref()
            .and_then(|p| Path::new(p).parent())
            .map(Path::to_path_buf)
            .filter(|p| p.is_dir())
    })
}

/// Wszystkie korzenie spaceru: `install_dir` (baza główna) plus katalog `.exe`,
/// gdy ten leży poza `install_dir` (np. exe w podkatalogu wskazanym przez
/// `install_dir` nie jest duplikatem, ale inny dysk/ścieżka już tak).
/// Gdy `install_dir` brak, jedynym korzeniem jest katalog `.exe`.
fn local_folder_bases(info: &LocalGameInfo) -> Vec<PathBuf> {
    let exe_dir = info
        .exe_path
        .as_deref()
        .and_then(|p| Path::new(p).parent())
        .map(Path::to_path_buf)
        .filter(|p| p.is_dir());

    let Some(base) = local_folder_base(info) else {
        return Vec::new();
    };
    let Some(exe_dir) = exe_dir.filter(|exe| *exe != base) else {
        return vec![base];
    };

    let inside = match (
        std::fs::canonicalize(&exe_dir),
        std::fs::canonicalize(&base),
    ) {
        (Ok(exe), Ok(base)) => exe.starts_with(&base),
        _ => exe_dir.starts_with(&base),
    };
    if inside {
        vec![base]
    } else {
        vec![base, exe_dir]
    }
}

/// Dzieli budżet plików między korzenie (nie mniej niż 500 na korzeń, suma
/// nie przekracza `LOCAL_ART_FOLDER_BUDGET`).
fn split_folder_budget(roots: usize) -> Vec<usize> {
    if roots == 0 {
        return Vec::new();
    }
    let share = (LOCAL_ART_FOLDER_BUDGET / roots).max(500);
    let mut remaining = LOCAL_ART_FOLDER_BUDGET;
    let mut budgets = Vec::with_capacity(roots);
    for _ in 0..roots {
        let take = share.min(remaining);
        budgets.push(take);
        remaining -= take;
    }
    budgets
}

/// Ręczny spacer po folderach gry (bez nowych zależności): głębokość 4, wspólny
/// budżet 4000 plików dzielony między korzenie, pomijane katalogi/pliki,
/// scoring jak w legacy. Trzecia wartość krotki wyniku skanu to ścieżka
/// relatywna do korzenia pliku.
fn collect_folder_candidates(
    collector: &mut VariantCollector,
    bases: &[PathBuf],
    title: &str,
) {
    let words = local_title_words(title);
    let mut scored: Vec<(u32, PathBuf, String)> = Vec::new();
    for (base, budget) in bases.iter().zip(split_folder_budget(bases.len())) {
        scored.extend(scan_folder_root(base, &words, budget));
    }

    // Malejąco po bonusie, potem rosnąco po długości ścieżki (jak w legacy).
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| {
            a.1.to_string_lossy()
                .len()
                .cmp(&b.1.to_string_lossy().len())
        })
    });
    for (_, path, _rel) in scored.into_iter().take(LOCAL_ART_FOLDER_TAKE) {
        collector.add(&path, "folder");
    }
}

/// Spacer po jednym korzeniu; zwraca kandydatów jako `(bonus, ścieżka, rel)`.
fn scan_folder_root(
    base: &Path,
    words: &[String],
    budget: usize,
) -> Vec<(u32, PathBuf, String)> {
    if !base.is_dir() || budget == 0 {
        return Vec::new();
    }
    let mut scored: Vec<(u32, PathBuf, String)> = Vec::new();
    let mut budget = budget;
    let mut stack: Vec<(PathBuf, usize)> = vec![(base.to_path_buf(), 0)];

    while let Some((dir, depth)) = stack.pop() {
        if budget == 0 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget == 0 {
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            let low = name.to_lowercase();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };

            if file_type.is_dir() {
                // Głębokość 4 = jeszcze nie schodzimy niżej (pliki na 4. poziomie są brane).
                if depth >= LOCAL_ART_FOLDER_DEPTH
                    || LOCAL_ART_SKIP_DIRS.iter().any(|skip| low.contains(*skip))
                {
                    continue;
                }
                stack.push((entry.path(), depth + 1));
                continue;
            }

            budget = budget.saturating_sub(1);
            if !has_local_image_ext(&name) {
                continue;
            }
            if LOCAL_ART_SKIP_FILES.iter().any(|skip| low.contains(*skip)) {
                continue;
            }

            let mut bonus = 0u32;
            if words.iter().any(|word| low.contains(word.as_str())) {
                bonus += 10_000_000;
            }
            if LOCAL_ART_ART_WORDS.iter().any(|word| low.contains(*word)) {
                bonus += 5_000_000;
            }
            let path = entry.path();
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            scored.push((bonus, path, rel));
        }
    }
    scored
}

/// Ikona lokalna gry. Zapisuje PNG do `covers\{platform}\{id}\icon-local.png`,
/// ale nie nadpisuje istniejącego pliku — kolejne wywołania używają gotowego.
fn collect_exe_icon(collector: &mut VariantCollector, dir: &Path, exe: &str) {
    let dest = dir.join(LOCAL_ICON_FILE);
    if !dest.is_file() {
        let Ok(icon) = crate::icons::render_icon(exe) else {
            return;
        };
        let Ok(bytes) = encode_png(&icon) else {
            return;
        };
        if write_bytes_atomic(&dest, &bytes).is_err() {
            return;
        }
    }
    collector.add(&dest, "exe");
}

/// Ranga źródła: `current` 0, `default` 1, `steam` 2, `exe` 3, `folder` 4.
fn local_source_rank(source: &str) -> u8 {
    match source {
        "current" => 0,
        "default" => 1,
        "steam" => 2,
        "exe" => 3,
        "folder" => 4,
        _ => 5,
    }
}

/// Odległość proporcji obrazu od docelowej (0.01 = zaokrąglenie jak w legacy).
fn local_shape_score(variant: &LocalArtVariant, target: f64) -> f64 {
    if variant.height == 0 {
        return f64::MAX;
    }
    let ratio = variant.width as f64 / variant.height as f64;
    ((ratio - target).abs() * 100.0).round() / 100.0
}

/// Zbiera warianty i sortuje: ranga źródła → kształt → malejąca powierzchnia.
fn collect_local_art_variants(platform: &str, id: &str, kind: ArtKind) -> Vec<LocalArtVariant> {
    let platform = platform.trim();
    let id = id.trim();
    let dir = game_dir(platform, id);
    let mut collector = VariantCollector::new();

    // 1. Grafika aktualnie używana: nadpisanie z biblioteki (`current`) i plik
    //    cache. Gdy nadpisanie weszło na listę, cache jest tylko plikiem
    //    domyślnym (`default`) — inaczej picker pokazywał dwa kafle „obecna”.
    if let Some(path) = current_override_path(platform, id, kind) {
        collector.add(&path, "current");
    }
    if let Some(path) = cached_file(&dir, kind) {
        // `items` zawiera wyłącznie wynik pierwszego `add`, więc pustka oznacza
        // brak (lub odrzucone) nadpisanie użytkownika.
        let cache_source = if collector.items.is_empty() {
            "current"
        } else {
            "default"
        };
        collector.add(&path, cache_source);
    }

    // 2. Steam librarycache (tylko Steam z cyfrowym appid).
    if platform.eq_ignore_ascii_case("steam") && is_steam_appid(id) {
        collect_steam_candidates(&mut collector, id, kind);
    }

    // 3. Obrazki z katalogu instalacji (fallback/dodatkowo katalog `.exe`).
    let info = local_game_info(platform, id);
    if let Some(info) = &info {
        let bases = local_folder_bases(info);
        if !bases.is_empty() {
            collect_folder_candidates(&mut collector, &bases, &info.name);
        }
    }

    // 4. Ikona wyciągnięta z `.exe` (tylko rodzaj `icon`).
    if kind == ArtKind::Icon {
        if let Some(exe) = info.as_ref().and_then(|i| i.exe_path.as_deref()) {
            collect_exe_icon(&mut collector, &dir, exe);
        }
    }

    let mut items = collector.items;
    sort_local_art_variants(&mut items, kind);
    items
}

/// Finalne sortowanie pickera (jak `score` w legacy): ranga źródła → odległość
/// proporcji od docelowej → malejąca powierzchnia; na końcu cięcie do
/// [`LOCAL_ART_LIMIT`].
fn sort_local_art_variants(items: &mut Vec<LocalArtVariant>, kind: ArtKind) {
    let target_ratio = if kind == ArtKind::Icon {
        1.0_f64
    } else {
        16.0_f64 / 9.0
    };
    items.sort_by(|a, b| {
        let rank = local_source_rank(&a.source).cmp(&local_source_rank(&b.source));
        if rank != std::cmp::Ordering::Equal {
            return rank;
        }
        let shape =
            local_shape_score(a, target_ratio).total_cmp(&local_shape_score(b, target_ratio));
        if shape != std::cmp::Ordering::Equal {
            return shape;
        }
        let area_a = u64::from(a.width) * u64::from(a.height);
        let area_b = u64::from(b.width) * u64::from(b.height);
        area_b.cmp(&area_a)
    });
    items.truncate(LOCAL_ART_LIMIT);
}

/// Komenda Tauri: lokalne warianty grafiki gry (picker „wybierz z dysku”).
///
/// Maksymalnie 60 pozycji, źródła: nadpisanie użytkownika (`current`), plik
/// domyślny z cache (`default`, gdy nadpisanie istnieje), Steam librarycache
/// (`steam`), ikona `.exe` (`exe`), pliki w folderze gry (`folder`).
/// `Err` tylko dla nieprawidłowego `kind` — błędy I/O są połykane per plik.
/// Dopuszcza zwracane pliki w runtime scope asset protocol.
///
/// Statyczny scope z `tauri.conf.json` obejmuje tylko `$LOCALDATA/FinalLauncher/**`,
/// więc `convertFileSrc` nie potrafi wczytać plików z folderu gry ani
/// `librarycache` Steam. `allow_file` przyjmuje wzorzec glob (znaki specjalne
/// escapuje sam), ale `is_allowed` porównuje ścieżkę **po** kanonizacji
/// (symlinki + prefiks `\\?\` na Windows), dlatego wzorzec budujemy z tej samej
/// kanonicznej postaci — inaczej plik z prefiksem lub krótką nazwą 8.3 nie trafi.
///
/// Błędy są połykane per plik (log na stderr), żeby nie blokować zwrotu listy.
fn allow_asset_scope_paths(app: &tauri::AppHandle, variants: &[LocalArtVariant]) {
    use tauri::Manager;

    let scope = app.asset_protocol_scope();
    for variant in variants {
        let raw = Path::new(&variant.path);
        let target = match std::fs::canonicalize(raw) {
            Ok(path) => path,
            // Plik zniknął między zbieraniem a dopuszczaniem - zostaw ścieżkę
            // bez zmian, `allow_file` i tak zgłosi błąd wzorca, jeśli jest zły.
            Err(_) => raw.to_path_buf(),
        };
        if let Err(err) = scope.allow_file(&target) {
            log::error!(
                "Nie udało się dopuścić wariantu grafiki do asset protocol ({}): {err}",
                variant.path
            );
        }
    }
}

/// Kontrakt wejściowy komendy [`local_art_variants`]: frontend wysyła `cover`
/// (kafel) albo `icon` (ikona). `cover`, jak i alias wsteczny `grid`, mapują się
/// na [`ArtKind::Grid`] — czyli `Library::covers["{platform}:{id}"]`,
/// `art["{platform}:{id}"]["grid"]` oraz cache `covers\{platform}\{id}\grid.*`.
/// `hero`, `logo` i `header` zachowują dotychczasowe znaczenie.
fn parse_local_art_kind(raw: &str) -> Result<ArtKind, String> {
    match raw.trim().to_lowercase().as_str() {
        "cover" | "grid" => Ok(ArtKind::Grid),
        "icon" => Ok(ArtKind::Icon),
        "hero" => Ok(ArtKind::Hero),
        "logo" => Ok(ArtKind::Logo),
        "header" => Ok(ArtKind::Header),
        "" => Err("Nie podano rodzaju grafiki (cover, icon)".to_string()),
        other => Err(format!(
            "Nieznany rodzaj grafiki: \"{other}\" (dozwolone: cover, icon)"
        )),
    }
}

#[cfg(test)]
mod local_art_kind_tests {
    use super::*;

    #[test]
    fn cover_i_grid_to_ten_sam_kafel() {
        assert_eq!(parse_local_art_kind("cover").unwrap(), ArtKind::Grid);
        assert_eq!(parse_local_art_kind(" GRID ").unwrap(), ArtKind::Grid);
        assert_eq!(parse_local_art_kind("icon").unwrap(), ArtKind::Icon);
        assert_eq!(parse_local_art_kind("hero").unwrap(), ArtKind::Hero);
    }

    #[test]
    fn nieznany_rodzaj_ma_polski_komunikat() {
        let err = parse_local_art_kind("poster").unwrap_err();
        assert!(err.contains("poster"), "{err}");
        assert!(err.contains("cover, icon"), "{err}");
    }
}

#[tauri::command]
pub async fn local_art_variants(
    app: tauri::AppHandle,
    platform: String,
    id: String,
    kind: String,
) -> Result<Vec<LocalArtVariant>, AppError> {
    let art_kind = parse_local_art_kind(&kind).map_err(AppError::Msg)?;
    if platform.trim().is_empty() || id.trim().is_empty() {
        return Ok(Vec::new());
    }

    tauri::async_runtime::spawn_blocking(move || {
        let variants = collect_local_art_variants(&platform, &id, art_kind);
        allow_asset_scope_paths(&app, &variants);
        variants
    })
    .await
    .map_err(|e| {
        AppError::Msg(format!(
            "Wyszukiwanie lokalnych wariantów grafiki zostało przerwane: {e}"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::Future;
    use std::sync::atomic::AtomicUsize;

    /// Minimalny nagłówek PNG (sygnatura + IHDR) — `image_dimensions` czyta
    /// wyłącznie nagłówek, więc reszta pliku nie jest potrzebna.
    fn png_header(width: u32, height: u32) -> Vec<u8> {
        let mut data = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        data.extend_from_slice(&13u32.to_be_bytes());
        data.extend_from_slice(b"IHDR");
        data.extend_from_slice(&width.to_be_bytes());
        data.extend_from_slice(&height.to_be_bytes());
        data.extend_from_slice(&[8, 6, 0, 0, 0]);
        data.extend_from_slice(&[0, 0, 0, 0]);
        data
    }

    /// Minimalny nagłówek BMP (`BM` + BITMAPINFOHEADER) o poprawnych wymiarach.
    fn bmp_header(width: i32, height: i32) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(b"BM");
        data.extend_from_slice(&54u32.to_le_bytes()); // rozmiar pliku
        data.extend_from_slice(&[0u8; 4]); // reserved
        data.extend_from_slice(&54u32.to_le_bytes()); // offset pikseli
        data.extend_from_slice(&40u32.to_le_bytes()); // BITMAPINFOHEADER
        data.extend_from_slice(&width.to_le_bytes());
        data.extend_from_slice(&height.to_le_bytes());
        data.extend_from_slice(&1u16.to_le_bytes()); // planes
        data.extend_from_slice(&24u16.to_le_bytes()); // bpp
        data.extend_from_slice(&[0u8; 24]); // compression..important
        data
    }

    /// Minimalny kontener ICO (ICONDIR + jeden wpis) o podanym boku.
    fn ico_header(side: u8) -> Vec<u8> {
        let mut data = Vec::new();
        data.extend_from_slice(&[0, 0, 1, 0, 1, 0]); // reserved, type=1, count=1
        data.extend_from_slice(&[side, side, 0, 0]); // w, h, colors, reserved
        data.extend_from_slice(&1u16.to_le_bytes()); // planes
        data.extend_from_slice(&32u16.to_le_bytes()); // bpp
        data.extend_from_slice(&[0u8; 4]); // rozmiar danych
        data.extend_from_slice(&[0u8; 4]); // offset danych
        data
    }

    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("finallauncher_art_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("katalog tymczasowy testów");
        dir.join(name)
    }

    static CACHE_TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    #[test]
    fn art_cache_stats_and_clear_on_empty_and_filled_dir() {
        let dir = std::env::temp_dir().join(format!(
            "finallauncher_artcache_{}_{}",
            std::process::id(),
            CACHE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);

        // Brak katalogu → 0/0; clear nie tworzy katalogu i nie zgłasza błędu.
        assert_eq!(cache_stats(&dir), (0, 0));
        assert_eq!(clear_cache_dir(&dir), (0, 0));
        assert!(!dir.exists(), "clear nie może tworzyć katalogu");

        // Pusty katalog → 0/0.
        std::fs::create_dir_all(dir.join("steam")).expect("katalog testowy");
        assert_eq!(cache_stats(&dir), (0, 0));

        // Dwa pliki (jeden w podkatalogu) → liczba i suma bajtów.
        std::fs::write(dir.join("steam").join("a.png"), vec![0u8; 10]).expect("plik a");
        std::fs::write(dir.join("b.txt"), vec![0u8; 5]).expect("plik b");
        assert_eq!(cache_stats(&dir), (2, 15));

        // Clear zwraca to samo, co było w cache, i zostawia pusty katalog.
        assert_eq!(clear_cache_dir(&dir), (2, 15));
        assert_eq!(cache_stats(&dir), (0, 0));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_an_error() {
        let path = temp_path("missing.png");
        let _ = std::fs::remove_file(&path);

        let result = validate_art_file(&path, InspectKind::Cover, 1024);

        assert_eq!(result.bytes, 0);
        assert!(result.warnings.is_empty());
        assert!(!result.ratio_ok);
        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains("nie istnieje"));
    }

    #[test]
    fn oversized_file_is_an_error() {
        let path = temp_path("oversized.png");
        std::fs::write(&path, png_header(600, 900)).expect("zapis pliku testowego");
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

        let result = validate_art_file(&path, InspectKind::Cover, size.saturating_sub(1));
        let _ = std::fs::remove_file(&path);

        assert_eq!(result.bytes, size);
        assert!(result.errors.iter().any(|e| e.contains("za duży")));
        // Wymiary nadal raportowane mimo przekroczenia limitu.
        assert_eq!((result.width, result.height), (600, 900));
        assert!(result.ratio_ok);
    }

    #[test]
    fn wrong_ratio_is_only_a_warning() {
        let path = temp_path("square_cover.png");
        std::fs::write(&path, png_header(600, 600)).expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Cover, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(result.errors.is_empty());
        assert_eq!(result.warnings.len(), 1);
        assert!(!result.ratio_ok);
    }

    #[test]
    fn cover_with_expected_ratio_is_clean() {
        let path = temp_path("cover_ok.png");
        std::fs::write(&path, png_header(600, 900)).expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Cover, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(result.errors.is_empty());
        assert!(result.warnings.is_empty());
        assert!(result.ratio_ok);
        assert_eq!((result.width, result.height), (600, 900));
    }

    #[test]
    fn unknown_dimensions_are_an_error() {
        // Poprawna sygnatura PNG, brak `IHDR` → format znany, wymiarów brak.
        let path = temp_path("not_an_image.png");
        std::fs::write(&path, b"\x89PNG\r\n\x1a\n0000").expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Icon, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert_eq!(result.errors.len(), 1);
        assert!(result.errors[0].contains("wymiarów"));
        assert!(result.warnings.is_empty());
        assert!(!result.ratio_ok);
    }

    #[test]
    fn too_small_png_is_an_error() {
        // (a) 32×32 < LOCAL_ART_MIN_SIDE (48) — zapis musi zostać zablokowany.
        let path = write_png("too_small.png", 32, 32);

        let result = validate_art_file(&path, InspectKind::Icon, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(
            result.errors.iter().any(|e| e.contains("za mała")),
            "{:?}",
            result.errors
        );
        assert_eq!((result.width, result.height), (32, 32));
    }

    #[test]
    fn png_extension_with_non_image_content_is_an_error() {
        // (b) Rozszerzenie nie jest dowodem — format z magic bytes.
        let path = temp_path("fake.png");
        std::fs::write(&path, b"to nie jest grafika").expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Cover, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(!result.errors.is_empty());
        assert!(
            result.errors.iter().any(|e| e.contains("Nierozpoznany format")),
            "{:?}",
            result.errors
        );
    }

    #[test]
    fn bmp_is_rejected_even_with_valid_dimensions() {
        // Poprawny nagłówek BMP 300×450 — odrzuca format, nie wymiary.
        let path = temp_path("cover_valid.bmp");
        std::fs::write(&path, bmp_header(300, 450)).expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Cover, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(
            result
                .errors
                .iter()
                .any(|e| e.contains("Format BMP nieobsługiwany")),
            "{:?}",
            result.errors
        );
    }

    #[test]
    fn ico_is_rejected_even_for_icon() {
        // ICO 64×64: poprawny kontener, ale spoza allowlisty (PNG/JPEG/WebP).
        let path = temp_path("icon_valid.ico");
        std::fs::write(&path, ico_header(64)).expect("zapis pliku testowego");

        let result = validate_art_file(&path, InspectKind::Icon, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(
            result
                .errors
                .iter()
                .any(|e| e.contains("Format ICO nieobsługiwany")),
            "{:?}",
            result.errors
        );
    }

    #[test]
    fn jpeg_passes_validation() {
        // Pozytywny przypadek: prawdziwy JPEG 2:3 bez błędów i ostrzeżeń.
        let path = temp_path("cover_ok.jpg");
        image::RgbImage::from_pixel(300, 450, image::Rgb([10, 20, 30]))
            .save(&path)
            .expect("zapis JPEG testowego");

        let result = validate_art_file(&path, InspectKind::Cover, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert_eq!((result.width, result.height), (300, 450));
    }

    #[test]
    fn unknown_kind_is_rejected() {
        assert!(inspect_art_file("x.png".to_string(), "banner".to_string()).is_err());
        assert!(inspect_art_file("x.png".to_string(), String::new()).is_err());
    }

    #[test]
    fn default_art_limit_is_20_mb() {
        assert_eq!(crate::config::ART_MAX_BYTES_KEY, "art_max_bytes");
        assert_eq!(crate::config::DEFAULT_ART_MAX_BYTES, 20 * 1024 * 1024);
    }

    /// Zapisuje prawdziwy PNG o podanych wymiarach do katalogu tymczasowego.
    fn write_png(name: &str, width: u32, height: u32) -> PathBuf {
        let path = temp_path(name);
        let img = image::RgbaImage::from_pixel(width, height, image::Rgba([10, 20, 30, 255]));
        img.save(&path).expect("zapis PNG testowego");
        path
    }

    #[test]
    fn preview_missing_file_is_an_error() {
        let path = temp_path("preview_missing.png");
        let _ = std::fs::remove_file(&path);

        let message = preview_art_path(&path, 1024).err().unwrap_or_default();

        assert!(message.contains("nie istnieje"), "{message}");
    }

    #[test]
    fn preview_oversized_file_is_an_error() {
        let path = write_png("preview_oversized.png", 8, 12);
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

        let result = preview_art_path(&path, size.saturating_sub(1));
        let _ = std::fs::remove_file(&path);

        let message = result.err().unwrap_or_default();
        assert!(message.contains("za duży"), "{message}");
    }

    #[test]
    fn preview_png_returns_data_url_scaled() {
        let path = write_png("preview_cover.png", 1280, 1920);

        let png = render_preview_png(&path, 10 * 1024 * 1024).expect("podgląd PNG");
        let url = preview_art_path(&path, 10 * 1024 * 1024).expect("data URL");
        let _ = std::fs::remove_file(&path);

        const PREFIX: &str = "data:image/png;base64,";
        assert!(url.starts_with(PREFIX), "{url}");
        let payload = &url[PREFIX.len()..];
        assert!(!payload.is_empty());
        assert_eq!(payload.len() % 4, 0);

        let decoded = image::load_from_memory(&png).expect("podgląd to PNG");
        assert_eq!((decoded.width(), decoded.height()), (427, 640));
    }

    #[test]
    fn preview_small_icon_is_not_upscaled() {
        let path = write_png("preview_icon.png", 40, 40);

        let png = render_preview_png(&path, 10 * 1024 * 1024).expect("podgląd PNG");
        let _ = std::fs::remove_file(&path);

        let decoded = image::load_from_memory(&png).expect("podgląd to PNG");
        assert_eq!((decoded.width(), decoded.height()), (40, 40));
    }

    #[test]
    fn preview_unknown_kind_is_rejected() {
        assert!(preview_target_path("x.png", "banner").is_err());
        assert!(preview_target_path("", "cover").is_err());
    }

    /// Zapisuje prawdziwy JPEG (bez kanału alfa) do katalogu tymczasowego.
    fn write_jpeg(name: &str, width: u32, height: u32) -> PathBuf {
        let path = temp_path(name);
        let img = image::RgbImage::from_pixel(width, height, image::Rgb([200, 30, 30]));
        img.save(&path).expect("zapis JPEG testowego");
        path
    }

    #[test]
    fn preview_jpeg_returns_png_data_url() {
        // Okładka 2:3 z JPEG — najczęstszy przypadek plików użytkownika.
        let path = write_jpeg("preview_cover.jpg", 600, 900);

        let png = render_preview_png(&path, 10 * 1024 * 1024).expect("podgląd JPEG");
        let url = preview_art_path(&path, 10 * 1024 * 1024).expect("data URL");
        let _ = std::fs::remove_file(&path);

        const PREFIX: &str = "data:image/png;base64,";
        assert!(url.starts_with(PREFIX), "{url}");
        assert!(!url[PREFIX.len()..].is_empty());

        // Wynik zawsze jest PNG (sygnatura pliku), w proporcjach źródła.
        assert_eq!(&png[..8], &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
        let decoded = image::load_from_memory(&png).expect("podgląd to PNG");
        assert_eq!((decoded.width(), decoded.height()), (427, 640));
    }

    #[test]
    fn preview_unsupported_format_is_an_error() {
        let path = temp_path("preview_not_image.txt");
        std::fs::write(&path, b"to nie jest grafika").expect("zapis pliku testowego");

        let result = preview_art_path(&path, 10 * 1024 * 1024);
        let _ = std::fs::remove_file(&path);

        let message = result.err().unwrap_or_default();
        assert!(message.contains("PNG"), "{message}");
        assert!(message.contains("JPEG"), "{message}");
    }

    // --- Reset grafiki (`set_game_art(.., None)`) ---------------------------

    /// Katalog tymczasowy per test (nazwa unikalna) — sprzątany na końcu testu.
    fn test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("finallauncher_art_{}_{}", std::process::id(), name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("katalog tymczasowy testów");
        dir
    }

    #[test]
    fn set_game_art_rejects_too_small_file_without_touching_library() {
        // (c) Walidacja przed `import_override`: `Err`, zero zmian w danych.
        // `with_data_dir` izoluje `library.json` i cache od realnego profilu.
        let data = test_dir("set_art_reject");
        let library_file = data.join("library.json");
        const SENTINEL: &str = r#"{"sentinel":true}"#;
        std::fs::write(&library_file, SENTINEL).expect("zapis sentinela biblioteki");
        let source = write_png("set_art_small.png", 32, 32);

        let result = crate::config::with_data_dir(&data, || {
            set_game_art(
                "steam".to_string(),
                "440".to_string(),
                "grid".to_string(),
                Some(path_string(&source)),
            )
        });
        let _ = std::fs::remove_file(&source);

        let message = result.expect_err("32×32 musi zostać odrzucone");
        assert!(message.contains("za mała"), "{message}");
        let after = std::fs::read_to_string(&library_file).expect("biblioteka nietknięta");
        assert_eq!(after, SENTINEL);
        assert!(
            !data.join("covers").exists(),
            "odrzucony plik nie może trafić do cache"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn reset_grid_keeps_banner_cache_and_icon_files() {
        let dir = test_dir("reset_grid");
        // `grid.jpg` = kopia nadpisania, `grid_wide.jpg` = cache CDN (baner 16:9),
        // `icon.png` = ikona. Reset okładki kasuje wyłącznie plik nadpisania.
        let override_file = dir.join("grid.jpg");
        let banner_file = dir.join("grid_wide.jpg");
        let icon_file = dir.join("icon.png");
        // Prawdziwy wpis cache: nagłówek PNG 920×430 + zapas bajtów ponad
        // `MIN_IMAGE_BYTES` (inaczej `cached_file` uzna plik za uszkodzony).
        let mut banner_bytes = png_header(920, 430);
        banner_bytes.resize(MIN_IMAGE_BYTES + 1, 0);
        std::fs::write(&banner_file, &banner_bytes).expect("zapis pliku testowego");
        for path in [&override_file, &icon_file] {
            std::fs::write(path, b"img").expect("zapis pliku testowego");
        }

        let key = library_key("steam", "440");
        let mut library = crate::config::Library::default();
        let kinds = library.art.entry(key.clone()).or_default();
        kinds.insert(
            ArtKind::Grid.as_str().to_string(),
            path_string(&override_file),
        );
        kinds.insert(ArtKind::Icon.as_str().to_string(), path_string(&icon_file));
        library
            .covers
            .insert(key.clone(), path_string(&override_file));

        remove_override_file(&library, &key, ArtKind::Grid, &dir).expect("reset okładki");
        drop_art_entries(&mut library, &key, ArtKind::Grid);

        assert!(!override_file.exists(), "plik nadpisania okładki został");
        assert!(
            banner_file.exists(),
            "reset okładki usunął baner (grid_wide)"
        );
        assert!(icon_file.exists(), "reset okładki usunął plik ikony");
        assert!(
            !library.covers.contains_key(&key),
            "covers nie wyczyszczone"
        );
        let remaining = library.art.get(&key).expect("wpis ikony musi zostać");
        assert!(
            !remaining.contains_key(ArtKind::Grid.as_str()),
            "wpis art.grid został"
        );
        assert!(
            remaining.contains_key(ArtKind::Icon.as_str()),
            "reset okładki usunął wpis ikony"
        );

        // Z cache’em kaskada zwraca plik domyślny, nie placeholder.
        assert_eq!(cached_file(&dir, ArtKind::Grid), Some(banner_file));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_grid_without_cache_returns_placeholder() {
        let dir = test_dir("reset_grid_placeholder");
        let game_dir = dir.join("gra");
        let key = library_key("gog", "1234");
        let mut library = crate::config::Library::default();
        // Plik spoza katalogu gry nie jest nadpisaniem cache — nie wolno go kasować.
        let outside = dir.join("outside.png");
        std::fs::write(&outside, b"img").expect("zapis pliku testowego");
        library
            .art
            .entry(key.clone())
            .or_default()
            .insert(ArtKind::Grid.as_str().to_string(), path_string(&outside));
        library.covers.insert(key.clone(), path_string(&outside));

        remove_override_file(&library, &key, ArtKind::Grid, &game_dir).expect("reset okładki");
        drop_art_entries(&mut library, &key, ArtKind::Grid);

        assert!(outside.exists(), "reset usunął plik spoza katalogu gry");
        assert!(
            cached_file(&game_dir, ArtKind::Grid).is_none(),
            "po resecie nie ma cache — powinien zostać placeholder"
        );
        let placeholder = placeholder_resolve(ArtKind::Grid, "Test", "gog", None, &game_dir)
            .expect("placeholder okładki");
        assert!(placeholder.is_file());
        assert!(is_placeholder_path(&placeholder));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_without_previous_art_is_not_an_error() {
        let dir = test_dir("reset_empty");
        let key = library_key("gog", "1234");
        let mut library = crate::config::Library::default();

        // Brak plików i wpisów: operacja nadal kończy się sukcesem.
        remove_override_file(&library, &key, ArtKind::Hero, &dir)
            .expect("brak wpisu to nie błąd");
        drop_art_entries(&mut library, &key, ArtKind::Hero);

        assert!(library.art.is_empty());
        assert!(library.covers.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reset_icon_keeps_grid_files() {
        let dir = test_dir("reset_icon");
        let icon_file = dir.join("icon.png");
        let grid_file = dir.join("grid.jpg");
        let wide_file = dir.join("grid_wide.jpg");
        for path in [&icon_file, &grid_file, &wide_file] {
            std::fs::write(path, b"img").expect("zapis pliku testowego");
        }

        let key = library_key("steam", "570");
        let mut library = crate::config::Library::default();
        library
            .art
            .entry(key.clone())
            .or_default()
            .insert(ArtKind::Icon.as_str().to_string(), path_string(&icon_file));
        library.covers.insert(key.clone(), path_string(&grid_file));

        remove_override_file(&library, &key, ArtKind::Icon, &dir).expect("reset ikony");
        drop_art_entries(&mut library, &key, ArtKind::Icon);

        assert!(!icon_file.exists(), "ikona powinna zniknąć");
        assert!(grid_file.exists(), "reset ikony ruszył plik grid");
        assert!(wide_file.exists(), "reset ikony ruszył plik grid_wide");
        // `icon` nie czyści `covers`.
        assert!(library.covers.contains_key(&key));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sgdb_tag_source_marks_candidates() {
        let list = vec![SgdbCandidate {
            id: 7,
            url: "https://cdn2.steamgriddb.com/x.png".to_string(),
            thumb: "https://cdn2.steamgriddb.com/x.png".to_string(),
            width: 920,
            height: 430,
            mime: "image/png".to_string(),
            source: None,
        }];

        let tagged = tag_source(list, "name");
        assert_eq!(tagged[0].source.as_deref(), Some("name"));
    }

    #[test]
    fn ikona_nie_bierze_pionowych_assetow_biblioteki() {
        let icons = steam_selected_suffixes(ArtKind::Icon);
        assert!(
            !icons.iter().any(|name| name.contains("library_capsule")),
            "ikona nie może dostać pionowego library_capsule: {icons:?}"
        );
        assert!(
            !icons.iter().any(|name| name.contains("library_hero")),
            "ikona nie może dostać szerokiego library_hero: {icons:?}"
        );
        assert!(
            !icons.iter().any(|name| name.contains("library_header")),
            "ikona nie może dostać library_header: {icons:?}"
        );
        assert!(
            icons.iter().any(|name| name.contains("logo")),
            "ikona powinna dostać logo.png: {icons:?}"
        );
        assert!(
            steam_art_name_rank_for(ArtKind::Icon, "library_capsule.jpg").is_none(),
            "library_capsule.jpg musi być odrzucony dla icon"
        );
    }

    #[test]
    fn cover_nadal_bierze_pionowe_assety_biblioteki() {
        let covers = steam_selected_suffixes(ArtKind::Grid);
        assert_eq!(
            covers.len(),
            LOCAL_ART_STEAM_SUFFIXES.len(),
            "cover musi zachować wszystkie dotychczasowe sufiksy: {covers:?}"
        );
        assert!(covers.iter().any(|name| name.contains("library_capsule")));
        assert!(covers.iter().any(|name| name.contains("library_hero")));
        assert_eq!(
            steam_art_name_rank_for(ArtKind::Grid, "library_capsule.jpg"),
            Some(steam_art_name_rank("library_capsule.jpg"))
        );
    }

    #[test]
    fn ikona_preferuje_logo_nad_library_header() {
        let logo = steam_art_name_rank_for(ArtKind::Icon, "logo.png")
            .expect("logo.png dozwolone dla icon");
        let header =
            steam_art_name_rank_for(ArtKind::Icon, "library_header.jpg").unwrap_or(usize::MAX);
        assert_eq!(logo, 0, "logo.png powinno mieć najwyższy priorytet");
        assert!(
            logo < header,
            "logo.png ({logo}) musi mieć lepszą rangę niż library_header ({header})"
        );
    }

    #[test]
    fn name_matches_rozroznia_cyfre_w_tytule() {
        assert!(
            !name_matches("Aion 2", "Aion"),
            "„Aion 2” nie może łapać „Aion”"
        );
        assert!(name_matches("Aion 2", "Aion 2"));
        assert!(
            name_matches("Aion", "Aion: The Tower of Eternity"),
            "szukana nazwa jako osobny token"
        );
        assert!(
            name_matches("aion 2", "AION 2"),
            "wielkość liter bez znaczenia"
        );
        assert!(name_matches("Aion", "Aion 2"), "szukana jako osobny token");
        assert!(!name_matches("Aion 2", "Aion II"));
        assert!(!name_matches("Aion", ""));
    }

    #[test]
    fn pick_name_match_preferuje_dokladna_nazwe() {
        let found = vec![(11u64, "Aion".to_string()), (22u64, "Aion 2".to_string())];
        assert_eq!(
            pick_name_match("Aion 2", &found).map(|(id, _)| *id),
            Some(22),
            "dokładna nazwa musi wygrać z frazą"
        );
        assert_eq!(
            pick_name_match("Aion", &found).map(|(id, _)| *id),
            Some(11),
            "dokładne „Aion” wygrywa z „Aion 2”"
        );
        assert!(
            pick_name_match("Aion: The Tower of Eternity", &found).is_none(),
            "„Aion” nie może udawać pełnej frazy"
        );
        assert!(pick_name_match("Aion 3", &found).is_none());
    }

    #[test]
    fn pick_store_search_appid_wybiera_po_nazwie_nie_pierwszy() {
        let json: serde_json::Value = serde_json::json!({
            "items": [
                { "id": 1263240, "name": "Skate Story" },
                { "id": 3354750, "name": "skate." },
                { "id": 999999, "name": "Skate 3" }
            ]
        });
        assert_eq!(
            pick_store_search_appid(&json, "skate."),
            Some("3354750".to_string()),
            "dokładne „skate.” musi wygrać z pierwszym „Skate Story”"
        );
        assert_eq!(
            pick_store_search_appid(&json, "Skate Story"),
            Some("1263240".to_string())
        );
        assert_eq!(
            pick_store_search_appid(&json, "Nieistniejąca Gra"),
            None,
            "brak pasującego tytułu → None"
        );
    }

    #[test]
    fn pick_store_search_appid_dopasowanie_po_frazie() {
        let json: serde_json::Value = serde_json::json!({
            "items": [
                { "id": 1234, "name": "Inna Gra" },
                { "id": 9999, "name": "Aion: The Tower of Eternity" }
            ]
        });
        assert_eq!(
            pick_store_search_appid(&json, "Aion"),
            Some("9999".to_string()),
            "gdy brak exact, wybiera dopasowanie po oknie tokenów"
        );
    }

    #[test]
    fn pick_store_search_appid_preferuje_bez_sequela_z_cyfra() {
        let json: serde_json::Value = serde_json::json!({
            "items": [
                { "id": 2001, "name": "Aion 2" },
                { "id": 2002, "name": "Aion: The Tower of Eternity" }
            ]
        });
        assert_eq!(
            pick_store_search_appid(&json, "Aion"),
            Some("2002".to_string()),
            "„Aion 2” (cyfra po oknie) przegrywa z pełną frazą"
        );

        let only_sequel: serde_json::Value = serde_json::json!({
            "items": [{ "id": 2001, "name": "Aion 2" }]
        });
        assert_eq!(
            pick_store_search_appid(&only_sequel, "Aion"),
            Some("2001".to_string()),
            "gdy jedyny kandydat to „Aion 2”, nadal go zwraca"
        );

        let with_exact: serde_json::Value = serde_json::json!({
            "items": [
                { "id": 2002, "name": "Aion: The Tower of Eternity" },
                { "id": 2003, "name": "Aion" }
            ]
        });
        assert_eq!(
            pick_store_search_appid(&with_exact, "Aion"),
            Some("2003".to_string()),
            "exact nadal wygrywa"
        );
    }

    #[test]
    fn pick_store_search_appid_pusta_lista_i_brak_pol() {
        let empty = serde_json::json!({ "items": [] });
        assert_eq!(pick_store_search_appid(&empty, "skate."), None);
        let no_items = serde_json::json!({ "total": 0 });
        assert_eq!(pick_store_search_appid(&no_items, "skate."), None);
        assert_eq!(
            pick_store_search_appid(&serde_json::json!({}), "skate."),
            None
        );
    }

    // -----------------------------------------------------------------------
    // Lokalne warianty grafiki (`collect_local_media_variants` — paritet)
    // -----------------------------------------------------------------------

    /// Świeży katalog testowy (unikalny per test, żeby równoległe testy nie
    /// nadpisywały sobie plików).
    fn fresh_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("finallauncher_localart_{}", std::process::id()))
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("katalog testowy lokalnych wariantów");
        dir
    }

    /// Plik PNG o prawidłowym nagłówku (wymiary czytane z `IHDR`).
    fn write_png_in(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("podkatalog testowy");
        }
        std::fs::write(&path, png_header(width, height)).expect("zapis PNG testowego");
        path
    }

    #[test]
    fn zrodla_maja_stala_kolejnosc_priorytetu() {
        assert_eq!(local_source_rank("current"), 0);
        assert_eq!(local_source_rank("default"), 1);
        assert_eq!(local_source_rank("steam"), 2);
        assert_eq!(local_source_rank("exe"), 3);
        assert_eq!(local_source_rank("folder"), 4);
        assert_eq!(
            local_source_rank("nieznane"),
            5,
            "nieznane źródło trafia na koniec, za `folder`"
        );
    }

    /// Prawdziwy wpis cache danego rodzaju w katalogu gry: nagłówek PNG 920×430
    /// z zapasem bajtów ponad `MIN_IMAGE_BYTES`, żeby [`cached_file`] nie uznał
    /// pliku za uszkodzony (a `Grid` przeszedł [`grid_cache_usable`]).
    fn write_cache_entry(dir: &Path, kind: ArtKind) -> PathBuf {
        let mut bytes = png_header(920, 430);
        bytes.resize(MIN_IMAGE_BYTES + 1, 0);
        std::fs::create_dir_all(dir).expect("katalog cache testowego");
        let path = dir.join(format!("{}.png", cache_stem(kind)));
        std::fs::write(&path, bytes).expect("zapis wpisu cache");
        path
    }

    #[test]
    fn nadpisanie_i_cache_daja_current_oraz_default() {
        // `with_data_dir` izoluje `library.json` i cache od realnego profilu.
        let data = test_dir("variants_override");
        let platform = "test";
        let id = "warianty";

        let (sources, paths) = crate::config::with_data_dir(&data, || {
            let dir = game_dir(platform, id);
            let cache = write_cache_entry(&dir, ArtKind::Grid);
            assert!(cache.is_file(), "wpis cache musi istnieć");
            let override_file = data.join("moja_okladka.png");
            std::fs::write(&override_file, png_header(600, 900)).expect("zapis nadpisania");
            crate::config::update_library(|library| {
                library
                    .art
                    .entry(library_key(platform, id))
                    .or_default()
                    .insert(
                        ArtKind::Grid.as_str().to_string(),
                        path_string(&override_file),
                    );
                Ok(())
            })
            .expect("zapis biblioteki testowej");

            let variants = collect_local_art_variants(platform, id, ArtKind::Grid);
            let sources: Vec<String> = variants.iter().map(|v| v.source.clone()).collect();
            let paths: Vec<String> = variants.iter().map(|v| v.path.clone()).collect();
            (sources, paths)
        });

        assert_eq!(
            sources,
            vec!["current".to_string(), "default".to_string()],
            "nadpisanie = current, plik cache = default"
        );
        assert_eq!(
            sources.iter().filter(|s| s.as_str() == "current").count(),
            1,
            "dwa kafle „obecna” to błąd"
        );
        assert_ne!(paths[0], paths[1], "override i cache to różne pliki");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn bez_nadpisania_cache_jest_current() {
        let data = test_dir("variants_no_override");
        let platform = "test";
        let id = "warianty-bez";

        let variants = crate::config::with_data_dir(&data, || {
            let dir = game_dir(platform, id);
            write_cache_entry(&dir, ArtKind::Grid);
            collect_local_art_variants(platform, id, ArtKind::Grid)
        });

        assert_eq!(variants.len(), 1, "tylko wpis cache");
        assert_eq!(variants[0].source, "current");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn dedup_po_sciezce_kanonicznej() {
        let dir = fresh_dir("dedup");
        let file = write_png_in(&dir, "cover.png", 600, 900);
        std::fs::create_dir_all(dir.join("sub")).unwrap();

        let mut collector = VariantCollector::new();
        collector.add(&file, "folder");
        collector.add(&file, "steam");
        // Ta sama ścieżka przez `..` — kanonizacja musi ją rozpoznać.
        collector.add(&dir.join("sub").join("..").join("cover.png"), "folder");

        assert_eq!(
            collector.items.len(),
            1,
            "ten sam plik nie może wejść dwa razy"
        );
        assert_eq!(
            collector.items[0].source, "folder",
            "pierwsze źródło wygrywa dedup"
        );
    }

    #[test]
    fn dedup_pomija_obraz_schowany_pod_progiem_48px() {
        let dir = fresh_dir("dedup_small");
        let small = write_png_in(&dir, "tiny_cover.png", 47, 900);

        let mut collector = VariantCollector::new();
        collector.add(&small, "folder");

        assert!(
            collector.items.is_empty(),
            "obraz < 48 px nie wchodzi do listy"
        );
    }

    #[test]
    fn spacer_pomija_katalogi_i_pliki_z_listy() {
        let dir = fresh_dir("skip");
        write_png_in(&dir, "cover.png", 600, 900);
        write_png_in(&dir, "assets/art_banner.png", 920, 430);
        write_png_in(&dir, "battleye/hidden.png", 600, 900);
        write_png_in(&dir, "_CommonRedist/extra.png", 600, 900);
        write_png_in(&dir, "splash_intro.png", 600, 900);
        write_png_in(&dir, "logo_small.png", 600, 900);
        std::fs::write(dir.join("readme.txt"), b"nie obraz").unwrap();

        let scored = scan_folder_root(&dir, &[], LOCAL_ART_FOLDER_BUDGET);
        let mut found: Vec<(u32, String)> = scored
            .iter()
            .map(|(bonus, path, rel)| {
                (
                    *bonus,
                    format!(
                        "{}|{}",
                        path.file_name().unwrap().to_string_lossy(),
                        rel.replace('\\', "/")
                    ),
                )
            })
            .collect();
        found.sort();

        // `scan_folder_root(&dir, &[])` daje 0 za słowa tytułu (pusta lista) i
        // +5M za art-word („cover”, „art” są w `LOCAL_ART_ART_WORDS`).
        // `splash_intro.png` po zmianie listy pomijania wchodzi do wyniku z
        // bonusem 0; sort po (bonus, nazwa) daje 0 pierwszy, potem 5M wg nazwy.
        assert_eq!(
            found,
            vec![
                (0, "splash_intro.png|splash_intro.png".to_string()),
                (
                    5_000_000,
                    "art_banner.png|assets/art_banner.png".to_string()
                ),
                (5_000_000, "cover.png|cover.png".to_string()),
            ],
            "pominięte: battleye, _commonredist, logo_small, .txt; \
             splash_intro.png wchodzi z bonusem 0; \
             bonus „cover”/„art” = 5M, `rel` względny korzenia: {found:?}"
        );
    }

    #[test]
    fn spacer_liczy_bonus_za_slowa_tytulu() {
        let dir = fresh_dir("bonus");
        write_png_in(&dir, "mojagra_cover.png", 600, 900);
        write_png_in(&dir, "obrazek.png", 600, 900);

        let words = local_title_words("Mojagra: Deluxe");
        let scored = scan_folder_root(&dir, &words, LOCAL_ART_FOLDER_BUDGET);
        assert_eq!(scored.len(), 2);

        let bonus_of = |name: &str| {
            scored
                .iter()
                .find(|(_, path, _)| path.file_name().and_then(|n| n.to_str()) == Some(name))
                .map(|(bonus, _, _)| *bonus)
                .expect("kandydat w wyniku skanu")
        };
        assert_eq!(
            bonus_of("mojagra_cover.png"),
            15_000_000,
            "słowo z tytułu (+10M) i „cover” (+5M) sumują się"
        );
        assert_eq!(bonus_of("obrazek.png"), 0);
    }

    #[test]
    fn spacer_trzyma_glebokosc_4_i_budzet() {
        let dir = fresh_dir("glebokosc");
        write_png_in(&dir, "a/b/c/d/na_granicy.png", 600, 900);
        write_png_in(&dir, "a/b/c/d/e/za_gleboko.png", 600, 900);

        let scored = scan_folder_root(&dir, &[], LOCAL_ART_FOLDER_BUDGET);
        let names: Vec<String> = scored
            .iter()
            .map(|(_, path, _)| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();

        assert_eq!(
            names,
            vec!["na_granicy.png".to_string()],
            "pliki na 4. poziomie wchodzą, głębiej już nie"
        );

        // Budżet 0 = brak skanu; budżet 1 = tylko pierwszy napotkany plik.
        assert!(scan_folder_root(&dir, &[], 0).is_empty());
    }

    #[test]
    fn folder_tnie_do_120_kandydatow_przed_walidacja() {
        let dir = fresh_dir("limit120");
        for i in 0..(LOCAL_ART_FOLDER_TAKE + 10) {
            write_png_in(&dir, &format!("img_{i:03}.png"), 600, 900);
        }

        let mut collector = VariantCollector::new();
        collect_folder_candidates(
            &mut collector,
            std::slice::from_ref(&dir),
            "Gra",
        );

        assert_eq!(
            collector.items.len(),
            LOCAL_ART_FOLDER_TAKE,
            "z folderu wchodzi najwyżej {LOCAL_ART_FOLDER_TAKE} kandydatów"
        );
    }

    #[test]
    fn finalne_ciecie_do_60_z_zachowaniem_rangi_zrodla() {
        let variant = |source: &str, width: u32, height: u32| LocalArtVariant {
            path: format!("{source}_{width}x{height}.png"),
            width,
            height,
            bytes: 1,
            source: source.to_string(),
        };
        let mut items: Vec<LocalArtVariant> = Vec::new();
        for _ in 0..5 {
            items.push(variant("current", 920, 430));
        }
        for _ in 0..5 {
            items.push(variant("steam", 920, 430));
        }
        for _ in 0..60 {
            items.push(variant("folder", 920, 430));
        }
        assert_eq!(items.len(), LOCAL_ART_LIMIT + 10);

        sort_local_art_variants(&mut items, ArtKind::Grid);

        assert_eq!(
            items.len(),
            LOCAL_ART_LIMIT,
            "lista kończy się na {LOCAL_ART_LIMIT}"
        );
        assert!(items[..5].iter().all(|v| v.source == "current"));
        assert!(items[5..10].iter().all(|v| v.source == "steam"));
        assert!(
            items[10..].iter().all(|v| v.source == "folder"),
            "folder wchodzi tylko na wolne miejsca"
        );
    }

    #[test]
    fn sortowanie_finalne_preferuje_docelowe_proporcje() {
        let variant = |name: &str, width: u32, height: u32| LocalArtVariant {
            path: name.to_string(),
            width,
            height,
            bytes: 1,
            source: "folder".to_string(),
        };
        let mut items = vec![
            variant("kwadrat.png", 600, 600),
            variant("baner.png", 920, 430),
            variant("pion.png", 600, 900),
        ];

        sort_local_art_variants(&mut items, ArtKind::Grid);

        assert_eq!(items[0].path, "baner.png", "16:9 wygrywa dla cover");
        assert_eq!(items[2].path, "pion.png", "2:3 jest najdalsze od 16:9");
    }

    #[test]
    fn sufiksy_steam_pokrywaja_liste_legacy() {
        let covers = steam_selected_suffixes(ArtKind::Grid);
        for legacy in [
            "header.jpg",
            "library_600x900_2x.jpg",
            "capsule_616x353.jpg",
            "library_hero.jpg",
            "library_600x900.jpg",
            "logo.png",
            "capsule_231x87.jpg",
        ] {
            assert!(
                covers.contains(&legacy),
                "brak sufiksu z PICKER_STEAM_SUFFIXES: {legacy}"
            );
        }
        // Nowe sufiksy nie mogą wyciekać do ikony (pionowe/szerokie kafle).
        assert!(
            steam_art_name_rank_for(ArtKind::Icon, "library_600x900_2x.jpg").is_none(),
            "library_600x900_2x.jpg to pionowy kafel — nie dla icon"
        );
        assert!(
            steam_art_name_rank_for(ArtKind::Icon, "capsule_616x353.jpg").is_none(),
            "capsule_616x353.jpg jest szeroki — nie dla icon"
        );
        assert!(steam_art_name_rank_for(ArtKind::Icon, "logo.png").is_some());
    }

    #[test]
    fn picker_odrzuca_bmp_i_ico_jak_walidacja() {
        // Ta sama allowlista co `validate_art_file`: picker nie może proponować
        // plików, których `set_game_art` nie przyjmie.
        assert!(!has_local_image_ext("cover.bmp"));
        assert!(!has_local_image_ext("Cover.BMP"));
        assert!(!has_local_image_ext("game.ico"));
        assert!(!has_local_image_ext("game.ICO"));
        assert!(!has_local_image_ext("game.exe"));
        assert!(has_local_image_ext("cover.png"));
        assert!(has_local_image_ext("Cover.JPG"));
        assert!(has_local_image_ext("cover.jpeg"));
        assert!(has_local_image_ext("cover.webp"));
    }

    /// Dociąga trywialną future do końca bez runtime'u (wszystkie transfery
    /// w tych testach kończą się natychmiast po zwolnieniu bramki).
    fn poll_to_end<F>(future: std::pin::Pin<Box<F>>) -> F::Output
    where
        F: std::future::Future,
    {
        let mut future = future;
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(value) => value,
            std::task::Poll::Pending => panic!("future powinien zakończyć się natychmiast"),
        }
    }

    #[test]
    fn single_flight_laczy_rownolegle_zadania() {
        use std::task::{Context, Poll, Waker};

        let url = "https://cdn.akamai.steamstatic.com/steam/apps/9001/header.jpg";
        let calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Semaphore::new(0));

        let first_calls = Arc::clone(&calls);
        let first_gate = Arc::clone(&gate);
        let mut first = Box::pin(single_flight(url, move || async move {
            first_calls.fetch_add(1, Ordering::SeqCst);
            // Transfer „wisi” do zwolnienia bramki — w tym czasie wpis żyje.
            let _ = first_gate.acquire().await;
            Ok(PathBuf::from("pierwszy.jpg"))
        }));

        let mut cx = Context::from_waker(Waker::noop());
        assert!(matches!(first.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            inflight_contains(url),
            "trwający transfer musi mieć wpis w mapie"
        );

        let second_calls = Arc::clone(&calls);
        let mut second = Box::pin(single_flight(url, move || async move {
            second_calls.fetch_add(1, Ordering::SeqCst);
            Ok(PathBuf::from("drugi.jpg"))
        }));
        assert!(matches!(second.as_mut().poll(&mut cx), Poll::Pending));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "drugie żądanie nie może uruchomić własnego transferu"
        );

        gate.add_permits(1);
        let first_result = match first.as_mut().poll(&mut cx) {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("pierwszy transfer powinien się zakończyć"),
        };
        assert_eq!(first_result, Ok(PathBuf::from("pierwszy.jpg")));
        let second_result = match second.as_mut().poll(&mut cx) {
            Poll::Ready(result) => result,
            Poll::Pending => panic!("drugie żądanie powinno dostać gotowy wynik"),
        };
        assert_eq!(
            second_result,
            Ok(PathBuf::from("pierwszy.jpg")),
            "oba żądania dostają wynik pierwszego transferu"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(
            !inflight_contains(url),
            "wpis nie może wyciekać po zakończeniu transferu"
        );
    }

    #[test]
    fn single_flight_ponawia_transfer_po_zakonczeniu() {
        let url = "https://cdn.akamai.steamstatic.com/steam/apps/9002/header.jpg";
        let calls = Arc::new(AtomicUsize::new(0));

        let first_calls = Arc::clone(&calls);
        let first = poll_to_end(Box::pin(single_flight(url, move || async move {
            first_calls.fetch_add(1, Ordering::SeqCst);
            Ok(PathBuf::from("a.jpg"))
        })));
        assert_eq!(first, Ok(PathBuf::from("a.jpg")));
        assert!(
            !inflight_contains(url),
            "ukończony transfer nie zostawia wpisu"
        );

        let second_calls = Arc::clone(&calls);
        let second = poll_to_end(Box::pin(single_flight(url, move || async move {
            second_calls.fetch_add(1, Ordering::SeqCst);
            Ok(PathBuf::from("b.jpg"))
        })));
        assert_eq!(
            second,
            Ok(PathBuf::from("b.jpg")),
            "po zakończeniu ten sam URL jest pobierany od nowa"
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn klucz_dedupe_rozroznia_katalog_i_rodzaj() {
        let url = "https://cdn.akamai.steamstatic.com/steam/apps/9003/header.jpg";
        let base = transfer_key(Path::new("C:/covers/1"), ArtKind::Grid, url);
        assert_ne!(
            base,
            transfer_key(Path::new("C:/covers/2"), ArtKind::Grid, url),
            "ten sam URL do innej gry to osobny plik i osobny transfer"
        );
        assert_ne!(
            base,
            transfer_key(Path::new("C:/covers/1"), ArtKind::Header, url),
            "ten sam URL dla innego rodzaju grafiki to osobny plik"
        );
        assert_eq!(
            base,
            transfer_key(Path::new("C:/covers/1"), ArtKind::Grid, url)
        );
    }

    #[test]
    fn appdetails_cache_respektuje_gorny_limit() {
        let mut cache: HashMap<String, (Instant, Option<SteamAssets>)> = HashMap::new();
        for id in 0..APPDETAILS_CACHE_MAX {
            appdetails_insert(&mut cache, &id.to_string(), None);
        }
        assert_eq!(cache.len(), APPDETAILS_CACHE_MAX);

        // Nadpisanie istniejącego klucza nie może czyścić cache.
        appdetails_insert(&mut cache, "0", None);
        assert_eq!(cache.len(), APPDETAILS_CACHE_MAX);

        // Nowy klucz przy pełnym cache → reset i jeden wpis.
        appdetails_insert(&mut cache, "nowy", None);
        assert_eq!(
            cache.len(),
            1,
            "pełny cache jest czyszczony zamiast rosnąć bez końca"
        );
        assert!(cache.contains_key("nowy"));
    }

    // --- Źródła sieciowe grafiki (`art_web_sources`, etap 4) ----------------

    #[test]
    fn flaga_art_web_sources_domyslnie_wylaczona() {
        let data = test_dir("web_flag_default");
        let enabled = crate::config::with_data_dir(&data, crate::config::art_web_sources_enabled);
        assert!(!enabled, "brak klucza musi oznaczać `false`");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn flaga_art_web_sources_wymaga_booleana() {
        let data = test_dir("web_flag_types");
        let config = data.join("widget_config.json");
        for raw in [r#"{"art_web_sources":"true"}"#, r#"{"art_web_sources":1}"#] {
            std::fs::write(&config, raw).expect("zapis configu testowego");
            let enabled =
                crate::config::with_data_dir(&data, crate::config::art_web_sources_enabled);
            assert!(!enabled, "tylko bool `true` włącza źródła: {raw}");
        }
        std::fs::write(&config, r#"{"art_web_sources":true}"#).expect("zapis configu testowego");
        assert!(crate::config::with_data_dir(
            &data,
            crate::config::art_web_sources_enabled
        ));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn ext_from_magic_rozpoznaje_naglowki() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F'];
        assert_eq!(ext_from_magic(&jpeg), Some("jpg"));
        let png = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0];
        assert_eq!(ext_from_magic(&png), Some("png"));
        assert_eq!(ext_from_magic(b"GIF87a\x01\x00"), Some("gif"));
        assert_eq!(ext_from_magic(b"GIF89a\x01\x00"), Some("gif"));
        assert_eq!(ext_from_magic(b"RIFF\x24\x00\x00\x00WEBPVP8 "), Some("webp"));
        assert_eq!(ext_from_magic(&[0x00, 0x00, 0x01, 0x00, 0x01]), Some("ico"));
        assert!(ext_from_magic(b"").is_none());
        assert!(ext_from_magic(&[0xFF, 0xD8]).is_none());
        assert!(ext_from_magic(b"RIFF\x24\x00\x00\x00WAVEfmt ").is_none());
        assert!(ext_from_magic(b"nie jest obrazem").is_none());
        assert!(ext_from_magic(&[0x89, b'P', b'N', b'G']).is_none());
    }

    #[test]
    fn choose_ext_woli_bajty_od_content_type() {
        let jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        assert_eq!(choose_ext("png", &jpeg), "jpg");
        assert_eq!(choose_ext("png", b"smieci"), "png");
        assert_eq!(choose_ext("webp", b"RIFF\x24\x00\x00\x00WEBPVP8 "), "webp");
    }

    #[test]
    fn ensure_remote_url_odrzuca_http_i_obce_hosty() {
        assert!(ensure_remote_url("https://cdn.akamai.steamstatic.com/steam/apps/10/header.jpg")
            .is_ok());
        assert!(ensure_remote_url("https://store.steampowered.com/app/10/").is_ok());
        assert!(ensure_remote_url(
            "https://blz-contentstack-images.akamaized.net/v3/assets/x/Header-bg-2600.jpg"
        )
        .is_ok());
        assert!(ensure_remote_url(
            "https://catalog.blzstatic.com/f96/8d92f4d8bd316d3787f02d8a86935d6a-Store_Product_960x540_D3.jpg"
        )
        .is_ok());
        assert!(ensure_remote_url("https://images.gog.com/abc123.jpg?namespace=gamesdb").is_ok());
        assert!(ensure_remote_url("https://cdn1.epicgames.com/spt-assets/abc/wide.png").is_ok());
        assert!(ensure_remote_url("https://img.itch.zone/aW1nLzI0MjgyMDY3.gif").is_ok());
        assert!(ensure_remote_url("https://static.itch.io/abc/cover.png").is_ok());
        assert!(ensure_remote_url(
            "https://launchercontent.mojang.com/v2/images/MinecraftDeepFreezeLauncher772x350.png"
        )
        .is_ok());
        assert!(
            ensure_remote_url("https://img.itch.zone.evil.com/cover.gif").is_err(),
            "sufiks itch.zone nie może udawać allowlisty"
        );
        assert!(
            ensure_remote_url("https://static.itch.io.evil.com/cover.png").is_err(),
            "sufiks itch.io nie może udawać allowlisty"
        );
        assert!(
            ensure_remote_url("http://cdn.akamai.steamstatic.com/steam/apps/10/header.jpg")
                .is_err(),
            "tylko https"
        );
        assert!(
            ensure_remote_url("https://images.gog.com.evil.com/cover.jpg").is_err(),
            "sufiks gog.com nie może udawać allowlisty"
        );
        assert!(
            ensure_remote_url("https://cdn1.epicgames.com.evil.com/wide.png").is_err(),
            "sufiks epicgames.com nie może udawać allowlisty"
        );
        assert!(ensure_remote_url("file:///C:/cover.png").is_err());
        assert!(ensure_remote_url("https://127.0.0.1/cover.png").is_err());
        assert!(ensure_remote_url("https://evil.example/cover.png").is_err());
        assert!(
            ensure_remote_url("https://steamstatic.com.evil.com/cover.png").is_err(),
            "sufiks domeny nie może udawać allowlisty"
        );
    }

    #[test]
    fn build_store_asset_url_replaces_filename() {
        let url = build_store_asset_url(
            "steam/apps/730/${FILENAME}?t=123",
            "deadbeef/library_capsule_2x.jpg",
        );
        assert_eq!(
            url,
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/730/deadbeef/library_capsule_2x.jpg?t=123"
        );
    }

    #[test]
    fn build_store_asset_url_no_filename_placeholder_keeps_path() {
        let url = build_store_asset_url("steam/apps/730/header.jpg?t=9", "ignored.jpg");
        assert_eq!(
            url,
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/730/header.jpg?t=9"
        );
    }

    #[test]
    fn parse_assets_aion2_fragment() {
        // Realny fragment odpowiedzi GetItems/v1 dla AION 2 (appid 3393110).
        let body = r#"{
            "response": {
                "store_items": [{
                    "success": 1,
                    "assets": {
                        "asset_url_format": "steam/apps/3393110/${FILENAME}?t=1792771538",
                        "library_capsule_2x": "a1b2c3d4e5f6/library_capsule_2x.jpg",
                        "library_capsule": "a1b2c3d4e5f6/library_capsule.jpg",
                        "header_2x": "a1b2c3d4e5f6/header_2x.jpg",
                        "header": "a1b2c3d4e5f6/header.jpg"
                    }
                }]
            }
        }"#;
        let assets = parse_assets(body).expect("parsowanie powinno się udać");
        assert_eq!(
            assets.asset_url_format,
            "steam/apps/3393110/${FILENAME}?t=1792771538"
        );
        assert_eq!(
            assets.header_2x.as_deref(),
            Some("a1b2c3d4e5f6/header_2x.jpg")
        );

        // Pełny URL dla poziomej okładki `header_2x`.
        let url = build_store_asset_url(
            &assets.asset_url_format,
            assets.header_2x.as_deref().unwrap(),
        );
        assert_eq!(
            url,
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3393110/a1b2c3d4e5f6/header_2x.jpg?t=1792771538"
        );
    }

    #[test]
    fn parse_assets_success_zero_is_err() {
        let body = r#"{"response": {"store_items": [{"success": 0}]}}"#;
        assert!(parse_assets(body).is_err());
    }

    #[test]
    fn parse_assets_missing_store_items_is_err() {
        let body = r#"{"response": {"store_items": []}}"#;
        assert!(parse_assets(body).is_err());
    }

    #[test]
    fn parse_assets_missing_assets_is_err() {
        let body = r#"{"response": {"store_items": [{"success": 1, "name": "AION 2"}]}}"#;
        assert!(parse_assets(body).is_err());
    }

    #[test]
    fn parse_assets_missing_response_is_err() {
        let body = r#"{"success": 1, "store_items": []}"#;
        assert!(parse_assets(body).is_err());
    }

    #[test]
    fn parse_assets_invalid_json_is_err() {
        assert!(parse_assets("not json").is_err());
    }

    #[test]
    fn web_art_thumb_zawsze_na_dozwolonym_hoscie() {
        let urls = [
            "https://cdn.cloudflare.steamstatic.com/steam/apps/10/header.jpg",
            "https://cdn.akamai.steamstatic.com/steam/apps/10/library_600x900.jpg",
            "https://cdn.akamai.steamstatic.com/steam/apps/10/library_capsule.jpg",
            "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/3393110/hash/library_hero.jpg?t=1",
            "https://cdn.cloudflare.steamstatic.com/steam/apps/10/logo.png",
        ];
        for url in urls {
            let thumb = web_art_thumb(url).expect("kandydat Steam musi mieć miniaturę");
            assert!(ensure_remote_url(&thumb).is_ok(), "zły host: {thumb}");
        }
        assert_eq!(
            web_art_thumb("https://cdn.cloudflare.steamstatic.com/steam/apps/10/header_2x.jpg")
                .as_deref(),
            Some("https://cdn.cloudflare.steamstatic.com/steam/apps/10/header.jpg"),
            "wariant 2x schodzi do mniejszego pliku"
        );
        // Hosty poza CSP `img-src` (tylko `*.steamstatic.com`) i spoza allowlisty → `None`.
        assert!(web_art_thumb("https://images.igdb.com/igdb/image/upload/t_cover_big/x.jpg").is_none());
        assert!(web_art_thumb("https://store.steampowered.com/app/10/header.jpg").is_none());
        assert!(web_art_thumb("https://evil.example/cover.jpg").is_none());
        assert!(web_art_thumb("https://steamstatic.com.evil.com/cover.jpg").is_none());
    }

    #[test]
    fn web_art_candidates_przy_wylaczonej_fladze_nie_tworzy_cache() {
        let data = test_dir("web_candidates_off");
        let result = crate::config::with_data_dir(&data, || {
            tauri::async_runtime::block_on(web_art_candidates(
                "steam".to_string(),
                "10".to_string(),
                "Counter-Strike".to_string(),
                "grid".to_string(),
            ))
        });
        let message = result.expect_err("wyłączona flaga musi dać błąd");
        assert!(message.contains("wyłączone"), "{message}");
        assert!(
            !data.join("covers").exists(),
            "bez flagi nie wolno wykonać żądania ani utworzyć cache"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn etapowanie_odrzuca_plik_mniejszy_niz_48_px_i_go_usuwa() {
        let data = test_dir("web_stage_small");
        let staged = data.join("web_stage").join("grid_wide.png");
        std::fs::create_dir_all(staged.parent().expect("katalog etapowania"))
            .expect("katalog etapowania");
        std::fs::write(&staged, png_header(32, 32)).expect("zapis małego PNG");

        let result = crate::config::with_data_dir(&data, || {
            finalize_staged_web_art(&staged, ArtKind::Grid)
        });

        let message = result.expect_err("32×32 musi zostać odrzucone");
        assert!(message.contains("za mała"), "{message}");
        assert!(!staged.exists(), "odrzucony plik musi zostać usunięty");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn etapowanie_odrzuca_plik_powyzej_art_max_bytes() {
        let data = test_dir("web_stage_big");
        std::fs::write(
            data.join("widget_config.json"),
            r#"{"art_max_bytes":1000}"#,
        )
        .expect("zapis configu testowego");
        let staged = data.join("web_stage").join("grid_wide.png");
        std::fs::create_dir_all(staged.parent().expect("katalog etapowania"))
            .expect("katalog etapowania");
        let noise = image::RgbaImage::from_fn(512, 768, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, (x ^ y) as u8, 255])
        });
        noise.save(&staged).expect("zapis dużego PNG");
        assert!(
            std::fs::metadata(&staged).expect("metadane").len() > 1000,
            "plik testowy musi przekraczać limit"
        );

        let result = crate::config::with_data_dir(&data, || {
            finalize_staged_web_art(&staged, ArtKind::Grid)
        });

        let message = result.expect_err("plik ponad limit musi zostać odrzucony");
        assert!(message.contains("za duży"), "{message}");
        assert!(!staged.exists(), "plik ponad limit nie może zostać w cache");
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn etapowanie_zostawia_poprawny_plik_i_zwraca_inspekcje() {
        let data = test_dir("web_stage_ok");
        let staged = data.join("web_stage").join("grid_wide.png");
        std::fs::create_dir_all(staged.parent().expect("katalog etapowania"))
            .expect("katalog etapowania");
        let img = image::RgbaImage::from_pixel(600, 900, image::Rgba([5, 6, 7, 255]));
        img.save(&staged).expect("zapis poprawnego PNG");

        let staged_art = crate::config::with_data_dir(&data, || {
            finalize_staged_web_art(&staged, ArtKind::Grid)
        })
        .expect("poprawna grafika przechodzi etapowanie");

        assert!(staged_art.inspection.errors.is_empty(), "{staged_art:?}");
        assert_eq!(
            (staged_art.inspection.width, staged_art.inspection.height),
            (600, 900)
        );
        assert!(staged.exists());
        assert_eq!(staged_art.path, path_string(&staged));
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn gog_icon_path_uses_appid_and_install_dir() {
        // Prefiks `gog:` (dowolna wielkość liter) nie jest częścią appid.
        assert_eq!(gog_app_id("gog:1423049311"), "1423049311");
        assert_eq!(gog_app_id("GOG:1423049311"), "1423049311");
        assert_eq!(gog_app_id(" 1423049311 "), "1423049311");
        // Brak katalogu instalacji albo appid → brak ikony.
        assert!(gog_icon_file("gog:1423049311", None).is_none());
        assert!(gog_icon_file("gog:", Some(r"C:\GOG\Gra")).is_none());

        let dir = test_dir(&format!("gog_ico_{}", std::process::id()));
        let ico = dir.join("goggame-1423049311.ico");
        std::fs::write(&ico, [0u8; 6]).expect("plik .ico dla testu");
        let found = gog_icon_file("gog:1423049311", dir.to_str()).expect("ikona GOG");
        assert_eq!(found, ico);
        // Inne appid → inne pliku, brak fałszywego trafienia.
        assert!(gog_icon_file("gog:1", dir.to_str()).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn epic_sibling_exe_wybrany_z_tego_samego_katalogu() {
        let target = r"C:\EpicGames\Fortnite\";
        let main = r"C:\EpicGames\Fortnite\FortniteBootstrapper.exe";
        let siblings = vec![
            (None, Some(r"c:\epicgames\fortnite".to_string())),
            (Some(r"C:\Inna\Gra.exe".to_string()), Some(r"C:\Inna".to_string())),
            (Some(main.to_string()), Some(r"c:/EpicGames/Fortnite/".to_string())),
        ];
        let exists = |p: &str| p.eq_ignore_ascii_case(main);
        assert_eq!(
            pick_epic_sibling_exe(target, &siblings, exists).as_deref(),
            Some(main)
        );
    }

    #[test]
    fn epic_sibling_exe_deterministyczny_i_brak_rodzenstwa() {
        let dir = r"C:\EpicGames\Fortnite";
        let a = r"C:\EpicGames\Fortnite\A.exe";
        let b = r"C:\EpicGames\Fortnite\B.exe";
        let exists = |p: &str| p == a || p == b;

        let first = vec![
            (Some(b.to_string()), Some(dir.to_string())),
            (None, Some(dir.to_string())),
            (Some(a.to_string()), Some(dir.to_string())),
        ];
        let second = vec![
            (Some(a.to_string()), Some(dir.to_string())),
            (Some(b.to_string()), Some(dir.to_string())),
        ];
        assert_eq!(pick_epic_sibling_exe(dir, &first, exists).as_deref(), Some(a));
        assert_eq!(pick_epic_sibling_exe(dir, &second, exists).as_deref(), Some(a));
        // Plik nieistniejący, filtr istnienia false albo pusty katalog → brak.
        let missing = vec![(
            Some(r"C:\EpicGames\Fortnite\Brak.exe".to_string()),
            Some(dir.to_string()),
        )];
        assert!(pick_epic_sibling_exe(dir, &missing, exists).is_none());
        assert!(pick_epic_sibling_exe(dir, &second, |_| false).is_none());
        assert!(pick_epic_sibling_exe("", &second, exists).is_none());
    }

    #[test]
    fn resolve_scanned_paths_epic_fallback_i_battlenet() {
        use crate::models::Platform;
        let dir = test_dir(&format!("scanned_paths_{}", std::process::id()));
        let exe = dir.join("FortniteBootstrapper.exe");
        std::fs::write(&exe, b"stub").expect("plik testowy");
        let mk = |id: &str, name: &str, platform: Platform, exe: Option<&Path>, dir: &Path| {
            crate::models::Game {
                id: id.to_string(),
                name: name.to_string(),
                platform,
                install_dir: Some(dir.to_string_lossy().into_owned()),
                launch_target: String::new(),
                last_owner: None,
                exe_path: exe.map(|p| p.to_string_lossy().into_owned()),
                cover: None,
            }
        };
        // Epic: wpis content-only dostaje `.exe` rodzeństwa z tego samego katalogu.
        let games = vec![
            mk("epic:legofn", "LEGO Fortnite", Platform::Epic, None, &dir),
            mk(
                "epic:fn",
                "Fortnite",
                Platform::Epic,
                Some(&exe),
                &dir,
            ),
        ];
        let paths = resolve_scanned_paths("epic", &games, "epic:legofn", "LEGO Fortnite")
            .expect("wpis Epic");
        assert_eq!(paths.exe.as_deref(), Some(exe.to_string_lossy().as_ref()));
        assert_eq!(
            paths.install_dir.as_deref(),
            Some(dir.to_string_lossy().as_ref())
        );

        // Wpis z fallbacku `.egstore` (id `epic_<hash>`, bez manifestu `.item`)
        // też dostaje `.exe` rodzeństwa z tego samego katalogu instalacji.
        let egstore = vec![
            mk(
                "epic_c9e2f1",
                "Panic Room: Duchy Przeszłości",
                Platform::Epic,
                None,
                &dir,
            ),
            mk("epic:fn", "Fortnite", Platform::Epic, Some(&exe), &dir),
        ];
        let paths = resolve_scanned_paths(
            "epic",
            &egstore,
            "epic_c9e2f1",
            "Panic Room: Duchy Przeszłości",
        )
        .expect("wpis Epic z .egstore");
        assert_eq!(paths.exe.as_deref(), Some(exe.to_string_lossy().as_ref()));
        assert_eq!(
            paths.install_dir.as_deref(),
            Some(dir.to_string_lossy().as_ref())
        );

        // Battle.net: wybór wpisu po id bez rejestru i bez katalogu platformy.
        let ow = dir.join("Overwatch.exe");
        std::fs::write(&ow, b"stub").expect("plik testowy");
        let bn = vec![mk(
            "battlenet:prometheus",
            "Overwatch",
            Platform::Battlenet,
            Some(&ow),
            &dir,
        )];
        let paths = resolve_scanned_paths("battlenet", &bn, "battlenet:prometheus", "Overwatch")
            .expect("wpis Battle.net");
        assert_eq!(paths.exe.as_deref(), Some(ow.to_string_lossy().as_ref()));
        assert_eq!(
            paths.install_dir.as_deref(),
            Some(dir.to_string_lossy().as_ref())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonical_artwork_platform_aliasy_jak_glowny_skan() {
        assert_eq!(canonical_artwork_platform("Steam"), Some("steam"));
        assert_eq!(canonical_artwork_platform("Epic Games"), Some("epic"));
        assert_eq!(canonical_artwork_platform("GOG Galaxy"), Some("gog"));
        assert_eq!(canonical_artwork_platform(" origin "), Some("ea"));
        assert_eq!(canonical_artwork_platform("Ubisoft Connect"), Some("ubisoft"));
        assert_eq!(canonical_artwork_platform("Battle.net"), Some("battlenet"));
        assert_eq!(canonical_artwork_platform("itch.io"), Some("itch"));
        assert_eq!(canonical_artwork_platform("xbox"), None);
    }

    #[test]
    fn pick_best_ico_najwiekszy_i_deterministyczny() {
        let a = PathBuf::from(r"C:\Gra\a.ico");
        let b = PathBuf::from(r"C:\Gra\b.ico");
        let c = PathBuf::from(r"C:\Gra\z.ico");
        let candidates = vec![(b.clone(), 900), (a.clone(), 900), (c.clone(), 9000)];
        assert_eq!(pick_best_ico(&candidates), Some(c));
        // Remis → leksykograficznie niższa ścieżka, niezależnie od kolejności.
        let tie1 = vec![(b.clone(), 500), (a.clone(), 500)];
        let tie2 = vec![(a.clone(), 500), (b.clone(), 500)];
        assert_eq!(pick_best_ico(&tie1), Some(a.clone()));
        assert_eq!(pick_best_ico(&tie2), Some(a));
        assert_eq!(pick_best_ico(&[]), None);
    }

    #[test]
    fn find_install_dir_ico_root_pierwszy_potem_plytkie_podkatalogi() {
        let root = test_dir(&format!("epic_ico_scan_{}", std::process::id()));
        std::fs::write(root.join("launchpoint.ico"), vec![0u8; 300]).unwrap();
        std::fs::write(root.join("small.ico"), vec![0u8; 100]).unwrap();
        let setup = root.join("gmxp-cfg").join("setup");
        std::fs::create_dir_all(&setup).unwrap();
        std::fs::write(setup.join("MainIcon.ico"), vec![0u8; 900]).unwrap();
        // Root ma priorytet nad większym `.ico` w podkatalogu.
        assert_eq!(
            find_install_dir_ico(&root),
            Some(root.join("launchpoint.ico"))
        );

        // Brak `.ico` w root → podkatalogi (2 poziomy), `uninstall` pomijany.
        std::fs::remove_file(root.join("launchpoint.ico")).unwrap();
        std::fs::remove_file(root.join("small.ico")).unwrap();
        let uninstall = root.join("uninstall");
        std::fs::create_dir_all(&uninstall).unwrap();
        std::fs::write(uninstall.join("big.ico"), vec![0u8; 5000]).unwrap();
        assert_eq!(find_install_dir_ico(&root), Some(setup.join("MainIcon.ico")));

        let empty = test_dir(&format!("epic_ico_empty_{}", std::process::id()));
        assert_eq!(find_install_dir_ico(&empty), None);
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }

    /// Buduje poprawny ICO z osadzoną ramką PNG (dekodowalny przez `image`).
    fn write_ico_with_png(dir: &Path, name: &str, side: u32) -> PathBuf {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("katalog testowego ICO");
        }
        let img = image::RgbaImage::from_pixel(side, side, image::Rgba([30, 120, 200, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut png, image::ImageFormat::Png)
            .expect("zapis PNG testowego");
        let png = png.into_inner();
        let mut ico = Vec::new();
        ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
        ico.push(if side >= 256 { 0 } else { side as u8 });
        ico.push(if side >= 256 { 0 } else { side as u8 });
        ico.extend_from_slice(&[0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(&png);
        std::fs::write(&path, ico).expect("zapis testowego ICO");
        path
    }

    #[test]
    fn epic_ico_z_katalogu_przed_exe_i_fallback_do_exe() {
        let root = test_dir(&format!("epic_ico_pref_{}", std::process::id()));
        write_ico_with_png(&root, "launchpoint.ico", 256);
        let exe = root.join("launchpoint.exe");
        std::fs::write(&exe, b"not a pe").unwrap();
        let paths = LocalGamePaths {
            exe: Some(exe.to_string_lossy().into_owned()),
            install_dir: Some(root.to_string_lossy().into_owned()),
        };
        let (icon, marker) = build_local_icon("epic", "epic_c9e2", &paths)
            .expect("ikona z katalogowego .ico");
        assert_eq!((icon.width(), icon.height()), (256, 256));
        assert!(marker.starts_with("v2|epic-ico|"), "{marker}");
        assert!(marker.contains("launchpoint.ico"), "{marker}");

        // Brak `.ico` → fallback do ekstrakcji z `.exe` (marker źródła `exe`).
        let empty = test_dir(&format!("epic_ico_fallback_exe_{}", std::process::id()));
        let bad_exe = empty.join("launchpoint.exe");
        std::fs::write(&bad_exe, b"not a pe").unwrap();
        let paths = LocalGamePaths {
            exe: Some(bad_exe.to_string_lossy().into_owned()),
            install_dir: Some(empty.to_string_lossy().into_owned()),
        };
        let (_, marker) =
            build_local_icon("epic", "epic_c9e2", &paths).expect("fallback do .exe");
        assert!(marker.starts_with("v2|exe|"), "{marker}");
        assert!(marker.contains("launchpoint.exe"), "{marker}");
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&empty);
    }

    #[test]
    fn lokalna_ikona_inwaliduje_brak_lub_stary_marker() {
        let root = test_dir(&format!("icon_marker_{}", std::process::id()));
        let icon = write_thumb_png(&root, LOCAL_ICON_FILE, 256, 256);
        let marker = root.join(LOCAL_ICON_MARKER_FILE);
        let source = write_ico_with_png(&root, "launchpoint.ico", 256);

        // Stary `icon-local.png` bez markera → nieaktualny (regeneracja).
        assert!(!local_icon_is_current(&icon, &marker));

        // Marker sprzed zmiany reguł → nieaktualny.
        std::fs::write(&marker, "v1|exe|C:\\Gra\\launchpoint.exe").unwrap();
        assert!(!local_icon_is_current(&icon, &marker));

        // Marker bieżący, ale plik źródłowy zniknął → nieaktualny.
        std::fs::write(
            &marker,
            icon_source_marker("epic-ico", &root.join("brak.ico")),
        )
        .unwrap();
        assert!(!local_icon_is_current(&icon, &marker));

        // Aktualny marker + istniejące źródło → ikona uznana za aktualną.
        std::fs::write(&marker, icon_source_marker("epic-ico", &source)).unwrap();
        assert!(local_icon_is_current(&icon, &marker));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sgdb_miss_cache_roundtrip() {
        // Statyk jest globalny — czyścimy przed i po, by nie przeciekać.
        clear_sgdb_misses();
        let key = sgdb_miss_key("steam", "123", "Test Game");
        assert!(!sgdb_miss_cached(&key));

        sgdb_miss_record(&key);
        assert!(sgdb_miss_cached(&key));

        clear_sgdb_misses();
        assert!(!sgdb_miss_cached(&key));
    }

    #[test]
    fn sgdb_miss_key_normalizes_name_and_platform() {
        clear_sgdb_misses();
        let base = sgdb_miss_key("steam", " 42 ", "  Half-Life 2  ");
        // Ta sama gra: inna wielkość liter, inne odstępy, platforma z literówką.
        assert_eq!(base, sgdb_miss_key("Steam", "42", "half-life 2"));
        assert_eq!(base, sgdb_miss_key("STEAM", "42 ", "  HALF-LIFE 2  "));
        // Inna nazwa albo platforma → inny klucz (nowe zapytanie).
        assert_ne!(base, sgdb_miss_key("steam", "42", "Half-Life 2 Episode One"));
        assert_ne!(base, sgdb_miss_key("epic", "42", "Half-Life 2"));
        assert_ne!(base, sgdb_miss_key("steam", "43", "Half-Life 2"));
        clear_sgdb_misses();
    }

    #[test]
    fn zapis_png_usuwa_stary_jpg_tego_samego_cache_stemu() {
        let data = test_dir("cache_variant_png");
        let dir = data.join("covers").join("steam").join("123");
        std::fs::create_dir_all(&dir).expect("katalog cache");
        let old_jpg = dir.join("grid_wide.jpg");
        let old_webp = dir.join("grid_wide.webp");
        let override_jpg = dir.join("grid.jpg");
        let override_png = dir.join("grid.png");
        std::fs::write(&old_jpg, png_header(920, 430)).unwrap();
        std::fs::write(&old_webp, png_header(920, 430)).unwrap();
        std::fs::write(&override_jpg, b"override").unwrap();
        std::fs::write(&override_png, b"override").unwrap();

        let mut png = png_header(920, 430);
        png.resize(MIN_IMAGE_BYTES + 1, 0);
        let saved = save_downloaded_cache_file(&dir, ArtKind::Grid, "png", &png)
            .expect("zapis cache");

        assert_eq!(saved, dir.join("grid_wide.png"));
        assert!(saved.is_file());
        assert!(!old_jpg.exists(), "stary JPG tego samego stemu musi zniknąć");
        assert!(!old_webp.exists(), "stary WEBP tego samego stemu musi zniknąć");
        assert!(override_jpg.is_file(), "nadpisanie grid.jpg zostaje nietknięte");
        assert!(override_png.is_file(), "nadpisanie grid.png zostaje nietknięte");
        let _ = std::fs::remove_dir_all(&data);
    }

    // --- Miniatury okładek (`get_game_art(thumb = true)`) -------------------

    /// Zapisuje prawdziwy kolorowy PNG o podanych wymiarach do `dir/name`.
    fn write_thumb_png(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let path = dir.join(name);
        let img = image::RgbaImage::from_fn(width, height, |x, y| {
            image::Rgba([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8, 255])
        });
        img.save(&path).expect("zapis PNG testowego");
        path
    }

    #[test]
    fn miniatura_grid_skaluje_do_640_i_nazywa_sie_thumb_jpg() {
        let dir = test_dir("thumb_grid_scale");
        let orig = write_thumb_png(&dir, "grid_wide.png", 1280, 720);
        let result = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Grid));
        let expected = dir.join("grid_wide_thumb.jpg");
        assert_eq!(result, expected);
        assert!(expected.is_file(), "miniatura musi zostać zapisana");
        let dims = image::image_dimensions(&expected).expect("nagłówek JPEG");
        assert_eq!(dims, (640, 360), "najdłuższy bok 640 px");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_grid_bez_upscalingu_i_gif_pomijany() {
        let dir = test_dir("thumb_no_upscale");
        // ≤640 w obu wymiarach → oryginał, bez pliku miniatury.
        let small = write_thumb_png(&dir, "grid_wide.png", 640, 360);
        let result = tauri::async_runtime::block_on(thumb_or_original(small.clone(), ArtKind::Grid));
        assert_eq!(result, small);
        assert!(!dir.join("grid_wide_thumb.jpg").exists());

        // Duży GIF animowany (po rozszerzeniu) → oryginał.
        let gif = dir.join("grid_wide.gif");
        std::fs::write(&gif, b"GIF89a").expect("zapis GIF");
        let result = tauri::async_runtime::block_on(thumb_or_original(gif.clone(), ArtKind::Grid));
        assert_eq!(result, gif);
        assert!(!dir.join("grid_wide_thumb.jpg").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_icon_ma_192_px_i_png_z_alfa() {
        let dir = test_dir("thumb_icon_192");
        let orig = write_thumb_png(&dir, "icon.png", 512, 512);
        let result = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Icon));
        let expected = dir.join("icon_thumb.png");
        assert_eq!(result, expected);
        let img = image::open(&expected).expect("dekodowanie miniatury PNG");
        assert_eq!((img.width(), img.height()), (192, 192));
        assert!(img.color().has_alpha(), "PNG miniatury ikony z kanałem alfa");

        // Mała ikona ≤192 px → oryginał (bez upscalingu).
        let small = write_thumb_png(&dir, "icon-local.png", 128, 128);
        let result = tauri::async_runtime::block_on(thumb_or_original(small.clone(), ArtKind::Icon));
        assert_eq!(result, small);
        assert!(!dir.join("icon-local_thumb.png").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_odswieza_sie_po_nowszym_mtime_oryginalu() {
        let dir = test_dir("thumb_mtime_refresh");
        let orig = write_thumb_png(&dir, "grid_wide.png", 1280, 720);
        let thumb = dir.join("grid_wide_thumb.jpg");
        let first = thumb_generate_or_reuse(&orig, ArtKind::Grid, &thumb);
        assert_eq!(first, thumb);
        assert_eq!(image::image_dimensions(&thumb).unwrap(), (640, 360));

        // Podmiana oryginału (nowszy mtime, inny kształt) unieważnia miniaturę.
        std::thread::sleep(Duration::from_millis(60));
        let newer = write_thumb_png(&dir, "grid_wide.png", 900, 500);
        let second = thumb_generate_or_reuse(&newer, ArtKind::Grid, &thumb);
        assert_eq!(second, thumb);
        assert_eq!(image::image_dimensions(&thumb).unwrap(), (640, 355));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_uszkodzona_jest_regenerowana_a_blad_zapisu_zwraca_oryginal() {
        let dir = test_dir("thumb_corrupt");
        let orig = write_thumb_png(&dir, "grid_wide.png", 1280, 720);
        let thumb = dir.join("grid_wide_thumb.jpg");
        let _ = thumb_generate_or_reuse(&orig, ArtKind::Grid, &thumb);
        assert!(thumb.is_file());

        // Uszkodzona miniatura (śmieci, nowszy mtime) → regeneracja.
        std::fs::write(&thumb, b"to nie jest obraz").expect("zapis uszkodzonej miniatury");
        let regenerated = thumb_generate_or_reuse(&orig, ArtKind::Grid, &thumb);
        assert_eq!(regenerated, thumb);
        assert_eq!(image::image_dimensions(&thumb).unwrap(), (640, 360));

        // Zapis niemożliwy (katalog zamiast pliku) → oryginał, bez paniki.
        let orig2 = write_thumb_png(&dir, "grid.png", 1280, 720);
        let blocked = dir.join("grid_thumb.jpg");
        std::fs::create_dir_all(&blocked).expect("katalog blokujący zapis");
        let fallback = thumb_generate_or_reuse(&orig2, ArtKind::Grid, &blocked);
        assert_eq!(fallback, orig2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_nie_koliduje_z_cached_file() {
        let dir = test_dir("thumb_no_collision");
        // Prawdziwy, dostatecznie duży JPEG `grid_wide.jpg` (oryginał cache).
        let orig = dir.join("grid_wide.jpg");
        let img = image::RgbImage::from_fn(1280, 720, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
        });
        img.save(&orig).expect("zapis JPEG testowego");
        assert!(std::fs::metadata(&orig).unwrap().len() > MIN_IMAGE_BYTES as u64);

        let result = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Grid));
        assert_eq!(result, dir.join("grid_wide_thumb.jpg"));
        let picked = cached_file(&dir, ArtKind::Grid).expect("oryginał w cache");
        assert_eq!(picked, orig, "cached_file nie może wybrać miniatury");

        // Nazwa miniatury wg stemu oryginału: `grid.jpg` → `grid_thumb.jpg`.
        assert_eq!(
            thumb_path(&orig, ArtKind::Grid),
            Some(dir.join("grid_wide_thumb.jpg"))
        );
        assert_eq!(
            thumb_path(&dir.join("grid.jpg"), ArtKind::Grid),
            Some(dir.join("grid_thumb.jpg"))
        );
        assert_eq!(
            thumb_path(&dir.join("icon.png"), ArtKind::Icon),
            Some(dir.join("icon_thumb.png"))
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_hero_i_header_maja_limity_i_jpeg() {
        // Hero: realny oryginał `hero.jpg` 3840×1240 → `hero_thumb.jpg` 960×310.
        let dir = test_dir("thumb_hero");
        let orig = dir.join("hero.jpg");
        image::RgbImage::from_pixel(3840, 1240, image::Rgb([30, 60, 90]))
            .save(&orig)
            .expect("zapis JPEG Hero");
        let result = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Hero));
        let expected = dir.join("hero_thumb.jpg");
        assert_eq!(result, expected);
        let dims = image::image_dimensions(&expected).expect("nagłówek JPEG Hero");
        assert_eq!(dims, (960, 310));
        assert!(dims.0 <= THUMB_HERO_MAX_SIDE && dims.1 <= THUMB_HERO_MAX_SIDE);
        let bytes = std::fs::read(&expected).expect("odczyt miniatury Hero");
        assert_eq!(bytes[..2], [0xFF, 0xD8], "miniatura Hero to JPEG");

        // Ponowny odczyt: ta sama ścieżka i plik bez przepisania (reuse).
        let again = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Hero));
        assert_eq!(again, expected);
        assert_eq!(std::fs::read(&expected).expect("odczyt"), bytes);
        assert_eq!(thumb_max_side(ArtKind::Hero), Some(THUMB_HERO_MAX_SIDE));
        assert_eq!(thumb_path(&orig, ArtKind::Hero), Some(expected));
        let _ = std::fs::remove_dir_all(&dir);

        // Header: `header_2x.jpg` (920×430) → `header_2x_thumb.jpg` 640×299;
        // `header.jpg` (460×215) ≤ 640 zostaje oryginałem (bez upscalingu).
        let dir = test_dir("thumb_header");
        let big = dir.join("header_2x.jpg");
        image::RgbImage::from_pixel(920, 430, image::Rgb([120, 40, 40]))
            .save(&big)
            .expect("zapis JPEG Header 2x");
        let result =
            tauri::async_runtime::block_on(thumb_or_original(big.clone(), ArtKind::Header));
        let expected = dir.join("header_2x_thumb.jpg");
        assert_eq!(result, expected);
        let dims = image::image_dimensions(&expected).expect("nagłówek JPEG Header");
        assert_eq!(dims, (640, 299));
        assert!(dims.0 <= THUMB_HEADER_MAX_SIDE && dims.1 <= THUMB_HEADER_MAX_SIDE);
        let bytes = std::fs::read(&expected).expect("odczyt miniatury Header");
        assert_eq!(bytes[..2], [0xFF, 0xD8], "miniatura Header to JPEG");
        let again = tauri::async_runtime::block_on(thumb_or_original(big.clone(), ArtKind::Header));
        assert_eq!(again, expected);
        assert_eq!(std::fs::read(&expected).expect("odczyt"), bytes);

        let small = dir.join("header.jpg");
        image::RgbImage::from_pixel(460, 215, image::Rgb([120, 40, 40]))
            .save(&small)
            .expect("zapis JPEG Header");
        let result =
            tauri::async_runtime::block_on(thumb_or_original(small.clone(), ArtKind::Header));
        assert_eq!(result, small);
        assert!(!dir.join("header_thumb.jpg").exists());
        assert_eq!(thumb_max_side(ArtKind::Header), Some(THUMB_HEADER_MAX_SIDE));
        assert_eq!(thumb_max_side(ArtKind::Logo), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn miniatura_grid_przezroczysty_png_dostaje_tlo_14161a() {
        let dir = test_dir("thumb_alpha");
        let orig = dir.join("grid_alpha.png");
        // Trzy pionowe pasy (1280 px → 640 px w miniaturze): w pełni
        // przezroczysty, półprzezroczysty (a=128) i nieprzezroczysty.
        let img = image::RgbaImage::from_fn(1280, 720, |x, _y| {
            if x < 426 {
                image::Rgba([0, 0, 0, 0])
            } else if x < 852 {
                image::Rgba([200, 100, 50, 128])
            } else {
                image::Rgba([200, 100, 50, 255])
            }
        });
        img.save(&orig).expect("zapis PNG z alfą");
        let result = tauri::async_runtime::block_on(thumb_or_original(orig.clone(), ArtKind::Grid));
        let expected = dir.join("grid_alpha_thumb.jpg");
        assert_eq!(result, expected);
        let thumb = image::open(&expected).expect("dekod JPEG").to_rgb8();
        assert_eq!(thumb.dimensions(), (640, 360));

        // Wzór docelowy: out = (src*a + bg*(255-a) + 127) / 255.
        let blend = |src: [u8; 3], a: u32| -> [u8; 3] {
            let inv = 255 - a;
            let mut out = [0u8; 3];
            for i in 0..3 {
                out[i] = ((u32::from(src[i]) * a
                    + u32::from(THUMB_JPEG_BG[i]) * inv
                    + 127)
                    / 255) as u8;
            }
            out
        };
        let checks = [
            ((100u32, 180u32), blend([0, 0, 0], 0), "przezroczysty → tło"),
            ((320, 180), blend([200, 100, 50], 128), "półprzezroczysty a=128"),
            ((530, 180), blend([200, 100, 50], 255), "nieprzezroczysty bez zmian"),
        ];
        for ((x, y), want, opis) in checks {
            let px = thumb.get_pixel(x, y);
            for i in 0..3 {
                let diff = (px[i] as i32 - i32::from(want[i])).abs();
                assert!(
                    diff <= 3,
                    "{opis}: kanał {i} = {} vs {} (diff {diff})",
                    px[i],
                    want[i]
                );
            }
        }
        let tlo = thumb.get_pixel(100, 180);
        assert!(
            tlo[0] >= 14 && tlo[1] >= 14 && tlo[2] >= 14,
            "tło nie może być czarne: {tlo:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn thumb_usable_odrzuca_obciety_jpeg_z_poprawnym_naglowkiem() {
        let dir = test_dir("thumb_truncated");
        let orig = dir.join("grid_wide.jpg");
        let img = image::RgbImage::from_fn(1280, 720, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x * y) % 256) as u8])
        });
        img.save(&orig).expect("zapis JPEG");
        let thumb = dir.join("grid_wide_thumb.jpg");
        let first = thumb_generate_or_reuse(&orig, ArtKind::Grid, &thumb);
        assert_eq!(first, thumb);
        let full = std::fs::read(&thumb).expect("odczyt miniatury");
        let orig_mtime = modified_time(&orig).expect("mtime oryginału");
        // Po generacji miniatura jest od razu w cache walidacji (pkt 2c/5).
        let stamp = (
            modified_time(&thumb).expect("mtime miniatury"),
            std::fs::metadata(&thumb).expect("meta miniatury").len(),
        );
        assert_eq!(
            thumb_valid_cache().lock().expect("cache").get(&thumb),
            Some(&stamp)
        );
        assert!(thumb_usable(&thumb, orig_mtime));

        // Trailer po EOI jest tolerowany (poprawny JPEG z ogonkiem).
        let mut with_trailer = full.clone();
        with_trailer.extend_from_slice(b"TRAILER\0\0");
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&thumb, &with_trailer).expect("zapis JPEG z trailerem");
        assert!(
            thumb_usable(&thumb, orig_mtime),
            "trailer po EOI nie unieważnia poprawnej miniatury"
        );

        // Obcięty JPEG z poprawnym nagłówkiem (SOF nadal czytelny), ale bez
        // EOI. mtime nowszy niż oryginał → dawny check nagłówka by go przepuścił.
        let cut = full[..full.len() * 3 / 5].to_vec();
        assert_eq!(&cut[..2], [0xFF, 0xD8], "nagłówek JPEG zachowany");
        assert!(
            cut.windows(2).rposition(|w| w == [0xFF, 0xD9]).is_none(),
            "obcięcie musi usuwać EOI"
        );
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&thumb, &cut).expect("zapis obciętej miniatury");
        assert_eq!(
            image::image_dimensions(&thumb).ok(),
            Some((640, 360)),
            "nagłówek wymiarów nadal poprawny"
        );
        assert!(
            !thumb_usable(&thumb, orig_mtime),
            "obcięta miniatura z poprawnym nagłówkiem musi być odrzucona"
        );

        // Kolejne wywołanie regeneruje pełną, dekodowalną miniaturę.
        let regenerated = thumb_generate_or_reuse(&orig, ArtKind::Grid, &thumb);
        assert_eq!(regenerated, thumb);
        let fixed = std::fs::read(&thumb).expect("odczyt zregenerowanej");
        assert_eq!(fixed.len(), full.len());
        assert!(image::load_from_memory(&fixed).is_ok());
        assert!(thumb_usable(&thumb, orig_mtime));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
