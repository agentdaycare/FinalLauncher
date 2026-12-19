//! Profil `.flprofile` — przenośny ZIP z biblioteką użytkownika i podzbiorem
//! ustawień (`docs/plan/2026-12-10_p2-profil-flprofile.md`).
//!
//! Format: ZIP z wpisami wyłącznie z whitelisty — `manifest.json`, opcjonalny
//! `config.json`, `library.json` oraz zasoby `assets/{covers,art,custom}/*`.
//! W `library.json` ścieżki zasobów są względne (`assets/...`), po imporcie
//! dostają absolutne ścieżki w `artwork_root()/imported/<stamp>/`.
//!
//! Bezpieczeństwo importu: nazwy wpisów są walidowane (`..`, ścieżki absolutne,
//! dyski, separatory Windows), limit wpisów i sumy po dekompresji jest liczony
//! **strumieniem**, a JSON-y są parsowane i sprawdzane **przed** jakimkolwiek
//! zapisem danych aplikacji. Zapis idzie wyłącznie przez
//! [`config::write_library`] (pod `rmw_lock`) i [`config::update_config_at`],
//! więc licznik `WRITE_GENERATION` i cache docka widzą zmianę.
//!
//! Świadomie **nie** eksportujemy: `accounts` i `last_played` (lokalne),
//! `platform_paths`, `autostart`, pozycji okna docka (`x`, `y`, `edge`) oraz
//! kluczy wrażliwych (`path`, `cmd`, `key`, `secret`, `token`).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::{self, Library};
use crate::error::AppError;

/// Wersja formatu pliku (pole `format_version` w `manifest.json`).
pub const FORMAT_VERSION: u32 = 1;

/// Maksymalna liczba wpisów w archiwum (ochrona przed zip-bombą nagłówkową).
/// Z zapasem na drzewo grafik: jeden katalog gry to kilka–kilkanaście plików.
const MAX_ENTRIES: usize = 4096;

/// Maksymalna suma bajtów po dekompresji (256 MB).
const MAX_UNCOMPRESSED_BYTES: u64 = 256 * 1024 * 1024;

/// Limit sumy bajtów drzewa grafik dopisywanego do profilu (200 MB).
const MAX_ART_TREE_BYTES: u64 = 200 * 1024 * 1024;

/// Pliki drzewa grafik, których nie pakujemy: placeholdery i pozostałości
/// zapisów tymczasowych (`.grid.<stamp>.tmp`, katalog `web_stage`).
fn is_skipped_art_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.is_empty()
        || name.starts_with('.')
        || lower == "placeholder.svg"
        || lower.ends_with(".tmp")
        || lower.ends_with(".stage")
        || lower.ends_with(".part")
}

/// Segment ścieżki zasobu: brak `..`, separatorów Windows i wiodącej kropki.
fn valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.starts_with('.')
        && !segment.contains('\\')
        && !segment.contains(':')
}

/// Wpis drzewa grafik `assets/art/<platform>/<id>/<plik>` po walidacji segmentów.
struct ArtEntry<'a> {
    platform: &'a str,
    id: &'a str,
    file: &'a str,
}

/// Rozbija nazwę wpisu drzewa grafik; `None` = nie jest wpisem zagnieżdżonym.
fn parse_art_entry(name: &str) -> Option<ArtEntry<'_>> {
    let rest = name.strip_prefix("assets/art/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [platform, id, file]
            if valid_segment(platform) && valid_segment(id) && valid_segment(file) =>
        {
            Some(ArtEntry {
                platform,
                id,
                file,
            })
        }
        _ => None,
    }
}

/// Fragmenty nazw kluczy JSON uznawanych za wrażliwe — ta sama reguła co
/// `diagnostics::is_sensitive_key` (moduł diagnostyki nie jest publiczny).
const SENSITIVE_MARKERS: [&str; 5] = ["path", "cmd", "key", "secret", "token"];

/// Klucze configu eksportowane poza prefiksem `dock_*`.
const CONFIG_EXPORT_KEYS: [&str; 4] = [
    "lang",
    "remote_art_auto",
    "art_web_sources",
    "art_max_bytes",
];

/// Tryb importu profilu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImportMode {
    /// Scalanie: importowane wpisy nadpisują kolizje, nowe są dopisywane.
    Merge,
    /// Pełna podmiana biblioteki (z `force = true` w zapisie).
    Replace,
}

/// Raport eksportu dla UI.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileExportReport {
    /// Absolutna ścieżka zapisanego pliku.
    pub path: String,
    /// Liczba wpisów w archiwum.
    pub files: usize,
    /// Rozmiar pliku na dysku (bajty).
    pub bytes: u64,
}

/// Raport importu dla UI.
#[derive(Debug, Clone, Serialize)]
pub struct ProfileImportReport {
    /// Nowe wpisy (gry własne, okładki, grafiki) dopisane w trybie `merge`.
    pub added: usize,
    /// Wpisy nadpisane (kolizje `id`/klucza).
    pub replaced: usize,
    /// Wpisy pominięte: brak pliku zasobu w archiwum.
    pub skipped: usize,
    /// Ile zaimportowanych gier wymaga wskazania pliku `.exe` na tej maszynie.
    pub needs_repair: usize,
    /// Ile plików zasobów rozpakowano do `artwork_root()/imported/`.
    pub assets_restored: usize,
}

/// Zawartość `manifest.json`.
#[derive(Debug, Serialize, Deserialize)]
struct Manifest {
    format_version: u32,
    app_version: String,
    exported_at_utc: String,
    library_schema: u32,
    includes_config: bool,
    asset_count: usize,
}

/// Rodzaj wpisu archiwum po walidacji nazwy.
#[derive(Debug, Clone, Copy)]
enum EntryKind {
    Manifest,
    Config,
    Library,
    Asset,
}

/// Klasyfikuje nazwę wpisu; `None` = nazwa spoza whitelisty.
fn classify(name: &str) -> Option<EntryKind> {
    match name {
        "manifest.json" => return Some(EntryKind::Manifest),
        "config.json" => return Some(EntryKind::Config),
        "library.json" => return Some(EntryKind::Library),
        _ => {}
    }
    // Zasoby: `assets/<folder>/<plik>` (płasko) albo zagnieżdżone drzewo
    // grafik `assets/art/<platform>/<id>/<plik>`.
    let rest = name.strip_prefix("assets/")?;
    let mut parts = rest.split('/');
    let folder = parts.next()?;
    if !matches!(folder, "covers" | "art" | "custom") {
        return None;
    }
    let parts: Vec<&str> = parts.collect();
    match parts.as_slice() {
        [file] => valid_segment(file).then_some(EntryKind::Asset),
        [platform, id, file] if folder == "art" => (valid_segment(platform)
            && valid_segment(id)
            && valid_segment(file))
        .then_some(EntryKind::Asset),
        _ => None,
    }
}

/// Odrzuca nazwy z `..`, ścieżki absolutne, dyski i separatory Windows.
fn validate_entry_name(name: &str) -> Result<(), AppError> {
    let bad = name.is_empty()
        || name.contains('\\')
        || name.starts_with('/')
        || name.as_bytes().get(1) == Some(&b':')
        || name.split('/').any(|part| part == ".." || part == ".");
    if bad {
        return Err(AppError::Msg(format!(
            "Profil zawiera niebezpieczną nazwę wpisu: \"{name}\"."
        )));
    }
    Ok(())
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_lowercase();
    SENSITIVE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

/// Podzbiór configu do eksportu: jawne klucze + `dock_*`, bez pozycji okna
/// (klucze `x`, `y`, `edge` nie mają prefiksu, więc wypadają same) i bez
/// kluczy wrażliwych.
fn filter_config(root: &serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    let mut out = serde_json::Map::new();
    if let serde_json::Value::Object(map) = root {
        for (key, value) in map {
            let allowed =
                CONFIG_EXPORT_KEYS.contains(&key.as_str()) || key.starts_with("dock_");
            if allowed && !is_sensitive_key(key) {
                out.insert(key.clone(), value.clone());
            }
        }
    }
    out
}

/// Wynik pierwszego przejścia po archiwum: same bajty JSON i nazwy zasobów.
struct Scanned {
    manifest: Vec<u8>,
    config: Option<Vec<u8>>,
    library: Vec<u8>,
    assets: Vec<String>,
}

/// Waliduje archiwum bez zapisów: limity, nazwy, whitelistę i sumę bajtów
/// po dekompresji liczoną strumieniem (nagłówki ZIP mogą kłamać).
fn scan_archive(
    archive: &mut zip::ZipArchive<std::fs::File>,
) -> Result<Scanned, AppError> {
    if archive.len() > MAX_ENTRIES {
        return Err(AppError::Msg(format!(
            "Profil ma {} wpisów — limit to {MAX_ENTRIES}.",
            archive.len()
        )));
    }

    let mut total: u64 = 0;
    let mut manifest: Option<Vec<u8>> = None;
    let mut config: Option<Vec<u8>> = None;
    let mut library: Option<Vec<u8>> = None;
    let mut assets: Vec<String> = Vec::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|e| {
            AppError::Msg(format!("Nie udało się odczytać wpisu {index} profilu: {e}"))
        })?;
        if entry.is_dir() {
            return Err(AppError::Msg(
                "Profil zawiera katalog — dozwolone są tylko pliki.".to_string(),
            ));
        }
        let name = entry
            .name()
            .map_err(|e| AppError::Msg(format!("Nieprawidłowa nazwa wpisu {index}: {e}")))?
            .to_string();
        validate_entry_name(&name)?;
        let kind = classify(&name).ok_or_else(|| {
            AppError::Msg(format!("Wpis \"{name}\" nie jest dozwolony w profilu."))
        })?;

        let mut data: Vec<u8> = Vec::new();
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = entry.read(&mut buffer).map_err(|e| {
                AppError::Msg(format!("Nie udało się rozpakować wpisu \"{name}\": {e}"))
            })?;
            if read == 0 {
                break;
            }
            total = total.saturating_add(read as u64);
            if total > MAX_UNCOMPRESSED_BYTES {
                return Err(AppError::Msg(format!(
                    "Profil przekracza limit {} MB po rozpakowaniu.",
                    MAX_UNCOMPRESSED_BYTES / (1024 * 1024)
                )));
            }
            if !matches!(kind, EntryKind::Asset) {
                data.extend_from_slice(&buffer[..read]);
            }
        }

        match kind {
            EntryKind::Manifest => manifest = Some(data),
            EntryKind::Config => config = Some(data),
            EntryKind::Library => library = Some(data),
            EntryKind::Asset => assets.push(name),
        }
    }

    let manifest = manifest
        .ok_or_else(|| AppError::Msg("Profil nie zawiera manifest.json.".to_string()))?;
    let library = library
        .ok_or_else(|| AppError::Msg("Profil nie zawiera library.json.".to_string()))?;
    Ok(Scanned {
        manifest,
        config,
        library,
        assets,
    })
}

/// Sprawdzony profil gotowy do scalenia (jeszcze bez żadnego zapisu).
struct ParsedProfile {
    manifest: Manifest,
    library: Library,
    /// `Some` tylko gdy `library.json` jawnie zawierał `sort_mode`.
    sort_mode: Option<String>,
    config: Option<serde_json::Value>,
}

/// Parsuje JSON-y profilu; każdy błąd przerywa import bez zapisów.
fn parse_profile(scanned: &Scanned) -> Result<ParsedProfile, AppError> {
    let manifest: Manifest = serde_json::from_slice(&scanned.manifest)
        .map_err(|e| AppError::Msg(format!("Nieprawidłowy manifest.json profilu: {e}")))?;
    if manifest.format_version != FORMAT_VERSION {
        return Err(AppError::Msg(format!(
            "Nieobsługiwana wersja profilu: {} (oczekiwano {FORMAT_VERSION}).",
            manifest.format_version
        )));
    }

    let raw: serde_json::Value = serde_json::from_slice(&scanned.library)
        .map_err(|e| AppError::Msg(format!("Nieprawidłowy library.json profilu: {e}")))?;
    let object = raw
        .as_object()
        .ok_or_else(|| AppError::Msg("library.json profilu nie jest obiektem.".to_string()))?;
    let sort_mode = object
        .get("sort_mode")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    let mut library: Library = serde_json::from_value(raw)
        .map_err(|e| AppError::Msg(format!("Nieprawidłowy library.json profilu: {e}")))?;
    // Przypisania kont i historia są lokalne — nigdy z profilu.
    library.accounts.clear();
    library.last_played.clear();

    let config = match &scanned.config {
        Some(bytes) => {
            let value: serde_json::Value = serde_json::from_slice(bytes)
                .map_err(|e| AppError::Msg(format!("Nieprawidłowy config.json profilu: {e}")))?;
            if !value.is_object() {
                return Err(AppError::Msg(
                    "config.json profilu nie jest obiektem.".to_string(),
                ));
            }
            Some(value)
        }
        None => None,
    };

    Ok(ParsedProfile {
        manifest,
        library,
        sort_mode,
        config,
    })
}

/// Bezpieczna nazwa pliku zasobu: indeks + rozszerzenie (nigdy nazwa z ZIP-a).
fn asset_file_name(index: usize, stored_name: &str) -> String {
    let ext = stored_name
        .rsplit('/')
        .next()
        .and_then(|file| file.rsplit_once('.').map(|(_, ext)| ext))
        .map(|ext| ext.to_ascii_lowercase())
        .filter(|ext| !ext.is_empty() && ext.len() <= 8)
        .filter(|ext| ext.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "bin".to_string());
    format!("{index}.{ext}")
}

/// Nazwa wpisu zasobu w eksportowanym archiwum.
fn asset_entry_name(folder: &str, index: usize, source: &Path) -> String {
    format!("assets/{folder}/{}", asset_file_name(index, &source.to_string_lossy()))
}

/// Sprząta katalog tymczasowy importu, jeśli rozpakowanie się nie udało.
struct TempDirGuard {
    path: PathBuf,
    keep: bool,
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// Liczniki wpisów raportu importu.
#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    added: usize,
    replaced: usize,
}

/// Unia bez duplikatów, zachowuje kolejność lokalną i dopisuje nowe.
fn union_unique(dst: &mut Vec<String>, src: Vec<String>) {
    for item in src {
        if !dst.contains(&item) {
            dst.push(item);
        }
    }
}

/// Scala (lub podmienia) bibliotekę lokalną. `accounts`/`last_played` są
/// lokalne w obu trybach — nie dotykamy ich wcale.
fn merge_library(
    local: &mut Library,
    imported: Library,
    mode: ImportMode,
    sort_mode: Option<String>,
) -> Counts {
    let mut counts = Counts::default();
    let Library {
        mut custom_games,
        mut covers,
        mut art,
        favorites,
        hidden,
        pinned,
        ..
    } = imported;

    match mode {
        ImportMode::Replace => {
            counts.replaced = custom_games.len()
                + covers.len()
                + art.values().map(HashMap::len).sum::<usize>();
            local.favorites = favorites;
            local.hidden = hidden;
            local.pinned = pinned;
            local.custom_games = custom_games;
            local.covers = covers;
            local.art = art;
        }
        ImportMode::Merge => {
            for game in custom_games.drain(..) {
                match local.custom_games.iter().position(|g| g.id == game.id) {
                    Some(index) => {
                        local.custom_games[index] = game;
                        counts.replaced += 1;
                    }
                    None => {
                        local.custom_games.push(game);
                        counts.added += 1;
                    }
                }
            }
            for (key, path) in covers.drain() {
                if local.covers.insert(key, path).is_some() {
                    counts.replaced += 1;
                } else {
                    counts.added += 1;
                }
            }
            for (key, kinds) in art.drain() {
                let target = local.art.entry(key).or_default();
                for (kind, path) in kinds {
                    if target.insert(kind, path).is_some() {
                        counts.replaced += 1;
                    } else {
                        counts.added += 1;
                    }
                }
            }
            union_unique(&mut local.favorites, favorites);
            union_unique(&mut local.hidden, hidden);
            union_unique(&mut local.pinned, pinned);
        }
    }

    // Tylko gdy `library.json` jawnie zawierał `sort_mode` — brak pola nie
    // może nadpisać lokalnego ustawienia wartością domyślną z `serde`.
    if let Some(mode) = sort_mode.filter(|mode| !mode.is_empty()) {
        local.sort_mode = mode;
    }
    counts
}

/// Przepisuje względne `assets/...` na ścieżki absolutne.
///
/// Wartości `data:` (ikony inline) zostają bez zmian. Wpis bez pliku w archiwum
/// jest pomijany i liczony w `skipped`.
fn rewrite_asset_paths(library: &mut Library, map: &HashMap<String, String>) -> usize {
    let mut skipped = 0usize;

    let cover_keys: Vec<String> = library.covers.keys().cloned().collect();
    for key in cover_keys {
        let Some(value) = library.covers.get(&key).cloned() else {
            continue;
        };
        let resolved = if value.starts_with("data:") {
            Some(value)
        } else {
            map.get(&value).cloned()
        };
        match resolved {
            Some(path) => {
                library.covers.insert(key, path);
            }
            None => {
                library.covers.remove(&key);
                skipped += 1;
            }
        }
    }

    let art_keys: Vec<String> = library.art.keys().cloned().collect();
    for key in art_keys {
        let kinds: Vec<String> = library
            .art
            .get(&key)
            .map(|kinds| kinds.keys().cloned().collect())
            .unwrap_or_default();
        for kind in kinds {
            let Some(value) = library
                .art
                .get(&key)
                .and_then(|kinds| kinds.get(&kind))
                .cloned()
            else {
                continue;
            };
            let resolved = if value.starts_with("data:") {
                Some(value)
            } else {
                map.get(&value).cloned()
            };
            match resolved {
                Some(path) => {
                    if let Some(kinds) = library.art.get_mut(&key) {
                        kinds.insert(kind, path);
                    }
                }
                None => {
                    if let Some(kinds) = library.art.get_mut(&key) {
                        kinds.remove(&kind);
                    }
                    skipped += 1;
                }
            }
        }
        if library
            .art
            .get(&key)
            .map(|kinds| kinds.is_empty())
            .unwrap_or(false)
        {
            library.art.remove(&key);
        }
    }

    for game in &mut library.custom_games {
        for slot in [&mut game.icon, &mut game.banner] {
            let Some(value) = slot.clone() else {
                continue;
            };
            if value.starts_with("data:") {
                continue;
            }
            match map.get(&value).cloned() {
                Some(path) => *slot = Some(path),
                None => {
                    *slot = None;
                    skipped += 1;
                }
            }
        }
    }

    skipped
}

/// Wynik rozpakowania zasobów: mapa ścieżek dla `library.json` oraz liczba
/// plików drzewa grafik odtworzonych bezpośrednio w `artwork_root()`.
struct RestoredAssets {
    mapped: HashMap<String, String>,
    nested: usize,
}

/// Dzieli wpisy na płaskie (`assets/<folder>/<plik>`, ścieżki z `library.json`)
/// i zagnieżdżone drzewo grafik (`assets/art/<platform>/<id>/<plik>`).
fn restore_assets(
    archive: &mut zip::ZipArchive<std::fs::File>,
    assets: &[String],
) -> Result<RestoredAssets, AppError> {
    let mut flat: Vec<&str> = Vec::new();
    let mut nested: Vec<(&str, ArtEntry<'_>)> = Vec::new();
    for name in assets {
        match parse_art_entry(name) {
            Some(entry) => nested.push((name.as_str(), entry)),
            None => flat.push(name.as_str()),
        }
    }

    let mapped = restore_flat_assets(archive, &flat)?;
    let nested = restore_art_tree(archive, &nested)?;
    Ok(RestoredAssets { mapped, nested })
}

/// Rozpakowuje płaskie zasoby do katalogu tymczasowego, potem przenosi cały
/// katalog atomowym `rename` do `artwork_root()/imported/<stamp>/`.
///
/// Zwraca mapę: nazwa wpisu w ZIP-ie → absolutna ścieżka po imporcie.
fn restore_flat_assets(
    archive: &mut zip::ZipArchive<std::fs::File>,
    assets: &[&str],
) -> Result<HashMap<String, String>, AppError> {
    let mut map = HashMap::new();
    if assets.is_empty() {
        return Ok(map);
    }

    let stamp = format!("{}-{}", epoch_nanos(), std::process::id());
    let root = crate::artwork::artwork_root();
    let temp = root.join(format!(".import-tmp-{stamp}"));
    let final_dir = root.join("imported").join(&stamp);

    std::fs::create_dir_all(&temp).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się utworzyć katalogu tymczasowego importu '{}': {e}",
            temp.display()
        ))
    })?;
    let mut guard = TempDirGuard {
        path: temp.clone(),
        keep: false,
    };

    for (index, name) in assets.iter().enumerate() {
        let name = *name;
        let mut entry = archive.by_name(name).map_err(|e| {
            AppError::Msg(format!("Nie udało się odczytać zasobu \"{name}\": {e}"))
        })?;
        let file_name = asset_file_name(index, name);
        let dest = temp.join(&file_name);
        let mut file = std::fs::File::create(&dest).map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się zapisać zasobu '{}': {e}",
                dest.display()
            ))
        })?;
        std::io::copy(&mut entry, &mut file).map_err(|e| {
            AppError::Msg(format!("Nie udało się rozpakować zasobu \"{name}\": {e}"))
        })?;
        map.insert(name.to_string(), final_dir.join(&file_name).to_string_lossy().into_owned());
    }

    if let Some(parent) = final_dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się utworzyć katalogu importu '{}': {e}",
                parent.display()
            ))
        })?;
    }
    std::fs::rename(&temp, &final_dir).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się przenieść zasobów do '{}': {e}",
            final_dir.display()
        ))
    })?;
    guard.keep = true;
    Ok(map)
}

/// Odtwarza drzewo grafik: `assets/art/<platform>/<id>/<plik>` →
/// `artwork_root()/<platform>/<id>/<plik>`.
///
/// Najpierw wszystko ląduje w katalogu tymczasowym pod `artwork_root()`, potem
/// każdy plik jest przenoszony `rename`em (nadpisuje istniejący plik cache).
/// Mapy `covers`/`art` w `library.json` pozostają nietknięte — są legacy.
fn restore_art_tree(
    archive: &mut zip::ZipArchive<std::fs::File>,
    entries: &[(&str, ArtEntry<'_>)],
) -> Result<usize, AppError> {
    if entries.is_empty() {
        return Ok(0);
    }

    let stamp = format!("{}-{}", epoch_nanos(), std::process::id());
    let root = crate::artwork::artwork_root();
    let temp = root.join(format!(".art-tmp-{stamp}"));
    std::fs::create_dir_all(&temp).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się utworzyć katalogu tymczasowego grafik '{}': {e}",
            temp.display()
        ))
    })?;
    let _guard = TempDirGuard {
        path: temp.clone(),
        keep: false,
    };
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(entries.len());
    for (index, (name, entry)) in entries.iter().enumerate() {
        let name = *name;
        // Indeks zamiast ścieżki z ZIP-a w katalogu tymczasowym — segmenty
        // są już zwalidowane, ale nazwy i tak nie trafiają wprost na dysk.
        let source = temp.join(index.to_string()).join(entry.file);
        if let Some(parent) = source.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się utworzyć katalogu '{}': {e}",
                    parent.display()
                ))
            })?;
        }
        let mut file_in = archive.by_name(name).map_err(|e| {
            AppError::Msg(format!("Nie udało się odczytać zasobu \"{name}\": {e}"))
        })?;
        let mut file = std::fs::File::create(&source).map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się zapisać zasobu '{}': {e}",
                source.display()
            ))
        })?;
        std::io::copy(&mut file_in, &mut file).map_err(|e| {
            AppError::Msg(format!("Nie udało się rozpakować zasobu \"{name}\": {e}"))
        })?;
        let dest = root
            .join(entry.platform)
            .join(entry.id)
            .join(entry.file);
        moves.push((source, dest));
    }

    let mut restored = 0usize;
    for (source, dest) in moves {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się utworzyć katalogu grafiki '{}': {e}",
                    parent.display()
                ))
            })?;
        }
        std::fs::rename(&source, &dest).map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się zapisać grafiki '{}': {e}",
                dest.display()
            ))
        })?;
        restored += 1;
    }
    Ok(restored)
}

/// Katalogi gier, których grafiki należą do biblioteki: klucze `"{platform}:{id}"`
/// oraz gry własne (`platform`, `id`). Porównanie po znormalizowanej ścieżce,
/// bo `artwork::game_dir` sanityzuje segmenty (Windows: bez rozróżniania wielkości).
fn expected_art_dirs(library: &Library) -> std::collections::HashSet<String> {
    let mut dirs = std::collections::HashSet::new();
    {
        let mut add = |platform: &str, id: &str| {
            if platform.trim().is_empty() || id.trim().is_empty() {
                return;
            }
            dirs.insert(norm_path(&crate::artwork::game_dir(platform, id)));
        };
        let keys = library
            .covers
            .keys()
            .chain(library.art.keys())
            .chain(library.favorites.iter())
            .chain(library.hidden.iter())
            .chain(library.pinned.iter());
        for key in keys {
            if let Some((platform, id)) = key.split_once(':') {
                add(platform, id);
            }
        }
        for game in &library.custom_games {
            add(&game.platform, &game.id);
        }
    }
    dirs
}

fn norm_path(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// Zbiera pliki drzewa cache grafik (`<data_dir>/covers/<platform>/<id>/…`)
/// dla gier obecnych w bibliotece, z pominięciem placeholderów i plików
/// tymczasowych. Nazwy segmentów bierzemy z dysku (już zsanityzowane).
///
/// Gdy suma przekracza [`MAX_ART_TREE_BYTES`], odpada największa nadwyżka
/// (sortowanie po rozmiarze rosnąco), a liczba pominiętych trafia do logu.
fn collect_art_tree(library: &Library) -> Vec<(String, PathBuf)> {
    let root = crate::artwork::artwork_root();
    if !root.is_dir() {
        return Vec::new();
    }
    let expected = expected_art_dirs(library);
    if expected.is_empty() {
        return Vec::new();
    }

    let platforms = match std::fs::read_dir(&root) {
        Ok(iter) => iter,
        Err(e) => {
            log::warn!(
                "[profile] Nie udało się odczytać katalogu grafik '{}': {e}",
                root.display()
            );
            return Vec::new();
        }
    };

    let mut files: Vec<(String, PathBuf, u64)> = Vec::new();
    for platform_entry in platforms.flatten() {
        let platform_dir = platform_entry.path();
        // Katalogi tymczasowe importu/eksportu startują od kropki.
        let platform = platform_entry.file_name().to_string_lossy().into_owned();
        if platform.starts_with('.') || platform == "imported" || !platform_dir.is_dir() {
            continue;
        }
        let games = match std::fs::read_dir(&platform_dir) {
            Ok(iter) => iter,
            Err(_) => continue,
        };
        for game_entry in games.flatten() {
            let game_dir = game_entry.path();
            if !game_dir.is_dir() || !expected.contains(&norm_path(&game_dir)) {
                continue;
            }
            let id = game_entry.file_name().to_string_lossy().into_owned();
            let entries = match std::fs::read_dir(&game_dir) {
                Ok(iter) => iter,
                Err(_) => continue,
            };
            for entry in entries.flatten() {
                // `file_type()` nie podąża za symlinkami; katalogi (np. `web_stage`)
                // i dowiązania wypadają.
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if !file_type.is_file() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if is_skipped_art_name(&name) {
                    continue;
                }
                let size = entry.metadata().map(|meta| meta.len()).unwrap_or(0);
                files.push((format!("assets/art/{platform}/{id}/{name}"), entry.path(), size));
            }
        }
    }

    limit_art_entries(files)
}

/// Tnie listę plików drzewa grafik do limitu sumy bajtów (największe odpadają).
fn limit_art_entries(mut files: Vec<(String, PathBuf, u64)>) -> Vec<(String, PathBuf)> {
    let total: u64 = files.iter().map(|(_, _, size)| *size).sum();
    if total <= MAX_ART_TREE_BYTES {
        return files
            .into_iter()
            .map(|(name, path, _)| (name, path))
            .collect();
    }

    files.sort_by_key(|(_, _, size)| *size);
    let mut kept = Vec::with_capacity(files.len());
    let mut used: u64 = 0;
    let mut skipped = 0usize;
    for (name, path, size) in files {
        if used.saturating_add(size) <= MAX_ART_TREE_BYTES {
            used = used.saturating_add(size);
            kept.push((name, path));
        } else {
            skipped += 1;
        }
    }
    log::warn!(
        "[profile] Drzewo grafik przekroczyło {} MB — pominięto {skipped} największych plików.",
        MAX_ART_TREE_BYTES / (1024 * 1024)
    );
    kept
}

/// Eksportuje profil do `dest` jako ZIP `Stored` (obrazki są już skompresowane).
pub fn export_profile(dest: &Path) -> Result<ProfileExportReport, AppError> {
    if dest.as_os_str().is_empty() {
        return Err(AppError::Msg("Nie wybrano miejsca zapisu profilu.".to_string()));
    }

    let library = config::get_library()
        .map_err(|e| AppError::Msg(format!("Nie udało się odczytać biblioteki: {e}")))?;

    let config_root = match std::fs::read_to_string(config::config_file_path()) {
        Ok(text) if !text.trim().is_empty() => match serde_json::from_str(&text) {
            Ok(value) => value,
            Err(e) => {
                // Uszkodzony config nie blokuje eksportu biblioteki — profil
                // powstaje bez ustawień, a problem trafia do logu.
                log::warn!("[profile] Pominięto config w eksporcie (uszkodzony JSON): {e}");
                serde_json::Value::Object(serde_json::Map::new())
            }
        },
        _ => serde_json::Value::Object(serde_json::Map::new()),
    };
    let config_map = filter_config(&config_root);
    let includes_config = !config_map.is_empty();

    let mut exported = library;
    exported.accounts.clear();
    exported.last_played.clear();
    exported.schema_version = config::CURRENT_LIBRARY_SCHEMA;

    let mut assets: Vec<(String, PathBuf)> = Vec::new();

    let mut cover_keys: Vec<String> = exported.covers.keys().cloned().collect();
    cover_keys.sort();
    for key in cover_keys {
        let Some(source) = exported.covers.get(&key).cloned() else {
            continue;
        };
        let path = Path::new(&source);
        if !path.is_file() {
            log::warn!("[profile] Pominięto okładkę '{key}' — brak pliku '{source}'");
            exported.covers.remove(&key);
            continue;
        }
        let entry = asset_entry_name("covers", assets.len(), path);
        exported.covers.insert(key, entry.clone());
        assets.push((entry, path.to_path_buf()));
    }

    let mut art_keys: Vec<String> = exported.art.keys().cloned().collect();
    art_keys.sort();
    for key in art_keys {
        let mut kinds: Vec<String> = exported
            .art
            .get(&key)
            .map(|kinds| kinds.keys().cloned().collect())
            .unwrap_or_default();
        kinds.sort();
        for kind in kinds {
            let Some(source) = exported
                .art
                .get(&key)
                .and_then(|kinds| kinds.get(&kind))
                .cloned()
            else {
                continue;
            };
            let path = Path::new(&source);
            if !path.is_file() {
                log::warn!("[profile] Pominięto grafikę '{key}/{kind}' — brak pliku '{source}'");
                if let Some(kinds) = exported.art.get_mut(&key) {
                    kinds.remove(&kind);
                }
                continue;
            }
            let entry = asset_entry_name("art", assets.len(), path);
            if let Some(kinds) = exported.art.get_mut(&key) {
                kinds.insert(kind, entry.clone());
            }
            assets.push((entry, path.to_path_buf()));
        }
        if exported
            .art
            .get(&key)
            .map(|kinds| kinds.is_empty())
            .unwrap_or(false)
        {
            exported.art.remove(&key);
        }
    }

    for game in &mut exported.custom_games {
        for slot in [&mut game.icon, &mut game.banner] {
            let Some(value) = slot.clone() else {
                continue;
            };
            if value.starts_with("data:") {
                continue;
            }
            let path = Path::new(&value);
            if !path.is_file() {
                log::warn!(
                    "[profile] Pominięto grafikę gry '{}' — brak pliku '{value}'",
                    game.id
                );
                *slot = None;
                continue;
            }
            let entry = asset_entry_name("custom", assets.len(), path);
            *slot = Some(entry.clone());
            assets.push((entry, path.to_path_buf()));
        }
    }

    // Drzewo cache grafik (`covers/<platform>/<id>/…`) — mapy `covers`/`art`
    // w `library.json` są legacy i zwykle puste, więc okładki żyją tylko na dysku.
    for (entry, path) in collect_art_tree(&exported) {
        assets.push((entry, path));
    }

    let manifest = Manifest {
        format_version: FORMAT_VERSION,
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        exported_at_utc: utc_stamp(epoch_secs()),
        library_schema: config::CURRENT_LIBRARY_SCHEMA,
        includes_config,
        asset_count: assets.len(),
    };
    let manifest_bytes = serde_json::to_vec_pretty(&manifest)
        .map_err(|e| AppError::Msg(format!("Nie udało się zserializować manifestu: {e}")))?;
    let config_bytes = serde_json::to_vec_pretty(&serde_json::Value::Object(config_map))
        .map_err(|e| AppError::Msg(format!("Nie udało się zserializować configu: {e}")))?;
    let library_bytes = {
        // Pola lokalne nie mają nawet pustych kluczy w pliku (plan §1).
        let mut value = serde_json::to_value(&exported)
            .map_err(|e| AppError::Msg(format!("Nie udało się zserializować biblioteki: {e}")))?;
        if let Some(object) = value.as_object_mut() {
            object.remove("accounts");
            object.remove("last_played");
        }
        serde_json::to_vec_pretty(&value)
            .map_err(|e| AppError::Msg(format!("Nie udało się zserializować biblioteki: {e}")))?
    };

    if let Some(parent) = dest.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się utworzyć katalogu '{}': {e}",
                    parent.display()
                ))
            })?;
        }
    }
    let file = std::fs::File::create(dest).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się utworzyć pliku profilu '{}': {e}",
            dest.display()
        ))
    })?;

    let mut files = 0usize;
    {
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);

        add_entry(&mut zip, options, "manifest.json", &manifest_bytes, &mut files)?;
        if includes_config {
            add_entry(&mut zip, options, "config.json", &config_bytes, &mut files)?;
        }
        add_entry(&mut zip, options, "library.json", &library_bytes, &mut files)?;
        for (entry, source) in &assets {
            let data = std::fs::read(source).map_err(|e| {
                AppError::Msg(format!(
                    "Nie udało się odczytać pliku '{}': {e}",
                    source.display()
                ))
            })?;
            add_entry(&mut zip, options, entry, &data, &mut files)?;
        }

        let mut writer = zip.finish().map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się zamknąć profilu '{}': {e}",
                dest.display()
            ))
        })?;
        writer.flush().map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się zapisać profilu '{}': {e}",
                dest.display()
            ))
        })?;
    }

    let bytes = std::fs::metadata(dest)
        .map_err(|e| {
            AppError::Msg(format!(
                "Nie udało się odczytać rozmiaru profilu '{}': {e}",
                dest.display()
            ))
        })?
        .len();

    log::info!(
        "[profile] Wyeksportowano profil '{}' ({} plików, {bytes} B)",
        dest.display(),
        files
    );
    Ok(ProfileExportReport {
        path: dest.to_string_lossy().into_owned(),
        files,
        bytes,
    })
}

/// Dodaje wpis do archiwum i zwiększa licznik plików.
fn add_entry<W: Write + std::io::Seek>(
    zip: &mut zip::ZipWriter<W>,
    options: zip::write::SimpleFileOptions,
    name: &str,
    data: &[u8],
    files: &mut usize,
) -> Result<(), AppError> {
    zip.start_file(name, options)
        .map_err(|e| AppError::Msg(format!("Nie udało się dodać wpisu '{name}' do profilu: {e}")))?;
    zip.write_all(data)
        .map_err(|e| AppError::Msg(format!("Nie udało się zapisać wpisu '{name}' profilu: {e}")))?;
    *files += 1;
    Ok(())
}

/// Importuje profil: pełna walidacja przed zapisem, potem podmiana/scalenie
/// biblioteki pod `rmw_lock` i na końcu podzbiór ustawień.
pub fn import_profile(src: &Path, mode: ImportMode) -> Result<ProfileImportReport, AppError> {
    if src.as_os_str().is_empty() {
        return Err(AppError::Msg("Nie wybrano pliku profilu.".to_string()));
    }
    let file = std::fs::File::open(src).map_err(|e| {
        AppError::Msg(format!(
            "Nie udało się otworzyć profilu '{}': {e}",
            src.display()
        ))
    })?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| {
        AppError::Msg(format!(
            "Plik '{}' nie jest poprawnym profilem ZIP: {e}",
            src.display()
        ))
    })?;

    // 1) Walidacja i parsowanie — zero zapisów danych aplikacji.
    let scanned = scan_archive(&mut archive)?;
    let mut parsed = parse_profile(&scanned)?;
    log::info!(
        "[profile] Import '{}': app {} (schema {}, wyeksportowano {}, zasobów {})",
        src.display(),
        parsed.manifest.app_version,
        parsed.manifest.library_schema,
        parsed.manifest.exported_at_utc,
        parsed.manifest.asset_count
    );

    // 2) Zasoby: dopiero po walidacji całego archiwum.
    let restored = restore_assets(&mut archive, &scanned.assets)?;
    let assets_restored = restored.mapped.len() + restored.nested;
    let skipped = rewrite_asset_paths(&mut parsed.library, &restored.mapped);

    // 3) Flaga „do naprawy”: ścieżka nie istnieje na tej maszynie.
    let mut needs_repair = 0usize;
    for game in &mut parsed.library.custom_games {
        let exe = game.exe_path.trim();
        let missing = !exe.is_empty() && !Path::new(exe).is_file();
        game.needs_repair = missing.then_some(true);
        if missing {
            needs_repair += 1;
        }
    }

    // 4) Zapis biblioteki pod tą samą blokadą co `set_library`.
    let path = config::library_file_path();
    let lock = config::rmw_lock(&path);
    let counts = {
        let _guard = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut local = config::read_library(&path)
            .map_err(|e| AppError::Msg(format!("Nie udało się odczytać biblioteki: {e}")))?;
        let counts = merge_library(&mut local, parsed.library, mode, parsed.sort_mode);
        // `force` tylko w trybie `replace` — świadome zastąpienie całości.
        config::write_library(&local, mode == ImportMode::Replace)
            .map_err(|e| AppError::Msg(format!("Nie udało się zapisać biblioteki: {e}")))?;
        counts
    };

    // 5) Ustawienia: ten sam filtr co przy eksporcie (obronnie, obcy ZIP).
    if parsed.manifest.includes_config {
        if let Some(value) = parsed.config {
            let patch = serde_json::Value::Object(filter_config(&value));
            if patch.as_object().map(|o| !o.is_empty()).unwrap_or(false) {
                config::update_config_at(&config::config_file_path(), patch).map_err(|e| {
                    AppError::Msg(format!(
                        "Biblioteka została zaimportowana, ale zapis ustawień nie powiódł się: {e}"
                    ))
                })?;
            }
        }
    }

    log::info!(
        "[profile] Zaimportowano profil '{}' ({mode:?}): +{} / ~{} / pominięto {}, do naprawy {}, zasobów {}",
        src.display(),
        counts.added,
        counts.replaced,
        skipped,
        needs_repair,
        assets_restored
    );
    Ok(ProfileImportReport {
        added: counts.added,
        replaced: counts.replaced,
        skipped,
        needs_repair,
        assets_restored,
    })
}

fn epoch_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn epoch_nanos() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// Znacznik czasu UTC bez zależności `chrono` (`2026-12-10T21:32:56Z`).
fn utc_stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

/// Konwersja dni od 1970-01-01 na datę cywilną (algorytm Howarda Hinnanta).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if month <= 2 { year + 1 } else { year }, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::CustomGame;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Unikalny katalog tymczasowy, usuwany po zakończeniu testu.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "finallauncher-profile-{tag}-{}-{unique}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("katalog tymczasowy testu");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// PNG 1×1 — wystarczy, że plik istnieje i ma bajty.
    const PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R',
    ];

    fn write_png(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, PNG).unwrap();
    }

    fn seed_library(dir: &Path) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let cover = dir.join("covers").join("okladka.png");
        let hero = dir.join("art").join("hero.png");
        let icon = dir.join("custom").join("ikona.png");
        write_png(&cover);
        write_png(&hero);
        write_png(&icon);

        let library = Library {
            schema_version: config::CURRENT_LIBRARY_SCHEMA,
            favorites: vec!["steam:730".to_string()],
            hidden: vec!["steam:570".to_string()],
            pinned: vec!["steam:730".to_string()],
            custom_games: vec![CustomGame {
                id: "custom:aaaa".to_string(),
                name: "Moja Gra".to_string(),
                exe_path: "C:\\Gry\\moja.exe".to_string(),
                platform: "other".to_string(),
                icon: Some(icon.to_string_lossy().into_owned()),
                banner: None,
                color: Some("#ff0000".to_string()),
                added_at: 1_700_000_000_000,
                needs_repair: None,
            }],
            last_played: BTreeMap::from([("steam:730".to_string(), 1_700_000_000_000)]),
            sort_mode: "platform".to_string(),
            covers: HashMap::from([(
                "steam:730".to_string(),
                cover.to_string_lossy().into_owned(),
            )]),
            art: HashMap::from([(
                "steam:730".to_string(),
                HashMap::from([("hero".to_string(), hero.to_string_lossy().into_owned())]),
            )]),
            accounts: HashMap::from([("730".to_string(), "konto1".to_string())]),
        };
        let content = serde_json::to_string_pretty(&library).unwrap();
        let path = dir.join("library.json");
        std::fs::write(&path, content).unwrap();
        path
    }

    fn seed_config(dir: &Path) {
        let config = serde_json::json!({
            "lang": "pl",
            "remote_art_auto": false,
            "art_web_sources": ["steamgriddb"],
            "art_max_bytes": 1234,
            "dock_scale": 120,
            "dock_vertical": true,
            "x": 10,
            "y": 20,
            "edge": "top",
            "platform_paths": { "steam": "C:\\Steam" },
            "autostart": true,
            "api_key": "sekret",
        });
        std::fs::write(
            dir.join("widget_config.json"),
            serde_json::to_string_pretty(&config).unwrap(),
        )
        .unwrap();
    }

    fn export_path(dir: &Path) -> PathBuf {
        dir.join("profil.flprofile")
    }

    fn zip_names(path: &Path) -> Vec<String> {
        let file = std::fs::File::open(path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut names = Vec::new();
        for index in 0..archive.len() {
            let entry = archive.by_index(index).unwrap();
            names.push(entry.name().unwrap().to_string());
        }
        names
    }

    fn zip_json(path: &Path, name: &str) -> serde_json::Value {
        let file = std::fs::File::open(path).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let mut entry = archive.by_name(name).unwrap();
        let mut text = String::new();
        entry.read_to_string(&mut text).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    /// Buduje ZIP z podanymi wpisami (nazwa, bajty).
    fn build_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
        let options =
            zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap();
    }

    fn manifest_bytes() -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "format_version": 1,
            "app_version": "0.1.0",
            "exported_at_utc": "2026-12-10T00:00:00Z",
            "library_schema": 1,
            "includes_config": false,
            "asset_count": 0,
        }))
        .unwrap()
    }

    #[test]
    fn roundtrip_przenosi_okladki_art_gry_i_klucze_configu() {
        let dir = TempDir::new("roundtrip");
        let data = dir.path().join("data");
        let out = export_path(dir.path());

        config::with_data_dir(&data, || {
            seed_library(&data);
            seed_config(&data);

            let report = export_profile(&out).expect("eksport profilu");
            assert!(report.files >= 6, "manifest + config + library + 3 zasoby");
            assert!(report.bytes > 0);

            // Import na czystą bibliotekę.
            let report = import_profile(&out, ImportMode::Replace).expect("import profilu");
            assert_eq!(report.added, 0);
            assert_eq!(report.needs_repair, 1, "ścieżka z innego PC");
            assert_eq!(report.assets_restored, 3);
            assert_eq!(report.skipped, 0);

            let library = config::get_library().unwrap();
            assert_eq!(library.favorites, vec!["steam:730".to_string()]);
            assert_eq!(library.sort_mode, "platform");
            // Ścieżki po imporcie są absolutne i wskazują na rozpakowane pliki.
            let cover = library.covers.get("steam:730").expect("okładka");
            assert!(Path::new(cover).is_file(), "brak pliku okładki: {cover}");
            let hero = library
                .art
                .get("steam:730")
                .and_then(|kinds| kinds.get("hero"))
                .expect("hero");
            assert!(Path::new(hero).is_file(), "brak pliku hero: {hero}");
            let game = &library.custom_games[0];
            assert_eq!(game.name, "Moja Gra");
            assert_eq!(game.needs_repair, Some(true));
            assert!(game
                .icon
                .as_deref()
                .map(|p| Path::new(p).is_file())
                .unwrap_or(false));

            let cfg = config::get_config();
            assert_eq!(cfg["lang"], serde_json::json!("pl"));
            assert_eq!(cfg["dock_scale"], serde_json::json!(120));
            assert_eq!(cfg["art_max_bytes"], serde_json::json!(1234));
        });
    }

    #[test]
    fn eksport_nie_zawiera_sekretow_ani_kluczy_maszynowych() {
        let dir = TempDir::new("sekrety");
        let data = dir.path().join("data");
        let out = export_path(dir.path());

        config::with_data_dir(&data, || {
            seed_library(&data);
            seed_config(&data);

            export_profile(&out).expect("eksport profilu");
            let config = zip_json(&out, "config.json");
            let map = config.as_object().expect("obiekt configu");
            for banned in ["platform_paths", "autostart", "api_key", "x", "y", "edge"] {
                assert!(!map.contains_key(banned), "klucz '{banned}' nie może wyciekać");
            }
            assert_eq!(config["dock_vertical"], serde_json::json!(true));

            let library = zip_json(&out, "library.json");
            assert!(library.get("accounts").is_none());
            assert!(library.get("last_played").is_none());
            // Ścieżki w bibliotece są względne.
            let cover = library["covers"]["steam:730"].as_str().unwrap();
            assert!(cover.starts_with("assets/covers/"), "ścieżka: {cover}");
            // Wszystkie nazwy wpisów mieszczą się w whitelistcie.
            for name in zip_names(&out) {
                assert!(
                    matches!(name.as_str(), "manifest.json" | "config.json" | "library.json")
                        || name.starts_with("assets/covers/")
                        || name.starts_with("assets/art/")
                        || name.starts_with("assets/custom/"),
                    "wpis spoza whitelisty: {name}"
                );
            }
        });
    }

    #[test]
    fn merge_nadpisuje_kolizje_i_dopisuje_nowe_bez_gubienia_lokalnych() {
        let dir = TempDir::new("merge");
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let out = export_path(dir.path());

        config::with_data_dir(&source, || {
            seed_library(&source);
            export_profile(&out).expect("eksport profilu");
        });

        config::with_data_dir(&target, || {
            std::fs::create_dir_all(&target).unwrap();
            let local = Library {
                favorites: vec!["steam:730".to_string(), "gog:1".to_string()],
                pinned: vec!["steam:570".to_string()],
                custom_games: vec![CustomGame {
                    id: "custom:aaaa".to_string(),
                    name: "Stara nazwa".to_string(),
                    exe_path: String::new(),
                    platform: "other".to_string(),
                    ..CustomGame::default()
                }],
                accounts: HashMap::from([("730".to_string(), "lokalne".to_string())]),
                last_played: BTreeMap::from([("steam:730".to_string(), 42)]),
                ..Library::default()
            };
            config::write_library(&local, true).unwrap();

            let report = import_profile(&out, ImportMode::Merge).expect("import merge");
            assert_eq!(report.added, 2, "okładka + art (gry nie ma w lokalnej)");
            assert_eq!(report.replaced, 1, "kolizja id custom:aaaa");

            let library = config::get_library().unwrap();
            assert_eq!(library.custom_games.len(), 1, "wpis nadpisany, nie zdublowany");
            assert_eq!(library.custom_games[0].name, "Moja Gra");
            assert!(library.favorites.contains(&"gog:1".to_string()));
            assert!(library.pinned.contains(&"steam:570".to_string()));
            // Lokalne konta i historia przeżywają.
            assert_eq!(
                library.accounts.get("730").map(String::as_str),
                Some("lokalne")
            );
            assert_eq!(library.last_played.get("steam:730"), Some(&42));
        });
    }

    #[test]
    fn replace_podmienia_biblioteke_a_lokalne_konta_i_historia_przezywaja() {
        let dir = TempDir::new("replace");
        let source = dir.path().join("source");
        let target = dir.path().join("target");
        let out = export_path(dir.path());

        config::with_data_dir(&source, || {
            seed_library(&source);
            export_profile(&out).expect("eksport profilu");
        });

        config::with_data_dir(&target, || {
            std::fs::create_dir_all(&target).unwrap();
            let local = Library {
                favorites: vec!["gog:1".to_string()],
                custom_games: vec![CustomGame {
                    id: "custom:bbbb".to_string(),
                    name: "Lokalna".to_string(),
                    ..CustomGame::default()
                }],
                accounts: HashMap::from([("730".to_string(), "lokalne".to_string())]),
                last_played: BTreeMap::from([("730".to_string(), 7)]),
                ..Library::default()
            };
            config::write_library(&local, true).unwrap();

            import_profile(&out, ImportMode::Replace).expect("import replace");

            let library = config::get_library().unwrap();
            assert_eq!(library.favorites, vec!["steam:730".to_string()]);
            assert_eq!(library.custom_games.len(), 1);
            assert_eq!(library.custom_games[0].id, "custom:aaaa");
            assert_eq!(
                library.accounts.get("730").map(String::as_str),
                Some("lokalne")
            );
            assert_eq!(library.last_played.get("730"), Some(&7));
        });
    }

    #[test]
    fn import_odrzuca_zip_slip_sciezke_absolutna_i_wpis_spoza_whitelisty() {
        let dir = TempDir::new("zip-slip");
        let out = dir.path().join("zly.flprofile");
        let library = serde_json::to_vec(&serde_json::json!({ "favorites": [] })).unwrap();
        let manifest = manifest_bytes();

        for bad in ["../evil.txt", "/abs/evil.txt", "C:/evil.txt", "assets/covers/../../x"] {
            build_zip(
                &out,
                &[
                    ("manifest.json", &manifest),
                    ("library.json", &library),
                    (bad, PNG),
                ],
            );
            let err = import_profile(&out, ImportMode::Merge)
                .expect_err("niebezpieczna nazwa musi być odrzucona");
            assert!(
                err.to_string().contains("niebezpieczną") || err.to_string().contains("dozwolony"),
                "nieoczekiwany błąd: {err}"
            );
        }

        build_zip(
            &out,
            &[
                ("manifest.json", &manifest),
                ("library.json", &library),
                ("notes.txt", b"x"),
            ],
        );
        let err = import_profile(&out, ImportMode::Merge).expect_err("wpis spoza whitelisty");
        assert!(err.to_string().contains("dozwolony"), "błąd: {err}");
    }

    #[test]
    fn import_odrzuca_limit_wpisow() {
        let dir = TempDir::new("limit-wpisow");
        let out = dir.path().join("duzy.flprofile");
        let manifest = manifest_bytes();
        let library = serde_json::to_vec(&serde_json::json!({ "favorites": [] })).unwrap();
        let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
        entries.push(("manifest.json".to_string(), manifest));
        entries.push(("library.json".to_string(), library));
        for index in 0..MAX_ENTRIES {
            entries.push((format!("assets/covers/{index}.png"), PNG.to_vec()));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, data)| (name.as_str(), data.as_slice()))
            .collect();
        build_zip(&out, &borrowed);

        let err = import_profile(&out, ImportMode::Merge).expect_err("limit wpisów");
        assert!(err.to_string().contains("limit"), "błąd: {err}");
    }

    #[test]
    fn brak_pliku_obrazka_daje_skipped_a_import_trwa() {
        let dir = TempDir::new("brak-obrazka");
        let out = dir.path().join("profil.flprofile");
        let manifest = manifest_bytes();
        let library = serde_json::to_vec(&serde_json::json!({
            "covers": { "steam:730": "assets/covers/0.png", "steam:570": "assets/covers/9.png" },
            "favorites": ["steam:730"],
        }))
        .unwrap();
        build_zip(
            &out,
            &[
                ("manifest.json", &manifest),
                ("library.json", &library),
                ("assets/covers/0.png", PNG),
            ],
        );

        config::with_data_dir(dir.path(), || {
            let report = import_profile(&out, ImportMode::Merge).expect("import");
            assert_eq!(report.skipped, 1, "brakujący plik = pominięty wpis");
            assert_eq!(report.assets_restored, 1);
            let library = config::get_library().unwrap();
            assert!(library.covers.contains_key("steam:730"));
            assert!(!library.covers.contains_key("steam:570"));
        });
    }

    #[test]
    fn uszkodzony_json_nie_zmienia_biblioteki() {
        let dir = TempDir::new("uszkodzony-json");
        let out = dir.path().join("profil.flprofile");
        let manifest = manifest_bytes();
        build_zip(
            &out,
            &[
                ("manifest.json", &manifest),
                ("library.json", b"{ nie json"),
            ],
        );

        config::with_data_dir(dir.path(), || {
            config::write_library(
                &Library {
                    favorites: vec!["gog:1".to_string()],
                    ..Library::default()
                },
                true,
            )
            .unwrap();
            let before = std::fs::read_to_string(dir.path().join("library.json")).unwrap();

            let err = import_profile(&out, ImportMode::Replace).expect_err("zły JSON");
            assert!(err.to_string().contains("library.json"), "błąd: {err}");

            let after = std::fs::read_to_string(dir.path().join("library.json")).unwrap();
            assert_eq!(before, after, "uszkodzony profil nie może nic zapisać");
        });
    }

    #[test]
    fn import_do_pustej_biblioteki_ustawia_flage_naprawy() {
        let dir = TempDir::new("pusta");
        let out = dir.path().join("profil.flprofile");
        let manifest = manifest_bytes();
        let library = serde_json::to_vec(&serde_json::json!({
            "custom_games": [
                { "id": "custom:cccc", "name": "Zniknieta", "exe_path": "D:\\Nie\\ma.exe" },
                { "id": "custom:dddd", "name": "Bez sciezki", "exe_path": "" }
            ],
        }))
        .unwrap();
        build_zip(
            &out,
            &[
                ("manifest.json", &manifest),
                ("library.json", &library),
            ],
        );

        config::with_data_dir(dir.path(), || {
            let report = import_profile(&out, ImportMode::Merge).expect("import");
            assert_eq!(report.added, 2);
            assert_eq!(report.needs_repair, 1);
            let saved = std::fs::read_to_string(dir.path().join("library.json")).unwrap();
            // Pole nie może pojawiać się jako `null` — tylko gdy ustawione.
            assert!(saved.contains("\"needs_repair\": true"), "{saved}");
            assert!(!saved.contains("\"needs_repair\": null"), "{saved}");
            assert!(!saved.contains("needs_repair\": false"), "{saved}");
        });
    }

    #[test]
    fn import_z_inna_wersja_manifestu_jest_odrzucany() {
        let dir = TempDir::new("wersja");
        let out = dir.path().join("profil.flprofile");
        let manifest = serde_json::to_vec(&serde_json::json!({
            "format_version": 2,
            "app_version": "9.9.9",
            "exported_at_utc": "2026-12-10T00:00:00Z",
            "library_schema": 1,
            "includes_config": false,
            "asset_count": 0,
        }))
        .unwrap();
        let library = serde_json::to_vec(&serde_json::json!({ "favorites": [] })).unwrap();
        build_zip(
            &out,
            &[("manifest.json", &manifest), ("library.json", &library)],
        );

        let err = import_profile(&out, ImportMode::Merge).expect_err("zła wersja");
        assert!(err.to_string().contains("wersja"), "błąd: {err}");
    }

    #[test]
    fn roundtrip_drzewa_grafik_odtwarza_pliki_bajt_w_bajt() {
        let dir = TempDir::new("art-tree");
        let source = dir.path().join("data");
        let target = dir.path().join("data2");
        let out = export_path(dir.path());

        config::with_data_dir(&source, || {
            seed_library(&source);
            let art = source.join("covers").join("steam").join("730");
            std::fs::create_dir_all(&art).unwrap();
            std::fs::write(art.join("icon.png"), PNG).unwrap();
            std::fs::write(art.join("grid.jpg"), b"jpg-bajty").unwrap();
            // Nie pakujemy placeholdera ani plików tymczasowych.
            std::fs::write(art.join("placeholder.svg"), b"<svg/>").unwrap();
            std::fs::write(art.join("grid.999.tmp"), b"tmp").unwrap();

            export_profile(&out).expect("eksport profilu");

            let names = zip_names(&out);
            assert!(
                names.contains(&"assets/art/steam/730/icon.png".to_string()),
                "{names:?}"
            );
            assert!(
                names.contains(&"assets/art/steam/730/grid.jpg".to_string()),
                "{names:?}"
            );
            assert!(!names.iter().any(|n| n.ends_with("placeholder.svg")));
            assert!(!names.iter().any(|n| n.ends_with(".tmp")));
        });

        config::with_data_dir(&target, || {
            std::fs::create_dir_all(&target).unwrap();
            let report = import_profile(&out, ImportMode::Merge).expect("import profilu");
            assert!(report.assets_restored >= 2, "drzewo grafik musi się odtworzyć");

            let restored = target.join("covers").join("steam").join("730");
            assert_eq!(std::fs::read(restored.join("icon.png")).unwrap(), PNG);
            assert_eq!(
                std::fs::read(restored.join("grid.jpg")).unwrap(),
                b"jpg-bajty"
            );
            assert!(!restored.join("placeholder.svg").exists());
        });
    }

    #[test]
    fn import_odrzuca_wyjscie_poza_katalog_grafiki() {
        let dir = TempDir::new("art-slip");
        let out = dir.path().join("art-slip.flprofile");
        let manifest = manifest_bytes();
        let library = serde_json::to_vec(&serde_json::json!({ "favorites": [] })).unwrap();

        // `..` w segmencie platformy lub id — odrzucone przez walidację nazwy.
        for bad in ["assets/art/../x/y.png", "assets/art/steam/../y.png"] {
            build_zip(
                &out,
                &[
                    ("manifest.json", &manifest),
                    ("library.json", &library),
                    (bad, PNG),
                ],
            );
            let err = import_profile(&out, ImportMode::Merge)
                .expect_err("wyjście poza katalog grafiki musi być odrzucone");
            assert!(
                err.to_string().contains("niebezpieczną")
                    || err.to_string().contains("dozwolony"),
                "nieoczekiwany błąd: {err}"
            );
        }

        // Zbyt głębokie zagnieżdżenie — spoza whitelisty (format jest 3-poziomowy).
        build_zip(
            &out,
            &[
                ("manifest.json", &manifest),
                ("library.json", &library),
                ("assets/art/steam/730/sub/icon.png", PNG),
            ],
        );
        let err = import_profile(&out, ImportMode::Merge).expect_err("zbyt głęboko");
        assert!(err.to_string().contains("dozwolony"), "błąd: {err}");
    }
}
