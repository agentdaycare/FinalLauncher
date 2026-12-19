/** Oficjalne logotypy marek z Wikimedia Commons, lokalne SVG — aplikacja działa offline.
 *  Pełny kształt i kolor znaku, nie 24×24 monochrom: kwadratowy `viewBox` +
 *  `preserveAspectRatio`, więc `object-contain` pokazuje cały znak bez deformacji.
 *  Klucz = `LauncherStatus.id` z backendu (`Platform::key`). 14 z 16 launcherów ma plik;
 *  HoYoPlay i Wargaming mają na Commons/Wikipedii wyłącznie wersje fair-use (non-free),
 *  więc ich kafle zostają na fallbacku: ikona z `.exe`, potem pierwsza litera nazwy.
 *  `paradox` to nadal simple-icons (logo Paradox brak w wolnym zasobie).
 *  Źródła plików i licencje: `docs/DESIGN.md` (adnotacja 2026-11-22).
 *  Kolejność źródeł w kaflu: ten SVG → ikona z `.exe` (`launcher_icons_all`) → litera.
 *  Wspólne dla `LinkedLaunchers` (classic) i `LinkedLaunchersV2` (DESIGN §10). */
import amazonIcon from "../assets/launchers/amazon.svg";
import battlenetIcon from "../assets/launchers/battlenet.svg";
import eaIcon from "../assets/launchers/ea.svg";
import epicIcon from "../assets/launchers/epic.svg";
import gogIcon from "../assets/launchers/gog.svg";
import itchIcon from "../assets/launchers/itch.svg";
import minecraftIcon from "../assets/launchers/minecraft.svg";
import paradoxIcon from "../assets/launchers/paradox.svg";
import riotIcon from "../assets/launchers/riot.svg";
import robloxIcon from "../assets/launchers/roblox.svg";
import rockstarIcon from "../assets/launchers/rockstar.svg";
import steamIcon from "../assets/launchers/steam.svg";
import ubisoftIcon from "../assets/launchers/ubisoft.svg";
import xboxIcon from "../assets/launchers/xbox.svg";

export const BRAND_ICONS: Record<string, string> = {
  amazon: amazonIcon,
  battlenet: battlenetIcon,
  ea: eaIcon,
  epic: epicIcon,
  gog: gogIcon,
  itch: itchIcon,
  minecraft: minecraftIcon,
  paradox: paradoxIcon,
  riot: riotIcon,
  roblox: robloxIcon,
  rockstar: rockstarIcon,
  steam: steamIcon,
  ubisoft: ubisoftIcon,
  xbox: xboxIcon,
};
