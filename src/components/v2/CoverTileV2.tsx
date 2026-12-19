/**
 * Kafel gry wariantu v2 (Etap 2c, DESIGN §10) — warstwa prezentacji.
 *
 * Interfejs props (`CoverTileProps`) jest eksportowany stąd — wariant classic
 * (`CoverTile`) został usunięty 2026-12-14, więc to jedyne źródło kontraktu
 * propsów kafla; `GameGrid` korzysta z tego komponentu bez przełącznika wariantu.
 * Cała logika kliku
 * (`play`/`single`/`double`), hover PLAY, PPM, ulubionych, naprawy ścieżki,
 * `StartErrorNotice` i hinta przelogowania Steam żyje po stronie `GameGrid`.
 *
 * Wygląd: kadr 16:9 (`aspect-video`) zamiast 208:97, promień superelipsy
 * (`v2-sq-md`, DESIGN §10), okładka `object-cover`. Badge launchera w prawym
 * górnym rogu (`v2-sq-2xs` = 4 px: kafel 12 px − inset 8 px, `bg-black/55
 * border border-white/10`) — logo marki
 * z `launcherBrands`, potem ikona gry, potem pierwsza litera platformy/źródła. Podpis gry
 * to **półprzezroczysty pasek** 30 px przy dolnej krawędzi (`bg-black/60`
 * + hairline `white/8`), bez gradientu przejścia nad nim — tylko tytuł
 * wyrównany do lewej. Bez okładki: gradient z `tint` + wyśrodkowana ikona
 * 44 px (`v2-sq-sm`).
 * Hover: podniesienie `translateY(-2px)` + cień i jaśniejsza ramka,
 * bez rozmycia (nakładka `TileHoverOverlay` z `blur={false}` i jedną
 * odznaką u góry), 240 ms z krzywą `cubic-bezier(0.22,1,0.36,1)`. Stany
 * neutralne (`white/25`, `white/50`) — bez żółtego akcentu.
 * Podniesienie żyje na wewnętrznej warstwie-„twarzy” (pełny kafel z ramką
 * i cieniem), a nie na korzeniu: hint Steam jest rodzeństwem tej warstwy,
 * więc nie jest przesuwany — tekst zostaje ostry i nie drga po 240 ms.
 * **Bez skalowania (2026-12-12, runda 6):** każda ułamkowa skala (także
 * `scale-[1.015]`) kazała przeglądarce przegenerować raster na końcu
 * animacji — stąd „przeskok” w obie strony; `translate` nie zmienia
 * rasteryzacji, więc tekst i krawędzie są ostre przez cały cykl.
 */
import { useState } from "react";
import type { KeyboardEvent, MouseEvent as ReactMouseEvent } from "react";
import type { Game } from "../../data/mock";
import { t } from "../../lib/i18n";
import { BRAND_ICONS } from "../../lib/launcherBrands";
import { placeholderGradient, useDominantColor } from "../../lib/dominantColor";
import { gameIconColorKey, useGameCover } from "../../lib/useGameCover";
import { useGameArt } from "../../lib/useGameArt";
import { resolveSourceKey, useLauncherIcon } from "../../lib/launcherIcons";
import { HeartIcon } from "../icons";
import StartErrorNotice from "../dock/StartErrorNotice";
import FocusAwareImage from "../FocusAwareImage";
import TileHoverOverlay from "../TileHoverOverlay";

export interface CoverTileProps {
  game: Game;
  /** Enter na zaznaczonym kafelku → uruchomienie (spacja zostawia klik=wybór). */
  onKeyDown?: (e: KeyboardEvent<HTMLButtonElement>) => void;
  /** Klik w `▶ Graj` (nakładka hovera) → uruchomienie gry (tryb „play”, patrz settings.ts). */
  onLaunch?: () => void;
  /** Konto Steam jawnie przypisane grze (`library.accounts[id]`); `null`/brak = auto → bez podpowiedzi. */
  account?: string | null;
  /**
   * Konto aktualnie zalogowane w Steam (`AutoLoginUser` / `most_recent` z `loginusers.vdf`).
   * `null`/brak = nieznane (np. `vite dev` bez backendu) → brak hinta restartu, żadnych fałszywych alarmów.
   */
  activeAccount?: string | null;
  /** Menu kontekstowe (PPM). Wisi na korzeniu kafla, więc łapie też PPM na nakładce hovera. */
  onContextMenu?: (e: ReactMouseEvent<HTMLElement>) => void;
  /** Gra w `library.favorites` → serduszko w rogu kafla (wskaźnik, nieklikalne). */
  favorite?: boolean;
  /** Nieudany start tej gry → `StartErrorNotice` na kaflu (ten sam komunikat co kafel docka, TTL 4 s). */
  failed?: boolean;
  /**
   * Kafel aktualnie wybrany / uruchamiany — trwała ramka `accent` (bez cienia: cień dokłada
   * dopiero hover, więc stan „active" i hover da się odróżnić). Jeden akcent na ekran.
   */
  active?: boolean;
  /** Kafel nieaktywny — `opacity-50`, `cursor-not-allowed`, bez hover-liftu i bez nakładki hovera. */
  disabled?: boolean;
  /**
   * Roving tabindex: `0` = aktywny kafel (jedyne wejście Tab do siatki), `-1` = pozostałe;
   * brak = natywnie (bez nadpisywania).
   */
  tabIndex?: number;
  /** Indeks kafla w siatce — nośnik `data-grid-index` dla nawigacji strzałkami. */
  gridIndex?: number;
  className?: string;
}

export default function CoverTileV2({
  game,
  onKeyDown,
  onLaunch,
  account,
  activeAccount,
  onContextMenu,
  favorite,
  failed,
  active,
  disabled,
  tabIndex,
  gridIndex,
  className,
}: CoverTileProps) {
  // Ten sam łańcuch źródeł co classic: grafika bazowa (B4F) → okładka własna.
  const { cover: fallbackCover, icon, tint } = useGameCover(game);
  const art = useGameArt(game, "grid", undefined, true);
  const image = art.src ?? fallbackCover;
  // Fallback badge'a: logo marki z `launcherBrands`, potem ikona launchera
  // z `.exe` (classic), potem pierwsza litera. Klucz z `game.platform`
  // (prawdziwa platforma, np. „itch", „battlenet"), a gdy brak/„other" —
  // z `game.source`; `game.source` jest spłaszczone do „Other" dla części platform.
  const sourceKey = resolveSourceKey(game.platform, game.source);
  const launcher = useLauncherIcon(sourceKey);
  const brandSrc = BRAND_ICONS[sourceKey] ?? null;
  // Kolor wiodący template'u — ten sam mechanizm co `TileTemplate`.
  const tintColor = useDominantColor(icon, tint, gameIconColorKey(game));
  const restartAccount =
    account && activeAccount && account !== activeAccount ? account : null;
  const actionLabel = game.needsRepair ? t("grid.repairPath") : t("quickLaunch.play");
  // Animowany GIF odtwarza się dopiero po najechaniu kursorem na kafel.
  const [hovered, setHovered] = useState(false);

  return (
    <div
      data-active={active || undefined}
      onContextMenu={onContextMenu}
      onPointerEnter={() => setHovered(true)}
      onPointerLeave={() => setHovered(false)}
      className={
        "group relative block aspect-video w-full min-w-0 v2-sq-md text-left has-[:focus-visible]:outline has-[:focus-visible]:outline-2 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-white/50 " +
        (disabled ? "opacity-50 " : "hover:z-10 ") +
        (className ? " " + className : "")
      }
    >
      {/* „Twarz” kafla: ramka, cień i skala hovera. Hint Steam jest jej
          rodzeństwem (poza transformem), więc nie dziedziczy skalowania. */}
      <div
        className={
          "absolute inset-0 v2-sq-md border transition-[transform,border-color,box-shadow] duration-[240ms] ease-[cubic-bezier(0.22,1,0.36,1)] " +
          (active && !disabled ? "border-white/50 " : "border-edge ") +
          (disabled
            ? ""
            : "group-hover:[transform:translateY(-2px)] group-hover:border-white/25 group-hover:shadow-[0_6px_14px_rgb(0_0_0/0.45)]")
        }
      >
      {/* Warstwa przycięta do wewnętrznego promienia (tej samej superelipsy). */}
      <div className="absolute inset-0 overflow-hidden v2-sq-md">
        {image ? (
          <FocusAwareImage
            src={image}
            alt=""
            animate={hovered && !disabled}
            loading="lazy"
            decoding="async"
            className="absolute inset-0 h-full w-full object-cover"
          />
        ) : (
          // Template v2: gradient z `tint` (jak `TileTemplate`), ikona 40 px
          // wyśrodkowana; podpis gry niesie wspólny dolny pas poniżej.
          <span
            className="relative flex h-full w-full flex-col items-center justify-center text-center"
            style={{ backgroundImage: placeholderGradient(tintColor) }}
          >
            <span className="flex h-11 w-11 shrink-0 items-center justify-center v2-sq-sm border border-white/10 bg-black/25 shadow-[0_4px_10px_rgb(0_0_0/0.35)]">
              {icon ? (
                <img src={icon} alt="" className="h-8 w-8 object-contain" />
              ) : (
                <span className="text-xl font-bold text-white/35">
                  {game.title.slice(0, 1).toUpperCase()}
                </span>
              )}
            </span>
          </span>
        )}

        {/* Przezroczysty przycisk całej powierzchni — nośnik kliku/dwukliku/Enter. */}
        <button
          type="button"
          disabled={disabled}
          tabIndex={tabIndex}
          data-grid-index={gridIndex}
          onKeyDown={onKeyDown}
          aria-label={
            `${actionLabel}: ${game.title}` +
            (favorite ? ` — ${t("grid.favoriteAria")}` : "") +
            (restartAccount ? ` — ${t("gameGrid.steamRestartNotice")}` : "")
          }
          className="absolute inset-0 z-[1] cursor-pointer disabled:cursor-not-allowed"
        />

        {/* Pasek podpisu: stała wysokość 30 px, `bg-black/60` + hairline górnej
            krawędzi, tytuł wyrównany do lewej. `pointer-events-none`, więc nie
            zasłania przycisku całej powierzchni. */}
        <div className="pointer-events-none absolute inset-x-0 bottom-0 z-[2] flex h-[30px] items-center border-t border-white/8 bg-black/60 px-3">
          <span className="min-w-0 truncate text-sm font-semibold text-ink">
            {game.title}
          </span>
        </div>

        {/* Ulubione: lewy górny róg (prawy zajmuje badge launchera), ten sam
            glif i `drop-shadow` co classic. */}
        {favorite && (
          <span
            aria-hidden="true"
            className="pointer-events-none absolute left-2 top-2 z-[5] text-favorite drop-shadow-[0_1px_2px_rgb(0_0_0/0.9)]"
          >
            <HeartIcon className="h-5 w-5 fill-current" />
          </span>
        )}

        {/* Badge launchera: zawsze widoczny, półprzezroczysty. */}
        <span
          aria-hidden="true"
          className="pointer-events-none absolute right-2 top-2 z-[5] flex h-6 w-6 items-center justify-center overflow-hidden v2-sq-2xs border border-white/10 bg-black/55 p-1"
        >
          {brandSrc ? (
            <img src={brandSrc} alt="" className="h-full w-full object-contain" />
          ) : launcher.src ? (
            <img src={launcher.src} alt="" className="h-full w-full object-contain" />
          ) : (
            <span className="text-[11px] font-bold leading-none text-white/70">
              {sourceKey.slice(0, 1).toUpperCase()}
            </span>
          )}
        </span>

        {/* Wspólna nakładka hovera w wariancie v2: bez blur (`blur={false}`),
            bez badge'a w dolnym rogu (odznaka siedzi u góry), jasny przycisk CTA. */}
        {!disabled && onLaunch && (
          <TileHoverOverlay
            playLabel={actionLabel}
            variant={game.needsRepair ? "repair" : "play"}
            launcherIconSrc={launcher.src}
            launcherName={launcher.name}
            onPlay={onLaunch}
            blur={false}
            showLauncherBadge={false}
            ctaTone="v2"
          />
        )}

        {failed && <StartErrorNotice />}
      </div>
      </div>

      {/* Hint przelogowania Steam — dymek pod kaflem, poza „twarzą” kafla
          (więc poza skalą hovera) i poza warstwą przycinającą.
          Solidna powierzchnia i `z-30`, żeby czytelnie leżał ponad hoverem;
          `pointer-events-none` nie przechwytuje kliku. To informacja, nie dekoracja
          (bez `aria-hidden`). */}
      {restartAccount && (
        <span
          className="pointer-events-none absolute left-1/2 top-full z-30 mt-0.5 hidden w-max max-w-[240px] -translate-x-1/2 rounded-md border border-line-strong bg-panel-deep px-2 py-1 text-center text-xs leading-[1.35] text-ink shadow-[0_6px_14px_rgb(0_0_0/0.55)] group-hover:block group-has-[:focus-visible]:block"
        >
          {t("gameGrid.steamRestartNotice")}
        </span>
      )}
    </div>
  );
}
