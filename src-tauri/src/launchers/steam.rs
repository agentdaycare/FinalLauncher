//! Wykrywanie i skanowanie instalacji Steam.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex as Mutex, OnceLock};

use winreg::enums::*;
use winreg::RegKey;

use crate::models::{Game, Platform};

/// Wartość w drzewie VDF: ciąg tekstowy albo zagnieżdżony obiekt.
#[derive(Debug)]
pub(crate) enum Vdf {
    Text(String),
    Map(Vec<(String, Vdf)>),
}

/// Minimalny parser VDF: pary `"klucz" "wartość"` i bloki `{ ... }`.
///
/// Wystarcza do `libraryfolders.vdf` (format stary i nowy) oraz
/// `appmanifest_*.acf`. Celowo bez zewnętrznych crate'ów (keyvalues itp.).
/// Maksymalne zagnieżdżenie bloków VDF; głębsze pliki są odrzucane.
pub(crate) const MAX_VDF_DEPTH: usize = 16;

pub(crate) struct VdfParser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
    depth: usize,
    too_deep: bool,
}

impl<'a> VdfParser<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            chars: text.chars().peekable(),
            depth: 0,
            too_deep: false,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&c) = self.chars.peek() {
            if c.is_whitespace() {
                self.chars.next();
            } else {
                break;
            }
        }
    }

    /// Czyta napis w cudzysłowie, rozwijając wyłącznie `\\` i `\"`.
    ///
    /// Nieznane sekwencje zostają literałami (backslash + znak), więc ścieżki
    /// Windows w rodzaju `D:\Games` przechodzą bez zmian.
    fn read_string(&mut self) -> Option<String> {
        self.skip_ws();
        if self.chars.peek() != Some(&'"') {
            return None;
        }
        self.chars.next();
        let mut out = String::new();
        let mut escaped = false;
        for ch in self.chars.by_ref() {
            if escaped {
                if ch != '"' && ch != '\\' {
                    out.push('\\');
                }
                out.push(ch);
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                return Some(out);
            } else {
                out.push(ch);
            }
        }
        if escaped {
            out.push('\\');
        }
        Some(out)
    }

    /// Parsuje cały dokument; `None`, gdy przekroczono limit zagnieżdżenia.
    pub(crate) fn parse(&mut self) -> Option<Vec<(String, Vdf)>> {
        let items = self.parse_object();
        (!self.too_deep).then_some(items)
    }

    /// Parsuje zawartość bloku `{ ... }` (po skonsumowaniu otwierającego `{`).
    ///
    /// Przy przekroczeniu [`MAX_VDF_DEPTH`] ustawia `too_deep` i przerywa
    /// parsowanie — bez paniki i bez dalszej rekurencji.
    pub(crate) fn parse_object(&mut self) -> Vec<(String, Vdf)> {
        if self.depth >= MAX_VDF_DEPTH {
            self.too_deep = true;
            return Vec::new();
        }
        self.depth += 1;
        let mut items = Vec::new();
        loop {
            if self.too_deep {
                break;
            }
            self.skip_ws();
            match self.chars.peek() {
                Some('}') => {
                    self.chars.next();
                    break;
                }
                Some('"') => {
                    let key = self.read_string().unwrap_or_default();
                    self.skip_ws();
                    match self.chars.peek() {
                        Some('{') => {
                            self.chars.next();
                            items.push((key, Vdf::Map(self.parse_object())));
                        }
                        Some('"') => {
                            let value = self.read_string().unwrap_or_default();
                            items.push((key, Vdf::Text(value)));
                        }
                        _ => { /* nieoczekiwany token — pomiń */ }
                    }
                }
                Some(_) => {
                    self.chars.next();
                }
                None => break,
            }
        }
        self.depth -= 1;
        items
    }
}

/// Wyszukuje tekstową wartość klucza w obiekcie VDF.
pub(crate) fn vdf_get<'a>(items: &'a [(String, Vdf)], key: &str) -> Option<&'a str> {
    items
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| match v {
            Vdf::Text(s) => Some(s.as_str()),
            Vdf::Map(_) => None,
        })
}

/// Wyszukuje zagnieżdżony blok (obiekt) po kluczu w obiekcie VDF.
pub(crate) fn vdf_get_map<'a>(
    items: &'a [(String, Vdf)],
    key: &str,
) -> Option<&'a [(String, Vdf)]> {
    items
        .iter()
        .find(|(k, _)| k == key)
        .and_then(|(_, v)| match v {
            Vdf::Map(m) => Some(m.as_slice()),
            Vdf::Text(_) => None,
        })
}

/// Kandydat z rejestru `HKCU\Software\Valve\Steam` → `SteamPath`.
fn reg_hkcu_steam_path() -> Option<PathBuf> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(r"Software\Valve\Steam").ok()?;
    let value: String = key.get_value("SteamPath").ok()?;
    let path = PathBuf::from(value.trim());
    (!path.as_os_str().is_empty()).then_some(path)
}

/// Kandydaci z rejestru HKLM (widok 32-bitowy i 64-bitowy) → `InstallPath`.
fn reg_hklm_install_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
    for subkey in [r"SOFTWARE\WOW6432Node\Valve\Steam", r"SOFTWARE\Valve\Steam"] {
        if let Ok(key) = hklm.open_subkey(subkey) {
            if let Ok(value) = key.get_value::<String, _>("InstallPath") {
                let path = PathBuf::from(value.trim());
                if !path.as_os_str().is_empty() {
                    out.push(path);
                }
            }
        }
    }
    out
}

/// Ścieżki fallback: katalogi programów + dyski C:–H: (`Steam`, `SteamLibrary`, `Games\Steam`).
fn fallback_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(pf) = std::env::var("ProgramFiles(x86)") {
        out.push(PathBuf::from(pf).join("Steam"));
    }
    if let Ok(pf) = std::env::var("ProgramFiles") {
        out.push(PathBuf::from(pf).join("Steam"));
    }
    for drive in ['C', 'D', 'E', 'F', 'G', 'H'] {
        let root = format!("{drive}:\\");
        out.push(PathBuf::from(&root).join("Steam"));
        out.push(PathBuf::from(&root).join("SteamLibrary"));
        out.push(PathBuf::from(&root).join("Games").join("Steam"));
    }
    out
}

/// Walidacja kandydata: katalog `<p>\steamapps` musi istnieć.
fn has_steamapps(path: &Path) -> bool {
    path.join("steamapps").is_dir()
}

/// AppID narzędzi i runtime'ów Steam, które nie są grami.
const STEAM_TOOL_APPIDS: &[&str] = &["228980", "1493710", "1628350", "1070560", "1007"];

/// Fragmenty nazw (lowercase), po których odrzucamy wpisy niebędące grami.
const STEAM_NAME_JUNK: &[&str] = &[
    "proton",
    "steam linux runtime",
    "steamworks",
    "redistributable",
    "dedicated server",
    "steamvr",
    "sdk",
    "steam controller",
    "soundtrack",
    "playtest",
];

/// Czy wpis z manifestu to narzędzie/runtime, a nie gra (po appid lub nazwie).
fn is_steam_junk(appid: &str, name: &str) -> bool {
    if STEAM_TOOL_APPIDS.contains(&appid) {
        return true;
    }
    let lower = name.to_lowercase();
    STEAM_NAME_JUNK.iter().any(|frag| lower.contains(frag))
}

/// Cache wyniku [`detect_steam_path`] (raz na życie procesu).
///
/// Lista kandydatów (HKCU + HKLM + zmienne środowiskowe + stałe dyski) jest
/// statyczna dla danej instalacji, więc budowanie jej i sprawdzanie `steamapps`
/// przy każdym wywołaniu to tylko powtarzalne I/O — wynik trzymamy w komórce.
/// `None` wewnątrz `Option` odróżnia „jeszcze nie policzono” od „Steam nie istnieje”.
///
/// Ograniczenie: instalacja/przeniesienie Steam w trakcie działania aplikacji nie
/// jest wykrywana. Rescan może wywołać [`clear_steam_path_cache`].
fn steam_path_cache() -> &'static Mutex<Option<Option<PathBuf>>> {
    static CELL: OnceLock<Mutex<Option<Option<PathBuf>>>> = OnceLock::new();
    CELL.get_or_init(|| Mutex::new(None))
}

/// Wykrywa ścieżkę instalacji Steam (rejestr → fallbacki). `None`, gdy brak Steam.
///
/// Wynik jest cache'owany (pierwsze trafienie wygrywa); kolejność kandydatów
/// pozostaje deterministyczna: HKCU, HKLM, `ProgramFiles*`, dyski C–H.
pub fn detect_steam_path() -> Option<PathBuf> {
    let mut guard = steam_path_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.is_none() {
        *guard = Some(detect_steam_path_uncached());
    }
    guard.clone().flatten()
}

/// Czyści cache ścieżki Steam, wymuszając ponowną detekcję przy następnym
/// wywołaniu [`detect_steam_path`] (np. po zainstalowaniu Steam bez restartu).
pub fn clear_steam_path_cache() {
    let mut guard = steam_path_cache()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = None;
}

/// Detekcja bez cache: rejestr → fallbacki, pierwszy kandydat z `steamapps`.
fn detect_steam_path_uncached() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = reg_hkcu_steam_path() {
        candidates.push(p);
    }
    candidates.extend(reg_hklm_install_paths());
    candidates.extend(fallback_paths());
    candidates.into_iter().find(|p| has_steamapps(p))
}

/// Klucz porównawczy katalogu biblioteki: lowercase, jednolite `\`, bez
/// końcowego separatora (z wyjątkiem korzenia dysku, np. `d:`).
///
/// Windows traktuje ścieżki bez wielkości liter, a Steam zapisuje je różnie
/// (`D:\SteamLibrary`, `D:/SteamLibrary\`), więc klucz musi być znormalizowany.
fn library_key(path: &Path) -> String {
    let mut key = path.to_string_lossy().replace('/', "\\").to_lowercase();
    while key.len() > 3 && key.ends_with('\\') {
        key.pop();
    }
    key
}

/// Dopisuje bibliotekę tylko raz, zachowując kolejność wejściową.
fn push_library(dirs: &mut Vec<PathBuf>, seen: &mut HashSet<String>, path: PathBuf) {
    if seen.insert(library_key(&path)) {
        dirs.push(path);
    }
}

/// Katalogi bibliotek Steam: główny + z `libraryfolders.vdf` (format stary i nowy).
///
/// Biblioteka główna jest zawsze pierwsza; duplikaty (także różniące się tylko
/// wielkością liter lub końcowym separatorem) są pomijane.
pub fn library_dirs(steam: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    push_library(&mut dirs, &mut seen, steam.to_path_buf());

    let vdf_path = steam.join("steamapps").join("libraryfolders.vdf");
    let Ok(text) = fs::read_to_string(&vdf_path) else {
        return dirs;
    };

    let Some(root) = VdfParser::new(&text).parse() else {
        return dirs;
    };
    let entries: &Vec<(String, Vdf)> = match root.iter().find(|(k, _)| k == "libraryfolders") {
        Some((_, Vdf::Map(m))) => m,
        _ => return dirs,
    };

    for (key, value) in entries.iter() {
        // Klucze numeryczne oznaczają biblioteki; pozostałe (statystyki) pomijamy.
        if key.parse::<u32>().is_err() {
            continue;
        }
        let path: Option<PathBuf> = match value {
            // Stary format: `"1"  "D:\\SteamLibrary"`.
            Vdf::Text(p) => Some(PathBuf::from(p.as_str())),
            // Nowy format: `"0"  { "path"  "D:\\SteamLibrary" ... }`.
            Vdf::Map(obj) => vdf_get(obj, "path").map(PathBuf::from),
        };
        if let Some(path) = path {
            if has_steamapps(&path) {
                push_library(&mut dirs, &mut seen, path);
            }
        }
    }

    dirs
}

/// Skanuje wszystkie biblioteki Steam w poszukiwaniu zainstalowanych gier.
///
/// Katalogi bibliotek są dodatkowo deduplikowane (ten sam katalog wskazany przez
/// `libraryfolders.vdf` więcej niż raz) i skanowane w kolejności z `library_dirs`.
pub fn scan_games(steam: &Path) -> Vec<Game> {
    let mut games = Vec::new();
    let mut scanned: HashSet<String> = HashSet::new();
    for lib in library_dirs(steam) {
        if !scanned.insert(library_key(&lib)) {
            continue;
        }
        let apps_dir = lib.join("steamapps");
        let Ok(entries) = fs::read_dir(&apps_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let file_name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if !file_name.starts_with("appmanifest_") || !file_name.ends_with(".acf") {
                continue;
            }
            if let Some(game) = parse_manifest(&path, &lib) {
                games.push(game);
            }
        }
    }
    games
}

/// Parsuje pojedynczy `appmanifest_*.acf` w obiekt `Game`.
fn parse_manifest(path: &Path, lib: &Path) -> Option<Game> {
    let text = fs::read_to_string(path).ok()?;
    let root = VdfParser::new(&text).parse()?;
    let app_state: &Vec<(String, Vdf)> = match root.iter().find(|(k, _)| k == "AppState") {
        Some((_, Vdf::Map(m))) => m,
        _ => return None,
    };

    let appid = vdf_get(app_state, "appid")?;
    let name = vdf_get(app_state, "name")?;
    if name.is_empty() || is_steam_junk(appid, name) {
        return None;
    }
    let install_dir_name = vdf_get(app_state, "installdir").unwrap_or("");
    let last_owner = vdf_get(app_state, "LastOwner");

    let install_dir: Option<PathBuf> = if install_dir_name.is_empty() {
        None
    } else {
        Some(lib.join("steamapps").join("common").join(install_dir_name))
    };
    let exe_path = install_dir.as_deref().and_then(super::find_main_exe);

    Some(Game {
        id: appid.to_string(),
        name: name.to_string(),
        platform: Platform::Steam,
        install_dir: install_dir.map(|p| p.to_string_lossy().into_owned()),
        launch_target: format!("steam://rungameid/{appid}"),
        last_owner: last_owner.map(|s| s.to_string()),
        exe_path,
        cover: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VDF: `"path"\t\t"D:\Games"` (pojedyncze backslashe, jak w starych plikach).
    #[test]
    fn read_string_keeps_windows_path_verbatim() {
        let mut parser = VdfParser::new("\"D:\\Games\"");
        assert_eq!(parser.read_string().as_deref(), Some("D:\\Games"));
    }

    /// VDF: `"a\"b"` → `a"b`.
    #[test]
    fn read_string_unescapes_quote() {
        let mut parser = VdfParser::new("\"a\\\"b\"");
        assert_eq!(parser.read_string().as_deref(), Some("a\"b"));
    }

    /// Nieznana sekwencja (`\n`) zostaje literałem, nie znakiem nowej linii.
    #[test]
    fn read_string_keeps_unknown_escape_literal() {
        let mut parser = VdfParser::new("\"a\\nb\"");
        assert_eq!(parser.read_string().as_deref(), Some("a\\nb"));
    }

    #[test]
    fn parse_accepts_nesting_within_limit() {
        let mut text = String::new();
        for _ in 0..(MAX_VDF_DEPTH - 1) {
            text.push_str("\"k\"\n{\n");
        }
        text.push_str("\"leaf\"\t\t\"v\"\n");
        for _ in 0..(MAX_VDF_DEPTH - 1) {
            text.push_str("}\n");
        }
        assert!(VdfParser::new(&text).parse().is_some());
    }

    #[test]
    fn parse_rejects_excessive_nesting_without_panic() {
        let mut text = String::new();
        for _ in 0..(MAX_VDF_DEPTH + 4) {
            text.push_str("\"k\"\n{\n");
        }
        assert!(VdfParser::new(&text).parse().is_none());
    }

    #[test]
    fn library_dirs_deduplicates_main_library() {
        let base = std::env::temp_dir().join(format!("fl_steam_dedup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let main = base.join("Steam");
        let second = base.join("SteamLibrary");
        fs::create_dir_all(main.join("steamapps")).expect("biblioteka główna");
        fs::create_dir_all(second.join("steamapps")).expect("druga biblioteka");

        let esc = |p: &Path| p.to_string_lossy().replace('\\', "\\\\");
        // "0" = biblioteka główna (duplikat), "1" = druga z końcowym separatorem,
        // "2" = główna wielkimi literami (duplikat po normalizacji).
        let vdf = format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\\\\\"\n\t}}\n\t\"2\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n",
            esc(&main),
            esc(&second),
            esc(&main).to_uppercase(),
        );
        fs::write(main.join("steamapps").join("libraryfolders.vdf"), vdf).expect("vdf");

        let dirs = library_dirs(&main);
        assert_eq!(dirs, vec![main.clone(), second.clone()]);

        let _ = fs::remove_dir_all(&base);
    }

    /// Cache zwraca ten sam wynik przy kolejnych wywołaniach, a `clear` wymusza
    /// ponowną detekcję bez zmiany rezultatu (instalacja na dysku się nie zmienia).
    #[test]
    fn detect_steam_path_cache_is_stable_and_clearable() {
        let first = detect_steam_path();
        assert_eq!(detect_steam_path(), first);
        clear_steam_path_cache();
        assert_eq!(detect_steam_path(), first);
    }
}
