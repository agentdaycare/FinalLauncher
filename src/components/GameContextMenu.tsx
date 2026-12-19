/**
 * Menu kontekstowe kafelka gry (PPM): zmiana grafiki (ArtworkDialog) / konto Steam /
 * przypnij/ukryj/ulubione / usuń własną grę (RemoveGameDialog).
 * Stany czytane z `useLibrary()` per `game.id`; akcje to istniejące toggle
 * z `library.ts` (limit 12 pinów egzekwuje store). Pozycjonowanie `fixed`
 * względem viewportu z flipem przy krawędziach (pomiar po zamontowaniu).
 * Zamykanie: klik poza menu, Esc, wybór pozycji. Kolory wyłącznie z tokenów
 * motywu (bg-panel / border-line / bg-control / text-accent) — jak SettingsDialog.
 *
 * Podmenu „Konto Steam" (tylko gry Steam): przypisanie z `library.json`
 * (`accounts[id]`), lista kont z `list_steam_accounts` pobierana leniwie przy
 * otwarciu menu. „auto (LastOwner)" = brak klucza w mapie. W oknie głównym lista
 * to **flyout** (`createPortal` → `document.body`, `fixed`) otwierany najechaniem na
 * pozycję (jak w Eksploratorze Windows, po `HOVER_OPEN_MS`) albo kliknięciem —
 * wewnątrz menu z `overflow-y-auto` panel tworzyłby natywny suwak
 * i wypychał konta poza widoczny obszar. W wariancie `compact` (okno docka 132 px)
 * lista zostaje **inline** pod pozycją, bo flyout poza małe okno byłby przycięty;
 * tam hover-open nie działa (rozwija tylko klik, bo okno musi urosnąć).
 *
 * Wariant `compact` (kafel docka, 2026-11-22): okno docka ma 132 px grubości,
 * więc wiersze są ciaśniejsze i brak minimalnej szerokości. Menu dostaje
 * `max-w/max-h` viewportu + `overflow-y-auto` + `scroll-thin`, żeby nigdy nie
 * wychodziło poza okno (dock renderuje je portalem do `document.body`, bo
 * kapsuła ma transform).
 */
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type ComponentType,
} from "react";
import { createPortal } from "react-dom";
import type { Game, SteamAccount } from "../data/mock";
import { listSteamAccounts } from "../lib/api";
import { t, type TranslationKey } from "../lib/i18n";
import { useLibrary } from "../lib/library";
import { resetGameArt } from "../lib/useGameArt";
import { pickAndRepairCustomGame } from "../lib/repairGame";
import {
  AlertIcon,
  CheckIcon,
  ChevronIcon,
  CloseIcon,
  EyeIcon,
  HeartIcon,
  ImageIcon,
  PinIcon,
  PlayIcon,
  ResetIcon,
  UsersIcon,
} from "./icons";
import RemoveGameDialog from "./RemoveGameDialog";
import { Tooltip } from "./Tooltip";

interface GameContextMenuProps {
  game: Game;
  /** Pozycja kursora (e.clientX/Y) w chwili otwarcia menu. */
  position: { x: number; y: number };
  /** Otwiera dialog grafiki (ArtworkDialog) — stan trzyma GameGrid. */
  onChangeArtwork?: (game: Game) => void;
  /** Uruchamia grę — pozycja „Uruchom" pojawia się tylko, gdy przekazana (dock). */
  onLaunch?: () => void;
  /** `false` → „Uruchom" nieaktywne (gra niezainstalowana / brak celu startu). */
  canLaunch?: boolean;
  /** `false` → bez pozycji „Zmień grafikę…" (okno docka nie mieści ArtworkDialog). */
  showArtwork?: boolean;
  /** Wariant docka: okno 132 px — ciaśniejsze wiersze, podmenu inline, brak min. szerokości. */
  compact?: boolean;
  /** Okno `dock-menu`: rozmiar = treść (bez limitu viewportu, backend dopasowuje okno). */
  fitToContent?: boolean;
  /** Okno `dock-menu`: zgłoś realny rozmiar treści (backend dopasowuje okno). */
  onContentResize?: (width: number, height: number) => void;
  onClose: () => void;
}

interface MenuItem {
  /** Stabilna tożsamość pozycji niezależna od etykiety — remount buttona pod
   *  kursorem odpalał `onMouseEnter` i cofał stan potwierdzenia. */
  id?: string;
  labelKey?: TranslationKey;
  /** Etykieta wprost — dla pozycji jeszcze bez klucza w słownikach (`t()` nie zna
   *  ich wcześniej); nadpisuje `labelKey`. */
  label?: string;
  Icon: ComponentType<{ className?: string; filled?: boolean }>;
  active: boolean;
  /** Ikona wypełniona (pinezka przypięta) — `fill="currentColor"` + `text-accent`. */
  filled?: boolean;
  /** Pozycja nieaktywna (np. gra niezainstalowana) — `title` mówi dlaczego. */
  disabled?: boolean;
  /** Akcja niszcząca — etykieta i ikona w `text-danger`. */
  danger?: boolean;
  /** Klik nie zamyka menu (pozycja otwiera overlay/dialog renderowany w menu). */
  keepOpen?: boolean;
  title?: string;
  /** Akcja synchroniczna; zwrot `Promise` (np. reset grafiki) trzyma menu otwarte
   *  i po błędzie pokazuje komunikat w linii pod pozycjami. `null` = akcja bez
   *  komunikatu (np. otwarcie dialogu usuwania). */
  action: () => void | null | Promise<string | null>;
}

const VIEWPORT_MARGIN = 8;
/** Opóźnienie hover-open flyoutu kont (okno główne) — jak w Eksploratorze Windows:
 *  krótkie najechanie w drodze do innej pozycji nie rozwija listy. */
const HOVER_OPEN_MS = 150;

/** Menu kontekstowe kafelka; renderowane w drzewie GameGrid (fixed — brak
 * transformów u przodków, patrz grep). Pozycja korygowana po pomiarze. */
export default function GameContextMenu({
  game,
  position,
  onChangeArtwork,
  onLaunch,
  canLaunch = true,
  showArtwork = true,
  compact = false,
  fitToContent = false,
  onContentResize,
  onClose,
}: GameContextMenuProps) {
  const { library, togglePinned, toggleHidden, toggleFavorite, setGameAccount } = useLibrary();
  const ref = useRef<HTMLDivElement>(null);
  /** Flyout kont (okno główne) — portal poza menu, więc własny ref do kliknięcia poza. */
  const panelRef = useRef<HTMLDivElement>(null);
  /** Pozycja „Konto Steam" — kotwica flyoutu (pomiar po mount panelu). */
  const triggerRef = useRef<HTMLButtonElement>(null);
  /** Pozycja flyoutu; `null` = jeszcze nie zmierzona (panel ukryty do pierwszego pomiaru). */
  const [panelPos, setPanelPos] = useState<{ left: number; top: number } | null>(null);
  const [pos, setPos] = useState(position);
  /** Błąd akcji asynchronicznej (reset grafiki) — linia pod pozycjami, nie `saveError`,
   *  bo ten podmienia całą siatkę (błąd zapisu `library.json`). */
  const [actionError, setActionError] = useState<string | null>(null);
  /** Pozycja „Usuń grę" otwiera modal potwierdzenia (`RemoveGameDialog`)
   *  renderowany jako overlay wewnątrz menu — menu zostaje otwarte (`keepOpen`). */
  const [removeTarget, setRemoveTarget] = useState<Game | null>(null);
  // Lustro stanu dla listenerów window (bez re-subskrypcji i wycieków nasłuchów).
  const removeTargetRef = useRef<Game | null>(null);
  removeTargetRef.current = removeTarget;

  // Lista kont „Konto Steam": otwarta/zamknięta (w oknie głównym hover po
  // `HOVER_OPEN_MS` lub klik, w `compact` tylko klik; ArrowRight/ArrowLeft w obu).
  // Okno główne → flyout w portalu obok pozycji; `compact` → akordeon inline pod nią.
  const [accountsOpen, setAccountsOpen] = useState(false);
  // `null` = jeszcze nie pobrano; `[]` = brak kont / błąd backendu (pozycja nieaktywna).
  const [accounts, setAccounts] = useState<SteamAccount[] | null>(null);
  /** Timer hover-open flyoutu kont (`!compact`); klik i zejście z pozycji go anulują. */
  const hoverTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null);
  const cancelHoverOpen = useCallback(() => {
    if (hoverTimerRef.current !== null) {
      clearTimeout(hoverTimerRef.current);
      hoverTimerRef.current = null;
    }
  }, []);
  // Unmount / zamknięcie menu: timer nie może odpalić `setAccountsOpen` po fakcie.
  useEffect(() => cancelHoverOpen, [cancelHoverOpen]);

  // Flip przy krawędziach: po pierwszym pomiarze menu cofamy tak, by mieściło
  // się w viewport (useLayoutEffect = korekta przed pierwszym paintem).
  // `actionError` w depsach: linia błędu zwiększa wysokość po akcji — menu
  // dociągamy ponownie, żeby nie wyjechało poza dół okna. W `compact` rozwinięcie
  // akordeonu kont też zmienia wysokość, więc liczba kont jest w depsach (w oknie
  // głównym flyout jest portalem i na wysokość menu nie wpływa).
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const x = Math.min(position.x, window.innerWidth - el.offsetWidth - VIEWPORT_MARGIN);
    const y = Math.min(position.y, window.innerHeight - el.offsetHeight - VIEWPORT_MARGIN);
    setPos({ x: Math.max(VIEWPORT_MARGIN, x), y: Math.max(VIEWPORT_MARGIN, y) });
  }, [position.x, position.y, actionError, accountsOpen, accounts?.length]);

  // Flyout kont (okno główne): pomiar triggera i panelu po mount — panel po prawej
  // od wiersza „Konto Steam", przy braku miejsca w lewo; góra wyrównana do wiersza
  // z korektą przy dolnej krawędzi. Pomiar raz na otwarcie i przy zmianie liczby kont.
  useLayoutEffect(() => {
    if (!accountsOpen || compact) {
      setPanelPos(null);
      return;
    }
    const trigger = triggerRef.current;
    const panel = panelRef.current;
    if (!trigger || !panel) return;
    const t = trigger.getBoundingClientRect();
    const width = panel.offsetWidth;
    const height = panel.offsetHeight;
    const gap = 4;
    let left = t.right + gap;
    if (left + width > window.innerWidth - VIEWPORT_MARGIN) left = t.left - width - gap;
    left = Math.max(VIEWPORT_MARGIN, Math.min(left, window.innerWidth - width - VIEWPORT_MARGIN));
    const top = Math.min(
      Math.max(VIEWPORT_MARGIN, t.top),
      window.innerHeight - height - VIEWPORT_MARGIN,
    );
    setPanelPos({ left, top });
  }, [accountsOpen, compact, accounts?.length]);

  // Klik poza menu + Esc → zamknięcie; listenery tylko przy otwartym menu.
  // Gdy otwarty jest dialog usuwania, menu pod nim zostaje: Esc obsługuje dialog,
  // a klik w backdrop trafia do wnętrza menu (dialog to jego dziecko).
  useEffect(() => {
    const onPointerDown = (e: PointerEvent) => {
      if (removeTargetRef.current) return;
      const target = e.target as Node;
      // Flyout kont jest portalem poza `ref` — klik w konto nie może zamknąć menu
      // przed wykonaniem akcji.
      if (ref.current?.contains(target) || panelRef.current?.contains(target)) return;
      onClose();
    };
    const onKeyDown = (e: globalThis.KeyboardEvent) => {
      if (removeTargetRef.current) return;
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [onClose]);

  // Okno `dock-menu` ma rozmiar treści — zgłaszamy go po mount i po każdej
  // zmianie wysokości (rozwinięcie podmenu Steam), bo backend pozycjonuje okno
  // od nowa z tą samą kotwicą kafelka.
  useEffect(() => {
    if (!onContentResize) return;
    const el = ref.current;
    if (!el) return;
    const report = () => onContentResize(el.offsetWidth, el.offsetHeight);
    report();
    const ro = new ResizeObserver(report);
    ro.observe(el);
    return () => ro.disconnect();
  }, [onContentResize]);

  // Gry Steam: tylko one mają konto Steam do wyboru (start idzie przez
  // `steam://rungameid/…`, gdzie backend czyta `accounts[id]`).
  const isSteam = game.platform === "steam" || game.source === "Steam";

  // Lista kont leniwie — dopiero przy otwarciu menu. Błąd kończy się pustą
  // listą (pozycja nieaktywna), ostrzeżenie wypisuje już `safeInvoke` w api.ts.
  useEffect(() => {
    if (!isSteam) return;
    let alive = true;
    void listSteamAccounts().then(
      (list) => {
        if (alive) setAccounts(list);
      },
      () => {
        if (alive) setAccounts([]);
      },
    );
    return () => {
      alive = false;
    };
  }, [isSteam]);

  const pinned = library.pinned.includes(game.id);
  const hidden = library.hidden.includes(game.id);
  const favorite = library.favorites.includes(game.id);
  const assignedAccount = library.accounts[game.id] ?? null;
  const accountsReady = isSteam && accounts !== null && accounts.length > 0;

  const items: MenuItem[] = [];

  // „Uruchom" tylko tam, gdzie menu jest podpięte do akcji startu (dock).
  if (onLaunch) {
    items.push({
      labelKey: "gameMenu.launch",
      Icon: PlayIcon,
      active: false,
      disabled: !canLaunch,
      title: canLaunch ? undefined : t("gameMenu.launchUnavailable"),
      action: onLaunch,
    });
  }

  if (showArtwork && onChangeArtwork) {
    items.push({
      labelKey: "gameMenu.changeArt",
      Icon: ImageIcon,
      active: false,
      action: () => onChangeArtwork(game),
    });
    // „Przywróć domyślną" tylko przy własnej grafice siatki: klucz jak w `library.json`
    // (`covers` z okładką, `art.grid` z grafiką wybraną w ArtworkDialog).
    const artKey = `${game.platform ?? "other"}:${game.id}`;
    const hasGridOverride = Boolean(library.covers?.[artKey] || library.art?.[artKey]?.grid);
    if (hasGridOverride) {
      items.push({
        labelKey: "artDialog.clear",
        Icon: ResetIcon,
        active: false,
        action: () => {
          // Reset bez modala — `resetGameArt` czyści grafikę i odświeża widoki;
          // zwrócony błąd backendu ląduje w `actionError` (menu zostaje otwarte).
          return resetGameArt(game.platform ?? "other", game.id, "grid");
        },
      });
    }
  }

  items.push(
    {
      labelKey: pinned ? "gameMenu.unpin" : "gameMenu.pin",
      Icon: PinIcon,
      active: pinned,
      filled: pinned,
      action: () => togglePinned(game.id),
    },
    {
      labelKey: hidden ? "gameMenu.show" : "gameMenu.hide",
      Icon: EyeIcon,
      active: hidden,
      action: () => toggleHidden(game.id),
    },
    {
      labelKey: favorite ? "gameMenu.unfavorite" : "gameMenu.favorite",
      Icon: HeartIcon,
      active: favorite,
      action: () => toggleFavorite(game.id),
    },
  );

  // Usuwanie tylko wpisów własnych: `id` ma prefiks `custom:` (źródło „Other"
  // obejmuje też battlenet/xbox/itch — po `source` nie można rozstrzygnąć).
  if (game.id.startsWith("custom:")) {
    // Gra własna bez pliku (import profilu z innego PC): naprawa ścieżki tuż nad
    // „Usuń". Sukces i anulowanie zamykają menu bez komunikatu; błąd backendu
    // wraca jako `Promise<string>` i ląduje w `actionError` (jak reset grafiki).
    if (game.needsRepair) {
      items.push({
        id: "repair",
        labelKey: "contextMenu.repairPath",
        Icon: AlertIcon,
        active: false,
        action: () =>
          pickAndRepairCustomGame(game).then((err) =>
            err === "" || err === "cancel" ? null : err,
          ),
      });
    }
    items.push({
      id: "remove",
      labelKey: "gameMenu.remove",
      Icon: CloseIcon,
      active: false,
      danger: true,
      keepOpen: true,
      action: () => {
        // Sam dialog potwierdza i woła `remove_custom_game`; menu czeka pod nim.
        setRemoveTarget(game);
        return null;
      },
    });
  }

  // Wybory w podmenu: „auto" (brak klucza) + konta z `loginusers.vdf`.
  const activeAccount = accounts?.find((a) => a.active)?.name ?? null;
  const accountChoices: {
    label: string;
    checked: boolean;
    /** Pełne zdanie o restarcie Steam — tylko dla konta innego niż aktywne (`most_recent`). */
    title?: string;
    pick: () => void;
  }[] = [
    {
      label: t("gameMenu.accountAuto"),
      checked: assignedAccount === null,
      pick: () => setGameAccount(game.id, null),
    },
    ...(accounts ?? []).map((account) => ({
      label: account.name,
      checked: assignedAccount === account.name,
      // Konto ≠ AutoLoginUser → start gry zrestartuje Steam na to konto (ten sam tekst co na kaflu).
      title:
        activeAccount && account.name !== activeAccount
          ? t("gameTile.steamRestartTitle", { account: account.name })
          : undefined,
      pick: () => setGameAccount(game.id, account.name),
    })),
  ];

  // Wiersze listy kont — wspólne dla flyoutu (okno główne) i akordeonu (`compact`);
  // różni się tylko gęstość wiersza.
  const accountRows = (rowClass: string) =>
    accountChoices.map((choice) => (
      <Tooltip key={choice.label} content={choice.title} variant="multiline" describe>
      <button
        key={choice.label}
        type="button"
        role="menuitemradio"
        aria-checked={choice.checked}
        onClick={() => {
          choice.pick();
          onClose();
        }}
        className={`flex w-full items-center gap-2 rounded-md text-left text-ink hover:bg-control ${rowClass}`}
      >
        <span className="flex-1 truncate">{choice.label}</span>
        {choice.checked && <CheckIcon className="h-3 w-3 shrink-0 text-accent" />}
      </button>
      </Tooltip>
    ));

  return (
    <div
      ref={ref}
      role="menu"
      aria-label={game.title}
      style={{
        left: pos.x,
        top: pos.y,
        // Okno docka bywa niższe/węższe od menu — nigdy nie wychodzimy poza viewport.
        // W oknie `dock-menu` limit viewportu blokowałby wzrost okna do treści.
        maxWidth: fitToContent ? undefined : "calc(100vw - 16px)",
        maxHeight: fitToContent ? undefined : "calc(100vh - 16px)",
      }}
      className={
        "fixed z-50 rounded-lg border border-line bg-panel p-1 shadow-[0_12px_28px_rgb(0_0_0/0.5)] " +
        (fitToContent ? "" : "scroll-thin overflow-y-auto ") +
        (compact ? "w-max" : "min-w-[176px]")
      }
    >
      {items.map((item) => (
        <Tooltip
          key={item.id ?? item.labelKey ?? item.label}
          content={item.title}
          variant="multiline"
          describe
        >
        <button
          key={item.id ?? item.labelKey ?? item.label}
          type="button"
          role="menuitem"
          disabled={item.disabled}
          onMouseEnter={() => {
            // Inna pozycja pod kursorem zamyka flyout kont (jak w Eksploratorze)
            // i anuluje timer — lista nie wyskoczy po przejściu na kolejny wiersz.
            if (accountsOpen) {
              cancelHoverOpen();
              setAccountsOpen(false);
            }
          }}
          onClick={() => {
            // Klik innej pozycji zamyka flyout kont (jak w Eksploratorze) — panel
            // nie może wisieć nad modalem usuwania ani nad zmienionym menu.
            setAccountsOpen(false);
            cancelHoverOpen();
            const result = item.action();
            if (result) {
              // Asynchroniczna akcja: menu czeka na wynik — sukces zamyka, błąd
              // zostawia menu z komunikatem (backend zwraca zdanie po polsku).
              void result.then((err) => {
                if (err) setActionError(err.trim() || t("artDialog.saveError"));
                else if (!item.keepOpen) onClose();
              });
              return;
            }
            if (!item.keepOpen) onClose();
          }}
          className={`flex w-full items-center gap-2 rounded-md text-left ${
            item.danger ? "text-danger" : "text-ink"
          } ${
            compact ? "px-2 py-[3px] text-hint" : "px-2.5 py-1.5 text-value"
          } ${item.disabled ? "cursor-not-allowed opacity-50" : "hover:bg-control"}`}
        >
          <item.Icon
            className={
              "h-3.5 w-3.5 shrink-0 " +
              (item.filled ? "text-accent" : item.danger ? "text-danger" : "text-muted")
            }
            filled={item.filled}
          />
          <span className="flex-1 truncate">
            {item.label ?? (item.labelKey ? t(item.labelKey) : "")}
          </span>
          {item.active && <CheckIcon className="h-3 w-3 shrink-0 text-accent" />}
        </button>
        </Tooltip>
      ))}

      {isSteam && (
        <>
          <Tooltip
            content={accountsReady ? undefined : t("gameMenu.accountsUnavailable")}
            variant="multiline"
          >
          <button
            ref={triggerRef}
            type="button"
            role="menuitem"
            aria-haspopup="menu"
            aria-expanded={accountsOpen}
            disabled={!accountsReady}
            onMouseEnter={() => {
              // Hover-open tylko w oknie głównym (flyout nie zmienia rozmiaru menu).
              // W `compact` lista rośnie w oknie docka, więc tam wyłącznie klik.
              if (compact || !accountsReady) return;
              cancelHoverOpen();
              hoverTimerRef.current = setTimeout(() => {
                hoverTimerRef.current = null;
                setAccountsOpen(true);
              }, HOVER_OPEN_MS);
            }}
            onMouseLeave={() => {
              // Zejście z pozycji przed upływem 300 ms anuluje otwarcie; po otwarciu
              // flyout zostaje — panel jest 4 px dalej i nie zamyka się na leave.
              cancelHoverOpen();
            }}
            onClick={() => {
              // Klik zawsze natychmiast anuluje timer (touch/klawiatura) i przełącza.
              cancelHoverOpen();
              setAccountsOpen((open) => !open);
            }}
            onKeyDown={(e) => {
              if (e.key === "ArrowRight") {
                e.preventDefault();
                cancelHoverOpen();
                setAccountsOpen(true);
              } else if (e.key === "ArrowLeft") {
                e.preventDefault();
                cancelHoverOpen();
                setAccountsOpen(false);
              }
            }}
            className={`flex w-full items-center gap-2 rounded-md text-left text-ink ${
              compact ? "px-2 py-[3px] text-hint" : "px-2.5 py-1.5 text-value"
            } ${accountsReady ? "hover:bg-control" : "cursor-not-allowed opacity-50"}`}
          >
            <UsersIcon className="h-3.5 w-3.5 shrink-0 text-muted" />
            <span className="flex-1 truncate">{t("gameMenu.steamAccount")}</span>
            <ChevronIcon
              className={
                "h-3 w-3 shrink-0 text-muted transition-transform " +
                (accountsOpen ? "rotate-90" : "")
              }
            />
          </button>
          </Tooltip>

          {/* `compact` (okno docka 132 px): lista inline pod pozycją — flyout poza
              małe okno zostałby przycięty. */}
          {compact && accountsOpen && (
            <div
              role="menu"
              aria-label={t("gameMenu.steamAccount")}
              className="mb-1 ml-3 mr-1 flex flex-col gap-0.5 border-l border-line pl-1"
            >
              {accountRows("px-2 py-[3px] text-hint")}
            </div>
          )}

          {/* Okno główne: flyout portalem do `document.body` — `fixed` poza menu
              z `overflow-y-auto`, więc lista nie tworzy wewnętrznego suwaka i nie
              rozpycha menu; pozycja mierzona względem wiersza „Konto Steam". */}
          {!compact &&
            accountsOpen &&
            createPortal(
              <div
                ref={panelRef}
                role="menu"
                aria-label={t("gameMenu.steamAccount")}
                style={{
                  left: panelPos?.left ?? 0,
                  top: panelPos?.top ?? 0,
                  maxHeight: "calc(100vh - 16px)",
                  // Do pierwszego pomiaru panel niewidoczny — brak skoku z (0,0).
                  visibility: panelPos ? "visible" : "hidden",
                }}
                className="fixed z-[60] flex min-w-[176px] flex-col gap-0.5 overflow-y-auto scroll-thin rounded-lg border border-line bg-panel p-1 shadow-[0_12px_28px_rgb(0_0_0/0.5)]"
              >
                {accountRows("px-2.5 py-1.5 text-value")}
              </div>,
              document.body,
            )}
        </>
      )}

      {actionError && (
        <p
          role="alert"
          className={`m-0 border-t border-line text-danger ${
            compact ? "mt-1 px-2 pt-1 text-hint" : "mt-1 px-2.5 pt-1.5 text-xs leading-[1.4]"
          }`}
        >
          {actionError}
        </p>
      )}

      {removeTarget && (
        <RemoveGameDialog
          game={{
            id: removeTarget.id,
            name: removeTarget.title,
            platform: removeTarget.platform,
            exePath: removeTarget.exePath,
          }}
          onClose={() => setRemoveTarget(null)}
          onRemoved={onClose}
        />
      )}
    </div>
  );
}
