import { useEffect, useMemo, useRef, useState } from "react";
import type { Game } from "../data/mock";
import { t, useLang, type Lang } from "../lib/i18n";
import { getAllGames, useGamesRev } from "../lib/library";
import { CheckIcon, ChevronIcon } from "./icons";

/** Kolejność launcherów w panelu; reszta źródeł dopisuje się alfabetycznie na końcu. */
const SOURCE_ORDER: readonly Game["source"][] = ["Steam", "Epic", "GOG", "EA", "Ubisoft", "Other"];

/** Nazwa źródła do UI: „Other" to nie launcher — pokazujemy „Inne". */
function sourceLabel(source: string): string {
  return source === "Other" ? t("filter.other") : source;
}

/** Odmiana PL: 2–4 (poza 12–14) → „N launchery", reszta → „N launcherów". */
function countLabel(n: number, lang: Lang): string {
  if (lang === "pl") {
    const mod10 = n % 10;
    const mod100 = n % 100;
    if (mod10 >= 2 && mod10 <= 4 && !(mod100 >= 12 && mod100 <= 14)) {
      return t("filter.launchersFew", { n });
    }
  }
  return t("filter.launchersMany", { n });
}

interface GridFilterMenuProps {
  /** Wybrane launchery (`game.source`); pusta lista = wszystkie. */
  launchers: string[];
  onLaunchersChange: (launchers: string[]) => void;
  /** Widok „Ukryte gry” (filter.hidden): na liście pokazuje tylko library.hidden. */
  hidden: boolean;
  onHiddenChange: (hidden: boolean) => void;
}

/**
 * Dropdown z multi-selectem launcherów i na końcu, po separatorze, pozycją „Ukryte gry"
 * (chipy „Ulubione" / „Ostatnio grane" stoją obok, w `TabBar` — to niezależne zawężenia,
 * nie pozycje tej listy). Panel `absolute` nad
 * siatką (`z-30`), zamykany Esc i klikiem poza (bez focus trapu — to nie modal).
 * Launchery pochodzą z realnych `game.source` w bibliotece, więc lista nie zawiera
 * platform bez gier. Pusta lista = wszystkie (nie ma stanu „żaden launcher").
 */
export default function GridFilterMenu({
  launchers,
  onLaunchersChange,
  hidden,
  onHiddenChange,
}: GridFilterMenuProps) {
  const lang = useLang();
  const [open, setOpen] = useState(false);
  const [games, setGames] = useState<Game[]>([]);
  const gamesRev = useGamesRev();
  const rootRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);

  // Ten sam cache co GameGrid/QuickLaunch — jedno `scan_all_games`, nie per menu.
  useEffect(() => {
    let alive = true;
    void getAllGames().then((list) => {
      if (alive) setGames(list);
    });
    return () => {
      alive = false;
    };
  }, [gamesRev]);

  const options = useMemo(() => {
    const present = new Set(games.map((g) => g.source));
    const known = SOURCE_ORDER.filter((s) => present.has(s));
    const rest = [...present].filter((s) => !SOURCE_ORDER.includes(s)).sort((a, b) => a.localeCompare(b));
    return [...known, ...rest];
  }, [games]);

  // Esc + klik poza; nasłuchy tylko przy otwartym panelu.
  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!rootRef.current?.contains(e.target as Node)) setOpen(false);
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        setOpen(false);
        buttonRef.current?.focus();
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    document.addEventListener("keydown", onKeyDown);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown);
      document.removeEventListener("keydown", onKeyDown);
    };
  }, [open]);

  const allSelected = launchers.length === 0;
  const isChecked = (source: string) => allSelected || launchers.includes(source);

  /** „Wszystkie" ([]) zdejmuje jedno źródło; zdjęcie ostatniego wraca do wszystkich. */
  const toggleLauncher = (source: string) => {
    if (allSelected) {
      onLaunchersChange(options.filter((s) => s !== source));
      return;
    }
    const next = launchers.includes(source)
      ? launchers.filter((s) => s !== source)
      : [...launchers, source];
    if (next.length === 0 || next.length === options.length) onLaunchersChange([]);
    else onLaunchersChange(next);
  };

  const launcherSummary = hidden
    ? t("filter.hiddenGames")
    : allSelected
      ? t("filter.allLaunchers")
      : launchers.length === 1
        ? sourceLabel(launchers[0] ?? "")
        : countLabel(launchers.length, lang);

  const row =
    "flex h-8 w-full items-center gap-2 rounded-md px-2 text-left text-value text-ink transition-colors hover:bg-control";

  return (
    <div ref={rootRef} className="relative shrink-0">
      <button
        ref={buttonRef}
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={t("filter.buttonAria")}
        onClick={() => setOpen((o) => !o)}
        className={
          "flex h-8 max-w-[190px] items-center gap-1.5 rounded-md border bg-panel pl-2.5 pr-2.5 text-value text-ink transition-colors hover:border-edge " +
          (open ? "border-accent" : "border-edge")
        }
      >
        <span className="truncate">{launcherSummary}</span>
        <ChevronIcon
          className={
            "h-3 w-3 shrink-0 text-muted transition-transform " + (open ? "-rotate-90" : "rotate-90")
          }
        />
      </button>

      {open && (
        <div
          role="listbox"
          aria-multiselectable="true"
          aria-label={t("filter.menuAria")}
          className="absolute left-0 top-full z-30 mt-1 w-56 rounded-lg border border-edge bg-panel p-1 shadow-[0_10px_24px_rgb(0_0_0/0.55)]"
        >
          {options.map((source) => {
            const checked = isChecked(source);
            return (
              <button
                key={source}
                type="button"
                role="option"
                aria-selected={checked}
                onClick={() => toggleLauncher(source)}
                className={row}
              >
                <span
                  aria-hidden="true"
                  className={
                    "grid h-3.5 w-3.5 shrink-0 place-items-center rounded-[4px] border " +
                    (checked ? "border-accent bg-accent/15 text-accent" : "border-edge text-transparent")
                  }
                >
                  <CheckIcon className="h-2.5 w-2.5" />
                </span>
                <span className="min-w-0 flex-1 truncate">{sourceLabel(source)}</span>
              </button>
            );
          })}
          <div className="my-1 h-px bg-edge" aria-hidden="true" />
          <button
            type="button"
            role="option"
            aria-selected={hidden}
            onClick={() => onHiddenChange(!hidden)}
            className={row}
          >
            <span
              aria-hidden="true"
              className={
                "grid h-3.5 w-3.5 shrink-0 place-items-center rounded-[4px] border " +
                (hidden ? "border-accent bg-accent/15 text-accent" : "border-edge text-transparent")
              }
            >
              <CheckIcon className="h-2.5 w-2.5" />
            </span>
            <span className="min-w-0 flex-1 truncate">{t("filter.hiddenGames")}</span>
          </button>
        </div>
      )}
    </div>
  );
}
