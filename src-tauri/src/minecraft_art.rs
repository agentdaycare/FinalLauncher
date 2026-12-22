//! Oficjalne grafiki Minecrafta (Java i Bedrock) z CDN Mojang.
//!
//! Obrazy pochodzą z `https://launchercontent.mojang.com/v2/images/` i mają
//! rozmiar 772×350 (poziomy key art launchera). Serwer deklaruje
//! `Content-Type: image/png`, a bajty są JPEG — walidacja treści w
//! `artwork::download_to` rozpoznaje format po magic bytes.

use crate::artwork::{download_to, ArtKind};
use std::path::{Path, PathBuf};

/// Oficjalny key art Minecraft: Java Edition.
const JAVA_URL: &str = "https://launchercontent.mojang.com/v2/images/MinecraftFallDropCampaignKeyArtMinecraftLauncher772x350.png";
/// Oficjalny key art Minecraft for Windows (Bedrock).
const BEDROCK_URL: &str = "https://launchercontent.mojang.com/v2/images/MinecraftDeepFreezeLauncher772x350.png";

/// Zwraca oficjalny URL grafiki dla `id` i `kind` (czysta funkcja).
///
/// `id` porównywane po `trim()` i małych literach: `"minecraft:java"` →
/// key art Java, `"minecraft:bedrock"` → key art Bedrock. `Icon`/`Logo`,
/// nieznane id i puste id → `None`.
pub fn url_for(id: &str, kind: ArtKind) -> Option<&'static str> {
    match kind {
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
        ArtKind::Icon | ArtKind::Logo => return None,
    }
    let key = id.trim().to_lowercase();
    match key.as_str() {
        "minecraft:java" => Some(JAVA_URL),
        "minecraft:bedrock" => Some(BEDROCK_URL),
        _ => None,
    }
}

/// Pobiera oficjalną grafikę Minecrafta dla `id` i `kind` do `dir`.
///
/// `Icon`/`Logo` i nieznane id → `None` bez sieci. Błąd pobrania → `None`.
pub async fn resolve(id: &str, kind: ArtKind, dir: &Path) -> Option<PathBuf> {
    let url = url_for(id, kind)?;
    download_to(dir, kind, url).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn java_i_bedrock_dla_grid_hero_header() {
        for kind in [ArtKind::Grid, ArtKind::Hero, ArtKind::Header] {
            assert_eq!(
                url_for("minecraft:java", kind),
                Some("https://launchercontent.mojang.com/v2/images/MinecraftFallDropCampaignKeyArtMinecraftLauncher772x350.png")
            );
            assert_eq!(
                url_for("minecraft:bedrock", kind),
                Some("https://launchercontent.mojang.com/v2/images/MinecraftDeepFreezeLauncher772x350.png")
            );
        }
    }

    #[test]
    fn icon_i_logo_zwracaja_none() {
        assert!(url_for("minecraft:java", ArtKind::Icon).is_none());
        assert!(url_for("minecraft:java", ArtKind::Logo).is_none());
        assert!(url_for("minecraft:bedrock", ArtKind::Icon).is_none());
        assert!(url_for("minecraft:bedrock", ArtKind::Logo).is_none());
    }

    #[test]
    fn nieznane_id_zwraca_none() {
        assert!(url_for("minecraft:dungeons", ArtKind::Grid).is_none());
        assert!(url_for("steam:12345", ArtKind::Grid).is_none());
        assert!(url_for("", ArtKind::Grid).is_none());
        assert!(url_for("   ", ArtKind::Grid).is_none());
    }

    #[test]
    fn id_wielkie_litery_i_spacje() {
        assert_eq!(
            url_for("  MINECRAFT:JAVA  ", ArtKind::Grid),
            url_for("minecraft:java", ArtKind::Grid)
        );
        assert_eq!(
            url_for("\tMinecraft:Bedrock ", ArtKind::Header),
            url_for("minecraft:bedrock", ArtKind::Header)
        );
        assert!(url_for("  Minecraft:Java", ArtKind::Grid).is_some());
        assert!(url_for(" MINECRAFT:BEDROCK ", ArtKind::Hero).is_some());
    }

    #[test]
    fn resolve_icon_i_logo_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_minecraft_art_test");
        tauri::async_runtime::block_on(async {
            assert!(resolve("minecraft:java", ArtKind::Icon, &dir).await.is_none());
            assert!(resolve("minecraft:bedrock", ArtKind::Logo, &dir).await.is_none());
            assert!(resolve("minecraft:dungeons", ArtKind::Grid, &dir).await.is_none());
        });
    }
}
