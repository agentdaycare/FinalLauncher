import { useState } from "react";
import { t, useLang } from "../lib/i18n";
import { useLibrary } from "../lib/library";
import type { LibraryData } from "../lib/api";
import { SearchIcon, ChevronIcon } from "./icons";
import GridFilterMenu from "./GridFilterMenu";
import AddGameDialog from "./AddGameDialog";
import { Tooltip } from "./Tooltip";

/** Filtr siatki trzymany w `MainWindow`; launchery to osobne, niezależne zawężenie. */
export interface GridFilter {
  /** Tylko gry z `library.favorites`. */
  favorites: boolean;
  /** Tylko gry z historią uruchomień (`library.last_played`); wymusza kolejność. */
  recent: boolean;
  /** Tylko gry z library.hidden (widok „Ukryte” — przywracanie ukrytych przez PPM → Pokaż). */
  hidden: boolean;
}

/** Chip filtra (toggle): aktywny = akcent (ramka + tło 15%), nieaktywny = jak kontrolka toolbara. */
function chipClass(active: boolean): string {
  return (
    "flex h-8 items-center rounded-md border px-2.5 text-value transition-colors " +
    (active
      ? "border-accent bg-accent/15 text-ink"
      : "border-edge bg-panel text-muted hover:border-edge hover:text-ink")
  );
}

/** Tryby sortowania backendu ↔ klucze i18n (kolejność = kolejność w selectcie).
 *  „Ostatnio grane" nie jest trybem sortowania — to widok z wymuszoną kolejnością. */
const SORT_MODES = [
  { mode: "name_asc", key: "tab.sort.nameAsc" },
  { mode: "name_desc", key: "tab.sort.nameDesc" },
  { mode: "platform", key: "tab.sort.platform" },
  { mode: "date_added", key: "tab.sort.dateAdded" },
] as const satisfies readonly { mode: LibraryData["sort_mode"]; key: import("../lib/i18n").TranslationKey }[];

interface TabBarProps {
  /** Fraza wyszukiwania trzymana w MainWindow (filtrowana w GameGrid). */
  value: string;
  onChange: (value: string) => void;
  /** Aktywne zawężenia siatki (chipy „Ulubione" / „Ostatnio grane") — stan w MainWindow. */
  filter: GridFilter;
  onFilterChange: (filter: GridFilter) => void;
  /** Wybrane launchery (`game.source`); pusta lista = wszystkie. */
  launchers: string[];
  onLaunchersChange: (launchers: string[]) => void;
}

/**
 * Pasek filtrów: po lewej dropdown launcherów (`GridFilterMenu`) i dwa niezależne
 * chipy: „Ulubione" / „Ostatnio grane" oraz przycisk „Dodaj grę"; po prawej
 * szukanie i sortowanie. Stan (`filter` + `launchers`) trzyma `MainWindow`.
 * Przy aktywnym „Ostatnio grane" select sortowania jest wyłączony — kolejność wymusza filtr.
 */
export default function TabBar({
  value,
  onChange,
  filter,
  onFilterChange,
  launchers,
  onLaunchersChange,
}: TabBarProps) {
  useLang();
  const { library, setSortMode } = useLibrary();
  const [addOpen, setAddOpen] = useState(false);

  // Jeden pas narzędzi: własna powierzchnia (`bg-panel`) na tle sekcji (`panel-deep`),
  // hairline `edge` i równy `gap-2`. Bez `mx-2.5`: pas nie cofa się już o gutter
  // scrollbara (GameGrid go nie rezerwuje), więc jego lewa krawędź wyrównuje się
  // do kafli. `p-2.5` (10 px) daje symetryczny odstęp z czterech stron wokół
  // kontrolek `h-8` — ten sam rytm co karty `p-[9px]` + 1 px ramki (etap 16);
  // wysokość pasa wynika z paddingu (32 + 20 + 2 = 54 px), bez sztywnego `h-*`.
  return (
    <nav
      className="flex flex-shrink-0 items-center gap-2 rounded-lg border border-edge bg-panel p-2.5"
      aria-label={t("tabBar.aria")}
    >
      <GridFilterMenu
        launchers={launchers}
        onLaunchersChange={onLaunchersChange}
        hidden={filter.hidden}
        onHiddenChange={(hidden) => onFilterChange({ ...filter, hidden })}
      />

      {/* Chipy: niezależne zawężenia nakładane na wybór launcherów (AND). */}
      <button
        type="button"
        aria-pressed={filter.favorites}
        onClick={() => onFilterChange({ ...filter, favorites: !filter.favorites })}
        className={chipClass(filter.favorites)}
      >
        {t("grid.favorites")}
      </button>
      <button
        type="button"
        aria-pressed={filter.recent}
        onClick={() => onFilterChange({ ...filter, recent: !filter.recent })}
        className={chipClass(filter.recent)}
      >
        {t("grid.recent")}
      </button>

      {/* Wejście do dodawania własnej gry (spoza launcherów): styl chipa
          nieaktywnego — to akcja, nie nowy wariant kolorystyczny paska. */}
      <button type="button" onClick={() => setAddOpen(true)} className={chipClass(false)}>
        {t("grid.addGame")}
      </button>

      {/* Szukanie zajmuje całą wolną szerokość pasa (`flex-1`), więc między lewą
          grupą a sortowaniem nie zostaje martwa strefa. Lupa siedzi w polu,
          `×` pojawia się tylko przy frazie; Escape czyści. */}
      <span className="relative flex min-w-0 flex-1 items-center">
        <SearchIcon className="pointer-events-none absolute left-2.5 h-4 w-4 text-muted" />
        <input
          type="text"
          value={value}
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === "Escape") onChange("");
          }}
          placeholder={t("tab.searchPlaceholder")}
          aria-label={t("tab.searchPlaceholder")}
          className={
            "h-8 w-full min-w-0 rounded-md border border-edge bg-panel pl-8 pr-7 text-value text-ink outline-none " +
            "placeholder:text-muted focus:border-accent"
          }
        />
        {value && (
          <Tooltip content={t("tab.searchClear")}>
            <button
              type="button"
              onClick={() => onChange("")}
              aria-label={t("tab.searchClear")}
              className="absolute right-1 grid h-6 w-6 place-items-center rounded text-muted hover:text-ink"
            >
              ×
            </button>
          </Tooltip>
        )}
      </span>

      {/* Select sortowania — wartość i zapis w bibliotece (backend).
          W widoku „Ostatnio grane" wyłączony: kolejność wymusza filtr, a disabled
          (bez nowego koloru — `muted` + obniżona opacity) nie udaje, że działa.
          Strzałka rysowana własnym `ChevronIcon` (nie UA): jej prawy odstęp
          = 11 px, tyle samo, ile ma lewy odstęp tekstu (10 pad + 1 border). */}
      <div className="relative shrink-0">
        <select
          value={library.sort_mode}
          onChange={(e) => setSortMode(e.target.value as LibraryData["sort_mode"])}
          disabled={filter.recent}
          className={
            "h-8 appearance-none rounded-md border border-edge bg-panel pl-2.5 pr-7 text-value text-muted " +
            "focus:border-accent focus:outline-none disabled:cursor-not-allowed disabled:opacity-50"
          }
        >
          {SORT_MODES.map(({ mode, key }) => (
            <option key={mode} value={mode}>
              {t(key)}
            </option>
          ))}
        </select>
        <ChevronIcon className="pointer-events-none absolute right-[11px] top-1/2 h-3 w-3 -translate-y-1/2 rotate-90 text-muted" />
      </div>

      {/* Dialog jest `fixed` względem viewportu — trzymanie go w `nav` nie wpływa
          na layout paska (poza przepływem), a stan należy do TabBar. */}
      {addOpen && <AddGameDialog onClose={() => setAddOpen(false)} />}
    </nav>
  );
}
