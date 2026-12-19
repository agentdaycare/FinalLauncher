import { useEffect, useState } from "react";
import { open, save } from "@tauri-apps/plugin-dialog";
import {
  artCacheClear,
  artCacheInfo,
  autofetchMissingArt,
  collectDiagnostics,
  exportProfile,
  getAutostart,
  getStartMode,
  importProfile,
  setAutostart,
  setStartMode,
  type ArtCacheInfo,
  type DiagnosticsReport,
  type ProfileExportReport,
  type ProfileImportMode,
  type ProfileImportReport,
  type StartMode,
} from "../lib/api";
import {
  setLangPref,
  t,
  useLang,
  useLangPref,
  type Lang,
  type LangPref,
} from "../lib/i18n";
import {
  useSettings,
  setCoverTtlDays,
  setIgdbClientId,
  setIgdbClientSecret,
  setSteamgriddbApiKey,
  type DockEdge,
  type DockScroll,
  type UiBackdropPattern,
} from "../lib/settings";
import { SliderRow } from "./SettingsSliderRow";
import ColorPickerDialog from "./ColorPickerDialog";
import RadioDot from "./RadioDot";
import { useAutofetchProgress, type AutofetchStatus } from "../lib/useAutofetchProgress";
import LibrarySection from "./LibrarySection";
import ProfileImportDialog from "./ProfileImportDialog";
import { EyeIcon } from "./icons";
import { Tooltip } from "./Tooltip";
import UpdatesSection from "./UpdatesSection";
import { refetchAllGames, refreshLibrary } from "../lib/library";

/**
 * Klasy wiersza wyboru — wspólne dla `ModeOption` i wiersza „Własny kolor"
 * (musi wyglądać identycznie, choć jest `<button>`em, nie `<label>`em).
 * Kompakt `p-2.5`/`gap-2.5` + neutralne zaznaczenie; promień 10 (`v2-sq-sm`).
 */
function modeRowClass(checked: boolean, dense = false): string {
  return (
    "flex cursor-pointer rounded-lg border transition-colors " +
    (dense ? "gap-2 px-2 py-1 " : "gap-2.5 p-2.5 ") +
    "v2-sq-sm " +
    (checked
      ? "border-white/25 bg-white/10"
      : "border-white/12 hover:border-white/20 hover:bg-white/5")
  );
}

/** Jeden wiersz wyboru — radiobutton w stylu reszty UI (wspólny dla obu sekcji). */
function ModeOption({
  name,
  value,
  label,
  hint,
  checked,
  onSelect,
  dense = false,
}: {
  name: string;
  value: string;
  label: string;
  hint?: string;
  checked: boolean;
  onSelect: () => void;
  /**
   * Wiersz kompaktowy (siatka Wyglądu): mniejszy padding i ciaśniejszy hint —
   * dwie sekcje w kolumnach mieszczą się w stałym panelu bez scrolla.
   */
  dense?: boolean;
}) {
  return (
    <label
      className={modeRowClass(checked, dense)}
    >
      <input
        type="radio"
        name={name}
        value={value}
        checked={checked}
        onChange={onSelect}
        // Accessible name z tłumaczonej etykiety — `<label>` obejmuje też hint,
        // więc bez tego czytnik czytał nazwę po zmianie języka wciąż po polsku.
        aria-label={label}
        className="peer sr-only"
      />
      {/* Kółko wyboru — wspólna geometria z importem profilu (`RadioDot`). */}
      <RadioDot checked={checked} />
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="flex items-center gap-1.5 text-sm font-medium text-ink">
          {label}
        </span>
        {hint && (
          <span className={"text-xs text-muted " + (dense ? "leading-[1.3]" : "leading-[1.4]")}>
            {hint}
          </span>
        )}
      </span>
    </label>
  );
}

/**
 * Miniatura wzoru tła dla chipa w Ustawieniach — ta sama geometria i paleta co
 * `index.css`, tylko zmniejszona. Wyłącznie tokeny (`--v2-glow-*`, `app*`),
 * więc chip reaguje na preset i paletę własną tak samo jak prawdziwe tło.
 */
const BACKDROP_PATTERN_SWATCH: Record<UiBackdropPattern, string> = {
  glow:
    "radial-gradient(60% 60% at 50% 0%, rgb(var(--v2-glow-1) / 0.85), transparent 72%)," +
    "radial-gradient(70% 55% at 100% 100%, rgb(var(--v2-glow-2) / 0.55), transparent 75%)," +
    "linear-gradient(180deg, var(--color-app-top), var(--color-app-bottom))",
  ribbon:
    "radial-gradient(58% 42% at 96% 0%, rgb(var(--v2-glow-1) / 0.8), transparent 72%)," +
    "linear-gradient(132deg, transparent 14%, rgb(var(--v2-glow-2) / 0.6) 46%, transparent 82%)," +
    "linear-gradient(180deg, var(--color-app-top), var(--color-app-bottom))",
  nebula:
    "radial-gradient(60% 50% at 14% 24%, rgb(var(--v2-glow-1) / 0.75), transparent 70%)," +
    "radial-gradient(66% 54% at 86% 76%, rgb(var(--v2-glow-2) / 0.55), transparent 74%)," +
    "linear-gradient(180deg, var(--color-app-top), var(--color-app-bottom))",
};

/**
 * Chip wzoru tła (Nie trzy pełne `ModeOption` — sekcja ma zmieścić się w ~46 px).
 * Miniatura wzoru nad etykietą; zaznaczenie neutralne jak w wierszach v2.
 */
function BackdropPatternChip({
  pattern,
  checked,
  onSelect,
}: {
  pattern: UiBackdropPattern;
  checked: boolean;
  onSelect: () => void;
}) {
  return (
    <Tooltip content={t(`settings.uiBackdropPattern.${pattern}Hint`)} variant="multiline">
      <button
        type="button"
        aria-pressed={checked}
        onClick={onSelect}
        className={
          "flex min-w-0 flex-1 flex-col items-stretch gap-1 rounded-lg border px-1 py-1 transition-colors " +
          (checked
            ? "border-white/25 bg-white/10"
            : "border-white/12 hover:border-white/20 hover:bg-white/5")
        }
      >
        <span
          aria-hidden="true"
          style={{ backgroundImage: BACKDROP_PATTERN_SWATCH[pattern] }}
          className="h-5 w-full rounded border border-white/10"
        />
        <span
          className={
            "truncate text-center text-xs leading-none " + (checked ? "text-ink" : "text-muted")
          }
        >
          {t(`settings.uiBackdropPattern.${pattern}`)}
        </span>
      </button>
    </Tooltip>
  );
}

/** Krawędź docka — kolejność segmentów i klucze i18n. */
const EDGES: readonly DockEdge[] = ["top", "bottom", "left", "right", "floating"];
const SCROLL_MODES: readonly DockScroll[] = ["arrows", "scroll", "both"];

/** Tekst wskaźnika auto-pobierania grafik ("" = linia pusta, zarezerwowana). */
function autofetchText(status: AutofetchStatus): string {
  const p = status.progress;
  if (status.phase === "idle" || !p) return "";
  if (status.phase === "running") {
    const base = t("settings.graphics.autofetchProgress", { done: p.done, total: p.total });
    return p.skipped > 0
      ? `${base} · ${t("settings.graphics.autofetchSkipped", { skipped: p.skipped })}`
      : base;
  }
  const summary =
    p.failed > 0
      ? t("settings.graphics.autofetchFailed", { found: p.found, failed: p.failed })
      : t("settings.graphics.autofetchFound", { found: p.found });
  return p.skipped > 0
    ? `${summary} · ${t("settings.graphics.autofetchSkipped", { skipped: p.skipped })}`
    : summary;
}

/** Rozmiar cache w jednostkach czytelnych dla użytkownika (MB z jednym miejscem
 *  po przecinku, poniżej 1 MB → KB, zero → „0 B”); separator dziesiętny wg języka UI. */
function formatBytes(bytes: number, lang: Lang): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const mb = bytes / (1024 * 1024);
  if (mb >= 1) {
    const value = new Intl.NumberFormat(lang === "pl" ? "pl-PL" : "en-US", {
      maximumFractionDigits: 1,
    }).format(mb);
    return `${value} MB`;
  }
  return `${Math.max(1, Math.round(bytes / 1024))} KB`;
}

/** Jedna linia pod checkboxem auto-pobierania. Stała wysokość — brak skoku layoutu.
 *  `error` (komunikat nieuruchomienia) zajmuje miejsce tekstu postępu: krótkie
 *  teksty i18n, więc linia zostaje jednolinijkowa. */
function AutofetchLine({
  status,
  error,
}: {
  status: AutofetchStatus;
  error?: string | null;
}) {
  const text = error ?? autofetchText(status);
  return (
    <div className="flex min-h-[1.25rem] items-center gap-1.5 pl-[26px] text-xs leading-[1.4] text-muted">
      {text && (
        <>
          {/* Slot kropki stały także po zakończeniu — tekst nie przesuwa się. */}
          <span
            aria-hidden="true"
            className={
              "h-[5px] w-[5px] flex-shrink-0 rounded-full " +
              (error ? "bg-danger" : status.phase === "running" ? "bg-accent" : "")
            }
          />
          <span aria-live="polite" className={error ? "text-danger" : undefined}>
            {text}
          </span>
        </>
      )}
    </div>
  );
}

/** Wiersz klucza API: etykieta nad polem (tekst albo hasło z przełącznikiem).
 *  Zapis jak w reszcie dialogu: on blur / Enter, nie per keystroke. */
function KeyRow({
  label,
  value,
  password,
  placeholder,
  onSave,
}: {
  label: string;
  /** Zapisana wartość ("" = nieustawiona); służy też do synchronizacji po cofnięciu. */
  value: string;
  password?: boolean;
  placeholder: string;
  onSave: (v: string) => void;
}) {
  const [draft, setDraft] = useState(value);
  const [show, setShow] = useState(false);
  // Synchronizacja draftu po wczytaniu configu / cofnięciu nieudanego zapisu.
  useEffect(() => setDraft(value), [value]);
  const inputCls =
    "h-7 min-w-0 flex-1 rounded-md border bg-panel px-2 text-xs text-ink outline-none " +
    "placeholder:text-muted " +
    "border-white/12 focus:border-white/60" +
    (password ? " pr-7" : "");
  return (
    <div className="flex flex-col gap-1">
      <span className="pl-0.5 text-sm font-medium text-ink">{label}</span>
      <div className="relative flex items-center">
        <input
          type={password && !show ? "password" : "text"}
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => onSave(draft)}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          }}
          placeholder={placeholder}
          aria-label={label}
          autoComplete="off"
          spellCheck={false}
          className={inputCls}
        />
        {password && (
          <button
            type="button"
            onClick={() => setShow((s) => !s)}
            aria-label={show ? t("settings.graphics.hideKey") : t("settings.graphics.showKey")}
            aria-pressed={show}
            className="absolute right-0 grid h-7 w-7 place-items-center rounded-md text-muted hover:text-ink"
          >
            <EyeIcon off={show} className="h-3.5 w-3.5" />
          </button>
        )}
      </div>
    </div>
  );
}

/**
 * Wiersz przełącznika (checkbox) — jedna zgoda na grafikę.
 * `disabled` tylko blokuje interakcję; `checked` zawsze pokazuje faktyczny
 * stan z configu (zablokowany przełącznik nie fałszuje wartości).
 */
function SwitchRow({
  label,
  hint,
  checked,
  disabled = false,
  onChange,
}: {
  label: string;
  hint: string;
  checked: boolean;
  disabled?: boolean;
  onChange: (next: boolean) => void;
}) {
  return (
    <label
      className={
        "flex items-start gap-2.5 pl-0.5 " +
        (disabled ? "cursor-not-allowed opacity-60" : "cursor-pointer")
      }
    >
      <input
        type="checkbox"
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 h-5 w-5 accent-white/60"
      />
      <span className="flex min-w-0 flex-col gap-0.5">
        <span className="text-sm font-medium text-ink">{label}</span>
        <span className="text-xs leading-[1.4] text-muted">{hint}</span>
      </span>
    </label>
  );
}

/** Kolejność segmentów języka. */
const LANG_OPTIONS: readonly LangPref[] = ["auto", "pl", "en"];

/** Zakres treści ustawień: pełna aplikacja albo sam dock. */
export type SettingsScope = "all" | "dock";

/** Kategorie panelu — kolejność = kolejność w nawigacji po lewej. */
type SettingsTab = "general" | "appearance" | "paths" | "graphics" | "dock";

const CATEGORIES = [
  { id: "general", key: "settings.cat.general" },
  { id: "appearance", key: "settings.cat.appearance" },
  { id: "paths", key: "settings.cat.paths" },
  { id: "graphics", key: "settings.cat.graphics" },
  { id: "dock", key: "settings.cat.dock" },
] as const satisfies readonly { id: SettingsTab; key: import("../lib/i18n").TranslationKey }[];

/** Pozycja nawigacji kategorii: lista po lewej; aktywna = neutralna pigułka
 *  `white/10` + `white/15`, bez akcentu; nieaktywna: sam kolor tekstu + hover. */
function navItemClass(active: boolean): string {
  return (
    "flex h-8 w-full flex-shrink-0 items-center rounded-md border px-2.5 text-left text-value transition-colors v2-sq-xs " +
    (active
      ? "border-white/15 bg-white/10 text-ink"
      : "border-transparent text-muted hover:text-ink")
  );
}

/** Segment wyboru (język / krawędź / przewijanie): geometry wspólna, stan
 *  aktywny to neutralna obwódka i tło. */
function segmentClass(active: boolean): string {
  if (active) {
    return "v2-sq-xs border-white/25 bg-white/10 text-ink";
  }
  return "v2-sq-xs border-white/12 text-muted hover:border-white/20";
}

/**
 * Modal ustawień (tryb startu, uruchamianie z kafelka, dock).
 * Zamykanie: Escape lub klik w backdrop. Zmiany wołają natychmiast
 * akcje ustawień (`set_start_mode` / `set_config`); przy błędzie cofamy wybór.
 *
 * `scope` decyduje o zestawie kategorii: `"all"` (okno główne) — Ogólne /
 * Ścieżki platform / Grafiki i cache / Dock w nawigacji po lewej; `"dock"`
 * (zębatka docka) — tylko kategoria Dock, bez nawigacji (jednej kategorii
 * się nie nawiguje).
 * `embedded` = panel wewnątrz okna-popupu docka: bez backdropu i bez cienia,
 * wypełnia okno, własny scroll w środku.
 */
export default function SettingsDialog({
  onClose,
  scope = "all",
  embedded = false,
}: {
  onClose: () => void;
  scope?: SettingsScope;
  embedded?: boolean;
}) {
  const lang = useLang();
  const langPref = useLangPref();
  const [tab, setTab] = useState<SettingsTab>(scope === "dock" ? "dock" : "general");
  const [mode, setMode] = useState<StartMode | null>(null); // null = ładowanie
  const [autostart, setAutostartState] = useState<boolean | null>(null); // null = ładowanie
  /** Powód odrzucenia zmiany autostartu (np. build dev) — pod hintem, `role="alert"`. */
  const [autostartError, setAutostartError] = useState<string | null>(null);
  const {
    settings,
    loaded: settingsLoaded,
    setUiPalette,
    applyCustomPalette,
    setUiBackdrop,
    setUiBackdropPattern,
    setSlots,
    setDockScale,
    setIdleOpacity,
    setActiveOpacity,
    setEdge,
    setDockScroll,
    setRemoteArtAuto,
    setArtWebSources,
  } = useSettings();
  const autofetch = useAutofetchProgress(settings.remoteArtAuto);
  /** Picker „Własny kolor" (modal nad panelem); Escape zamyka jego, nie panel. */
  const [colorPickerOpen, setColorPickerOpen] = useState(false);
  /** Komunikat nieuruchomienia przebiegu (inline, w linii statusu grafik). */
  const [autofetchError, setAutofetchError] = useState<string | null>(null);
  const autofetchBusy = autofetch.phase === "running";

  /** Cache grafik: odczyt leniwy przy pierwszym wejściu w kategorię Grafiki. */
  const [cache, setCache] = useState<ArtCacheInfo | null>(null);
  const [cacheBusy, setCacheBusy] = useState(false);
  const [cacheMsg, setCacheMsg] = useState<string | null>(null);
  /** Bez klucza SteamGridDB zablokowany jest tylko auto-fetch (źródła sieciowe
   *  w dialogu grafiki działają niezależnie od klucza). */
  const hasSgdbKey = !!settings.steamgriddbApiKey;

  const refreshCacheInfo = () => {
    void artCacheInfo().then((info) => setCache(info));
  };

  const clearCache = () => {
    if (cacheBusy) return;
    setCacheBusy(true);
    setCacheMsg(null);
    void artCacheClear()
      .then(() => {
        refreshCacheInfo();
        setCacheMsg(t("settings.graphics.cacheCleared"));
      })
      .catch((err: unknown) => {
        console.warn("[settings] art_cache_clear failed:", err);
      })
      .finally(() => setCacheBusy(false));
  };

  /** Diagnostyka: wynik (ZIP) albo komunikat błędu — wynik wyklucza błąd i odwrotnie. */
  const [diag, setDiag] = useState<DiagnosticsReport | null>(null);
  const [diagBusy, setDiagBusy] = useState(false);
  const [diagError, setDiagError] = useState<string | null>(null);

  // Jedno wywołanie naraz; kolejne kliknięcie czyści poprzedni wynik.
  const runDiagnostics = () => {
    if (diagBusy) return;
    setDiagBusy(true);
    setDiag(null);
    setDiagError(null);
    void collectDiagnostics()
      .then((report) => setDiag(report))
      .catch((err: unknown) => {
        console.warn("[settings] collect_diagnostics failed:", err);
        setDiagError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => setDiagBusy(false));
  };

  /** Profil: eksport przez natywny `save` (anulacja nie jest błędem). */
  const [profileExport, setProfileExport] = useState<ProfileExportReport | null>(null);
  const [profileExportBusy, setProfileExportBusy] = useState(false);
  const [profileExportError, setProfileExportError] = useState<string | null>(null);

  const runExportProfile = () => {
    if (profileExportBusy) return;
    setProfileExportBusy(true);
    setProfileExport(null);
    setProfileExportError(null);
    void save({
      defaultPath: t("settings.system.profileExportFileName"),
      filters: [{ name: t("settings.system.profileFilterName"), extensions: ["flprofile"] }],
    })
      .then((dest) => {
        if (!dest) return; // anulowane — bez błędu, bez wyniku
        return exportProfile(dest).then((report) => setProfileExport(report));
      })
      .catch((err: unknown) => {
        console.warn("[settings] export_profile failed:", err);
        setProfileExportError(err instanceof Error ? err.message : String(err));
      })
      .finally(() => setProfileExportBusy(false));
  };

  /** Profil: wybór pliku do importu; niepusty `importPath` otwiera modal trybu. */
  const [importPath, setImportPath] = useState("");
  const [importError, setImportError] = useState<string | null>(null);
  const [importReport, setImportReport] = useState<ProfileImportReport | null>(null);

  const pickImportFile = () => {
    setImportError(null);
    void open({
      multiple: false,
      filters: [{ name: t("settings.system.profileFilterName"), extensions: ["flprofile"] }],
    })
      .then((src) => {
        if (typeof src === "string" && src !== "") setImportPath(src);
      })
      .catch((err: unknown) => {
        console.warn("[settings] import picker failed:", err);
        setImportError(err instanceof Error ? err.message : String(err));
      });
  };

  // Import robi modal (`ProfileImportDialog`) przez ten handler; odrzucenie wraca
  // do modala jako błąd, a linia w wierszu dostaje ten sam komunikat.
  const runImportProfile = (mode: ProfileImportMode): Promise<void> => {
    setImportError(null);
    return importProfile(importPath, mode)
      .then(async (report) => {
        // Import zmienił `library.json` — stany czytane przez okno muszą się przeliczyć.
        await refreshLibrary();
        void refetchAllGames();
        setImportReport(report);
      })
      .catch((err: unknown) => {
        console.warn("[settings] import_profile failed:", err);
        setImportError(err instanceof Error ? err.message : String(err));
        throw err;
      });
  };

  // Stan początkowy z backendu (poza Tauri → "app" / false).
  useEffect(() => {
    let alive = true;
    void getStartMode().then((m) => {
      if (alive) setMode(m);
    });
    void getAutostart().then((v) => {
      if (alive) setAutostartState(v);
    });
    return () => {
      alive = false;
    };
  }, []);

  // Escape zamyka modal — chyba że otwarty jest modal importu profilu albo
  // picker koloru: wtedy Esc należy do niego (zamyka tylko jego), a panel zostaje.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (colorPickerOpen) {
        setColorPickerOpen(false);
        return;
      }
      if (importPath !== "") return;
      onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose, importPath, colorPickerOpen]);

  // Optymistyczna zmiana trybu; błąd → powrót do poprzedniej wartości.
  const selectMode = (next: StartMode) => {
    if (next === mode) return;
    const prev = mode;
    setMode(next);
    void setStartMode(next).catch((err) => {
      console.warn("[settings] set_start_mode failed:", err);
      setMode(prev);
    });
  };

  // Optymistyczna zmiana autostartu; `ok: false` z backendu → powrót i powód pod hintem.
  const toggleAutostart = (next: boolean) => {
    const prev = autostart;
    setAutostartState(next);
    setAutostartError(null);
    void setAutostart(next).then((result) => {
      if (!result.ok) {
        setAutostartState(prev);
        setAutostartError(result.error);
      }
    });
  };

  // Auto-pobieranie dla całej biblioteki: wynik idzie eventem, tu tylko
  // powód nieuruchomienia (albo błąd invoke) trafia do linii statusu.
  const refreshArtwork = () => {
    setAutofetchError(null);
    void autofetchMissingArt()
      .then((report) => {
        if (report.started) return;
        switch (report.reason) {
          case "disabled":
            setAutofetchError(t("settings.graphics.autofetchOff"));
            break;
          case "no_api_key":
            setAutofetchError(t("settings.graphics.autofetchNoKey"));
            break;
          case "already_running":
            setAutofetchError(t("settings.graphics.autofetchRunning"));
            break;
          default:
            setAutofetchError(t("settings.graphics.autofetchError"));
        }
      })
      .catch((err: unknown) => {
        console.warn("[settings] autofetch_missing_art failed:", err);
        setAutofetchError(t("settings.graphics.autofetchError"));
      });
  };

  // Przebieg ruszył (event postępu) → komunikat błędu nie jest już aktualny.
  useEffect(() => {
    if (autofetch.phase !== "idle") setAutofetchError(null);
  }, [autofetch.phase]);

  // Wejście w kategorię Grafiki: tylko odczyt cache. Przełączniki pokazują
  // faktyczne wartości z configu — żadnej migracji ani wyrównywania kluczy.
  useEffect(() => {
    if (tab === "graphics" && settingsLoaded) refreshCacheInfo();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tab, settingsLoaded]);

  // Atrybut `data-settings-open` na <html>: filtrujemy wyłącznie powłokę okna
  // głównego (`[data-settings-open] .app-surface`), a CSS nie widzi
  // stanu Reacta. Panel `embedded` (popup docka) niczego nie ustawia — dock ma
  // własne, przezroczyste tło.
  useEffect(() => {
    if (embedded) return;
    document.documentElement.dataset.settingsOpen = "";
    return () => {
      delete document.documentElement.dataset.settingsOpen;
    };
  }, [embedded]);

  // Powłoka: modal w oknie głównym albo panel w oknie-popupie docka (bez backdropu
  // i bez cienia — popup docka jest przezroczysty, patrz DESIGN.md 2026-11-23).
  const rootCls = embedded
    ? "h-full w-full"
    : "modal-scrim fixed inset-0 z-50 grid transform-gpu place-items-center bg-black/60";
  const panelCls =
    // `relative` = kotwica overlayu pickera koloru (`absolute inset-0` w panelu,
    // więc przyciemniona jest tylko karta ustawień).
    "relative flex flex-col overflow-hidden bg-panel transform-gpu " +
    (embedded
      ? // Popup docka: 12 px wewnątrz (skala odstępów), bo okno dokłada już
        // własne `p-2` — 16 + 8 dawało 24 px podwójnej ramki na 520 px szerokości.
        "h-full w-full p-3 v2-sq-md border border-white/10"
      : // Stała wysokość (etap 14): prostokąt panelu nie zmienia się przy
        // przełączaniu kategorii — także gdy któraś kolumna dostaje pasek.
        // 720 px klienta → 86vh = 619 px; max-h zostaje jako zabezpieczenie.
        // Promień 14 px (`v2-sq-lg`, squircle), hairline `white/10`.
        // Rozmiar i padding bez zmian.
        "h-[min(620px,86vh)] max-h-[86vh] w-[min(780px,calc(100%-24px))] p-4 " +
        "v2-sq-lg border border-white/10 shadow-[0_18px_50px_rgb(0_0_0/0.55)]") +
    // Natywny tor suwaka (`SettingsSliderRow`) bierze kolor
    // akcentu z `accent-color`. Nadpisujemy go z panelu jednym descendantem
    // (`input` = specyficzność 0,1,1 > klasa `accent-accent` na samym polu),
    // więc suwak nie wymaga propsa wariantu ani zmiany w drugim pliku.
    " [&_input]:accent-white/60";
  // Nagłówek stoi, a pod nim dwie niezależne kolumny scrolla: nawigacja kategorii
  // (lewa, 190 px) i treść (prawa). Odstęp sekcji ma **jedno źródło** — `contentCls`:
  // 12 px (`mt-3`) w obu wariantach (classic 16 px przepełniał Ogólne o 2 px i
  // włączał pasek); sekcje w JSX nie noszą marginesu.
  const navCls =
    "scroll-settings flex w-[190px] flex-shrink-0 flex-col gap-1 overflow-y-auto border-r border-edge pr-3";
  // Pasek treści stoi **przy prawej krawędzi karty**: ujemny prawy margines
  // wynosi kolumnę do wewnętrznej krawędzi panelu (p-4, w popupie docka p-3),
  // a `pr-*` przywraca odstęp tekstu od paska — suma (padding panelu + gutter)
  // zostaje ta sama, więc treść się nie przesuwa.
  const contentCls =
    "scroll-settings min-h-0 flex-1 overflow-y-auto pb-6 [&>section:first-child]:mt-0 [&>section]:mt-3 " +
    (embedded ? "-mr-3 pr-3" : "-mr-4 pr-4");

  return (
    <div
      className={rootCls}
      onClick={embedded ? undefined : onClose}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("settings.title")}
        onClick={(e) => e.stopPropagation()}
        className={panelCls}
      >
        {/* Nagłówek */}
        <div className="flex flex-shrink-0 items-center justify-between pl-0.5">
          <h2 className="m-0 text-base font-semibold text-ink">{t("settings.title")}</h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("settings.close")}
            className="grid h-7 w-7 place-items-center rounded-md text-muted hover:bg-control hover:text-ink"
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        {/* Nawigacja kategorii + treść: dwie niezależne kolumny scrolla. W popupie
            docka (`scope="dock"`) nawigacja znika — zostaje sama kategoria Dock. */}
        <div className="mt-3 flex min-h-0 flex-1 gap-4">
          {scope === "all" && (
            <nav
              role="tablist"
              aria-orientation="vertical"
              aria-label={t("settings.title")}
              className={navCls}
            >
              {CATEGORIES.map((cat) => (
                <button
                  key={cat.id}
                  type="button"
                  role="tab"
                  aria-selected={tab === cat.id}
                  onClick={() => setTab(cat.id)}
                  className={navItemClass(tab === cat.id)}
                >
                  {t(cat.key)}
                </button>
              ))}
            </nav>
          )}

          <div role="tabpanel" className={contentCls}>
          {tab === "general" && (
            <>

              {/* Sekcja: Uruchamianie */}
              <section className="flex flex-col gap-2">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.startupSection")}
                </h3>
                {mode !== null && (
                  <>
                    <ModeOption
                      name="start-mode"
                      value="app"
                      label={t("settings.modeApp")}
                      hint={t("settings.modeAppHint")}
                      checked={mode === "app"}
                      onSelect={() => selectMode("app")}
                    />
                    <ModeOption
                      name="start-mode"
                      value="dock"
                      label={t("settings.modeDock")}
                      hint={t("settings.modeDockHint")}
                      checked={mode === "dock"}
                      onSelect={() => selectMode("dock")}
                    />
                  </>
                )}
              </section>

              {/* Sekcja: System (autostart / język) */}
              <section className="flex flex-col gap-3">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.systemSection")}
                </h3>
                {autostart !== null && (
                  <label className="flex cursor-pointer items-start gap-2.5 pl-0.5">
                    <input
                      type="checkbox"
                      checked={autostart}
                      onChange={(e) => toggleAutostart(e.target.checked)}
                      className="mt-0.5 h-5 w-5 accent-white/60"
                    />
                    <span className="flex min-w-0 flex-col gap-0.5">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.system.autostart")}
                      </span>
                      <span className="text-xs leading-[1.4] text-muted">
                        {t("settings.system.autostartHint")}
                      </span>
                      {autostartError && (
                        <span role="alert" className="text-xs leading-[1.4] text-danger">
                          {autostartError}
                        </span>
                      )}
                    </span>
                  </label>
                )}
                {/* Diagnostyka: jeden wiersz akcji (etykieta + hint po lewej, przycisk
                    po prawej) w rytmie autostartu; wynik — linia + ścieżka pod nim. */}
                <div className="flex flex-col gap-1">
                  <div className="flex items-start gap-2 pl-0.5">
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.system.diagnostics")}
                      </span>
                      {!diag && (
                        <span className="text-xs leading-[1.4] text-muted">
                          {t("settings.system.diagnosticsHint")}
                        </span>
                      )}
                    </span>
                    <button
                      type="button"
                      onClick={runDiagnostics}
                      disabled={diagBusy}
                      className="mt-0.5 whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60"
                    >
                      {diagBusy
                        ? t("settings.system.diagnosticsBusy")
                        : t("settings.system.diagnosticsButton")}
                    </button>
                  </div>
                  {diag && (
                    <div className="flex flex-col gap-1 pl-0.5">
                      <span aria-live="polite" className="text-xs leading-[1.4] text-muted">
                        {t("settings.system.diagnosticsSaved", {
                          name: diag.path.split(/[\\/]/).pop() ?? diag.path,
                          size: formatBytes(diag.bytes, lang),
                        })}
                      </span>
                      <input
                        readOnly
                        value={diag.path}
                        aria-label={t("settings.system.diagnostics")}
                        onFocus={(e) => e.currentTarget.select()}
                        className="h-7 w-full min-w-0 rounded-md border border-line-strong bg-panel px-2 text-xs text-ink outline-none"
                      />
                    </div>
                  )}
                  {diagError && (
                    <Tooltip content={diagError} variant="multiline" describe>
                      <span className="pl-0.5 text-xs leading-[1.4] text-danger">
                        {t("settings.system.diagnosticsError")}
                      </span>
                    </Tooltip>
                  )}
                </div>
                {/* Eksport profilu: ten sam wiersz akcji co diagnostyka (etykieta/hint
                    po lewej, przycisk po prawej), wynik — linia „Zapisano: …". */}
                <div className="flex flex-col gap-1">
                  <div className="flex items-start gap-2 pl-0.5">
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.system.profileExport")}
                      </span>
                      {!profileExport && (
                        <span className="text-xs leading-[1.4] text-muted">
                          {t("settings.system.profileExportHint")}
                        </span>
                      )}
                    </span>
                    <button
                      type="button"
                      onClick={runExportProfile}
                      disabled={profileExportBusy}
                      className="mt-0.5 whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60"
                    >
                      {profileExportBusy
                        ? t("settings.system.profileExportBusy")
                        : t("settings.system.profileExportButton")}
                    </button>
                  </div>
                  <div aria-live="polite" className="flex flex-col gap-1 pl-0.5">
                    {profileExport && (
                      <span className="text-xs leading-[1.4] text-muted">
                        {t("settings.system.profileExportSaved", {
                          name: profileExport.path.split(/[\\/]/).pop() ?? profileExport.path,
                          size: formatBytes(profileExport.bytes, lang),
                        })}
                      </span>
                    )}
                  </div>
                  {profileExportError && (
                    <Tooltip content={profileExportError} variant="multiline" describe>
                      <span className="pl-0.5 text-xs leading-[1.4] text-danger">
                        {t("settings.system.profileExportError")}
                      </span>
                    </Tooltip>
                  )}
                </div>
                {/* Import profilu: wybór pliku natywnym `open` → modal trybu
                    (`ProfileImportDialog`); wynik — liczby z raportu, naprawa osobno. */}
                <div className="flex flex-col gap-1">
                  <div className="flex items-start gap-2 pl-0.5">
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.system.profileImport")}
                      </span>
                      {!importReport && (
                        <span className="text-xs leading-[1.4] text-muted">
                          {t("settings.system.profileImportHint")}
                        </span>
                      )}
                    </span>
                    <button
                      type="button"
                      onClick={pickImportFile}
                      className="mt-0.5 whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60"
                    >
                      {t("settings.system.profileImportButton")}
                    </button>
                  </div>
                  <div aria-live="polite" className="flex flex-col gap-1 pl-0.5">
                    {importReport && (
                      <span className="text-xs leading-[1.4] text-muted">
                        {t("settings.system.profileImportResult", {
                          added: importReport.added,
                          replaced: importReport.replaced,
                          skipped: importReport.skipped,
                          assets: importReport.assets_restored,
                        })}
                      </span>
                    )}
                    {importReport && importReport.needs_repair > 0 && (
                      <span className="text-xs leading-[1.4] text-accent">
                        {t("settings.system.profileImportNeedsRepair", {
                          count: importReport.needs_repair,
                        })}
                      </span>
                    )}
                  </div>
                  {importError && (
                    <Tooltip content={importError} variant="multiline" describe>
                      <span className="pl-0.5 text-xs leading-[1.4] text-danger">
                        {t("settings.system.profileImportError")}
                      </span>
                    </Tooltip>
                  )}
                </div>
                {/* Język: 3 segmenty w jednym rzędzie */}
                <div className="flex flex-col gap-1.5">
                  <span className="pl-0.5 text-sm font-medium text-ink">
                    {t("settings.language")}
                  </span>
                  <div
                    role="group"
                    aria-label={t("settings.language")}
                    className="flex gap-1.5"
                  >
                    {LANG_OPTIONS.map((l) => (
                      <button
                        key={l}
                        type="button"
                        aria-pressed={langPref === l}
                        onClick={() => setLangPref(l)}
                        className={
                          "flex-1 rounded-md border px-1 py-1.5 text-xs transition-colors " +
                          segmentClass(langPref === l)
                        }
                      >
                        {t(`settings.lang.${l}`)}
                      </button>
                    ))}
                  </div>
                </div>
              </section>

              {/* Sekcja: Aktualizacje (ręczne sprawdzanie + akcja wydania) */}
              <UpdatesSection />

            </>
          )}

          {/* Kategoria: Wygląd (`ui_palette` / `ui_backdrop_pattern` /
              `ui_backdrop`). Jedna kompozycja pionowa bez przewijania:
              780×620 zostawia 522 px na treść, układ zajmuje ~398 px.
              Każda sekcja na pełną szerokość 532 px (palety 2×3, wzory 1×3,
              typ tła 2×2); odstępy między sekcjami mają **jedno źródło** —
              `contentCls` (`[&>section]:mt-3`), więc sekcje w JSX nie noszą
              marginesu (stąd fragment: sekcje są bezpośrednimi dziećmi
              panelu zakładki). */}
          {tab === "appearance" && (
            <>
              <section className="flex flex-col gap-2">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.uiPalette.title")}
                </h3>
                {/* 5 presetów (graphite→amber) + własny kolor = 2 kolumny × 3
                    rzędy; wiersze `dense` (~47,6 px) bez zmian. */}
                <div className="grid grid-cols-2 gap-1.5">
                  {(["graphite", "navy", "plum", "moss", "amber"] as const).map((p) => (
                    <ModeOption
                      key={p}
                      name="ui-palette"
                      value={p}
                      label={t(`settings.uiPalette.${p}`)}
                      hint={t(`settings.uiPalette.${p}Hint`)}
                      checked={settings.uiPalette === p}
                      onSelect={() => setUiPalette(p)}
                      dense
                    />
                  ))}
                  {/* Szósta pozycja: własny kolor jako **baza palety**. Ten sam
                      wiersz co `ModeOption`, ale `<button>`: klik zawsze otwiera
                      picker (także gdy już zaznaczony), a wybór zatwierdza
                      dopiero „Zastosuj" w pickerze. */}
                  <button
                    type="button"
                    aria-pressed={settings.uiPalette === "custom"}
                    onClick={() => setColorPickerOpen(true)}
                    className={modeRowClass(settings.uiPalette === "custom", true) + " min-w-0 text-left"}
                  >
                    <RadioDot checked={settings.uiPalette === "custom"} />
                    {/* Swatch przeniesiony za napis (2026-12-12): kropka
                        radio → tekst → kolor bazy przy prawej krawędzi. */}
                    <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.uiPalette.custom")}
                      </span>
                      <span className="text-xs leading-[1.3] text-muted">
                        {t("settings.uiPalette.customHint")}
                      </span>
                    </span>
                    <span
                      aria-hidden="true"
                      style={{ backgroundColor: settings.uiPaletteCustom }}
                      className="ml-auto h-4 w-4 flex-shrink-0 self-center rounded-full border border-white/20"
                    />
                  </button>
                </div>
              </section>

              {/* Wzór tła — ortogonalny do intensywności: geometria gradientu,
                  nie jego moc. Trzy chipsy w jednym rzędzie (1×3). */}
              <section className="flex flex-col gap-2">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.uiBackdropPattern.title")}
                </h3>
                <div
                  role="group"
                  aria-label={t("settings.uiBackdropPattern.title")}
                  className="grid grid-cols-3 gap-1.5"
                >
                  {(["glow", "ribbon", "nebula"] as const).map((p) => (
                    <BackdropPatternChip
                      key={p}
                      pattern={p}
                      checked={settings.uiBackdropPattern === p}
                      onSelect={() => setUiBackdropPattern(p)}
                    />
                  ))}
                </div>
              </section>

              {/* Typ tła — 4 opcje w siatce 2×2 (bez `flex-1`/`justify-between`,
                  które rozciągały wiersze na wysokość kolumny). */}
              <section className="flex flex-col gap-2">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.uiBackdrop.title")}
                </h3>
                <div className="grid grid-cols-2 gap-1.5">
                  {(["flat", "light", "medium", "strong"] as const).map((b) => (
                    <ModeOption
                      key={b}
                      name="ui-backdrop"
                      value={b}
                      label={t(`settings.uiBackdrop.${b}`)}
                      hint={t(`settings.uiBackdrop.${b}Hint`)}
                      checked={settings.uiBackdrop === b}
                      onSelect={() => setUiBackdrop(b)}
                      dense
                    />
                  ))}
                </div>
              </section>
            </>
          )}

          {/* Kategoria: Ścieżki platform (`platform_paths`) — cała lista launcherów
              z akcjami Wykryj / Przeglądaj… / Test, przeniesiona z sekcji ogólnych. */}
          {tab === "paths" && <LibrarySection hideHeader />}

          {/* Kategoria: Grafiki i cache (steamgriddb_api_key / igdb_* / art_web_sources / cover_ttl_days) */}
          {tab === "graphics" && (
            <section className="flex flex-col gap-3">
                <div className="flex flex-col gap-1">
                  <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                    {t("settings.graphicsSection")}
                  </h3>
                  <p className="m-0 pl-0.5 text-xs leading-[1.4] text-muted">
                    {t("settings.graphics.hint")}
                  </p>
                </div>
                {settingsLoaded && (
                  <>
                    <KeyRow
                      label={t("settings.graphics.sgdb")}
                      password
                      value={settings.steamgriddbApiKey ?? ""}
                      placeholder={t("settings.graphics.optional")}
                      onSave={setSteamgriddbApiKey}
                    />
                    {/* Dwie niezależne zgody (osobne klucze configu):
                        (a) `remote_art_auto` — auto-pobieranie ikony/bannera nowych gier;
                            wymaga klucza SGDB, ale `checked` pokazuje faktyczny stan.
                        (b) `art_web_sources` — wyszukiwanie okładek w dialogu grafiki;
                            niezależne od (a) i od klucza. */}
                    <SwitchRow
                      label={t("settings.graphics.remoteAuto")}
                      hint={
                        hasSgdbKey
                          ? t("settings.graphics.remoteAutoHint")
                          : t("settings.graphics.remoteAutoNoKey")
                      }
                      checked={settings.remoteArtAuto}
                      disabled={!hasSgdbKey}
                      onChange={setRemoteArtAuto}
                    />
                    <SwitchRow
                      label={t("settings.graphics.webSources")}
                      hint={t("settings.graphics.webSourcesHint")}
                      checked={settings.artWebSources}
                      onChange={setArtWebSources}
                    />
                    {/* Akcja tego samego wariantu co „Przeglądaj…" w LibrarySection:
                        obrys `border-line`, 11 px; stała szerokość, by zmiana etykiety
                        („Pobieranie…") nie ruszała sąsiednich pól. */}
                    <div className="flex pl-0.5">
                      <button
                        type="button"
                        onClick={refreshArtwork}
                        disabled={autofetchBusy}
                        className="min-w-[7rem] whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60"
                      >
                        {autofetchBusy
                          ? t("settings.graphics.autofetchBusy")
                          : t("settings.graphics.autofetchRefresh")}
                      </button>
                    </div>
                    <AutofetchLine status={autofetch} error={autofetchError} />
                    {/* Cache grafik: ścieżka, liczba plików i rozmiar + czyszczenie. */}
                    <div className="flex flex-col gap-1 border-t border-line pt-3">
                      <span className="text-sm font-medium text-ink">
                        {t("settings.graphics.cache")}
                      </span>
                      <span className="break-all text-xs leading-[1.4] text-muted">
                        {cache?.path ?? "—"}
                      </span>
                      <div className="flex items-center gap-2">
                        <span className="text-xs leading-[1.4] text-muted">
                          {cache
                            ? t("settings.graphics.cacheUsage", {
                                files: cache.files,
                                size: formatBytes(cache.bytes, lang),
                              })
                            : "—"}
                        </span>
                        <button
                          type="button"
                          onClick={clearCache}
                          disabled={cacheBusy}
                          className="ml-auto whitespace-nowrap rounded-md border border-line-strong px-2 py-1 text-hint text-muted transition-colors hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60"
                        >
                          {t("settings.graphics.cacheClear")}
                        </button>
                      </div>
                      <span
                        aria-live="polite"
                        className="min-h-[1rem] text-xs leading-[1.4] text-muted"
                      >
                        {cacheMsg}
                      </span>
                    </div>
                    <KeyRow
                      label={t("settings.graphics.igdbId")}
                      value={settings.igdbClientId ?? ""}
                      placeholder={t("settings.graphics.optional")}
                      onSave={setIgdbClientId}
                    />
                    <KeyRow
                      label={t("settings.graphics.igdbSecret")}
                      password
                      value={settings.igdbClientSecret ?? ""}
                      placeholder={t("settings.graphics.optional")}
                      onSave={setIgdbClientSecret}
                    />
                    {/* TTL cache grafik: ten sam suwak co dotąd w „Biblioteka" */}
                    <div className="flex flex-col gap-1">
                      <SliderRow
                        label={t("settings.graphics.ttl")}
                        min={0}
                        max={365}
                        step={1}
                        value={settings.coverTtlDays}
                        format={(v) =>
                          v === 0
                            ? t("settings.graphics.ttlNever")
                            : t("settings.graphics.ttlDays", { n: v })
                        }
                        onChange={setCoverTtlDays}
                      />
                      <span className="pl-0.5 text-xs leading-[1.4] text-muted">
                        {t("settings.graphics.ttlHint")}
                      </span>
                    </div>
                  </>
                )}
              </section>
          )}

          {/* Kategoria: Dock (slots / dock_scale / *_opacity / edge / dock_scroll).
              Ta sama treść w oknie głównym i w popupie docka (`scope="dock"`).
              T4 (2026-12-11): jedna kolumna (`flex flex-col gap-2`) zarówno
              w oknie głównym, jak i w popupie docka (`scope="dock"`), bez
              podglądu kapsuły — kategoria mieści się bez pionowego scrolla
              (pomiar CDP 2026-12-11). */}
          {tab === "dock" && (
            <section
              className={
                scope === "all" ? "w-full" : "flex flex-col gap-2"
              }
            >
              {/* W popupie docka nie ma nawigacji — tytuł panelu + jedna kategoria
                  wystarczą; zdublowany nagłówek „Dock" zjadał 24 px z 292 px treści. */}
              {scope === "all" && (
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("settings.dockSection")}
                </h3>
              )}
              {settingsLoaded && (
                <div
                  className={
                    scope === "all"
                      ? "mt-3 flex flex-col gap-2"
                      : "flex flex-col gap-2"
                  }
                >
                  {/* Liczba kafelków: 3–12 */}
                  <SliderRow
                    label={t("settings.dock.slots")}
                    min={3}
                    max={12}
                    step={1}
                    value={settings.slots}
                    format={(v) => `${v} ${t("settings.dock.slotsUnit")}`}
                    onChange={setSlots}
                    compact
                  />
                  {/* Skala docka: 72–208% (`scale = percent/160` w `dock.rs`; 80% = okno 480×66) */}
                  <SliderRow
                    label={t("settings.dock.scale")}
                    min={72}
                    max={208}
                    step={4}
                    value={settings.dockScale}
                    format={(v) => `${v}%`}
                    onChange={setDockScale}
                    compact
                  />
                  {/* Przezroczystość: spoczynek 0.2–0.9, aktywny 0.3–1 */}
                  <SliderRow
                    label={t("settings.dock.idle")}
                    min={0.2}
                    max={0.9}
                    step={0.01}
                    value={settings.idleOpacity}
                    format={(v) => `${Math.round(v * 100)}%`}
                    onChange={setIdleOpacity}
                    compact
                  />
                  <SliderRow
                    label={t("settings.dock.active")}
                    min={0.3}
                    max={1}
                    step={0.01}
                    value={settings.activeOpacity}
                    format={(v) => `${Math.round(v * 100)}%`}
                    onChange={setActiveOpacity}
                    compact
                  />
                  {/* Krawędź: 5 segmentów w jednym rzędzie */}
                  <div className="flex flex-col gap-1.5">
                    <span className="pl-0.5 text-sm font-medium text-ink">
                      {t("settings.dock.edge")}
                    </span>
                    <div
                      role="group"
                      aria-label={t("settings.dock.edge")}
                      className="flex gap-1.5"
                    >
                      {EDGES.map((e) => (
                        <button
                          key={e}
                          type="button"
                          aria-pressed={settings.edge === e}
                          onClick={() => setEdge(e)}
                          className={
                            "flex-1 rounded-md border px-1 py-1.5 text-xs transition-colors " +
                            segmentClass(settings.edge === e)
                          }
                        >
                          {t(`settings.dock.edge.${e}`)}
                        </button>
                      ))}
                    </div>
                  </div>
                  {/* Sposób przewijania karuzeli: 3 segmenty (strzałki / kółko / oba) */}
                  <div className="flex flex-col gap-1.5">
                    <span className="pl-0.5 text-sm font-medium text-ink">
                      {t("settings.dock.scroll")}
                    </span>
                    <Tooltip content={t("settings.dock.scrollHint")} variant="multiline">
                    <div
                      role="group"
                      aria-label={t("settings.dock.scroll")}
                      // T4: opis trybów nie zajmuje wiersza — ląduje w tooltipie
                      // i w `aria-description` grupy.
                      aria-description={t("settings.dock.scrollHint")}
                      className="flex gap-1.5"
                    >
                      {SCROLL_MODES.map((m) => (
                        <button
                          key={m}
                          type="button"
                          aria-pressed={settings.dockScroll === m}
                          onClick={() => setDockScroll(m)}
                          className={
                            "flex-1 rounded-md border px-1 py-1.5 text-xs transition-colors " +
                            segmentClass(settings.dockScroll === m)
                          }
                        >
                          {t(`settings.dock.scroll.${m}`)}
                        </button>
                      ))}
                    </div>
                    </Tooltip>
                  </div>
                </div>
              )}
            </section>
          )}
          </div>
        </div>

        {/* Picker koloru nad treścią panelu (własny overlay); montowany tylko gdy
            otwarty, więc draft zawsze startuje z bieżącej bazy palety. */}
        {colorPickerOpen && (
          <ColorPickerDialog
            initialHex={settings.uiPaletteCustom}
            recent={settings.uiPaletteRecent}
            onCancel={() => setColorPickerOpen(false)}
            onApply={(hex) => {
              applyCustomPalette(hex);
              setColorPickerOpen(false);
            }}
          />
        )}
      </div>
      {importPath !== "" && (
        <ProfileImportDialog
          path={importPath}
          onClose={() => setImportPath("")}
          onSubmit={runImportProfile}
        />
      )}
    </div>
  );
}
