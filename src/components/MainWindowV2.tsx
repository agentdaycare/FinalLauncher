/**
 * Okno główne — jedyny wariant UI (Etap 2a, 2026-12-11).
 *
 * Powłoka i logika 1:1 z `MainWindow` (ten sam stan: fraza, chipy filtrów,
 * launchery, modale, czyszczenie filtrów, odświeżanie, „Pokaż ukryte gry"),
 * `TitleBar`, `TabBar` i `GameGrid` bez zmian. Różnica to układ Bento: trzy karty
 * równej wysokości (190 px) w siatce `1.15fr 1fr 1.05fr`, nagłówki wewnątrz kart.
 * Etap 2b (2026-12-11): karty B i C to `SteamSwitcherV2` i `LinkedLaunchersV2`
 * (własne powłoki kart, wspólne hooki danych z classic; DESIGN §10).
 */
import { useState } from "react";
import { t, useLang } from "../lib/i18n";
import { refetchAllGames, refreshLibrary, useLibrary } from "../lib/library";
import TitleBar from "./TitleBar";
import TabBar, { type GridFilter } from "./TabBar";
import GameGrid from "./GameGrid";
import QuickLaunchV2 from "./v2/QuickLaunchV2";
import SteamSwitcherV2 from "./v2/SteamSwitcherV2";
import LinkedLaunchersV2 from "./v2/LinkedLaunchersV2";
import UpdateBanner from "./UpdateBanner";

export default function MainWindowV2() {
  useLang();
  // Fraza wyszukiwania żyje tutaj: TabBar ją pisze, GameGrid ją filtruje.
  const [search, setSearch] = useState("");
  // Zawężenia siatki (chipy w TabBar) — niezależne, nakładają się na siebie i na launchery.
  const [filter, setFilter] = useState<GridFilter>({ favorites: false, recent: false, hidden: false });
  // Wybrane launchery (`game.source`); pusta lista = wszystkie. Lista opcji powstaje
  // z realnych gier w `GridFilterMenu`, więc oba komponenty dostają ten sam stan.
  const [launchers, setLaunchers] = useState<string[]>([]);
  // Dialog przypinania kont Steam: ołówek stoi w nagłówku karty B (w `SteamSwitcherV2`),
  // więc stan otwarcia trzyma rodzic — tak samo jak w classic.
  const [steamDialogOpen, setSteamDialogOpen] = useState(false);
  // Lista ukrytych gier — źródło dla zbiorczego „Pokaż ukryte gry" (brak akcji hurtowej
  // w `library.ts`, więc zdejmujemy ukrycie per gra istniejącym `toggleHidden`).
  const { library, toggleHidden } = useLibrary();
  // „Wyczyść filtry" w pustej siatce: fraza + wszystkie chipy + launchery — jedno miejsce resetu.
  const clearFilters = () => {
    setSearch("");
    setFilter({ favorites: false, recent: false, hidden: false });
    setLaunchers([]);
  };
  // „Pokaż ukryte gry": każda ukryta gra wraca przez `toggleHidden` (stan czyta świeżo
  // z `state.library`, więc pętla się kumuluje, a nie nadpisuje).
  const unhideAll = () => {
    for (const id of [...library.hidden]) toggleHidden(id);
  };
  // „Odśwież bibliotekę" w pustej bibliotece: najpierw `library.json` (gry własne), potem skan —
  // sekwencyjnie, inaczej świeżo dodana gra własna mogłaby nie trafić do tej tury `getAllGames`.
  const refreshGames = async () => {
    try {
      await refreshLibrary();
      await refetchAllGames();
    } catch (err) {
      console.warn("[main] odświeżenie biblioteki nie powiodło się:", err);
    }
  };

  return (
    // Ta sama powłoka co classic: `.app-surface` na całą powierzchnię okna,
    // `TitleBar` na pełną szerokość, pod nim wyśrodkowany blok 1200×678.
    <div className="app-surface relative flex h-full min-h-0 flex-col">
      <div className="w-full shrink-0">
        <TitleBar />
      </div>
      {/* Cichy check po starcie + nieintruzyjny pasek w środku paska tytułu
          (pozycja absolutna — bez przesuwania układu okna głównego). */}
      <UpdateBanner />

      <div className="flex min-h-0 flex-1 items-center justify-center">
        <div className="flex h-[678px] w-[1200px] shrink-0 flex-col overflow-hidden text-ink">
          <main className="flex min-h-0 flex-1 flex-col gap-4 px-4 pb-4 pt-3">
            {/* Bento: trzy karty równej wysokości, nagłówki wewnątrz kart.
                Szerokości (2026-12-12): 1.05 / 1 / 1.2 — karta A węższa
                (okładka skaluje się lepiej), karta C szersza o miejsce na
                8 kolumn launcherów (kafel 42 px, gap 6 px). */}
            <section
              className="grid shrink-0 grid-cols-[1.05fr_1fr_1.2fr] items-stretch gap-4"
              aria-label={t("main.sectionAria")}
            >
              <article className="h-[190px] min-w-0 overflow-hidden v2-sq-md border border-edge bg-panel">
                <QuickLaunchV2 />
              </article>
              {/* Karty B i C mają nagłówek (i ołówek w B) wewnątrz karty, więc
                  przynoszą własną powłokę `190 px` — układ kolumn bez zmian. */}
              <SteamSwitcherV2
                accountsDialogOpen={steamDialogOpen}
                onManageAccounts={() => setSteamDialogOpen(true)}
                onCloseAccountsDialog={() => setSteamDialogOpen(false)}
              />
              <LinkedLaunchersV2 />
            </section>

            {/* Wspólny panel dolny — bez zmian wobec classic: pas filtrów + siatka
                okładek na `panel-deep`, przewija się wyłącznie siatka (`GameGrid`). */}
            <section className="flex min-h-0 flex-1 flex-col gap-2 v2-sq-md border border-edge-soft bg-panel-deep p-3">
              <TabBar
                value={search}
                onChange={setSearch}
                filter={filter}
                onFilterChange={setFilter}
                launchers={launchers}
                onLaunchersChange={setLaunchers}
              />
              <GameGrid
                search={search}
                filter={filter}
                launchers={launchers}
                onClearFilters={clearFilters}
                onRefreshLibrary={refreshGames}
                onUnhideAll={unhideAll}
              />
            </section>
          </main>
        </div>
      </div>
    </div>
  );
}
