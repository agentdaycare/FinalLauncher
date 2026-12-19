/**
 * Karta A wariantu v2 — „Ostatnio grane".
 *
 * Logika wyboru gry, startu, naprawy ścieżki i błędu odczytu biblioteki jest
 * wspólna z classic (`useRecentGame`) — ten plik odpowiada wyłącznie za wygląd:
 * nagłówek karty w tym samym rytmie co B/C (`header` `px-4 pb-2.5 pt-3`),
 * kadr okładki **nie full-bleed** — `mx-4 mb-3` (16 px inset jak treść
 * pozostałych kart) i własny `v2-sq-sm`; w środku `object-cover`, dolny gradient,
 * tytuł + meta po lewej i pigułka „Graj" po prawej. Bez żółtego akcentu
 * w chromie v2 — stany neutralne (`white/*`), DESIGN §10.
 */
import { useState } from "react";
import { t, useLang } from "../../lib/i18n";
import { useRecentGame } from "../../lib/useRecentGame";
import { AlertIcon } from "../icons";
import StartErrorNotice from "../dock/StartErrorNotice";
import FocusAwareImage from "../FocusAwareImage";
import TileTemplate from "../TileTemplate";
import { Tooltip } from "../Tooltip";

/** Akcja pustego stanu i błędu — ten sam styl co `GameGrid` (DESIGN §6.5). */
const EMPTY_ACTION_CLASS =
  "v2-sq-xs border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-white/60";

export default function QuickLaunchV2() {
  useLang();
  const { game, loadError, cover, icon, tint, failedId, launch, retrying, retryLibrary } =
    useRecentGame();
  // Animowany GIF kadru odtwarza się dopiero po najechaniu kursorem.
  const [hovered, setHovered] = useState(false);

  return (
    <div className="flex h-full min-h-0 flex-col">
      {/* Nagłówek identyczny z kartami B/C (ten sam `header` i padding), żeby
          trzy karty czytały się jako jeden rząd, nie „pasek + dwie karty". */}
      <header className="flex shrink-0 items-center px-4 pb-2.5 pt-3">
        <h2 className="m-0 text-sm font-semibold leading-[1.2] text-ink">
          {t("main.quickLaunchTitle")}
        </h2>
      </header>

      {/* Kadr z 16 px insetem (`mx-4 mb-3`) i własnym `v2-sq-sm`: okładka jest
          elementem wewnętrznym karty, nie jej tłem full-bleed. */}
      <div className="relative mx-4 mb-3 min-h-0 flex-1 overflow-hidden v2-sq-sm">
        {loadError ? (
          // Ten sam blok co classic/`GameGrid` (ikona + zdanie + jedna akcja),
          // wersja kompaktowa dla karty 190 px.
          <div className="flex h-full w-full flex-col items-center justify-center gap-2 px-3 text-center">
            <span aria-hidden="true" className="text-danger">
              <AlertIcon className="h-5 w-5" />
            </span>
            <Tooltip content={loadError} variant="multiline" describe>
            <p className="m-0 text-status text-muted">
              {t("library.loadError")}
            </p>
            </Tooltip>
            <button
              type="button"
              onClick={() => void retryLibrary()}
              disabled={retrying}
              className={`${EMPTY_ACTION_CLASS} disabled:cursor-default disabled:opacity-60`}
            >
              {t("library.loadErrorAction")}
            </button>
          </div>
        ) : game ? (
          // Cały kadr jest jednym przyciskiem: klik w okładkę = start. Pigułka CTA
          // jest elementem wizualnym wewnątrz tego samego przycisku (jeden cel, jedna
          // akcja; zagnieżdżony `<button>` byłby niepoprawnym HTML-em).
          <button
            type="button"
            onClick={() => void launch()}
            onPointerEnter={() => setHovered(true)}
            onPointerLeave={() => setHovered(false)}
            aria-label={`${t("quickLaunch.play")}: ${game.title}`}
            className="group relative block h-full w-full overflow-hidden text-left focus-visible:outline focus-visible:outline-2 focus-visible:-outline-offset-2 focus-visible:outline-white/60"
          >
            {cover ? (
              <FocusAwareImage
                src={cover}
                alt=""
                animate={hovered}
                animatePriority={1}
                className="absolute inset-0 h-full w-full object-cover"
              />
            ) : (
              // Template jak w kafelkach siatki: ikona na gradiencie → inicjał.
              <span className="absolute inset-0">
                <TileTemplate game={game} icon={icon} tint={tint} />
              </span>
            )}

            {/* Dolny gradient: czytelny tytuł i meta niezależnie od okładki;
                `from-black/85` = neutralny, bez akcentu (DESIGN §10). */}
            <span className="absolute inset-x-0 bottom-0 flex items-end justify-between gap-3 bg-gradient-to-t from-black/85 via-black/55 to-transparent px-4 pb-3 pt-10">
              <span className="flex min-w-0 flex-col">
                <span className="truncate text-sm font-semibold text-ink">{game.title}</span>
                {/* Meta tylko z realnych danych: playtime nie jest zwracany przez
                    backend, więc zostaje źródło/launcher gry. */}
                <span className="truncate text-hint text-muted">{game.source}</span>
              </span>
              <span className="shrink-0 v2-sq-sm border border-white/15 bg-white/10 px-3 py-1.5 text-xs font-semibold text-ink transition-colors group-hover:border-white/25 group-hover:bg-white/20">
                {t("quickLaunch.play")}
              </span>
            </span>

            {failedId && failedId === game.id && <StartErrorNotice />}
          </button>
        ) : (
          <p className="m-0 flex h-full items-center justify-center px-3 text-center text-status text-muted">
            {t("quickLaunch.empty")}
          </p>
        )}
      </div>

      {/* Trwały live-region jak w classic: `StartErrorNotice` jest w przycisku,
          więc czytnik dostaje komunikat stąd. */}
      <div role="alert" className="sr-only">
        {failedId && failedId === game?.id
          ? `${t("dock.launchFailed")}${game ? `: ${game.title}` : ""}`
          : ""}
      </div>
    </div>
  );
}
