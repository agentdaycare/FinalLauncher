//! Oficjalne grafiki gier Battle.net z CDN Blizzarda (bez klucza API).
//!
//! Tabela mapuje wewnętrzne identyfikatory produktów (`battlenet:<uid>`) na
//! publiczne adresy grafik poziomych (16:9 / wide) hostowane na
//! `blz-contentstack-images.akamaized.net` i `catalog.blzstatic.com`.

use crate::artwork::ArtKind;
use std::path::{Path, PathBuf};

/// Tabela: klucz (małe litery, bez prefiksu `battlenet:`) → oficjalny URL CDN.
const ART_TABLE: &[(&str, &str)] = &[
    (
        "gryphon",
        "https://blz-contentstack-images.akamaized.net/v3/assets/blt7dfe5c83c8dfe10f/blt0f85a3228e69b288/6268744a88d84e24b5018dc5/Header-bg-2600.jpg",
    ),
    (
        "gry",
        "https://blz-contentstack-images.akamaized.net/v3/assets/blt7dfe5c83c8dfe10f/blt0f85a3228e69b288/6268744a88d84e24b5018dc5/Header-bg-2600.jpg",
    ),
    (
        "wow",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt80af93933ab07df3/68b8bf2d804a9776216cd63e/Midnight_keyart.png",
    ),
    (
        "world_of_warcraft",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt80af93933ab07df3/68b8bf2d804a9776216cd63e/Midnight_keyart.png",
    ),
    (
        "wowc",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt6a80c8e7260f84f2/690d2219b415dd246153245b/BCC.png",
    ),
    (
        "wowf",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt1d58537e928b17c5/6ae2c99668c747dd1b4f558b/WoW_Forever_AnimatedTrailerSupportAssets_BnetShop_1920x1080.png",
    ),
    (
        "d3",
        "https://catalog.blzstatic.com/f96/8d92f4d8bd316d3787f02d8a86935d6a-Store_Product_960x540_D3.jpg",
    ),
    (
        "diablo_iii",
        "https://catalog.blzstatic.com/f96/8d92f4d8bd316d3787f02d8a86935d6a-Store_Product_960x540_D3.jpg",
    ),
    (
        "diablo3",
        "https://catalog.blzstatic.com/f96/8d92f4d8bd316d3787f02d8a86935d6a-Store_Product_960x540_D3.jpg",
    ),
    (
        "s2",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt4b6d6857f147a6de/61254804841f180993fedb61/6885-32192.png",
    ),
    (
        "starcraft_ii",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt4b6d6857f147a6de/61254804841f180993fedb61/6885-32192.png",
    ),
    (
        "s1",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt03d69a4563a6ae63/6a34b50f799ece2cb2da248c/9458-28298.jpg",
    ),
    (
        "starcraft_remastered",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt03d69a4563a6ae63/6a34b50f799ece2cb2da248c/9458-28298.jpg",
    ),
    (
        "wtcg",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt5a3d84e1d0b2bbcf/662aea9f842cecfd4fd95327/HS_Key_Art_SG2.png",
    ),
    (
        "hearthstone",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt5a3d84e1d0b2bbcf/662aea9f842cecfd4fd95327/HS_Key_Art_SG2.png",
    ),
    (
        "hs_beta",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt5a3d84e1d0b2bbcf/662aea9f842cecfd4fd95327/HS_Key_Art_SG2.png",
    ),
    (
        "hsb",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt5a3d84e1d0b2bbcf/662aea9f842cecfd4fd95327/HS_Key_Art_SG2.png",
    ),
    (
        "hero",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt73de967d17ca81ca/67db7dea931b380b4c76239a/Hanamura_Loading_Screen7.png",
    ),
    (
        "heroes",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt73de967d17ca81ca/67db7dea931b380b4c76239a/Hanamura_Loading_Screen7.png",
    ),
    (
        "heroes_of_the_storm",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt73de967d17ca81ca/67db7dea931b380b4c76239a/Hanamura_Loading_Screen7.png",
    ),
    (
        "w3",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt66c211421d2c5495/6a7e66d8dee8846a67cba6fa/WC_Rebirth_Announce_BnetShop_ComparsionCard_Reforged_1920x1080.png",
    ),
    (
        "warcraft_iii",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt66c211421d2c5495/6a7e66d8dee8846a67cba6fa/WC_Rebirth_Announce_BnetShop_ComparsionCard_Reforged_1920x1080.png",
    ),
    (
        "vipr",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltd11d425fcbbe3c46/63eecbbd1e040260dfbede83/BO4_(2).png",
    ),
    (
        "odin",
        "https://catalog.blzstatic.com/ffe/5e9926e8de75095fa953b8e71aea966c-_Kronos-Bnet_Game-Card_Feature_3A_Standard-960x540.jpg",
    ),
    (
        "lazr",
        "https://catalog.blzstatic.com/7f/ec4770b465f107f24f9a46a66d163ab9-Lazarus-Bnet_Placeholder-Card_PDG-960x540-For_20200331.jpg",
    ),
    (
        "zeus",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt3e4e126b8153648b/63eeca6b998e686b2e53b748/CW-keyArt-thumb.jpg",
    ),
    (
        "fore",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltff4d6ec7afd2e49a/63f695ff583a5b674fbcde69/CODVG_Reveal_Ultimate_Keyart_Textless-Bnet-Launcher_Content_UI_(Phoenix)-1920x1080_01a_FINAL.jpg",
    ),
    (
        "auks",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltd31831eda9199937/62abc0df5cbe472513c0ce59/Cortez_Base_Game-Bnet_Game-Card_Feature-960x540.jpg",
    ),
    (
        "pnta",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltd6fa384b60ff3fbd/64cc2fe367e57a3aa2cec653/Jupiter_Coming_Soon-Bnet_Game-Content_UI_(Phoenix)-EN-1920x1080_textless.jpg",
    ),
    (
        "wlby",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt861e34883e31a113/63eec7f166192b60e0205205/CB4_Launch_Keyart_CTA_02-Bnet-Launcher_Launcher_2.0-1920x1080_textless.jpg",
    ),
    (
        "rtro",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltc2737ca8175c8330/620d7693f2a06e30446fa9c7/BCO_PR_Shop_Assets_prod-thumb_TS01.jpg",
    ),
    (
        "anbs",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltcd126fd51eb09be1/6a21ee1fc451656b3d6841b5/DI_Art_Warlock-Login_illustration_(all_classes)-Illustration_(2).png",
    ),
    (
        "fen",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt8de255bf153ad1e2/63d0275cd791066264c678f4/en_D4_pre-purchase_blog_1920x1080_Primary_TS01.jpg",
    ),
    (
        "fenris",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt8de255bf153ad1e2/63d0275cd791066264c678f4/en_D4_pre-purchase_blog_1920x1080_Primary_TS01.jpg",
    ),
    (
        "d4",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt8de255bf153ad1e2/63d0275cd791066264c678f4/en_D4_pre-purchase_blog_1920x1080_Primary_TS01.jpg",
    ),
    (
        "d1",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltf183b52d38f5d94e/65a089802357a8ed25a05da1/blizzard_diablo_launch_desktop_shopproductasset_bchbnet_stat_enus_1920x1080_EE01.png",
    ),
    (
        "drtl",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltf183b52d38f5d94e/65a089802357a8ed25a05da1/blizzard_diablo_launch_desktop_shopproductasset_bchbnet_stat_enus_1920x1080_EE01.png",
    ),
    (
        "w1",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt20214ec16801085a/65a07418cd72b186912c1fac/blizzard_warcraft1_launch_desktop_shopproductasset_bchbnet_stat_enus_1920x1080_EE01.png",
    ),
    (
        "w2",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt45a874eacd7a27e4/65a08bf2db6bb9361a1fbc63/blizzard_warcraft2_launch_desktop_shopproductasset_bchbnet_stat_enus_1920x1080_EE01.png",
    ),
    (
        "w1r",
        "https://catalog.blzstatic.com/7d/405b3c58ecc70c495dcf4b333cdd9e01-WC01_keyArt_finalcopy.png",
    ),
    (
        "w2r",
        "https://catalog.blzstatic.com/7d/924e7c287781c84865b662d20029680c-WC02_KeyArt_finalcopyV2.png",
    ),
    (
        "aris",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/bltc5face49eea05c7e/67ca48cb4b61d73198918ba6/shop_product_feature_card_aries_standard.webp",
    ),
    (
        "scor",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt82dbffc2b51e8aa1/67a562cc7113284f3b17ff7d/phx_notification_browsing_card_scorpio_announce.webp",
    ),
    (
        "ark",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blt4a061067c30285dc/6837812aedfd13b46a16c38b/shop_asset_gallery_card_arkansas_wishlist.webp",
    ),
    (
        "aqua",
        "https://blz-contentstack-images.akamaized.net/v3/assets/bltf408a0557f4e4998/blte982469df0746ee4/672ea9f71dee4754a60cde05/shop_product_edition_card_avowed_standard.jpg",
    ),
];

/// Klucz normalizujący: `id` bez prefiksu `battlenet:` (case-insensitive), małymi literami.
fn normalize_id(id: &str) -> String {
    let trimmed = id.trim();
    let lower = trimmed.to_ascii_lowercase();
    match lower.strip_prefix("battlenet:") {
        Some(rest) => rest.to_string(),
        None => lower,
    }
}

/// Zwraca oficjalny URL key artu dla identyfikatora Battle.net (czysta funkcja).
pub fn key_art_url(id: &str) -> Option<&'static str> {
    let key = normalize_id(id);
    if key.is_empty() {
        return None;
    }
    ART_TABLE
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, url)| *url)
}

/// Fallback dopasowania po nazwie (lowercase) dla tytułów, których `id`
/// nie ma w tabeli lub jest inny niż oczekiwany.
fn id_from_name(name: &str) -> Option<&'static str> {
    let lower = name.trim().to_ascii_lowercase();
    match lower.as_str() {
        "warcraft rumble" | "warcraft® rumble" => Some("gryphon"),
        "world of warcraft" => Some("wow"),
        "hearthstone" | "hearthstone®" => Some("wtcg"),
        "heroes of the storm" | "heroes of the storm®" => Some("hero"),
        "diablo iii" | "diablo 3" => Some("d3"),
        "diablo iv" | "diablo 4" => Some("fenris"),
        "diablo ii: resurrected" => Some("d1"),
        "starcraft ii" | "starcraft® ii" => Some("s2"),
        "starcraft remastered" => Some("s1"),
        "warcraft iii: reforged" | "warcraft iii" => Some("w3"),
        "warcraft: orcs & humans" => Some("w1"),
        "warcraft ii: tides of darkness" => Some("w2"),
        "call of duty: black ops 4" => Some("vipr"),
        "call of duty: modern warfare" => Some("zeus"),
        "call of duty: vanguard" => Some("fore"),
        "call of duty: black ops cold war" => Some("wlby"),
        _ => None,
    }
}

/// Pobiera oficjalną grafikę Battle.net dla `id` (z fallbackiem po `name`).
/// Obsługuje tylko rodzaje `Grid`, `Hero`, `Header`; dla `Icon`/`Logo` → `None`.
pub async fn resolve(
    id: &str,
    name: &str,
    kind: ArtKind,
    dir: &Path,
) -> Option<PathBuf> {
    match kind {
        ArtKind::Grid | ArtKind::Hero | ArtKind::Header => {}
        ArtKind::Icon | ArtKind::Logo => return None,
    }
    let url = key_art_url(id)
        .or_else(|| id_from_name(name).and_then(key_art_url))?;
    crate::artwork::download_to(dir, kind, url).await.ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gryphon_id_daje_warcraft_rumble() {
        let url = key_art_url("battlenet:gryphon").expect("gryphon ma URL");
        assert!(url.contains("Header-bg-2600.jpg"));
        assert!(url.starts_with("https://blz-contentstack-images.akamaized.net/"));
    }

    #[test]
    fn prefiks_battlenet_jest_case_insensitive() {
        let a = key_art_url("battlenet:gryphon");
        let b = key_art_url("BattleNet:GRYPHON");
        let c = key_art_url("  BATTLENET:Gryphon  ");
        assert_eq!(a, b);
        assert_eq!(a, c);
        assert!(a.is_some());
    }

    #[test]
    fn aliasy_znanych_gier() {
        let fenris = key_art_url("battlenet:fenris").expect("fenris");
        assert_eq!(fenris, key_art_url("battlenet:d4").unwrap());
        assert!(fenris.contains("D4_pre-purchase_blog"));

        let wow = key_art_url("battlenet:WoW").expect("wow");
        assert!(wow.contains("Midnight_keyart.png"));
        assert_eq!(wow, key_art_url("battlenet:world_of_warcraft").unwrap());

        let hs = key_art_url("battlenet:WTCG").expect("wtcg");
        assert!(hs.contains("HS_Key_Art_SG2.png"));
        assert_eq!(hs, key_art_url("battlenet:hearthstone").unwrap());
        assert_eq!(hs, key_art_url("battlenet:hsb").unwrap());
        assert_eq!(hs, key_art_url("battlenet:hs_beta").unwrap());

        assert!(key_art_url("battlenet:d3").unwrap().contains("Store_Product_960x540_D3.jpg"));
        assert!(key_art_url("battlenet:s2").unwrap().contains("6885-32192.png"));
        assert!(key_art_url("battlenet:hero").unwrap().contains("Hanamura_Loading_Screen7.png"));
        assert!(key_art_url("battlenet:odin").unwrap().contains("Kronos-Bnet_Game-Card"));
        assert!(key_art_url("battlenet:aqua").unwrap().contains("avowed_standard.jpg"));
    }

    #[test]
    fn nieznany_uid_daje_none() {
        assert!(key_art_url("battlenet:nieistniejacy_uid").is_none());
        assert!(key_art_url("").is_none());
        assert!(key_art_url("battlenet:").is_none());
        assert!(key_art_url("steam:12345").is_none());
    }

    #[test]
    fn klucze_i_url_e_w_porzadku() {
        assert_eq!(ART_TABLE.len(), 45);
        for (key, url) in ART_TABLE {
            assert!(!key.contains("battlenet:"), "klucz z prefiksem: {key}");
            assert_eq!(*key, key.to_ascii_lowercase(), "klucz nie mały: {key}");
            assert!(url.starts_with("https://"), "brak https: {url}");
            assert!(url.contains("blz-contentstack-images.akamaized.net")
                || url.contains("catalog.blzstatic.com"), "obcy host: {url}");
            assert_eq!(key_art_url(key), Some(*url));
            assert_eq!(key_art_url(&format!("battlenet:{key}")), Some(*url));
        }
    }

    #[test]
    fn resolve_icon_i_logo_zwraca_none_bez_sieci() {
        let dir = std::env::temp_dir().join("fl_battlenet_art_test");
        tauri::async_runtime::block_on(async {
            assert!(
                resolve("battlenet:gryphon", "Warcraft Rumble", ArtKind::Icon, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("battlenet:gryphon", "Warcraft Rumble", ArtKind::Logo, &dir)
                    .await
                    .is_none()
            );
            assert!(
                resolve("battlenet:nieznany", "Nieznana Gra", ArtKind::Grid, &dir)
                    .await
                    .is_none()
            );
        });
    }

    #[test]
    fn fallback_po_nazwie() {
        let via_name = id_from_name("Warcraft Rumble").and_then(key_art_url);
        assert_eq!(via_name, key_art_url("battlenet:gryphon"));
        assert!(id_from_name("Zupełnie inna gra").is_none());
    }
}
