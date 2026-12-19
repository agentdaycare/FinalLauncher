//! Typy danych współdzielone między backendem a frontendem (serde).

use serde::{Deserialize, Serialize};

/// Platforma / launcher, z którego pochodzi gra.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Steam,
    Epic,
    Gog,
    Ea,
    Ubisoft,
    /// Battle.net / Blizzard (klient `Battle.net.exe`).
    Battlenet,
    /// Xbox PC App (AppX/MSIX — brak zwykłej ścieżki `.exe`).
    Xbox,
    Amazon,
    Rockstar,
    Itch,
    Riot,
    /// HoYoPlay (Genshin / Star Rail / ZZZ).
    Hoyoplay,
    Wargaming,
    Paradox,
    Minecraft,
    Roblox,
    Other,
}

/// Zainstalowana gra.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Game {
    /// Identyfikator gry na platformie (np. Steam `appid`).
    pub id: String,
    /// Wyświetlana nazwa gry.
    pub name: String,
    /// Platforma, z której gra pochodzi.
    pub platform: Platform,
    /// Katalog instalacji, jeśli udało się go ustalić.
    pub install_dir: Option<String>,
    /// Cel uruchomienia (URI protokołu launcherów).
    pub launch_target: String,
    /// Ostatni właściciel (Steam ID64), jeśli znany.
    pub last_owner: Option<String>,
    /// Ścieżka do głównego pliku .exe gry, jeśli ustalona.
    pub exe_path: Option<String>,
    /// Ścieżka do własnej okładki gry (plik na dysku, nie URL), jeśli ustawiona.
    #[serde(default)]
    pub cover: Option<String>,
}

impl Platform {
    /// Klucz tekstowy platformy (`"steam"`, `"epic"`…), zgodny z serializacją
    /// JSON (`rename_all = "lowercase"`). Używany m.in. w kluczach okładek.
    pub fn key(&self) -> &'static str {
        match self {
            Platform::Steam => "steam",
            Platform::Epic => "epic",
            Platform::Gog => "gog",
            Platform::Ea => "ea",
            Platform::Ubisoft => "ubisoft",
            Platform::Battlenet => "battlenet",
            Platform::Xbox => "xbox",
            Platform::Amazon => "amazon",
            Platform::Rockstar => "rockstar",
            Platform::Itch => "itch",
            Platform::Riot => "riot",
            Platform::Hoyoplay => "hoyoplay",
            Platform::Wargaming => "wargaming",
            Platform::Paradox => "paradox",
            Platform::Minecraft => "minecraft",
            Platform::Roblox => "roblox",
            Platform::Other => "other",
        }
    }

    /// Odwrotność `key()`: klucz tekstowy → wariant. `None` dla nieznanego
    /// klucza (np. nowej platformy dodanej tylko w configu legacy).
    pub fn from_key(key: &str) -> Option<Platform> {
        let key = key.trim().to_lowercase();
        Some(match key.as_str() {
            "steam" => Platform::Steam,
            "epic" => Platform::Epic,
            "gog" => Platform::Gog,
            "ea" => Platform::Ea,
            "ubisoft" => Platform::Ubisoft,
            "battlenet" => Platform::Battlenet,
            "xbox" => Platform::Xbox,
            "amazon" => Platform::Amazon,
            "rockstar" => Platform::Rockstar,
            "itch" => Platform::Itch,
            "riot" => Platform::Riot,
            "hoyoplay" => Platform::Hoyoplay,
            "wargaming" => Platform::Wargaming,
            "paradox" => Platform::Paradox,
            "minecraft" => Platform::Minecraft,
            "roblox" => Platform::Roblox,
            "other" => Platform::Other,
            _ => return None,
        })
    }
}

/// Stan wykrytego launchera — wynik komendy `list_launchers`.
///
/// `exe` zawiera cel uruchomienia: dla zwykłych klientów jest to ścieżka do
/// pliku `.exe`, a dla aplikacji AppX/MSIX (Xbox, awaryjnie Minecraft) prefiks
/// `shell:AppsFolder\` + AUMID (np. `shell:AppsFolder\Microsoft.GamingApp_8wekyb3d8bbwe!Microsoft.XboxApp`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherStatus {
    /// Klucz platformy (`Platform::key`), np. `"steam"`.
    pub id: String,
    /// Nazwa wyświetlana, np. `"Steam"`.
    pub name: String,
    /// Czy launcher jest zainstalowany (istnieje plik lub katalog AppX).
    pub installed: bool,
    /// Cel uruchomienia, `None` gdy launcher nie jest zainstalowany.
    pub exe: Option<String>,
}

/// Konto Steam odczytane z `loginusers.vdf`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SteamAccount {
    pub steam_id64: String,
    pub account_name: String,
    pub persona_name: String,
    pub most_recent: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `key()` i `from_key()` muszą być wzajemnie odwrotne, a klucz zgodny
    /// z serializacją JSON (`rename_all = "lowercase"`).
    #[test]
    fn platform_key_round_trip() {
        let all = [
            Platform::Steam,
            Platform::Epic,
            Platform::Gog,
            Platform::Ea,
            Platform::Ubisoft,
            Platform::Battlenet,
            Platform::Xbox,
            Platform::Amazon,
            Platform::Rockstar,
            Platform::Itch,
            Platform::Riot,
            Platform::Hoyoplay,
            Platform::Wargaming,
            Platform::Paradox,
            Platform::Minecraft,
            Platform::Roblox,
            Platform::Other,
        ];
        for platform in all {
            let key = platform.key();
            assert_eq!(Platform::from_key(key), Some(platform), "klucz {key}");
            let json = serde_json::to_string(&platform).unwrap();
            assert_eq!(json, format!("\"{key}\""));
        }
        assert_eq!(Platform::from_key("nieznana"), None);
        // Spacje i wielkość liter w danych legacy nie mogą przeszkadzać.
        assert_eq!(
            Platform::from_key("  BattleNet "),
            Some(Platform::Battlenet)
        );
    }
}
