/**
 * Dialog wyboru grafiki gry (PPM na kafelku → „Zmień grafikę…").
 * Plik użytkownika najpierw przechodzi walidację backendu (`inspect_art_file`):
 * podgląd + wymiary/rozmiar/proporcje przed zapisem, `errors` blokują zapis,
 * `warnings` tylko ostrzegają (limit bajtów liczy backend, nie UI).
 * Jedno zaznaczenie przed zapisem dla obu źródeł: plik z dysku (`inspect_art_file`)
 * i propozycja SteamGridDB (`sgdb_candidates`) tylko ustawiają podgląd i ring;
 * plik SGDB jest pobierany (`download_art_url`) dopiero przy „Zapisz", więc
 * „Anuluj wybór" nie zostawia plików w cache.
 * Reset: „Przywróć domyślną" usuwa override wybranego rodzaju (`path: null`).
 * Po udanym zapisie `notifyArtChanged()` — cache grafiki i rewizja gier: dock,
 * QuickLaunch i siatka widzą zmianę od razu.
 * Modal jak SettingsDialog: `rounded-xl bg-panel`, Esc / klik w overlay zamyka,
 * Tab krąży wewnątrz panelu, fokus wraca do kafelka.
 */
import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import type { Game } from "../data/mock";
import {
  downloadArtUrl,
  fileSrc,
  inspectArtFile,
  localArtVariants,
  previewArtFile,
  setGameArt,
  sgdbCandidates,
  stageWebArt,
  webArtCandidates,
  type ArtInspection,
  type LocalArtVariant,
  type SgdbCandidate,
  type WebArtCandidate,
} from "../lib/api";
import { getLang, t, useLang } from "../lib/i18n";
import { useSettings } from "../lib/settings";
import { TILE_THUMB_MIN_WIDTH } from "../lib/tile";
import { notifyArtChanged, resetGameArt, useGameArt } from "../lib/useGameArt";
import { Tooltip } from "./Tooltip";

interface ArtworkDialogProps {
  game: Game;
  onClose: () => void;
}

type ArtKind = "grid" | "icon";

type Busy = "pick" | "clear" | "save" | "candidates" | null;

/** Jedno zaznaczenie przed zapisem, niezależne od źródła. `kind` przypina je do
 *  zakładki (zmiana rodzaju waliduje plik z dysku ponownie, wybór SGDB/sieci czyści);
 *  `path` ma tylko plik z dysku i kandydat z sieci po etapowaniu (backend zapisuje go
 *  w `covers/{platform}/{id}/web_stage/`), propozycja SGDB niesie `candidate` (URL + wymiary).
 *  Zapis możliwy w `ready` / `warning` / `selected`; `inspecting` i `blocked` nie. */
type PendingArt =
  | { stage: "idle" }
  | { stage: "inspecting"; kind: ArtKind; source: "disk"; path: string }
  | { stage: "ready"; kind: ArtKind; source: "disk" | "web"; inspection: ArtInspection }
  | { stage: "warning"; kind: ArtKind; source: "disk" | "web"; inspection: ArtInspection }
  | { stage: "blocked"; kind: ArtKind; source: "disk"; path: string; errors: string[] }
  | { stage: "selected"; kind: ArtKind; source: "sgdb"; candidate: SgdbCandidate };

/** Rodzaj w dialogu (`grid`/`icon`) → rodzaj walidacji w backendzie. */
const INSPECT_KIND: Record<ArtKind, "cover" | "icon"> = { grid: "cover", icon: "icon" };

/** Ile lokalnych propozycji renderujemy (backend zwraca max 60). */
const LOCAL_LIMIT = 24;

/** Kadr kafla wyboru wg rodzaju: okładka **16:9**, ikona 1:1.
 *  Świadomie NIE `208/97` jak kafel listy: propozycje mają różne proporcje źródeł
 *  (600×900, 460×215, 1920×620), a 16:9 (1,78) kadruje mniej z pionu niż 2,14:1;
 *  dokładny kadr kafla pokazuje podgląd po lewej (`PREVIEW_SLOT`, `aspect-[208/97]`),
 *  więc miniatura nie musi go udawać. `object-cover` kadruje środek. */
const TILE_ASPECT: Record<ArtKind, string> = { grid: "aspect-video", icon: "aspect-square" };

/** Siatka kafli: okładki — `minmax(TILE_THUMB_MIN_WIDTH, 1fr)` z `lib/tile.ts`,
 *  więc przy kolumnie akcji ~302 px wychodzą **2 kolumny** po ~147 px (nie 1 jak przy
 *  stałych 148 px); szerokość dalej płynna, ale nigdy poniżej 140 px.
 *  Ikony — 3 × 96 px = kafel docka. Odstęp `gap-2` (8 px) w obu siatkach. */
const TILE_GRID: Record<ArtKind, string> = {
  grid: "grid gap-2",
  icon: "grid grid-cols-3 gap-2",
};

/** Kolumny tylko dla okładek (ikony zostają na `grid-cols-3`). */
const TILE_COLUMNS: Record<ArtKind, string | undefined> = {
  grid: `repeat(auto-fill, minmax(${TILE_THUMB_MIN_WIDTH}px, 1fr))`,
  icon: undefined,
};

/** Styl wspólny dla obu siatek kafli w dialogu. */
const tileGridStyle = (kind: ArtKind) => ({ gridTemplateColumns: TILE_COLUMNS[kind] });

/** Podgląd = **1:1 geometria kafelka**, nie „ładniejszy": ten sam kadr i ta sama
 *  wielkość, więc dialog pokazuje dokładnie to, co użytkownik widzi w liście.
 *  Okładka: kafel `CoverTile` 208×97 (`aspect-[208/97]`, `rounded-lg`).
 *  Ikona: kafel docka 96×96 (`v2-sq-sm` — 10 px squircle, jak kafel docka).
 *  Szerokość stała, wysokość wyłącznie z proporcji (żadnego sztywnego `h-[…]`):
 *  wczytanie obrazu, spinner i podmiana kandydata nie przesuwają układu. */
const PREVIEW_SLOT: Record<ArtKind, string> = {
  grid: "aspect-[208/97] w-[208px] rounded-lg",
  icon: "aspect-square w-[96px] v2-sq-sm",
};

/** Sekcja „Z dysku": `idle` do pierwszego „Skanuj dysk", potem ładowanie / lista / błąd. */
type LocalState =
  | { stage: "idle" }
  | { stage: "loading" }
  | { stage: "ready"; items: LocalArtVariant[] }
  | { stage: "error"; message: string };

/** Sekcja „Z sieci": ten sam kształt co „Z dysku" (leniwy przycisk, lista, błąd). */
type WebState =
  | { stage: "idle" }
  | { stage: "loading" }
  | { stage: "ready"; items: WebArtCandidate[] }
  | { stage: "error"; message: string };

const IMAGE_FILTERS = [{ name: "Obrazy", extensions: ["jpg", "jpeg", "png", "webp", "bmp"] }];

/** Rozmiar pliku z sufiksem: `B` (< 1 KiB), `KB` całkowite (< 1 MiB), inaczej `MB`
 *  z jednym miejscem po przecinku (pl: przecinek, en: kropka). Złe wejście → „—". */
function formatSize(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  const value = (bytes / (1024 * 1024)).toFixed(1);
  return `${getLang() === "pl" ? value.replace(".", ",") : value} MB`;
}

/** Przełącznik rodzaju grafiki — dwa segmenty, styl jak w SettingsDialog. */
function KindSwitch({
  kind,
  onChange,
}: {
  kind: ArtKind;
  onChange: (k: ArtKind) => void;
}) {
  const options: readonly ArtKind[] = ["grid", "icon"];
  return (
    <div role="group" aria-label={t("artDialog.kind.grid")} className="flex w-fit gap-1.5">
      {options.map((k) => (
        <button
          key={k}
          type="button"
          aria-pressed={kind === k}
          onClick={() => onChange(k)}
          className={
            "rounded-md border px-2 py-1.5 text-xs transition-colors " +
            (kind === k
              ? "border-accent bg-panel-deep text-ink"
              : "border-line-strong text-muted hover:border-line-strong hover:text-ink")
          }
        >
          {t(`artDialog.kind.${k}`)}
        </button>
      ))}
    </div>
  );
}

/** Kafel lokalnej propozycji: miniatura z asset protocol + podpis `źródło · w×h`.
 *  Klik tylko wybiera kandydata (walidacja/podgląd/zapis w dialogu, ta sama ścieżka
 *  co plik z „Wybierz plik…"). Kadr wg rodzaju: okładka 16:9 (poziomo) / ikona 1:1. */
function LocalThumb({
  variant,
  kind,
  caption,
  selected,
  overrideSrc,
  disabled,
  onPick,
}: {
  variant: LocalArtVariant;
  kind: ArtKind;
  caption: string;
  selected: boolean;
  /** Podgląd świeżo zapisanej grafiki (data URL z `preview_art_file`) — zastępuje
   *  bitmapę spod tej samej ścieżki w cache WebView2 po zapisie. */
  overrideSrc?: string | null;
  disabled: boolean;
  onPick: (v: LocalArtVariant) => void;
}) {
  const [broken, setBroken] = useState(false);
  const src = overrideSrc ?? fileSrc(variant.path);
  // Nowe źródło (np. data URL po zapisie) = nowa próba, poprzedni błąd nie zostaje.
  useEffect(() => setBroken(false), [src]);
  return (
    <Tooltip content={caption}>
    <button
      type="button"
      onClick={() => onPick(variant)}
      disabled={disabled}
      aria-label={caption}
      aria-pressed={selected}
      className="group flex w-full cursor-pointer flex-col gap-1 text-left disabled:cursor-wait disabled:opacity-50"
    >
      <span
        className={
          "block w-full overflow-hidden rounded-md border bg-panel-deep transition-colors " +
          TILE_ASPECT[kind] +
          (selected ? " border-accent" : " border-line group-hover:border-line-strong")
        }
      >
        {src && !broken && (
          <img
            src={src}
            alt=""
            loading="lazy"
            onError={() => setBroken(true)}
            className="h-full w-full object-cover"
          />
        )}
      </span>
      <span className="w-full truncate text-hint leading-[1.3] text-muted">{caption}</span>
    </button>
    </Tooltip>
  );
}

/** Kafel kandydata z sieci: miniatura `thumb` (`*.steamstatic.com`, CSP `img-src`)
 *  + podpis `źródło · w×h`. Kafel bez obrazka (`thumb: null` albo błąd wczytania)
 *  zostaje pustym prostokątem `bg-panel-deep` — nigdy złamana ikona.
 *  Kadr i siatka identyczne jak w sekcji SteamGridDB (`TILE_ASPECT`/`TILE_GRID`). */
function WebThumb({
  candidate,
  kind,
  caption,
  selected,
  disabled,
  onPick,
}: {
  candidate: WebArtCandidate;
  kind: ArtKind;
  caption: string;
  selected: boolean;
  disabled: boolean;
  onPick: (c: WebArtCandidate) => void;
}) {
  const [broken, setBroken] = useState(false);
  const src = candidate.thumb;
  // Nowy URL = nowa próba; błąd poprzedniej miniatury nie zostaje na kaflu.
  useEffect(() => setBroken(false), [src]);
  return (
    <Tooltip content={caption}>
    <button
      type="button"
      onClick={() => onPick(candidate)}
      disabled={disabled}
      aria-label={caption}
      aria-pressed={selected}
      className="group flex w-full cursor-pointer flex-col gap-1 text-left disabled:cursor-wait disabled:opacity-50"
    >
      <span
        className={
          "block w-full overflow-hidden rounded-md border bg-panel-deep transition-colors " +
          TILE_ASPECT[kind] +
          (selected ? " border-accent" : " border-line group-hover:border-line-strong")
        }
      >
        {src && !broken && (
          <img
            src={src}
            alt=""
            loading="lazy"
            onError={() => setBroken(true)}
            className="h-full w-full object-cover"
          />
        )}
      </span>
      <span className="w-full truncate text-hint leading-[1.3] text-muted">{caption}</span>
    </button>
    </Tooltip>
  );
}

/**
 * Modal grafiki gry. Podgląd po lewej w stałym slocie per rodzaj (`PREVIEW_SLOT`;
 * zaznaczenie z dysku lub SGDB, po zapisie — data URL zapisanego pliku), walidacja
 * i propozycje po prawej. Jedno zaznaczenie przed zapisem dla obu źródeł.
 * Przyciski blokowane podczas operacji (`disabled` + `opacity`), bez pełnoekranowych spinnerów.
 */
export default function ArtworkDialog({ game, onClose }: ArtworkDialogProps) {
  useLang();
  // Flaga zgody na źródła sieciowe (`art_web_sources`): sekcja „Z sieci" istnieje
  // tylko przy `true`, więc bez flagi UI dialogu jest identyczne jak dotąd.
  const { settings } = useSettings();
  const [kind, setKind] = useState<ArtKind>("grid");
  const [busy, setBusy] = useState<Busy>(null);
  const [candidates, setCandidates] = useState<SgdbCandidate[] | null>(null);
  const [candNote, setCandNote] = useState<string | null>(null);
  const [local, setLocal] = useState<LocalState>({ stage: "idle" });
  // Sekcja „Z sieci" — renderowana tylko przy `artWebSources` (bez flagi UI bez zmian).
  const [web, setWeb] = useState<WebState>({ stage: "idle" });
  const [webNote, setWebNote] = useState<string | null>(null);
  // URL kandydata, którego plik jest już zaetapowany (ring `accent` na kaflu).
  const [webPicked, setWebPicked] = useState<string | null>(null);
  /** Etapowanie kandydata w backendzie (`stage_web_art`) — własna flaga, bo w tym
   *  czasie `pending` jest `idle` (podgląd pokazuje spinner, jak przy walidacji dysku). */
  const [webStaging, setWebStaging] = useState(false);
  const [pending, setPending] = useState<PendingArt>({ stage: "idle" });
  // Lustro `pending` dla efektu zmiany rodzaju (bez dokładania go do deps).
  const pendingRef = useRef(pending);
  pendingRef.current = pending;
  // Który konkretnie URL się nie wczytał — flaga per-źródło. Sam `boolean`
  // zostawał `true` po resecie (stary plik nadpisania znika z dysku, `<img>`
  // łapie błąd), więc nowa grafika domyślna nie była już pokazywana.
  const [brokenSrc, setBrokenSrc] = useState<string | null>(null);
  const [previewDataUrl, setPreviewDataUrl] = useState<string | null>(null);
  // Dekodowanie kandydata w backendzie (`preview_art_file`) padło — URL-a nie ma,
  // więc błąd trzymamy osobno od `brokenSrc` (błąd konkretnego `<img>`).
  const [previewFailed, setPreviewFailed] = useState(false);
  // Świeżo zapisana grafika jako data URL z backendu (`preview_art_file`): zapis SGDB
  // nadpisuje ten sam plik cache, więc `<img>` dostawał identyczny URL — kafel
  // „obecna" trzymał starą bitmapę z cache WebView2 do zamknięcia dialogu.
  const [savedPreview, setSavedPreview] = useState<string | null>(null);
  const savedSeq = useRef(0);
  const inspectSeq = useRef(0);
  const localSeq = useRef(0);
  // Własny licznik sekcji „Z sieci": unieważnia spóźnione `web_art_candidates`
  // i `stage_web_art` po zmianie rodzaju albo po kolejnym kliknięciu kafla.
  const webSeq = useRef(0);
  // Lustro `local` dla efektu zmiany rodzaju (bez dokładania go do deps).
  const localRef = useRef(local);
  localRef.current = local;
  const panelRef = useRef<HTMLDivElement | null>(null);
  const art = useGameArt(game, kind);
  const platform = game.platform ?? "other";

  // Esc zamyka modal; Tab krąży wewnątrz panelu, po zamknięciu fokus wraca na kafelek.
  useEffect(() => {
    const panel = panelRef.current;
    const previous = document.activeElement as HTMLElement | null;
    panel?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        onClose();
        return;
      }
      if (e.key !== "Tab" || !panel) return;
      const focusable = panel.querySelectorAll<HTMLElement>(
        'button:not([disabled]), input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [href], [tabindex]:not([tabindex="-1"])',
      );
      if (focusable.length === 0) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (e.shiftKey && document.activeElement === first) {
        e.preventDefault();
        last.focus();
      } else if (!e.shiftKey && document.activeElement === last) {
        e.preventDefault();
        first.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("keydown", onKey);
      previous?.focus?.();
    };
  }, [onClose]);

  // Zmiana rodzaju = nowe propozycje (stare dotyczyły innego zestawu obrazów).
  // Sekcja „Z sieci" jest porzucana w całości: licznik unieważnia spóźnione
  // odpowiedzi `web_art_candidates`/`stage_web_art`, więc stary kandydat nie
  // wróci już na nowej zakładce.
  useEffect(() => {
    setCandidates(null);
    setCandNote(null);
    webSeq.current += 1;
    setWeb({ stage: "idle" });
    setWebNote(null);
    setWebPicked(null);
    setWebStaging(false);
  }, [kind]);

  /** Zapis grafiki (lub `null` = reset) + emisja zmiany (cache grafiki + rewizja gier).
   *  `null` = zapisano, string = komunikat błędu z backendu (pusty → fallback w locale). */
  const saveArt = async (path: string | null): Promise<string | null> => {
    // Reset (`null`) idzie przez `resetGameArt` — ta sama ścieżka emisji co menu
    // kontekstowe (cache + rewizja + event do docka); zapis pliku emituje niżej.
    const err = path
      ? await setGameArt(platform, game.id, kind, path)
      : await resetGameArt(platform, game.id, kind);
    if (!err) {
      if (path) notifyArtChanged(platform, game.id, kind);
      art.refresh();
      // Podgląd zapisanego pliku dekoduje backend (jak kandydat SGDB): data URL nie
      // przechodzi przez cache bitmap asset protocol, więc nowa grafika jest widoczna
      // od razu także wtedy, gdy ścieżka pliku się nie zmieniła (nadpisanie cache).
      const seq = ++savedSeq.current;
      setSavedPreview(null);
      if (path) {
        void previewArtFile(path, INSPECT_KIND[kind])
          .then((url) => {
            if (seq === savedSeq.current) setSavedPreview(url);
          })
          .catch(() => {
            /* fallback: `art.src` z hooka (nowa ścieżka lub `?v=<rev>`) */
          });
      }
    }
    return err;
  };

  /** Komunikat błędu zapisu: tekst backendu, a gdy pusty — ogólny z locale. */
  const saveErrorNote = (err: string) => err.trim() || t("artDialog.saveError");

  /** Walidacja pliku przed zapisem; odpowiedzi dla starego rodzaju są ignorowane. */
  const inspect = async (path: string, k: ArtKind) => {
    const seq = ++inspectSeq.current;
    setBrokenSrc(null);
    setPending({ stage: "inspecting", kind: k, source: "disk", path });
    try {
      const info = await inspectArtFile(path, INSPECT_KIND[k]);
      if (seq !== inspectSeq.current) return;
      const warned = !info.ratioOk || info.warnings.length > 0;
      setPending(
        info.errors.length > 0
          ? { stage: "blocked", kind: k, source: "disk", path, errors: info.errors }
          : warned
            ? { stage: "warning", kind: k, source: "disk", inspection: info }
            : { stage: "ready", kind: k, source: "disk", inspection: info },
      );
    } catch (err) {
      if (seq !== inspectSeq.current) return;
      // Komunikat z backendu (np. „Plik grafiki nie istnieje") wprost w dialogu.
      setPending({
        stage: "blocked",
        kind: k,
        source: "disk",
        path,
        errors: [err instanceof Error ? err.message : String(err)],
      });
    }
  };

  // Zmiana rodzaju: plik z dysku jest walidowany ponownie (`inspect` ustawia
  // `inspecting` synchronicznie, więc podgląd nie zostaje ze starego rodzaju do
  // czasu odpowiedzi backendu; `inspectSeq` odrzuca spóźnione odpowiedzi).
  // Wybór SGDB i kandydat z sieci znikają razem z listą propozycji — dotyczyły
  // poprzedniego rodzaju.
  useEffect(() => {
    const p = pendingRef.current;
    if (p.stage === "idle") return;
    if (p.source === "sgdb" || p.source === "web") {
      setPending({ stage: "idle" });
      return;
    }
    const path = p.stage === "ready" || p.stage === "warning" ? p.inspection.path : p.path;
    void inspect(path, kind);
  }, [kind]);

  /** Wybór pliku = tylko podgląd + walidacja; zapis dopiero przyciskiem „Zapisz". */
  const pickFile = async () => {
    setBusy("pick");
    setCandNote(null);
    try {
      const path = await open({ multiple: false, directory: false, filters: IMAGE_FILTERS });
      if (typeof path === "string" && path.trim()) await inspect(path, kind);
    } catch (err) {
      console.warn("[ArtworkDialog] wybór pliku nie powiódł się:", err);
    } finally {
      setBusy(null);
    }
  };

  /** „Zapisz" wspólny dla obu źródeł: plik z dysku ma gotową ścieżkę, propozycja
   *  SGDB jest pobierana dopiero teraz (`download_art_url`) — dzięki temu
   *  „Anuluj wybór" nie zostawia pobranych plików w cache gry. */
  const savePending = async () => {
    if (
      pending.stage !== "ready" &&
      pending.stage !== "warning" &&
      pending.stage !== "selected"
    )
      return;
    if (pending.kind !== kind) return;
    setBusy("save");
    setCandNote(null);
    let path: string;
    if (pending.source === "sgdb") {
      const downloaded = await downloadArtUrl(platform, game.id, pending.candidate.url, kind);
      if (!downloaded) {
        setCandNote(t("artDialog.downloadError"));
        setBusy(null);
        return;
      }
      path = downloaded;
    } else {
      path = pending.inspection.path;
    }
    const err = await saveArt(path);
    if (!err) {
      setPending({ stage: "idle" });
      // Zapisany plik nie jest już „wyborem" w sekcji sieci — ring gaśnie.
      setWebPicked(null);
      setWebNote(null);
    } else setCandNote(saveErrorNote(err));
    setBusy(null);
  };

  /** „Anuluj wybór": czyści zaznaczenie (oba źródła) i wraca do zapisanej grafiki
   *  — bez pobierania i bez zapisu; spóźniona walidacja jest odrzucana przez `inspectSeq`. */
  const cancelSelection = () => {
    inspectSeq.current += 1;
    setPending({ stage: "idle" });
    setCandNote(null);
    setWebPicked(null);
    setWebNote(null);
  };

  const resetDefault = async () => {
    setBusy("clear");
    inspectSeq.current += 1; // spóźniona walidacja nie wskrzesi zaznaczenia
    setPending({ stage: "idle" });
    setCandNote(null);
    setWebPicked(null);
    setWebNote(null);
    const err = await saveArt(null);
    if (err) setCandNote(saveErrorNote(err));
    setBusy(null);
  };

  const fetchCandidates = async () => {
    setBusy("candidates");
    setCandNote(null);
    try {
      const res = await sgdbCandidates(platform, game.id, game.title, kind);
      setCandidates(res.candidates);
      if (res.candidates.length === 0) {
        // `reason` z backendu rozróżnia „SGDB nic nie zna" od „trafienie po nazwie nie pasuje".
        setCandNote(
          t(
            res.reason === "name_mismatch"
              ? "artDialog.noResultsNameMismatch"
              : "artDialog.noResults",
          ),
        );
      }
    } catch (err) {
      // Komunikat z backendu (brak klucza, HTTP 401/403…) wprost w notce dialogu.
      setCandidates([]);
      setCandNote(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(null);
    }
  };

  /** Leniwe skanowanie dysku — jawny przycisk (spójne z „Pobierz propozycje" w SGDB),
   *  nie automat przy otwarciu dialogu: backend potrafi skanować kilka sekund. */
  const scanLocal = async (k: ArtKind) => {
    const seq = ++localSeq.current;
    setLocal({ stage: "loading" });
    try {
      const items = await localArtVariants(platform, game.id, INSPECT_KIND[k]);
      if (seq !== localSeq.current) return;
      setLocal({ stage: "ready", items });
    } catch (err) {
      if (seq !== localSeq.current) return;
      setLocal({ stage: "error", message: err instanceof Error ? err.message : String(err) });
    }
  };

  // Po pierwszym skanie zmiana rodzaju przeładowuje listę (inny zestaw plików);
  // przed pierwszym skanem sekcja zostaje w `idle`, żeby nic nie skanowało się samo.
  useEffect(() => {
    if (localRef.current.stage === "idle") return;
    void scanLocal(kind);
  }, [kind]);

  /** Klik propozycji SGDB = tylko zaznaczenie (podgląd z `thumb`, ring `accent`);
   *  pobieranie i zapis dopiero „Zapisz" — ta sama ścieżka co plik z dysku. */
  const pickCandidate = (c: SgdbCandidate) => {
    inspectSeq.current += 1; // porzuca walidację pliku z dysku w toku
    setBrokenSrc(null);
    setCandNote(null);
    setPending({ stage: "selected", kind, source: "sgdb", candidate: c });
  };

  /** Leniwe wyszukiwanie w sieci (ten sam wzorzec co „Skanuj dysk" i SGDB):
   *  jawny przycisk, własny licznik `webSeq` odrzuca spóźnione odpowiedzi po
   *  zmianie rodzaju. Pusta lista = komunikat `artDialog.webEmpty` w slocie sekcji. */
  const fetchWeb = async () => {
    const seq = ++webSeq.current;
    setWeb({ stage: "loading" });
    setWebNote(null);
    try {
      const items = await webArtCandidates(platform, game.id, game.title, kind);
      if (seq !== webSeq.current) return;
      setWeb({ stage: "ready", items });
    } catch (err) {
      if (seq !== webSeq.current) return;
      // Surowy komunikat backendu idzie w `title`, wiersz zostaje jednym zdaniem
      // z locale — ten sam układ co błąd sekcji „Z dysku".
      setWeb({ stage: "error", message: err instanceof Error ? err.message : String(err) });
    }
  };

  /** Klik kandydata z sieci: najpierw `stage_web_art` (pobranie + walidacja po stronie
   *  Rusta; plik po odrzuceniu jest już usunięty przez backend), dopiero potem
   *  zaznaczenie z `inspection.path` — podgląd i „Zapisz" idą tą samą ścieżką co plik
   *  z dysku (`preview_art_file`, `set_game_art`). Błąd = komunikat, zero zapisu. */
  const pickWeb = async (c: WebArtCandidate) => {
    const k = kind;
    const seq = ++webSeq.current;
    inspectSeq.current += 1; // porzuca walidację pliku z dysku w toku
    setBrokenSrc(null);
    setWebNote(null);
    setWebPicked(null);
    setPending({ stage: "idle" }); // poprzednie zaznaczenie nie zostaje w kadrze
    setWebStaging(true);
    try {
      // Kandydat musi przejść przez backend: `stage_web_art` pobiera plik i zwraca
      // parę `{ path, inspection }` — typ `StagedWebArt` z `lib/api.ts`.
      const staged = await stageWebArt(platform, game.id, c.url, k);
      if (seq !== webSeq.current) return;
      const warned = !staged.inspection.ratioOk || staged.inspection.warnings.length > 0;
      setPending({
        stage: warned ? "warning" : "ready",
        kind: k,
        source: "web",
        inspection: staged.inspection,
      });
      setWebPicked(c.url);
    } catch (err) {
      if (seq !== webSeq.current) return;
      // Zero `setPending`: odrzucony plik nie jest zaznaczeniem i nie da się zapisać.
      setWebNote(err instanceof Error ? err.message : String(err));
    } finally {
      // Tylko ostatnie etapowanie gasi spinner; przy zmianie rodzaju flagę czyści
      // efekt `[kind]` (spóźniona odpowiedź i tak jest odrzucana przez `webSeq`).
      if (seq === webSeq.current) setWebStaging(false);
    }
  };

  /** Ścieżka pliku z dysku (walidacja + podgląd). Wybór SGDB nie ma lokalnej
   *  ścieżki — plik powstaje dopiero przy „Zapisz". */
  const pendingPath =
    pending.stage === "ready" || pending.stage === "warning"
      ? pending.inspection.path
      : pending.stage === "inspecting" || pending.stage === "blocked"
        ? pending.path
        : null;

  // Podgląd pliku przed zapisem: backend zwraca gotowy data URL (PNG ≤640 px).
  // Jedno zdjęcie w stanie + flaga alive — stare żądanie nie nadpisze nowego,
  // a poprzedni data URL znika przy zmianie ścieżki/rodzaju (bez stashu).
  // Wybór SGDB ma `pendingPath === null`: podglądem jest `candidate.thumb`.
  useEffect(() => {
    let alive = true;
    setPreviewDataUrl(null);
    setBrokenSrc(null);
    setPreviewFailed(false);
    if (!pendingPath) return;
    void previewArtFile(pendingPath, INSPECT_KIND[kind])
      .then((url) => {
        if (alive) setPreviewDataUrl(url);
      })
      .catch(() => {
        if (alive) setPreviewFailed(true);
      });
    return () => {
      alive = false;
    };
  }, [pendingPath, kind]);

  const changeKind = (k: ArtKind) => {
    if (k === kind) return;
    // Podgląd zapisu dotyczy poprzedniego rodzaju — nowy kadr rozwiązuje hook.
    savedSeq.current += 1;
    setSavedPreview(null);
    // Wybór z sieci i jego komunikaty dotyczą poprzedniego rodzaju.
    setWebPicked(null);
    setWebNote(null);
    setKind(k);
    art.refresh();
    // Zaznaczenie: plik z dysku waliduje efekt `[kind]`, wybór SGDB czyści ten sam efekt.
  };

  const inspecting = pending.stage === "inspecting";
  // Spinner kadru: walidacja pliku z dysku albo etapowanie kandydata z sieci.
  const previewBusy = inspecting || webStaging;
  const sgdbPick = pending.stage === "selected" ? pending.candidate : null;
  // Plik z dysku / z sieci: data URL z backendu; SGDB: miniatura z listy (gotowa od razu).
  const pendingSrc = sgdbPick ? sgdbPick.thumb : pendingPath ? previewDataUrl : null;
  const previewSrc = pendingSrc ?? (savedPreview ?? art.src);
  // Błąd dotyczy tylko tego URL-a — po nowej grafice (reset/zapis) kadr wraca.
  const previewBroken = previewFailed || (previewSrc !== null && brokenSrc === previewSrc);
  const info =
    pending.stage === "ready" || pending.stage === "warning" ? pending.inspection : null;
  const kindLabel = t(kind === "grid" ? "artDialog.meta.cover" : "artDialog.meta.icon");
  const metaLine = info
    ? `${info.width} × ${info.height} px · ${formatSize(info.bytes)} · ${kindLabel}`
    : sgdbPick
      ? // Rozmiaru pliku nie znamy przed pobraniem — podajemy wymiary i proporcję.
        `${sgdbPick.width} × ${sgdbPick.height} px · ${kindLabel}`
      : previewBusy
        ? t("artDialog.inspecting")
        : null;
  const validation =
    pending.stage === "blocked"
      ? pending.errors.join(" ")
      : pending.stage === "warning"
        ? t("artDialog.warningRatio")
        : null;

  const blocked = pending.stage === "blocked";
  const hasPending = pending.stage !== "idle";
  const pendingReady =
    (pending.stage === "ready" ||
      pending.stage === "warning" ||
      pending.stage === "selected") &&
    pending.kind === kind;
  // Etapowanie kandydata z sieci blokuje te same kontrolki co własne `busy` —
  // kafel nie da się kliknąć drugi raz, zanim backend nie odpowie.
  const disabled = busy !== null || webStaging;
  const btnCls =
    "rounded-md border border-line-strong bg-panel px-2 py-1.5 text-xs text-ink transition-colors hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";
  const saveCls =
    "rounded-md border border-accent bg-panel px-2 py-1.5 text-xs text-ink transition-colors hover:bg-control disabled:cursor-not-allowed disabled:opacity-50";
  const thumbCls =
    "cursor-pointer overflow-hidden rounded-md border transition-colors disabled:cursor-wait disabled:opacity-50";

  return (
    <div
      className="fixed inset-0 z-50 grid place-items-center bg-black/60"
      onClick={onClose}
      onPointerDown={(e) => e.stopPropagation()}
    >
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-label={game.title}
        tabIndex={-1}
        onClick={(e) => e.stopPropagation()}
        className="max-h-[86vh] w-[min(560px,calc(100%-16px))] overflow-y-auto scroll-thin rounded-xl border border-line bg-panel p-4 shadow-[0_18px_38px_rgb(0_0_0/0.55)] outline-none"
      >
        {/* Nagłówek: nazwa gry */}
        <div className="flex items-center justify-between pl-0.5">
          <h2 className="m-0 truncate text-base font-semibold text-ink">{game.title}</h2>
          <button
            type="button"
            onClick={onClose}
            aria-label={t("artDialog.close")}
            className="grid h-7 w-7 shrink-0 place-items-center rounded-md text-muted hover:bg-control hover:text-ink"
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        {/* Przełącznik rodzaju: Okładka / Ikona */}
        <div className="mt-3">
          <KindSwitch kind={kind} onChange={changeKind} />
        </div>

        <div className="mt-3 flex gap-4">
          {/* Podgląd: STAŁY slot per rodzaj (`PREVIEW_SLOT`) = dokładny kadr i rozmiar
              kafelka, więc wczytanie obrazu, spinner i podmiana kandydata nie zmieniają
              ani szerokości, ani wysokości (wysokość wynika z proporcji kafelka).
              Obraz: `object-cover` bez `object-position` — dokładnie ten sam kadr
              co w `CoverTile` (208×97) i w kaflu ikony w docku (96×96). Wąskie źródło
              dostaje te same pasy/obcięcie co kafelek, nie letterbox. `self-start`
              zostaje: w wierszu flex `stretch` nadpisywałby `aspect-ratio` i rozciągał
              kadr do wysokości prawej kolumny. */}
          <div
            aria-busy={previewBusy}
            className={
              "relative shrink-0 self-start overflow-hidden border border-line bg-panel " +
              PREVIEW_SLOT[kind]
            }
          >
            {previewSrc && !previewBroken ? (
              <img
                key={previewSrc}
                src={previewSrc}
                alt={game.title}
                onError={() => setBrokenSrc(previewSrc)}
                className="block h-full w-full object-cover"
              />
            ) : (
              <div
                className={
                  // Ikona = 96 px kadr, więc dłuższy komunikat błędu dostaje 11 px
                  // (3–4 linie mieszczą się w kaflu); okładka 208×97 zostaje przy 12 px.
                  "grid h-full w-full place-items-center px-2 text-center text-muted " +
                  (kind === "icon" ? "text-status leading-[1.35]" : "text-xs leading-[1.4]")
                }
              >
                {previewBroken
                  ? t("artDialog.previewUnavailable")
                  : pendingPath || art.loading
                    ? t("artDialog.loading")
                    : t("artDialog.none")}
              </div>
            )}
            {previewBusy && (
              <div className="absolute inset-0 grid place-items-center bg-panel-deep/70">
                <span
                  aria-hidden="true"
                  className="h-4 w-4 animate-spin rounded-full border-2 border-line border-t-accent"
                />
              </div>
            )}
          </div>

          <div className="flex min-w-0 flex-1 flex-col gap-3">
            {/* Dwie akcje: plik / reset do grafiki bazowej */}
            <div className="flex flex-wrap gap-2">
              <button type="button" onClick={() => void pickFile()} disabled={disabled} className={btnCls}>
                {t("artDialog.pickFile")}
              </button>
              <button
                type="button"
                onClick={() => void resetDefault()}
                disabled={disabled}
                className={btnCls}
              >
                {t("artDialog.clear")}
              </button>
            </div>

            {/* Zapis/anulowanie: ten sam rząd dla obu źródeł, slot renderowany
                zawsze (niewidoczny bez zaznaczenia) — pojawienie się akcji nie
                zmienia wysokości dialogu i nie przesuwa list pod spodem. */}
            <div
              aria-hidden={!hasPending}
              className={"flex flex-wrap gap-2 " + (hasPending ? "" : "invisible")}
            >
              <button
                type="button"
                onClick={() => void savePending()}
                disabled={disabled || !pendingReady}
                className={saveCls}
              >
                {t("artDialog.save")}
              </button>
              <button
                type="button"
                onClick={cancelSelection}
                disabled={disabled}
                className={btnCls}
              >
                {t("artDialog.cancelSelection")}
              </button>
            </div>

            {/* Metadane i komunikaty walidacji — slot na jedną linię jest
                zarezerwowany (`min-h-4`), więc pojawienie się metadanych nie
                przesuwa sekcji (ten sam wzorzec co slot statusu nad siatką). */}
            <div aria-live="polite" className="flex min-h-4 flex-col gap-1">
              {metaLine && <p className="m-0 text-xs text-muted">{metaLine}</p>}
              {validation && (
                <p
                  className={
                    "m-0 text-xs leading-[1.4] " + (blocked ? "text-danger" : "text-accent")
                  }
                >
                  {validation}
                </p>
              )}
            </div>

            {art.error && <p className="m-0 text-xs text-muted">{art.error}</p>}

            {/* Sekcja „Z dysku": lokalne pliki gry — leniwy skan, klik = ten sam
                podgląd i zapis co „Wybierz plik…" (jedna ścieżka `inspect`/`savePending`) */}
            <section className="flex flex-col gap-2">
              <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                {t("artDialog.local")}
              </h3>
              <div className="flex flex-wrap items-center gap-2">
                <button
                  type="button"
                  onClick={() => void scanLocal(kind)}
                  disabled={disabled || local.stage === "loading"}
                  className={btnCls}
                >
                  {t("artDialog.localScan")}
                </button>
                {local.stage === "loading" && (
                  <span
                    aria-hidden="true"
                    className="h-4 w-4 animate-spin rounded-full border-2 border-line border-t-accent"
                  />
                )}
              </div>
              <div aria-live="polite">
                {local.stage === "ready" && local.items.length === 0 && (
                  <p className="m-0 text-hint leading-[1.4] text-muted">
                    {t("artDialog.localEmpty")}
                  </p>
                )}
                {local.stage === "error" && (
                  <Tooltip content={local.message} variant="multiline" describe>
                  <p
                    className="m-0 text-status leading-[1.4] text-danger"
                  >
                    {t("artDialog.localError")}
                  </p>
                  </Tooltip>
                )}
              </div>
              {local.stage === "error" && (
                <div>
                  <button
                    type="button"
                    onClick={() => void scanLocal(kind)}
                    disabled={disabled}
                    className={btnCls}
                  >
                    {t("artDialog.localRetry")}
                  </button>
                </div>
              )}
              {local.stage === "ready" && local.items.length > 0 && (
                <div className={TILE_GRID[kind]} style={tileGridStyle(kind)}>
                  {local.items.slice(0, LOCAL_LIMIT).map((v) => (
                    <LocalThumb
                      key={v.path}
                      variant={v}
                      kind={kind}
                      caption={`${t(`artDialog.localSource.${v.source}`)} · ${v.width}×${v.height}`}
                      selected={pendingPath === v.path}
                      overrideSrc={v.source === "current" ? savedPreview : null}
                      disabled={disabled}
                      onPick={(picked) => void inspect(picked.path, kind)}
                    />
                  ))}
                </div>
              )}
            </section>

            {/* Sekcja SteamGridDB */}
            <section className="flex flex-col gap-2">
              <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                {t("artDialog.sgdb")}
              </h3>
              <div>
                <button
                  type="button"
                  onClick={() => void fetchCandidates()}
                  disabled={disabled}
                  className={btnCls}
                >
                  {t("artDialog.sgdbFetch")}
                </button>
              </div>
              {candNote && <p className="m-0 text-xs leading-[1.4] text-muted">{candNote}</p>}
              {candidates && candidates.length > 0 && (
                <div className={TILE_GRID[kind]} style={tileGridStyle(kind)}>
                  {candidates.slice(0, 9).map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      aria-label={t("artDialog.sgdb")}
                      aria-pressed={sgdbPick?.id === c.id}
                      onClick={() => pickCandidate(c)}
                      disabled={disabled}
                      className={
                        thumbCls +
                          " " +
                          TILE_ASPECT[kind] +
                          (sgdbPick?.id === c.id
                            ? " border-accent"
                            : " border-line hover:border-accent")
                      }
                    >
                      <img
                        src={c.thumb}
                        alt={game.title}
                        loading="lazy"
                        className="h-full w-full object-cover"
                      />
                    </button>
                  ))}
                </div>
              )}
            </section>

            {/* Sekcja „Z sieci" — tylko za zgodą `art_web_sources` (flaga w
                ustawieniach); ten sam układ co „Z dysku": nagłówek, przycisk,
                spinner, slot komunikatów, siatka kafli. Miniatury to gotowe
                `thumb` z `*.steamstatic.com` (CSP `img-src`), plik pobiera
                backend dopiero po kliknięciu (`stage_web_art`). */}
            {settings.artWebSources && (
              <section className="flex flex-col gap-2">
                <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
                  {t("artDialog.web")}
                </h3>
                <div className="flex flex-wrap items-center gap-2">
                  <button
                    type="button"
                    onClick={() => void fetchWeb()}
                    disabled={disabled || web.stage === "loading"}
                    className={btnCls}
                  >
                    {t("artDialog.webSearch")}
                  </button>
                  {web.stage === "loading" && (
                    <span
                      aria-hidden="true"
                      className="h-4 w-4 animate-spin rounded-full border-2 border-line border-t-accent"
                    />
                  )}
                </div>
                <div aria-live="polite" className="flex flex-col gap-1">
                  {web.stage === "ready" && web.items.length === 0 && (
                    <p className="m-0 text-hint leading-[1.4] text-muted">
                      {t("artDialog.webEmpty")}
                    </p>
                  )}
                  {web.stage === "error" && (
                    <Tooltip content={web.message} variant="multiline" describe>
                    <p className="m-0 text-status leading-[1.4] text-danger">
                      {t("artDialog.webError")}
                    </p>
                    </Tooltip>
                  )}
                  {/* Błąd etapowania (`stage_web_art`): surowy komunikat backendu,
                      bo mówi, dlaczego plik został odrzucony. Zero zapisu. */}
                  {webNote && (
                    <p className="m-0 text-status leading-[1.4] text-danger">{webNote}</p>
                  )}
                </div>
                {web.stage === "ready" && web.items.length > 0 && (
                  <div className={TILE_GRID[kind]} style={tileGridStyle(kind)}>
                    {web.items.slice(0, 9).map((c) => (
                      <WebThumb
                        key={c.url}
                        candidate={c}
                        kind={kind}
                        caption={`${t(`artDialog.webSource.${c.source}`)} · ${c.width}×${c.height}`}
                        selected={webPicked === c.url}
                        disabled={disabled}
                        onPick={(picked) => void pickWeb(picked)}
                      />
                    ))}
                  </div>
                )}
              </section>
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
