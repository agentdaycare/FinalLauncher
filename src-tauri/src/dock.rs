//! Pozycjonowanie oraz pokazywanie/ukrywanie okna docka.
//!
//! Dock jest umieszczany przy wybranej krawędzi **obszaru roboczego** monitora
//! (`work_area`, bez paska zadań) albo swobodnie (`floating`) zgodnie z
//! ustawieniami `edge`/`x`/`y`/`dock_scale` z `widget_config.json`. Współrzędne
//! są liczone w pikselach fizycznych, spójnie z `monitor.position()`/`size()`.

use crate::config::get_config;
use crate::error::AppError;
use serde::Deserialize;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{Monitor, PhysicalPosition, PhysicalSize, Position, Size, WebviewWindow, Window};

/// Długość docka **wzdłuż** krawędzi, w pikselach logicznych (skala docka 1.0,
/// `scale_factor` monitora 1.0). Dla `top`/`bottom` to szerokość, dla
/// `left`/`right` — wysokość pionowej kapsuły.
const DOCK_LONG_SIDE: i32 = 960;
/// Długość **widocznej kapsuły** wzdłuż krawędzi (piksele logiczne) — `DOCK_BASE_W`
/// w `src/components/dock/Dock.tsx`. Okno jest szersze o `DOCK_CAPSULE_PAD`
/// z każdej strony, a kapsuła jest w nim wyśrodkowana.
const DOCK_CAPSULE_LONG_SIDE: i32 = 924;
/// Przezroczysty zapas okna między jego krawędzią a widoczną kapsułą na osi
/// długiej (piksele logiczne). Stały także przy `extra_long`, bo wydłuża on okno
/// i kapsułę o tę samą wartość.
const DOCK_CAPSULE_PAD: i32 = (DOCK_LONG_SIDE - DOCK_CAPSULE_LONG_SIDE) / 2;
/// Krok kafla taśmy wzdłuż osi długiej (piksele logiczne): `TILE_PX` 86 + `GAP_PX`
/// 8 z `src/lib/dockCarousel.ts` (`TILE_STEP_PX`). Jednostka skracania docka przy
/// mniejszej liczbie gier niż slotów.
const DOCK_TILE_STEP: i32 = 94;
/// Liczba kafli mieszcząca się w bazowej kapsule 924 px: `924 = 360` chromu
/// (strzałki, kontrolki, przypięte) `+ 6 × 94`. To punkt odniesienia dla
/// skracania — poniżej tej liczby gier kapsuła jest za długa.
const DOCK_CAPSULE_BASE_SLOTS: i32 = 6;
/// Stała długość chromu kapsuły (przypięte kafle, strzałki, kontrolki) w
/// pikselach logicznych — część `DOCK_CAPSULE_LONG_SIDE` niezależna od taśmy.
const DOCK_CAPSULE_CHROME: i32 =
    DOCK_CAPSULE_LONG_SIDE - DOCK_CAPSULE_BASE_SLOTS * DOCK_TILE_STEP;
/// Najkrótsza widoczna kapsuła (chrom + jeden kafel) — dolna granica skracania,
/// żeby przy `slots` znacząco większym od liczby gier okno nie zniknęło.
const DOCK_CAPSULE_MIN_LONG: i32 = DOCK_CAPSULE_CHROME + DOCK_TILE_STEP;
/// Najkrótszy dłuższy bok **okna** (kapsuła + jej przezroczysty zapas z obu stron).
const DOCK_MIN_LONG_SIDE: i32 = DOCK_CAPSULE_MIN_LONG + 2 * DOCK_CAPSULE_PAD;
/// Grubość docka **w poprzek** krawędzi, w pikselach logicznych (skala docka
/// 1.0, `scale_factor` monitora 1.0). Dla `top`/`bottom` to wysokość, dla
/// `left`/`right` — szerokość pionowej kapsuły.
const DOCK_SHORT_SIDE: i32 = 132;
/// Bazowy odstęp od krawędzi obszaru roboczego (piksele logiczne).
const DOCK_MARGIN: i32 = 24;
/// Odległość (piksele **logiczne**) od krawędzi obszaru roboczego, przy której
/// upuszczenie docka przykleja go do tej krawędzi zamiast zostawiać pływającym.
const DOCK_SNAP_PX: f64 = 48.0;
/// Tolerancja (piksele fizyczne) porównania bieżącej pozycji/rozmiaru docka
/// z docelową geometrią przyklejenia. Mniejsza różnica oznacza „już przyklejony”
/// — wtedy nie ma po co obracać okna ani wysyłać zdarzenia.
const SNAP_NOOP_TOLERANCE_PX: i32 = 2;
/// Jak długo (ms) po programowej zmianie geometrii ignorować `WindowEvent::Moved`
/// wywołane tą zmianą. Windows wysyła je z opóźnieniem, więc samo porównanie
/// pozycji (`is_programmatic`) bywa niewystarczające.
///
/// Wartość jest krótka (90 ms) świadomie: strażnik obejmuje tylko własne,
/// spóźnione zdarzenia, a nie pierwsze 250 ms prawdziwego przeciągnięcia —
/// inaczej szybki ruch użytkownika tuż po przyklejeniu był wyciszany i dock
/// zostawał z poprzednią geometrią.
const SNAP_GUARD_MS: u64 = 90;
/// Liczba prób atomowego ustawienia geometrii docka (samo-naprawa po tym, jak
/// system nie przyjął docelowego rozmiaru/pozycji).
const SNAP_HEAL_ATTEMPTS: u32 = 3;
/// Przerwa (ms) między próbami samo-naprawy geometrii docka.
const SNAP_HEAL_DELAY_MS: u64 = 15;
/// Maksymalne dodatkowe wydłużenie docka (piksele logiczne) — np. gdy otwarte
/// jest pole szukania. Chroni przed rozjechaniem okna poza ekran.
const DOCK_EXTRA_LONG_MAX: i32 = 1440;
/// Odległość **kursora** (piksele logiczne) od krawędzi obszaru roboczego, przy
/// której przeciąganie przełącza dock na tę krawędź. Mierzy kursor, a nie bryłę
/// okna: dla poziomego docka 480 px szerokości bryła jest już 20 px od prawej
/// krawędzi, gdy kursor trzyma jego lewy koniec ~490 px od niej.
const DRAG_SNAP_ENTER_PX: f64 = 32.0;
/// Odległość kursora od **dotychczasowej** krawędzi, po przekroczeniu której dock
/// ją opuszcza. Większa niż `DRAG_SNAP_ENTER_PX`, żeby drgnięcie kursora przy
/// samej krawędzi nie przełączało orientacji tam i z powrotem w kolejnych
/// klatkach (histereza).
const DRAG_SNAP_LEAVE_PX: f64 = 52.0;
/// Tolerancja (piksele fizyczne) uznania długiego boku kapsuły za **leżący na
/// krawędzi** `work_area`. `SetWindowPos` i DPI zaokrąglają geometrię o 1–2 px,
/// więc bez tolerancji dock dociśnięty do dołu przestawał przyciągać (bok
/// „wisi” kilka pikseli nad krawędzią). Przy oknie wypełniającym całą oś oba
/// przeciwległe boki mieszczą się w tolerancji — wtedy zostaje ten bliższy
/// kursorowi (`flush_side_gaps`), żeby snap nie skakał góra↔dół.
const CAPSULE_FLUSH_TOLERANCE_PX: i32 = 4;
/// Dolna granica skali docka (`dock_scale` 72% → 0.45, dock 432×59).
const DOCK_SCALE_MIN: f32 = 0.45;
/// Górna granica skali docka (`dock_scale` 208% → 1.30).
const DOCK_SCALE_MAX: f32 = 1.30;
/// Skala docka, gdy `dock_scale` nie ma w configu (80% → 0.5, dock 480×66).
const DOCK_SCALE_DEFAULT: f32 = 0.5;
/// Margines (piksele fizyczne) zostawiony między dłuższym bokiem docka a
/// krawędzią obszaru roboczego, gdy skala z configu się na nim nie mieści.
///
/// Clamp jest **wyłącznie odczytowy**: `dock_scale` w `widget_config.json`
/// zostaje bez zmian (wzorzec D5 SET-31), więc po podłączeniu większego
/// monitora dock wraca do zapisanej skali bez zapisu configu.
const DOCK_FIT_MARGIN_PX: i32 = 24;
/// Dzielnik procentu `dock_scale` na skalę: `scale = percent / 160`.
///
/// 160 (a nie 100), bo 80% ma dawać 0.5, czyli dock 960×132 → 480×66.
/// Przykłady: 72 → 0.45, 80 → 0.5, 100 → 0.625, 208 → 1.30.
const DOCK_SCALE_DIVISOR: f64 = 160.0;
/// Szerokość okna wyszukiwania (piksele logiczne, stała — nie skaluje się z
/// `dock_scale`, żeby pole tekstowe pozostawało czytelne).
const SEARCH_W: f64 = 520.0;
/// Wysokość okna wyszukiwania (piksele logiczne).
///
/// 470 (nie 340) — od 2026-12-11 kategoria „Dock” ma 8 kontrolek ustawień i przy
/// 340 px wychodziła poza okno, wymuszając pionowy scroll. Wartość musi się
/// zgadzać z `app.windows[].height` okna `dock-search` w `tauri.conf.json`
/// (pilnuje tego test `search_popup_config_matches_constants`).
const SEARCH_H: f64 = 470.0;
/// Odstęp popupu wyszukiwania od docka i od krawędzi obszaru roboczego
/// (piksele logiczne; przy pozycjonowaniu mnożony przez `scale_factor`).
const SEARCH_GAP: f64 = 8.0;
/// Dolny limit szerokości tooltipa zgłoszonej przez frontend (piksele logiczne).
///
/// Chroni przed oknem 0×0 przy bardzo krótkim tytule albo pustej treści.
const TOOLTIP_MIN_W: f64 = 56.0;
/// Górny limit szerokości tooltipa zgłoszonej przez frontend (piksele logiczne).
/// Szerszy tytuł jest ucinany w CSS (`truncate`), a okno nie rośnie dalej.
const TOOLTIP_MAX_W: f64 = 260.0;
/// Domyślna (fallback) szerokość okna tooltipa z nazwą gry (piksele logiczne).
///
/// Ścieżka produkcyjna bierze szerokość zmierzonej pigułki tytułu z frontendu
/// (patrz [`TOOLTIP_MIN_W`]/[`TOOLTIP_MAX_W`]); ta wartość obowiązuje tylko,
/// gdy frontend jej nie zgłosił. Równa górnemu limitowi, więc fallback nigdy
/// nie jest przycinany.
const TOOLTIP_W: f64 = TOOLTIP_MAX_W;
/// Wysokość okna tooltipa (piksele logiczne).
///
/// Równa realnej wysokości pigułki (`text-xs` 16 + `py-1.5` 12 + border 2),
/// więc pigułka wypełnia okno bez wewnętrznego luzu. Przy 40 px pigułka była
/// wyśrodkowana i od strony docka dochodziło 5 px pustki — tooltip stał dalej
/// poziomo (15 px) niż pionowo (10 px). Runda 7 wyrównała oba do `TOOLTIP_GAP_PX`.
const TOOLTIP_H: f64 = 30.0;
/// Odstęp pigułki tooltipa od krawędzi docka/kotwicy (piksele **logiczne**;
/// przy pozycjonowaniu mnożony przez `scale_factor`, więc pigułka stoi tyle
/// samo „oczek” od kapsuły na każdym DPI). Ten sam margines trzyma tooltip
/// przy krawędzi obszaru roboczego. Runda 7: 10 → 8, bo użytkownik zgłaszał
/// zbyt duży dystans w obu orientacjach.
const TOOLTIP_GAP_PX: i32 = 8;
/// Minimalna szerokość **treści** menu kontekstowego docka (piksele logiczne).
///
/// Chroni przed pustą treścią, gdy frontend zgłosi rozmiar 0×0, zanim zdąży
/// ją ułożyć (pierwsza klatka po `show_dock_menu`). Margines cienia
/// ([`MENU_SHADOW_PAD`]) dolicza się do okna osobno.
const MENU_MIN_W: f64 = 120.0;
/// Minimalna wysokość **treści** menu kontekstowego docka (piksele logiczne).
const MENU_MIN_H: f64 = 32.0;
/// Przezroczysty margines okna menu na cień panelu (`0 12px 28px`), z każdej
/// strony (piksele **logiczne**). Lustro `MENU_MARGIN` w
/// `src/components/dock/DockMenuWindow.tsx`: frontend nie dodaje już marginesu
/// sam, Rust powiększa okno o ten pad, żeby cień nie był przycinany przez
/// granicę webview.
const MENU_SHADOW_PAD: f64 = 40.0;
/// Odstęp menu kontekstowego od krawędzi docka/kotwicy i od `work_area`
/// (piksele **fizyczne**, stałe). Menu ma stać tam, gdzie stałby tooltip, ale
/// nie przejmuje jego skali: tooltip liczy odstęp z `scale_factor`, menu
/// zostaje przy 5 px fizycznych — T1 nie zmienia zachowania menu.
const MENU_GAP_PX: i32 = 5;

/// Tolerancja (piksele fizyczne) porównania pozycji zgłoszonej przez
/// `WindowEvent::Moved` z pozycją ustawioną programowo.
///
/// 16 px (a nie 2) świadomie: własne przeciąganie z frontendu wywołuje
/// `SetWindowPos` kilkadziesiąt razy na sekundę, a Windows raportuje `Moved`
/// z opóźnieniem i po zaokrągleniu DPI. Mniejsza tolerancja przepuszczała
/// własne ruchy jako „przeciągnięcie użytkownika” → pętla snap↔resize.
const PROGRAMMATIC_TOLERANCE_PX: i32 = 16;
/// Jak długo (ms) wpis programowej pozycji pozostaje ważny.
const PROGRAMMATIC_TTL_MS: u128 = 1000;
/// Ile najnowszych programowych pozycji pamiętamy (kilka klatek ruchu).
const PROGRAMMATIC_MAX_ENTRIES: usize = 16;

/// Programowo ustawiona pozycja okna (piksele fizyczne) i czas zapisu.
struct ProgrammaticMove {
    pos: (i32, i32),
    at: std::time::Instant,
}

/// Ostatnie pozycje ustawione programowo (piksele fizyczne), najnowsza na końcu.
///
/// Używane do odróżnienia `WindowEvent::Moved` wywołanego przez `SetWindowPos`
/// (programowe pozycjonowanie docka) od prawdziwego przeciągnięcia. Kolejka,
/// nie jeden wpis: płynne przeciąganie z frontu generuje serię ruchów, a
/// zdarzenia systemowe przychodzą z opóźnieniem.
static PROGRAMMATIC_MOVES: std::sync::Mutex<Vec<ProgrammaticMove>> =
    std::sync::Mutex::new(Vec::new());

/// Znacznik „trwa programowe przestawianie docka” (`snap_to_edge`,
/// `snap_during_drag`, `layout_dock`).
///
/// Ustawiany **przed** `set_size`/`set_position`, zdejmowany po `SNAP_GUARD_MS`.
/// Póki jest ustawiony, obsługa `WindowEvent::Moved` w `lib.rs` pomija zdarzenia
/// — inaczej każdy programowy ruch okna wyglądałby jak przeciągnięcie i mógłby
/// wywołać kolejne przyklejenie (pętla zdarzeń).
static SNAPPING: AtomicBool = AtomicBool::new(false);

/// Generacja uzbrojenia strażnika — pozwala starszym wątkom nie zdejmować flagi
/// uzbrojonej ponownie w międzyczasie.
static SNAP_GUARD_GEN: AtomicU64 = AtomicU64::new(0);

/// Generacja layoutu docka — rośnie przy każdym nowym układzie geometrii.
///
/// `layout_dock`, `show_dock` i `dock_set_trim` liczą geometrię na puli
/// `spawn_blocking`, więc mogą biec **równolegle**. Bez serializacji starszy
/// layout mógłby wykonać swoje `SetWindowPos` po nowszym i nadpisać go
/// (`SetWindowPos` nie ma kolejności globalnej). Każdy layout zapamiętuje
/// generację z chwili startu, a `apply_dock_bounds` porzuca pracę **przed
/// pierwszym** `SetWindowPos`, gdy w międzyczasie powstał nowszy layout.
/// Wybrano licznik generacji, a nie `Mutex`: nowszy layout nie czeka na
/// starszy (ten kończy się szybko, bo przestaje pisać do okna), a blokada
/// wokół `SetWindowPos` nadal nie gwarantowałaby kolejności zapisu.
static LAYOUT_GEN: AtomicU64 = AtomicU64::new(0);

/// Zaczyna nowy layout: unieważnia wszystkie wcześniejsze. Zwraca własną
/// generację do przekazania w `apply_dock_bounds`.
fn begin_layout() -> u64 {
    LAYOUT_GEN.fetch_add(1, Ordering::SeqCst) + 1
}

/// Czy layout o danej generacji jest wciąż najnowszy?
fn layout_is_current(generation: u64) -> bool {
    LAYOUT_GEN.load(Ordering::SeqCst) == generation
}

/// Czy trwa programowe przestawianie docka (zob. `SNAPPING`).
pub(crate) fn is_snapping() -> bool {
    SNAPPING.load(Ordering::SeqCst)
}

/// Uzbraja strażnik programowej zmiany pozycji na `SNAP_GUARD_MS`.
fn arm_snap_guard() {
    // Najpierw nowa generacja, dopiero potem flaga: gdy dwa uzbrojenia biegną
    // równolegle, starszy wątek nie może zobaczyć generacji nowszego i zdjąć
    // flagi przed czasem („jedno uzbrojenie = jedna generacja”).
    let generation = SNAP_GUARD_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    SNAPPING.store(true, Ordering::SeqCst);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(SNAP_GUARD_MS));
        // Nowsze uzbrojenie ma własny wątek — nie zdejmujemy jego flagi.
        if SNAP_GUARD_GEN.load(Ordering::SeqCst) == generation {
            SNAPPING.store(false, Ordering::SeqCst);
        }
    });
}

/// Ostatnio zastosowane dodatkowe wydłużenie dłuższego boku docka (piksele
/// logiczne, już przycięte do `0..=DOCK_EXTRA_LONG_MAX`).
///
/// Utrzymuje szerokość docka przy ponownym pokazaniu (`show_dock`) i przy
/// składaniu pozycji po przeciągnięciu — okno nie wraca do 960 px, gdy pole
/// szukania jest otwarte. Pamięć tylko w procesie, bez persystencji.
static LAST_EXTRA_LONG: AtomicI32 = AtomicI32::new(0);

/// Przycina dodatkowe wydłużenie docka (piksele logiczne) do `0..=1440`.
fn clamp_extra_long(extra_long: i32) -> i32 {
    extra_long.clamp(0, DOCK_EXTRA_LONG_MAX)
}

/// Zwraca ostatnio zastosowane dodatkowe wydłużenie docka (piksele logiczne).
fn last_extra_long() -> i32 {
    LAST_EXTRA_LONG.load(Ordering::Relaxed)
}

/// Zapisuje dodatkowe wydłużenie docka po przycięciu do `0..=1440`.
fn remember_extra_long(extra_long: i32) {
    LAST_EXTRA_LONG.store(clamp_extra_long(extra_long), Ordering::Relaxed);
}

/// Wyznacza wydłużenie do zastosowania i aktualizuje pamięć: `Some` jest
/// przycinane i zapamiętywane, `None` znaczy „bez zmian” (reapply ostatniego) —
/// dzięki temu zmiana `edge`/`dock_scale` nie zwęża docka przy otwartym polu
/// szukania.
fn resolve_extra_long(extra_long: Option<i32>) -> i32 {
    match extra_long {
        Some(raw) => {
            remember_extra_long(raw);
            last_extra_long()
        }
        None => last_extra_long(),
    }
}

/// Skrócenie dłuższego boku docka (piksele **logiczne**, ≤ 0) wynikające z
/// mniejszej liczby gier niż slotów z opcji. `0` = pełna długość.
///
/// Trzymane osobno (a nie liczone przy każdym `dock_physical_size`) bo
/// `compute_position`/`dock_physical_size` są wołane kilkadziesiąt razy na
/// sekundę w trakcie przeciągania — odczyt configu w tej pętli byłby zbędnym
/// I/O. Ustawia je komenda `dock_set_trim` wartością policzoną przez frontend
/// (z pomiaru taśmy), a `layout_dock` tylko ją czyta.
static DOCK_GAME_TRIM: AtomicI32 = AtomicI32::new(0);

/// Aktualne skrócenie docka z pamięci procesu (piksele logiczne, ≤ 0).
fn current_game_trim() -> i32 {
    DOCK_GAME_TRIM.load(Ordering::Relaxed)
}

/// Ustawia skrócenie dłuższego boku docka (piksele **logiczne**, ≤ 0).
///
/// Wartość liczy frontend z **zmierzonej** pojemności taśmy (`stripBase`) i liczby
/// kafli, które faktycznie renderuje. Backend nie zna przypiętych kafli ani
/// orientacji, więc nie zgaduje geometrii — usuwa to pustkę na końcu taśmy,
/// która powstawała, gdy `slots` i liczba gier mówiły co innego niż pomiar.
///
/// Trzymane osobno (a nie liczone przy każdym `dock_physical_size`), bo
/// `compute_position`/`dock_physical_size` są wołane kilkadziesiąt razy na
/// sekundę w trakcie przeciągania. Zwraca zapamiętaną (przyciętą) wartość.
pub fn set_trim(trim: i32) -> i32 {
    let trim = trim.clamp(DOCK_MIN_LONG_SIDE - DOCK_LONG_SIDE, 0);
    DOCK_GAME_TRIM.store(trim, Ordering::Relaxed);
    trim
}

/// Zapisuje pozycję ustawioną programowo, by późniejszy `WindowEvent::Moved`
/// nie został potraktowany jako przeciągnięcie.
fn record_programmatic_position(pos: (i32, i32)) {
    let mut guard = PROGRAMMATIC_MOVES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.push(ProgrammaticMove {
        pos,
        at: std::time::Instant::now(),
    });
    if guard.len() > PROGRAMMATIC_MAX_ENTRIES {
        let excess = guard.len() - PROGRAMMATIC_MAX_ENTRIES;
        guard.drain(..excess);
    }
}

/// Pobiera i czyści najnowszą zapisaną programowo pozycję (jeśli jest).
///
/// Tylko do testów i diagnostyki — produkcyjnie wpisy zużywa `is_programmatic`.
#[cfg(test)]
pub(crate) fn take_programmatic_position() -> Option<(i32, i32)> {
    PROGRAMMATIC_MOVES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .pop()
        .map(|entry| entry.pos)
}

/// Zwraca `true`, gdy `pos` (piksele fizyczne z `WindowEvent::Moved`) odpowiada
/// którejś z pozycji ustawionych właśnie programowo — porównanie z tolerancją
/// ±`PROGRAMMATIC_TOLERANCE_PX`. Trafiony wpis jest usuwany (jednorazowy),
/// wpisy starsze niż `PROGRAMMATIC_TTL_MS` wygasają bez użycia.
pub(crate) fn is_programmatic(pos: (i32, i32)) -> bool {
    let mut guard = PROGRAMMATIC_MOVES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.retain(|entry| entry.at.elapsed().as_millis() <= PROGRAMMATIC_TTL_MS);
    match guard.iter().position(|entry| {
        (pos.0 - entry.pos.0).abs() <= PROGRAMMATIC_TOLERANCE_PX
            && (pos.1 - entry.pos.1).abs() <= PROGRAMMATIC_TOLERANCE_PX
    }) {
        Some(index) => {
            guard.remove(index);
            true
        }
        None => false,
    }
}

/// Krawędź ekranu, przy której ma być przyklejony dock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
    Floating,
}

impl Edge {
    /// Nazwa krawędzi w postaci zapisywanej w configu i wysyłanej do frontendu.
    pub fn as_str(self) -> &'static str {
        match self {
            Edge::Top => "top",
            Edge::Bottom => "bottom",
            Edge::Left => "left",
            Edge::Right => "right",
            Edge::Floating => "floating",
        }
    }
}

/// Aktualnie zapisana w configu krawędź docka (bez liczenia geometrii).
pub fn current_edge() -> Edge {
    dock_layout_settings().edge
}

/// Ustawienia pozycjonowania docka odczytane z `widget_config.json`.
#[derive(Debug, Clone, Copy)]
pub struct DockLayout {
    /// Krawędź, przy której dock jest przyklejony.
    pub edge: Edge,
    /// Pozycja X z configu: dla `Floating` lewy-górny róg okna, dla
    /// `Top`/`Bottom` — pozycja docka **wzdłuż** krawędzi.
    pub x: Option<i32>,
    /// Pozycja Y z configu: dla `Floating` lewy-górny róg okna, dla
    /// `Left`/`Right` — pozycja docka **wzdłuż** krawędzi.
    pub y: Option<i32>,
    /// Skala rozmiaru docka (0.45–1.30).
    pub scale: f32,
    /// Orientacja kapsuły dla `Floating` (`dock_vertical` w configu). `None`
    /// (brak klucza) → proporcje okna (`floating_vertical`), tak samo jak
    /// `settings.dockVertical ?? windowVertical` w `Dock.tsx`. Przy
    /// `top`/`bottom`/`left`/`right` orientacja wynika z krawędzi i to pole jest
    /// ignorowane — dotyczy wyłącznie docka przeciągniętego w dowolne miejsce.
    pub vertical: Option<bool>,
}

impl Default for DockLayout {
    fn default() -> Self {
        Self {
            edge: Edge::Bottom,
            x: None,
            y: None,
            scale: DOCK_SCALE_DEFAULT,
            vertical: None,
        }
    }
}

/// Czy dock ma stać pionowo (`dock_vertical` w configu).
///
/// Brak klucza, `null` albo wartość, która nie jest booleanem, dają `false` —
/// stary config bez tego pola musi wczytać się jako poziomy dock, a pole
/// zapisane ręcznie jako `"true"` (string) nie może wywrócić parsowania.
#[cfg(test)]
fn parse_dock_vertical(root: &serde_json::Value) -> bool {
    parse_dock_vertical_opt(root).unwrap_or(false)
}

/// `dock_vertical` z configu jako `Option` — `None` znaczy „nie zapisano”,
/// a wtedy o orientacji pływającej kapsuły rozstrzygają proporcje okna.
fn parse_dock_vertical_opt(root: &serde_json::Value) -> Option<bool> {
    root.get("dock_vertical").and_then(|v| v.as_bool())
}

/// Orientacja pływającej kapsuły: jawny `dock_vertical` z configu, a przy jego
/// braku proporcje okna — lustro `settings.dockVertical ?? windowVertical`
/// z `Dock.tsx` (`windowVertical` = `innerHeight > innerWidth`). Front liczy
/// z tej samej orientacji `extra_long`, więc obie strony muszą wybrać ją tak
/// samo.
fn floating_vertical(configured: Option<bool>, window_size: (u32, u32)) -> bool {
    match configured {
        Some(vertical) => vertical,
        None => window_size.1 > window_size.0,
    }
}

/// Patch configu z samą orientacją pływającego docka.
fn dock_vertical_patch(vertical: bool) -> serde_json::Value {
    serde_json::json!({ "dock_vertical": vertical })
}

/// Zapisuje orientację docka w configu (`dock_vertical`).
///
/// Błąd zapisu nie przerywa przeciągania — orientacja wpływa tylko na wygląd po
/// restarcie, więc trafia do logu zamiast do wartości zwracanej.
fn persist_dock_vertical(vertical: bool) {
    if let Err(e) = crate::config::set_config(dock_vertical_patch(vertical)) {
        log::error!("[dock] Nie udało się zapisać orientacji docka: {e}");
    }
}

/// Zamienia `dock_scale` z configu (procent, int) na skalę 0.45–1.30.
///
/// `scale = percent / 160`, więc mapa to 72% → 0.45, 80% → 0.5 (dock 480×66),
/// 100% → 0.625, 208% → 1.30. Wartości poza zakresem są przycinane (np. 10 →
/// 0.45, 999 → 1.30), więc zbyt mała wartość nie zrobi z docka kilkupikselowego
/// paska.
fn normalize_dock_scale(percent: i64) -> f32 {
    ((percent as f64 / DOCK_SCALE_DIVISOR) as f32).clamp(DOCK_SCALE_MIN, DOCK_SCALE_MAX)
}

/// Skala z configu bez clampu do monitora — dla ścieżek bez monitora
/// (komenda podglądu, gdy nie ma żadnego ekranu).
pub(crate) fn normalized_dock_scale(percent: i64) -> f32 {
    normalize_dock_scale(percent)
}

/// Ogranicza **efektywną** skalę docka tak, by jego dłuższy bok mieścił się w
/// obszarze roboczym monitora, wzdłuż którego dock stoi.
///
/// Dla krawędzi `Left`/`Right` długi bok leży na osi Y (mierzy się wysokością
/// obszaru), dla `Top`/`Bottom` — na osi X (szerokością); `vertical` rozstrzyga
/// to samo dla pływającego docka. Margines [`DOCK_FIT_MARGIN_PX`] jest w
/// pikselach fizycznych. Zwracana jest `min(scale, max_scale)`; skala, która się
/// mieści, wraca **bit w bit**, więc dock nie zmienia się ani o piksel.
///
/// Wartość w configu nie jest ruszana — clamp dotyczy tylko geometrii liczby
/// (`layout_dock`, przeciąganie), nie zapisu `dock_scale`.
fn fit_dock_scale(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    extra_long: i32,
    vertical: bool,
    area: (i32, i32, u32, u32),
    trim: i32,
) -> f32 {
    let (base_w, base_h) = base_size(edge, extra_long, trim);
    let long_base = base_w.max(base_h);
    let long_axis_vertical = is_vertical(edge) || (edge == Edge::Floating && vertical);
    let available = if long_axis_vertical { area.3 } else { area.2 } as i32;
    let usable = available - DOCK_FIT_MARGIN_PX;
    let factor = scale_factor as f32;
    if long_base <= 0 || factor <= 0.0 || usable <= 0 {
        return scale;
    }
    let max_scale = usable as f32 / (long_base as f32 * factor);
    scale.min(max_scale)
}

/// Zamienia nazwę krawędzi z frontendu/configu na [`Edge`]; nieznana wartość →
/// [`Edge::Floating`] (inaczej niż `dock_layout_settings`, gdzie domyślną jest
/// `Bottom`, bo tam brak klucza oznacza stary config).
pub fn edge_from_str(value: &str) -> Edge {
    match value {
        "top" => Edge::Top,
        "bottom" => Edge::Bottom,
        "left" => Edge::Left,
        "right" => Edge::Right,
        "floating" => Edge::Floating,
        _ => Edge::Floating,
    }
}

/// **Efektywna** skala dla podglądu kapsuły w Ustawieniach: `scale_percent`
/// z configu po [`normalize_dock_scale`] i po clampie do obszaru roboczego.
///
/// Ta sama formuła co [`fit_dock_scale`], ale długość dłuższego boku docka jest
/// podana wprost (`long_px`, piksele logiczne) — podgląd nie zna `extra_long`
/// ani `trim` docka, bo to ustawienia runtime, nie konfiguracji. Oś długa jest
/// pionowa dla `Left`/`Right` oraz dla `Floating` z `vertical`; wtedy limit
/// bierze się z wysokości `area`, w pozostałych przypadkach z szerokości.
/// Brak danych (`long_px == 0`, `scale_factor <= 0.0`, `usable <= 0`) → skala
/// z configu bez zmian.
pub fn preview_effective_scale(
    edge: Edge,
    scale_percent: i64,
    long_px: u32,
    vertical: bool,
    area: (i32, i32, u32, u32),
    scale_factor: f64,
) -> f32 {
    let scale = normalize_dock_scale(scale_percent);
    let long_axis_vertical = is_vertical(edge) || (edge == Edge::Floating && vertical);
    let available = if long_axis_vertical { area.3 } else { area.2 } as i32;
    let usable = available - DOCK_FIT_MARGIN_PX;
    let factor = scale_factor as f32;
    if long_px == 0 || factor <= 0.0 || usable <= 0 {
        return scale;
    }
    scale.min(usable as f32 / (long_px as f32 * factor))
}

/// Orientacja kapsuły stojącej przy `edge` — ta sama ścieżka co
/// `layout_on_monitor`: przyklejone krawędzie biorą ją z `edge` (pole
/// `vertical` jest tam ignorowane), a `Floating` bez zapisanego
/// `dock_vertical` — z proporcji okna (`floating_vertical`).
fn dock_vertical_for(edge: Edge, layout: &DockLayout, window: &Window) -> bool {
    match edge {
        Edge::Floating => floating_vertical(
            layout.vertical,
            window
                .outer_size()
                .map(|size| (size.width, size.height))
                .unwrap_or((0, 0)),
        ),
        _ => layout.vertical.unwrap_or(false),
    }
}

/// Skala, której backend **faktycznie** używa do rozmiaru okna docka stojącego
/// przy `edge`: `fit_dock_scale` z bieżącym `extra_long` i `trim`.
///
/// Jedno źródło prawdy dla `layout_on_monitor`, `save_drag_position_for` i
/// komendy [`dock_effective_scale`] — frontend musi liczyć CSS `k` z tej samej
/// wartości, bo przy przycięciu (np. 208% → 170%) okno jest mniejsze niż
/// kapsuła liczona z configu. `edge` jest **docelową** krawędzią, nie tą z
/// configu: orientacja zmienia dłuższy bok, więc i dopuszczalną skalę.
fn effective_dock_scale(
    edge: Edge,
    layout: &DockLayout,
    window: &Window,
    scale_factor: f64,
    extra_long: i32,
    area: (i32, i32, u32, u32),
) -> f32 {
    fit_dock_scale(
        edge,
        layout.scale,
        scale_factor,
        extra_long,
        dock_vertical_for(edge, layout, window),
        area,
        current_game_trim(),
    )
}

/// Zamienia współrzędną z configu (`i64`) na `i32` bez zawijania: wartości
/// spoza zakresu są przycinane do `i32::MIN`/`i32::MAX`.
fn clamp_config_coord(value: i64) -> i32 {
    i32::try_from(value).unwrap_or(if value < 0 { i32::MIN } else { i32::MAX })
}

/// Odczytuje ustawienia pozycjonowania docka z `widget_config.json`.
///
/// Klucze są płaskie, zgodne ze starą aplikacją: `edge` (string), `x`, `y`
/// (liczby całkowite; dla przyklejonego docka tylko jedna z nich — wzdłuż
/// krawędzi) oraz `dock_scale` (procent → skala: 72 → 0.45,
/// 80 → 0.5, 208 → 1.30; dzielnik 160). Brak klucza albo nieznana wartość
/// `edge` → `Edge::Bottom`. Skala jest przycinana do zakresu 0.45–1.30,
/// domyślnie 0.5 (czyli 80%). `dock_vertical` (bool, brak = proporcje okna)
/// trzyma orientację docka przeciągniętego w dowolne miejsce (`edge:
/// "floating"`), która inaczej ginęła przy restarcie.
fn dock_layout_settings() -> DockLayout {
    let root = get_config();

    let edge = match root.get("edge").and_then(|v| v.as_str()) {
        Some("top") => Edge::Top,
        Some("bottom") => Edge::Bottom,
        Some("left") => Edge::Left,
        Some("right") => Edge::Right,
        Some("floating") => Edge::Floating,
        _ => Edge::Bottom,
    };

    let x = root
        .get("x")
        .and_then(|v| v.as_i64())
        .map(clamp_config_coord);
    let y = root
        .get("y")
        .and_then(|v| v.as_i64())
        .map(clamp_config_coord);

    let scale = root
        .get("dock_scale")
        .and_then(|v| v.as_i64())
        .map(normalize_dock_scale)
        .unwrap_or(DOCK_SCALE_DEFAULT);

    DockLayout {
        edge,
        x,
        y,
        scale,
        vertical: parse_dock_vertical_opt(&root),
    }
}

/// Cache ustawień pozycjonowania docka dla ścieżki przeciągania.
///
/// `dock_drag_delta` jest wołane na **każdy** `pointermove`, a
/// `dock_layout_settings` czyta `widget_config.json` z dysku (`get_config`).
/// Tu stan trzymamy w pamięci i odświeżamy **tylko** wtedy, gdy config został
/// zapisany w tym procesie (`config::write_generation`) — zmiana ustawień w
/// panelu unieważnia cache natychmiast, a gest nie dotyka dysku. Ręczna edycja
/// pliku z zewnątrz jest widoczna dopiero po zapisie/z restarcie; dotyczy to
/// wyłącznie przeciągania, bo `layout_dock` czyta config świeżo.
static LAYOUT_CACHE: std::sync::Mutex<Option<(u64, DockLayout)>> = std::sync::Mutex::new(None);

/// Ustawienia docka z pamięci (patrz [`LAYOUT_CACHE`]) — bez I/O na klatkę gestu.
fn dock_layout_cached() -> DockLayout {
    let generation = crate::config::write_generation();
    {
        let guard = LAYOUT_CACHE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some((cached_generation, layout)) = *guard {
            if cached_generation == generation {
                return layout;
            }
        }
    }
    // Odczyt pliku **poza** blokadą — cache nie może blokować kolejnych klatek
    // dłużej niż trwa sam odczyt.
    let layout = dock_layout_settings();
    let mut guard = LAYOUT_CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some((generation, layout));
    layout
}

/// Liczba slotów docka z `widget_config.json` (klucz `slots`).
///
/// Zakres jak w ustawieniach frontendu (`lib/settings.ts`: 3–12, domyślnie 6);
/// brak klucza albo wartość spoza zakresu daje bezpieczną wartość domyślną.
/// **Nie jest już używana do geometrii** — od 2026-12-07 długość kapsuły liczy
/// frontend (pomiar taśmy); zostaje dla podglądu/testów konfiguracji.
#[allow(dead_code)]
fn dock_slots_from_config() -> i32 {
    get_config()
        .get("slots")
        .and_then(|v| v.as_i64())
        .map(|v| v.clamp(1, 12) as i32)
        .unwrap_or(6)
}

/// Czy krawędź wymaga pionowej (obróconej o 90°) kapsuły docka.
fn is_vertical(edge: Edge) -> bool {
    matches!(edge, Edge::Left | Edge::Right)
}

/// Bazowy rozmiar docka w pikselach logicznych jako `(width, height)` dla danej
/// krawędzi — bez skali docka i bez `scale_factor` monitora. Pionowa kapsuła ma
/// zamienione boki (`132×960`), pozioma `960×132`.
///
/// `extra_long` to dodatkowe piksele **logiczne** dodawane do dłuższego boku
/// (np. gdy otwarte jest pole szukania); tu, w jedynym miejscu, jest przycinane
/// do `0..=DOCK_EXTRA_LONG_MAX`. `trim` (≤ 0) skraca długi bok, gdy gier jest
/// mniej niż slotów (`set_trim` z frontendu); wynik nie spada poniżej `DOCK_MIN_LONG_SIDE`
/// (chrom kapsuły + jeden kafel), więc okno zostaje widoczne.
fn base_size(edge: Edge, extra_long: i32, trim: i32) -> (i32, i32) {
    let long_side = (DOCK_LONG_SIDE + clamp_extra_long(extra_long) + trim)
        .max(DOCK_MIN_LONG_SIDE);
    if is_vertical(edge) {
        (DOCK_SHORT_SIDE, long_side)
    } else {
        (long_side, DOCK_SHORT_SIDE)
    }
}

/// Rozmiar docka w pikselach **fizycznych** dla krawędzi, skali docka
/// (`0.45–1.30`) i `scale_factor` monitora.
///
/// Stałe bazowe są logiczne, więc wynik to `bok × dock_scale × scale_factor` —
/// kapsuła zajmuje tyle samo pikseli CSS niezależnie od DPI monitora.
/// `extra_long` (piksele logiczne) wydłuża dłuższy bok przed mnożeniem.
pub(crate) fn dock_physical_size(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    extra_long: i32,
) -> (u32, u32) {
    dock_physical_size_trimmed(edge, scale, scale_factor, extra_long, current_game_trim())
}

/// `dock_physical_size` z jawnym skróceniem długiego boku (piksele logiczne, ≤ 0).
fn dock_physical_size_trimmed(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    extra_long: i32,
    trim: i32,
) -> (u32, u32) {
    let (base_w, base_h) = base_size(edge, extra_long, trim);
    let factor = scale * scale_factor as f32;
    let to_px = |base: i32| -> u32 { (base as f32 * factor) as u32 };
    (to_px(base_w).max(1), to_px(base_h).max(1))
}

/// Przycina `value` do `[min, max]`; gdy zakres jest odwrócony (dock większy od
/// obszaru roboczego), zwraca `min`, żeby okno nie wyjechało za ekran.
fn clamp_to(value: i32, min: i32, max: i32) -> i32 {
    if max < min {
        min
    } else {
        value.clamp(min, max)
    }
}

/// Przezroczysty zapas między krawędzią okna a widoczną kapsułą na osi długiej
/// (piksele **fizyczne**, jak `outer_size`).
fn capsule_pad_long(scale: f32, scale_factor: f64) -> i32 {
    ((DOCK_CAPSULE_PAD as f32 * scale * scale_factor as f32).round() as i32).max(0)
}

/// Obszar roboczy poszerzony o zapas kapsuły na osi X — **tylko** dla krawędzi
/// poziomych (`top`/`bottom`), gdzie długa oś docka leży w X.
///
/// Widoczna kapsuła jest węższa od okna o `2 × DOCK_CAPSULE_PAD` (okno 960×132,
/// kapsuła 924×116 w `Dock.tsx`), więc clamp liczony dla okna zostawiał kapsułę
/// kilkanaście pikseli przed boczną krawędzią ekranu. Poszerzenie obszaru o ten
/// zapas pozwala oknu wystawać poza `work_area` (jest tam przezroczyste), a
/// kapsuła trafia **dokładnie** na krawędź. Oś Y i krawędzie pionowe bez zmian.
fn capsule_area(
    edge: Edge,
    area: (i32, i32, u32, u32),
    scale: f32,
    scale_factor: f64,
) -> (i32, i32, u32, u32) {
    match edge {
        Edge::Top | Edge::Bottom => {
            let pad = capsule_pad_long(scale, scale_factor);
            (area.0 - pad, area.1, area.2 + (2 * pad) as u32, area.3)
        }
        _ => area,
    }
}

/// Przycina geometrię docka do obszaru roboczego monitora.
///
/// `area` to `(left, top, width, height)` `work_area`. Gdy dock jest większy od
/// obszaru, zostaje dociśnięty do lewej/górnej krawędzi — nie da się go wtedy
/// zmieścić w całości, ale nie może też wyjechać poza ekran.
fn clamp_bounds_to_area(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    area: (i32, i32, u32, u32),
) -> (i32, i32, u32, u32) {
    let (left, top, area_w, area_h) = area;
    let max_x = left + area_w as i32 - width as i32;
    let max_y = top + area_h as i32 - height as i32;
    (
        clamp_to(x, left, max_x),
        clamp_to(y, top, max_y),
        width,
        height,
    )
}

/// Wirtualne biurko: prostokąt obejmujący `work_area` **wszystkich** monitorów.
///
/// To obszar, w którym wolno zostawić pływający dock — okno może wystawać poza
/// pojedynczy monitor (i leżeć na dwóch naraz), ale nie może zniknąć poza
/// wirtualnym biurkiem. Pusta lista → `None` (brak monitorów, nic nie przycinamy).
fn desk_area(areas: &[(i32, i32, u32, u32)]) -> Option<(i32, i32, u32, u32)> {
    let first = *areas.first()?;
    let mut left = first.0;
    let mut top = first.1;
    let mut right = first.0 + first.2 as i32;
    let mut bottom = first.1 + first.3 as i32;
    for area in &areas[1..] {
        left = left.min(area.0);
        top = top.min(area.1);
        right = right.max(area.0 + area.2 as i32);
        bottom = bottom.max(area.1 + area.3 as i32);
    }
    Some((
        left,
        top,
        (right - left).max(0) as u32,
        (bottom - top).max(0) as u32,
    ))
}

/// Przycina bryłę pływającego docka do **unii monitorów**, nie do jednego
/// `area` (stąd dock może przejechać z M1 na M2).
///
/// Najpierw clamp do prostokąta obejmującego całe wirtualne biurko
/// (`desk_area`). Gdy po tym bryła nie dotyka żadnego monitora (szczelina
/// między ekranami o różnej wysokości, monitor ustawiony w „schodki"),
/// dosuwana jest do najbliższego `area`, żeby zawsze była widoczna. Pusta lista
/// monitorów nie zmienia geometrii.
fn clamp_bounds_to_desk(
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    areas: &[(i32, i32, u32, u32)],
) -> (i32, i32, u32, u32) {
    let Some(desk) = desk_area(areas) else {
        return (x, y, width, height);
    };
    let (x, y, width, height) = clamp_bounds_to_area(x, y, width, height, desk);
    if areas
        .iter()
        .any(|area| intersection_area((x, y, width, height), *area) > 0)
    {
        return (x, y, width, height);
    }
    areas
        .iter()
        .copied()
        .map(|area| clamp_bounds_to_area(x, y, width, height, area))
        .min_by_key(|(bx, by, _, _)| (bx - x).abs() + (by - y).abs())
        .unwrap_or((x, y, width, height))
}

/// `work_area` wszystkich monitorów okna jako lista prostokątów; błąd odczytu
/// daje pustą listę (wtedy `clamp_bounds_to_desk` nic nie przycina, a wołający
/// zostaje przy pojedynczym `area`).
fn monitor_rects(window: &Window) -> Vec<(i32, i32, u32, u32)> {
    match window.available_monitors() {
        Ok(monitors) => monitors.iter().map(monitor_area_rect).collect(),
        Err(_) => Vec::new(),
    }
}

/// Ustawia pozycję **i** rozmiar okna jednym wywołaniem `SetWindowPos`
/// (piksele fizyczne, jak `outer_position`/`outer_size`).
///
/// Dwa osobne wywołania Tauri (`set_size` + `set_position`) potrafią zostawić
/// okno w stanie pośrednim — przy obrocie pion↔poziom dock bywa przycięty, bo
/// system zdąży pokazać ramkę o starym rozmiarze w nowym miejscu. Jedno
/// wywołanie WinAPI zmienia oba wymiary atomowo. Dock jest per-monitor
/// DPI-aware, więc współrzędne fizyczne są poprawne także na monitorze o innym
/// DPI niż główny.
fn set_bounds_atomic(
    window: &Window,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
) -> Result<(), AppError> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
    };

    let hwnd = window
        .hwnd()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać uchwytu okna docka: {e}")))?;
    let cx = width.max(1) as i32;
    let cy = height.max(1) as i32;

    // `SWP_NOZORDER` — nie zmieniamy kolejności okien (dock zostaje na wierzchu
    // z `alwaysOnTop`), `SWP_NOACTIVATE` — nie kradniemy fokusa,
    // `SWP_NOOWNERZORDER` — bez zmian w oknie właścicielu.
    let ok = unsafe {
        SetWindowPos(
            hwnd.0,
            std::ptr::null_mut(),
            x,
            y,
            cx,
            cy,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        )
    };
    if ok == 0 {
        return Err(AppError::Msg(format!(
            "Nie udało się ustawić geometrii docka (SetWindowPos): {}",
            std::io::Error::last_os_error()
        )));
    }
    Ok(())
}

/// Czy okno ma już docelową geometrię (tolerancja `SNAP_NOOP_TOLERANCE_PX`).
///
/// Błąd odczytu traktujemy jako „zgadza się” — nie ma sensu powtarzać prób,
/// gdy nie można zweryfikować wyniku (i tak nie da się tego naprawić).
fn bounds_match(window: &Window, x: i32, y: i32, width: u32, height: u32) -> bool {
    let pos = match window.outer_position() {
        Ok(pos) => pos,
        Err(_) => return true,
    };
    let size = match window.outer_size() {
        Ok(size) => size,
        Err(_) => return true,
    };
    (pos.x - x).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (pos.y - y).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (size.width as i32 - width as i32).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (size.height as i32 - height as i32).abs() <= SNAP_NOOP_TOLERANCE_PX
}

/// Ustawia geometrię docka atomowo, z przycięciem do `bounds` i samo-naprawą.
///
/// `bounds` to prostokąt, w którym okno ma prawo stać: `capsule_area` monitora
/// dla przyklejonych krawędzi albo wirtualne biurko (`desk_area`) dla
/// `Floating`, gdzie dock może leżeć na dwóch monitorach naraz.
/// Po każdym `SetWindowPos` porównuje faktyczną geometrię okna z docelową; przy
/// różnicy większej niż `SNAP_NOOP_TOLERANCE_PX` próbuje ponownie (maks.
/// `SNAP_HEAL_ATTEMPTS` prób). Przed każdą próbą odświeża strażnik `SNAPPING`
/// i zapis pozycji programowej, bo każda zmiana generuje własne
/// `WindowEvent::Moved`.
///
/// `generation` pochodzi z `begin_layout`. Przed **każdą** próbą zapisu sprawdzamy
/// `layout_is_current`: jeśli inny wątek zaczął nowszy layout, ten porzuca pracę
/// (`Ok(())`) bez dotykania okna — inaczej starsza geometria wygrałaby ostatnim
/// zapisem. Trwały mismatch geometrii (system blokuje rozmiar/pozycję) zwraca
/// `AppError`, żeby frontend odróżnił sukces od porażki.
fn apply_dock_bounds(
    window: &Window,
    bounds: (i32, i32, u32, u32),
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    generation: u64,
) -> Result<(), AppError> {
    let (x, y, width, height) = clamp_bounds_to_area(x, y, width, height, bounds);

    let mut last_error: Option<AppError> = None;
    for attempt in 0..SNAP_HEAL_ATTEMPTS {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(SNAP_HEAL_DELAY_MS));
        }
        if !layout_is_current(generation) {
            log::debug!(
                "[dock] Porzucono nieaktualny layout (generacja {generation}) — nowszy układ już trwa"
            );
            return Ok(());
        }
        arm_snap_guard();
        record_programmatic_position((x, y));

        match set_bounds_atomic(window, x, y, width, height) {
            Ok(()) => last_error = None,
            Err(e) => {
                last_error = Some(e);
                continue;
            }
        }
        if bounds_match(window, x, y, width, height) {
            return Ok(());
        }
    }

    match last_error {
        Some(e) => Err(e),
        None => {
            // Wywołania się udały, ale system uparcie trzyma inną geometrię
            // (np. wymuszone ograniczenia rozmiaru okna) — zgłaszamy porażkę,
            // żeby frontend wiedział, że dock stoi w złym miejscu.
            Err(AppError::Msg(format!(
                "Dock nie przyjął docelowej geometrii ({x},{y} {width}×{height}) po {SNAP_HEAL_ATTEMPTS} próbach — system blokuje zmianę rozmiaru lub pozycji okna."
            )))
        }
    }
}

/// Czysta funkcja licząca rozmiar i pozycję docka (w pikselach fizycznych).
///
/// `area` to obszar roboczy monitora jako `(left, top, width, height)`, a
/// `scale_factor` — skala DPI tego monitora. `extra_long` to dodatkowe piksele
/// logiczne dłuższego boku (już przycięte w `base_size`). Zwraca
/// `(x, y, width, height)`. Dla `Floating` bez obu współrzędnych `x`/`y`
/// pozycja liczona jest jak `Bottom` (z marginesem `DOCK_MARGIN`). Przyklejona
/// kapsuła dotyka `work_area` bez marginesu — oś wzdłuż krawędzi przycina się do
/// **widocznej kapsuły** (`capsule_area`), więc okno może wystawać o jej
/// przezroczysty zapas.
///
/// `x`/`y` to także **pozycja wzdłuż krawędzi** zapisana po przeciągnięciu:
/// dla `Top`/`Bottom` liczy się `x`, dla `Left`/`Right` — `y`, a gdy klucza
/// brak (stary config), dock jest wyśrodkowany na tej osi. Współrzędne są
/// przycinane do obszaru roboczego, żeby okno nie wyszło poza ekran.
pub(crate) fn compute_position(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    x: Option<i32>,
    y: Option<i32>,
    area: (i32, i32, u32, u32),
    extra_long: i32,
) -> (i32, i32, u32, u32) {
    compute_position_with_trim(
        edge,
        scale,
        scale_factor,
        x,
        y,
        area,
        extra_long,
        current_game_trim(),
    )
}

/// `compute_position` z jawnym skróceniem długiego boku (piksele logiczne, ≤ 0).
///
/// Skrócenie nie przesuwa docka od krawędzi: pozycja wzdłużna zapisana przy
/// prawej/dolnej krawędzi (`x ≥ dawny max` / `y ≥ dawny max`) jest dociągana do
/// nowego maksimum, więc kapsuła zostaje przyciśnięta mimo krótszego boku.
/// Wyśrodkowanie (brak `x`/`y`) liczy się od nowej długości — środek zostaje.
#[allow(clippy::too_many_arguments)]
fn compute_position_with_trim(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    x: Option<i32>,
    y: Option<i32>,
    area: (i32, i32, u32, u32),
    extra_long: i32,
    trim: i32,
) -> (i32, i32, u32, u32) {
    // Zakres liczony dla widocznej kapsuły (oś X, krawędzie poziome) — patrz
    // `capsule_area`. Wyśrodkowanie i oś Y wychodzą identycznie.
    let area = capsule_area(edge, area, scale, scale_factor);
    let (left, top, area_w, area_h) = area;
    let right = left + area_w as i32;
    let bottom = top + area_h as i32;

    let effective_edge = match edge {
        Edge::Floating if x.is_none() || y.is_none() => Edge::Bottom,
        other => other,
    };

    // Margines dotyczy wyłącznie pływającego docka: przyklejona kapsuła ma
    // własny przezroczysty margines w oknie, więc okno ma dotykać `work_area`
    // (również w fallbacku `Floating` → `Bottom`, który wygląda jak pływający).
    let margin = match edge {
        Edge::Floating => (DOCK_MARGIN as f32 * scale * scale_factor as f32) as i32,
        _ => 0,
    };

    // Rozmiar zależy od krawędzi: pionowa kapsuła ma zamienione boki.
    let (width, height) =
        dock_physical_size_trimmed(effective_edge, scale, scale_factor, extra_long, trim);
    let width_i = width as i32;
    let height_i = height as i32;

    // Dopuszczalny zakres lewego-górnego rogu okna w obszarze roboczym.
    let min_x = left;
    let max_x = right - width_i;
    let min_y = top;
    let max_y = bottom - height_i;

    // Pozycja wzdłuż krawędzi: zapisana w configu po upuszczeniu docka w tym
    // miejscu (`x` dla krawędzi poziomych, `y` dla pionowych — tylko ta oś jest
    // wtedy swobodna), a przy jej braku (stary config) — wyśrodkowanie.
    // `clamp_to` pilnuje, żeby dock nie schował się pod paskiem zadań (obszar
    // roboczy już go nie obejmuje) ani nie wyjechał za ekran.
    //
    // Bierzemy `x`/`y` tylko wtedy, gdy config wskazuje **tę** krawędź: przy
    // `Floating` z jedną współrzędną (fallback do `Bottom`) zachowujemy stare
    // wyśrodkowanie zamiast traktować luźne `x` jak pozycję przyklejenia.
    let along_x = match edge {
        Edge::Top | Edge::Bottom => x,
        _ => None,
    };
    let along_y = match edge {
        Edge::Left | Edge::Right => y,
        _ => None,
    };
    let centered_x = left + (area_w as i32 - width_i) / 2;
    let centered_y = top + (area_h as i32 - height_i) / 2;

    // Skrócenie (trim ≤ 0) zmniejsza długi bok, więc dawny zakres był większy
    // o `|trim|`: `x`/`y` zapisane przy prawej/dolnej krawędzi leżą poza nowym
    // maksimum i muszą zostać dociągnięte do niego, inaczej kapsuła odskoczyłaby
    // od krawędzi dokładnie o skrócenie.
    let old_width = width_i - trim;
    let old_height = height_i - trim;
    let old_max_x = right - old_width;
    let old_max_y = bottom - old_height;
    let along_x_value = match along_x {
        Some(v) if trim < 0 && v + SNAP_NOOP_TOLERANCE_PX >= old_max_x => max_x,
        Some(v) => clamp_to(v, min_x, max_x),
        None => clamp_to(centered_x, min_x, max_x),
    };
    let along_y_value = match along_y {
        Some(v) if trim < 0 && v + SNAP_NOOP_TOLERANCE_PX >= old_max_y => max_y,
        Some(v) => clamp_to(v, min_y, max_y),
        None => clamp_to(centered_y, min_y, max_y),
    };

    match effective_edge {
        Edge::Bottom => (
            along_x_value,
            clamp_to(bottom - height_i - margin, min_y, max_y),
            width,
            height,
        ),
        Edge::Top => (
            along_x_value,
            clamp_to(top + margin, min_y, max_y),
            width,
            height,
        ),
        Edge::Left => (
            clamp_to(left + margin, min_x, max_x),
            along_y_value,
            width,
            height,
        ),
        Edge::Right => (
            clamp_to(right - width_i - margin, min_x, max_x),
            along_y_value,
            width,
            height,
        ),
        Edge::Floating => (
            clamp_to(x.unwrap_or(left), min_x, max_x),
            clamp_to(y.unwrap_or(top), min_y, max_y),
            width,
            height,
        ),
    }
}

/// Nakłada orientację z configu (`dock_vertical`) na geometrię docka.
///
/// `compute_position` liczy dla `Floating` zawsze rozmiar poziomy (krawędź nie
/// mówi nic o orientacji), więc pionowa kapsuła zapisana przy przeciąganiu
/// wraca dopiero tutaj. Lewy-górny róg zostaje bez zmian — wołający przycina
/// bryłę do biurka (`apply_dock_bounds`). Przyklejone krawędzie ignorują to
/// pole: ich orientacja wynika z `edge`.
fn apply_floating_orientation(
    edge: Edge,
    vertical: bool,
    scale: f32,
    scale_factor: f64,
    extra_long: i32,
    frame: (i32, i32, u32, u32),
) -> (i32, i32, u32, u32) {
    if edge != Edge::Floating || !vertical {
        return frame;
    }
    let (width, height) = dock_physical_size(Edge::Left, scale, scale_factor, extra_long);
    (frame.0, frame.1, width, height)
}

/// Geometria docka z configu (przed przycięciem do `bounds` okna).
///
/// `compute_position` liczy rozmiar **poziomej** bryły i przycina `Floating` do
/// **jednego** monitora, a orientację z `dock_vertical` nakłada dopiero
/// `apply_floating_orientation`. Dla pionowego docka upuszczonego w pasie
/// granicznym M1/M2 (np. `x = 1883`) ten clamp liczył 488 px poziomej
/// szerokości i ściągał okno do `1920 − 488 = 1432` — dock przeskakiwał o setki
/// pikseli po zwolnieniu przycisku, mimo że krawędź nie była dociśnięta.
/// Dlatego dla `Floating` z **kompletnymi** `x`/`y` zapisana pozycja jest
/// autorytatywna (dock wolno położyć na dwóch ekranach); granicą pozostaje
/// wirtualne biurko, przycinane niżej w `apply_dock_bounds` już z faktycznym
/// rozmiarem po obrocie. Brak którejkolwiek współrzędnej → dotychczasowy
/// fallback `compute_position` (wyśrodkowanie jak dla `Bottom`).
#[allow(clippy::too_many_arguments)]
fn layout_frame(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    x: Option<i32>,
    y: Option<i32>,
    vertical: bool,
    area: (i32, i32, u32, u32),
    extra_long: i32,
) -> (i32, i32, u32, u32) {
    let (computed_x, computed_y, width, height) =
        compute_position(edge, scale, scale_factor, x, y, area, extra_long);
    let (computed_x, computed_y, width, height) = apply_floating_orientation(
        edge,
        vertical,
        scale,
        scale_factor,
        extra_long,
        (computed_x, computed_y, width, height),
    );
    let (x, y) = match (edge, x, y) {
        (Edge::Floating, Some(x), Some(y)) => (x, y),
        _ => (computed_x, computed_y),
    };
    (x, y, width, height)
}

/// Ustawia rozmiar i pozycję okna docka na podanym monitorze (bez `show()`).
///
/// `extra_long` — dodatkowe piksele logiczne dłuższego boku (pole szukania).
///
/// Każde wejście zaczyna **nowy** layout (`begin_layout`), co unieważnia
/// równolegle liczone układy — patrz `LAYOUT_GEN`.
fn layout_on_monitor(window: &Window, monitor: &Monitor, extra_long: i32) -> Result<(), AppError> {
    let generation = begin_layout();
    let layout = dock_layout_settings();
    let area = monitor.work_area();
    let scale_factor = monitor.scale_factor();
    let area_tuple = (
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
    );
    // Pływająca kapsuła bez zapisanego `dock_vertical` bierze orientację
    // z proporcji okna — front robi dokładnie to samo (`windowVertical`)
    // i z tej orientacji liczy `extra_long`, więc rozmiar z Rusta musi się zgadzać.
    let vertical = dock_vertical_for(layout.edge, &layout, window);
    // Efektywna skala: zapisana w configu może nie mieścić się na ekranie
    // (208% → dock 1303 px na 1080p). Clamp jest odczytowy — configu nie ruszamy.
    let scale = effective_dock_scale(
        layout.edge,
        &layout,
        window,
        scale_factor,
        extra_long,
        area_tuple,
    );
    let (x, y, width, height) = layout_frame(
        layout.edge,
        scale,
        scale_factor,
        layout.x,
        layout.y,
        vertical,
        area_tuple,
        extra_long,
    );

    // Zakres przycięcia: pływający dock stoi na wirtualnym biurku (może leżeć
    // na dwóch monitorach), przyklejony — na widocznej kapsule swojego monitora.
    let bounds = match layout.edge {
        Edge::Floating => desk_area(&monitor_rects(window)).unwrap_or(area_tuple),
        snapped => capsule_area(snapped, area_tuple, scale, scale_factor),
    };

    // Jedno `SetWindowPos` zamiast osobnych `set_size`/`set_position` — inaczej
    // przy zmianie orientacji okno bywa przycięte. `apply_dock_bounds` sam
    // przycina do `bounds`, uzbraja strażnik i rejestruje pozycję programową.
    apply_dock_bounds(window, bounds, x, y, width, height, generation)
}

/// Monitor, na którym dock ma stanąć przy starcie i przebudowie layoutu.
///
/// Dla `Floating` z zapisaną pozycją wybierany jest monitor zawierający ten
/// punkt: okno startuje na monitorze głównym, więc `current_monitor` przycinał
/// pozycję z drugiego ekranu do swojego `work_area` (dock wracał na M1 po
/// restarcie). Poza tym — bieżący monitor okna.
fn layout_monitor(window: &Window) -> Result<Monitor, AppError> {
    layout_monitor_for(window, &dock_layout_settings())
}

/// [`layout_monitor`] z już odczytanym configiem (jeden odczyt pliku na ścieżkę).
fn layout_monitor_for(window: &Window, layout: &DockLayout) -> Result<Monitor, AppError> {
    if layout.edge == Edge::Floating {
        if let (Some(x), Some(y)) = (layout.x, layout.y) {
            let monitors = window
                .available_monitors()
                .map_err(|e| AppError::Msg(format!("Nie udało się pobrać listy monitorów: {e}")))?;
            if let Some(monitor) = monitors
                .into_iter()
                .find(|m| point_in_rect((x, y), monitor_area_rect(m)))
            {
                return Ok(monitor);
            }
        }
    }
    current_monitor_or_first(window)
}

/// Zwraca monitor, na którym aktualnie jest okno; przy jego braku — pierwszy
/// dostępny monitor.
fn current_monitor_or_first(window: &Window) -> Result<Monitor, AppError> {
    if let Some(monitor) = window
        .current_monitor()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać bieżącego monitora: {e}")))?
    {
        return Ok(monitor);
    }
    window
        .available_monitors()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać listy monitorów: {e}")))?
        .into_iter()
        .next()
        .ok_or_else(|| AppError::Msg("Nie wykryto żadnego monitora".to_string()))
}

/// Pozycja kursora w pikselach fizycznych (układ wirtualnego pulpitu) albo
/// `None`, gdy WinAPI odmówi (np. sesja bez interaktywnego pulpitu).
///
/// W przeciąganiu monitor wybiera **bryła okna** (`pick_area`); kursor jest
/// tylko fallbackiem, gdy bryła nie pokrywa żadnego `work_area`.
fn cursor_position() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

    let mut point = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut point) };
    if ok == 0 {
        return None;
    }
    Some((point.x, point.y))
}

/// Prostokąt `work_area` monitora jako `(left, top, width, height)` — ten sam
/// kształt, jakiego używają wszystkie funkcje przyciągania.
fn monitor_area_rect(monitor: &Monitor) -> (i32, i32, u32, u32) {
    let area = monitor.work_area();
    (
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
    )
}

/// Pole przecięcia dwóch prostokątów w pikselach² (0, gdy się nie przecinają).
fn intersection_area(a: (i32, i32, u32, u32), b: (i32, i32, u32, u32)) -> i64 {
    let ax2 = a.0 as i64 + a.2 as i64;
    let ay2 = a.1 as i64 + a.3 as i64;
    let bx2 = b.0 as i64 + b.2 as i64;
    let by2 = b.1 as i64 + b.3 as i64;
    let w = ax2.min(bx2) - (a.0 as i64).max(b.0 as i64);
    let h = ay2.min(by2) - (a.1 as i64).max(b.1 as i64);
    if w <= 0 || h <= 0 {
        0
    } else {
        w * h
    }
}

/// Czy punkt leży w prostokącie `(left, top, width, height)`.
fn point_in_rect(point: (i32, i32), rect: (i32, i32, u32, u32)) -> bool {
    point.0 >= rect.0
        && point.0 < rect.0 + rect.2 as i32
        && point.1 >= rect.1
        && point.1 < rect.1 + rect.3 as i32
}

/// Wybiera `area` (obszar roboczy monitora), do którego należy dock.
///
/// Decyduje **bryła okna**, nie kursor: brane jest `area` o największym polu
/// przecięcia z `rect` (bryła z ostatniej klatki). Kursor przechodzi granicę
/// ekranów wcześniej niż okno, więc wybór po kursorze przyciągał pionowy dock
/// stojący jeszcze na M1 do lewej krawędzi M2 (`59×516 @ x = 1920`,
/// `edge: "left"` — pomiar z żywej aplikacji). Kursor jest tylko fallbackiem,
/// gdy bryła nie przecina żadnego `area` (np. leży w szczelinie między ekranami
/// o różnej wysokości).
fn pick_area(
    rect: (i32, i32, u32, u32),
    cursor: Option<(i32, i32)>,
    areas: &[(i32, i32, u32, u32)],
) -> Option<(i32, i32, u32, u32)> {
    let mut best: Option<(i64, (i32, i32, u32, u32))> = None;
    for area in areas {
        let cover = intersection_area(rect, *area);
        if cover <= 0 {
            continue;
        }
        if best
            .map(|(best_cover, _)| cover > best_cover)
            .unwrap_or(true)
        {
            best = Some((cover, *area));
        }
    }
    if let Some((_, area)) = best {
        return Some(area);
    }
    let cursor = cursor?;
    areas
        .iter()
        .copied()
        .find(|area| point_in_rect(cursor, *area))
}

/// Monitor, którego `work_area` wybiera `pick_area` dla bryły `rect`.
///
/// Fallback: monitor bieżący okna (a przy jego braku — pierwszy dostępny), gdy
/// bryła nie pokrywa żadnego `area` i kursor też nie trafia w monitor.
fn pick_monitor(
    window: &Window,
    rect: (i32, i32, u32, u32),
    cursor: Option<(i32, i32)>,
) -> Result<Monitor, AppError> {
    let monitors = window
        .available_monitors()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać listy monitorów: {e}")))?;
    let areas: Vec<(i32, i32, u32, u32)> = monitors.iter().map(monitor_area_rect).collect();
    if let Some(area) = pick_area(rect, cursor, &areas) {
        if let Some(monitor) = monitors.into_iter().find(|m| monitor_area_rect(m) == area) {
            return Ok(monitor);
        }
    }
    current_monitor_or_first(window)
}

/// Ustawia rozmiar i pozycję docka według ustawień z configu (bez `show()`).
///
/// `extra_long` to dodatkowe piksele **logiczne** dodawane do dłuższego boku
/// docka (np. gdy otwarte jest pole szukania); przycinane do `0..=1440` i
/// zapamiętywane w procesie (używa tego `show_dock`). `None` → ponowne
/// zastosowanie ostatnio zapamiętanej wartości. Monitor wybiera `layout_monitor`:
/// dla pływającego docka — ten pod zapisaną pozycją (może być drugi ekran), poza
/// tym bieżący monitor okna. Nie pokazuje okna ani nie zmienia fokusa.
pub fn layout_dock(window: &Window, extra_long: Option<i32>) -> Result<(), AppError> {
    // Długość kapsuły: `extra_long` (frontend) + zapamiętane `trim` (frontend,
    // z pomiaru taśmy). Backend nie czyta już `slots` z configu — frontend jest
    // jedynym źródłem prawdy o liczbie kafli, więc nie ma dwóch arytmetyk.
    let monitor = layout_monitor(window)?;
    layout_on_monitor(window, &monitor, resolve_extra_long(extra_long))
}

/// Asynchroniczny wariant `layout_dock` dla komend Tauri.
///
/// Cała praca geometryczna — `SetWindowPos`, odczyt monitorów i **pętla
/// samo-naprawy ze `std::thread::sleep`** w `apply_dock_bounds` — idzie na pulę
/// `blocking`, więc wątek główny (pętla zdarzeń Tauri) nie jest blokowany.
/// Zachowanie i wynik są identyczne jak w wersji synchronicznej: `tauri::Window`
/// jest `Send + Sync`, a jego metody (np. `outer_position`) same dyspozycjonują
/// się na wątek główny, więc wywołania z wątku roboczego są bezpieczne —
/// uchwyt `HWND` żyje tak długo, jak okno w aplikacji.
pub async fn layout_dock_async(window: &Window, extra_long: Option<i32>) -> Result<(), AppError> {
    let window = window.clone();
    tauri::async_runtime::spawn_blocking(move || layout_dock(&window, extra_long))
        .await
        .map_err(|e| AppError::Msg(format!("Nie udało się ułożyć docka: {e}")))?
}

/// Komenda: skala, której backend faktycznie używa do rozmiaru okna docka.
///
/// Ta sama ścieżka co `layout_on_monitor`: bieżący `edge`/`dock_vertical`
/// z configu, monitor wybrany przez `layout_monitor` (dla `Floating` — ten pod
/// zapisaną pozycją) i clamp [`effective_dock_scale`] z `extra_long`/`trim`.
/// Frontend liczy z niej CSS `k`: kapsuła z configu (np. 208%) może nie mieścić
/// się na ekranie, a po przycięciu okno jest mniejsze i treść się ucina.
///
/// Brak monitora (np. sesja bez pulpitu) → skala z configu i wpis w logu.
pub fn dock_effective_scale(window: &Window) -> f32 {
    let layout = dock_layout_settings();
    let monitor = match layout_monitor_for(window, &layout) {
        Ok(monitor) => monitor,
        Err(e) => {
            log::error!("[dock] dock_effective_scale: {e}");
            return layout.scale;
        }
    };
    let area = monitor.work_area();
    effective_dock_scale(
        layout.edge,
        &layout,
        window,
        monitor.scale_factor(),
        last_extra_long(),
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        ),
    )
}

/// Skala dla **podglądu kapsuły w Ustawieniach** liczona tą samą ścieżką
/// monitora co [`dock_effective_scale`] (`layout_monitor_for`, czyli monitor
/// docka z configu/pozycji, a nie „ten pod oknem"), więc `scale_factor` i
/// obszar roboczy są zgodne z realnym oknem docka.
///
/// Różnica wobec [`dock_effective_scale`]: długość dłuższego boku jest podana
/// wprost (`long_px`, piksele logiczne) i nie wchodzą `extra_long`/`trim`, bo
/// podgląd pokazuje kapsułę z configu. Brak monitora → skala z configu i wpis
/// w logu (bez paniki).
pub fn preview_scale_for(
    window: &Window,
    edge: Edge,
    scale_percent: i64,
    long_px: u32,
    vertical: bool,
) -> f32 {
    let layout = dock_layout_settings();
    let monitor = match layout_monitor_for(window, &layout) {
        Ok(monitor) => monitor,
        Err(e) => {
            log::error!("[dock] preview_scale_for: {e}");
            return normalized_dock_scale(scale_percent);
        }
    };
    let area = monitor.work_area();
    preview_effective_scale(
        edge,
        scale_percent,
        long_px,
        vertical,
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        ),
        monitor.scale_factor(),
    )
}

/// Ustala krawędź, do której należy przykleić dock po przeciągnięciu.
///
/// `pos` to lewy-górny róg okna, `size` jego rozmiar (oba w pikselach
/// fizycznych), `area` — obszar roboczy monitora jako `(left, top, width,
/// height)` (jak w `compute_position`), a `scale_factor` przelicza próg
/// przyciągania na piksele fizyczne. Spośród krawędzi mieszczących się w progu
/// wybierana jest **najbliższa**, a nie pierwsza w kolejności — upuszczenie
/// w narożniku ma trafić na krawędź, do której dock jest naprawdę bliżej.
fn snapped_edge(
    pos: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    area: (i32, i32, u32, u32),
    scale_factor: f64,
) -> Edge {
    let threshold = (DOCK_SNAP_PX * scale_factor).round() as i32;

    let (left, top, area_w, area_h) = area;
    let right = left + area_w as i32;
    let bottom = top + area_h as i32;

    let gap_left = pos.x - left;
    let gap_right = right - (pos.x + size.width as i32);
    let gap_top = pos.y - top;
    let gap_bottom = bottom - (pos.y + size.height as i32);

    nearest_edge_within(
        |edge| match edge {
            Edge::Left => gap_left,
            Edge::Right => gap_right,
            Edge::Top => gap_top,
            Edge::Bottom => gap_bottom,
            Edge::Floating => i32::MAX,
        },
        threshold,
    )
}

/// Kolejność krawędzi przy remisie odległości: deterministyczny tie-break
/// (lewa → prawa → góra → dół), niezależny od kolejności iteracji.
const EDGE_TIE_BREAK: [Edge; 4] = [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom];

/// Najbliższa krawędź spośród tych, których `distance` mieści się w `limit`.
///
/// `distance` zwraca odstęp od krawędzi (ujemny = okno/kursor wystaje poza
/// obszar roboczy — tym „bliżej” krawędzi). Remis rozstrzyga `EDGE_TIE_BREAK`,
/// więc wynik jest deterministyczny. Brak dopasowania → `Edge::Floating`.
fn nearest_edge_within(distance: impl Fn(Edge) -> i32, limit: i32) -> Edge {
    let mut best: Option<(i32, Edge)> = None;
    for edge in EDGE_TIE_BREAK {
        let dist = distance(edge);
        if dist > limit {
            continue;
        }
        if best.is_none_or(|(best_dist, _)| dist < best_dist) {
            best = Some((dist, edge));
        }
    }
    best.map_or(Edge::Floating, |(_, edge)| edge)
}

/// Odstęp **kursora** od danej krawędzi `area` (`Floating` → `i32::MAX`).
/// Ujemny = kursor jest poza obszarem roboczym (tym „bliżej” krawędzi).
fn cursor_edge_gap(cursor: (i32, i32), area: (i32, i32, u32, u32), edge: Edge) -> i32 {
    let (left, top, area_w, area_h) = area;
    let right = left + area_w as i32;
    let bottom = top + area_h as i32;
    match edge {
        Edge::Left => cursor.0 - left,
        Edge::Right => right - cursor.0,
        Edge::Top => cursor.1 - top,
        Edge::Bottom => bottom - cursor.1,
        Edge::Floating => i32::MAX,
    }
}

/// Odstępy boków **kapsuły** od odpowiadających im boków `area` — indeksy
/// `[Left, Right, Top, Bottom]`, kolejność `EDGE_TIE_BREAK`.
///
/// `rect` to bryła okna z ostatniej klatki (`(x, y, w, h)`, piksele fizyczne).
/// **Końce** kapsuły (boki prostopadłe do osi długiej) liczone są tam, gdzie
/// kapsuła **będzie** po tej klatce — `kursor − offset chwytu`, przycięte do
/// `area` jak `clamp_bounds_to_area`. To one dojeżdżają do krawędzi ekranu, gdy
/// przeciąga się dock wzdłuż własnej długości.
///
/// **Długie boki** liczą się tylko wtedy, gdy leżą na krawędzi `area`
/// (z tolerancją `CAPSULE_FLUSH_TOLERANCE_PX`, bo system zaokrągla geometrię):
/// dock jest wtedy do niej dociśnięty (clamp `work_area`) i kursor nie może już
/// dojechać bliżej — pionowa kapsuła trzymana za uchwyt zostaje o jej szerokość
/// od brzegu, więc bez pomiaru bryły `Left`/`Right` nie łapały wcale. Poza tym
/// przypadkiem bryła przy ścianie nie decyduje o krawędzi: dock przyklejony do
/// dołu przełączałby się na `Right`, bo jego prawy bok wypada 15 px od brzegu
/// ekranu, choć kursor jest setki pikseli dalej.
fn capsule_edge_gaps(
    cursor: (i32, i32),
    grip: f64,
    rect: (i32, i32, u32, u32),
    area: (i32, i32, u32, u32),
    tolerance: i32,
) -> [i32; 4] {
    let (left, top, area_w, area_h) = area;
    let right = left + area_w as i32;
    let bottom = top + area_h as i32;
    let (rx, ry) = (rect.0, rect.1);
    let (w, h) = (rect.2.max(1) as i32, rect.3.max(1) as i32);

    let mut gaps = [i32::MAX; 4];
    if w >= h {
        // Pozioma kapsuła: końce to `Left`/`Right`.
        let x = clamp_to((cursor.0 as f64 - grip).round() as i32, left, right - w);
        gaps[0] = x - left;
        gaps[1] = right - (x + w);
        // Długie boki (góra/dół) — tylko dociśnięte do krawędzi.
        let [gap_top, gap_bottom] = flush_side_gaps(
            ry - top,
            bottom - (ry + h),
            (cursor.1 - top).abs(),
            (bottom - cursor.1).abs(),
            tolerance,
        );
        gaps[2] = gap_top;
        gaps[3] = gap_bottom;
    } else {
        // Pionowa kapsuła: końce to `Top`/`Bottom`.
        let y = clamp_to((cursor.1 as f64 - grip).round() as i32, top, bottom - h);
        gaps[2] = y - top;
        gaps[3] = bottom - (y + h);
        // Długie boki (lewo/prawo) — tylko dociśnięte do krawędzi.
        let [gap_left, gap_right] = flush_side_gaps(
            rx - left,
            right - (rx + w),
            (cursor.0 - left).abs(),
            (right - cursor.0).abs(),
            tolerance,
        );
        gaps[0] = gap_left;
        gaps[1] = gap_right;
    }
    gaps
}

/// Odstęp pojedynczego długiego boku od krawędzi `area`, gdy mieści się
/// w `tolerance`; w przeciwnym razie `None` (bok nie leży na krawędzi).
fn flush_gap(distance: i32, tolerance: i32) -> Option<i32> {
    let gap = distance.abs();
    if gap <= tolerance {
        Some(gap)
    } else {
        None
    }
}

/// Odstępy dwóch przeciwległych długich boków kapsuły, w kolejności
/// `[bliższy, dalszy]` osi.
///
/// Bok liczy się tylko wtedy, gdy leży na krawędzi z tolerancją kilku pikseli
/// (zaokrąglenia `SetWindowPos`/DPI). Gdy w tolerancji mieszczą się **oba**
/// (okno wypełnia całą oś), zostaje bok bliższy kursorowi — bez tego przy
/// `height == area_h` wybór padał na `Top` z kolejności `EDGE_TIE_BREAK`, mimo
/// kursora przy dole, i kapsuła przeskakiwała góra↔dół.
fn flush_side_gaps(
    near: i32,
    far: i32,
    cursor_near: i32,
    cursor_far: i32,
    tolerance: i32,
) -> [i32; 2] {
    match (
        flush_gap(near, tolerance),
        flush_gap(far, tolerance),
    ) {
        (Some(near_gap), Some(far_gap)) => {
            if cursor_near <= cursor_far {
                [near_gap, i32::MAX]
            } else {
                [i32::MAX, far_gap]
            }
        }
        (Some(gap), None) => [gap, i32::MAX],
        (None, Some(gap)) => [i32::MAX, gap],
        (None, None) => [i32::MAX, i32::MAX],
    }
}

/// Ustala krawędź na podstawie **kursora i bryły kapsuły** — wyłącznie dla
/// przeciągania sterowanego z frontendu (`drag_delta`).
///
/// `snapped_edge` mierzy odległości od bryły okna, więc dla poziomego docka
/// 480 px szerokości przełączenie na `Right` następowało, gdy kursor był jeszcze
/// ~490 px od prawej krawędzi (lewy koniec docka dojeżdżał do niej pierwszy).
/// Sam kursor też nie wystarcza: przy szerokiej kapsule jej bok jest już przy
/// krawędzi ekranu, a kursor (środek uchwytu) musiałby dojechać do samej
/// krawędzi. Dlatego odstęp danej krawędzi to **mniejszy** z dwóch: kursor→bok
/// `area` oraz bok kapsuły→bok `area` (`capsule_edge_gaps`).
///
/// Histereza „od punktu przyciągnięcia”: `current` (krawędź trzymana w tej
/// chwili) wygrywa, dopóki **kursor** jest od niej nie dalej niż
/// `DRAG_SNAP_LEAVE_PX` + odstęp z chwili przyciągnięcia (`hold`, latch) —
/// przy czym ten odstęp nigdy nie jest mniejszy niż `DRAG_SNAP_ENTER_PX`
/// (patrz komentarz przy `latched`; inaczej krawędź zaczepiona bokiem kapsuły
/// przy kursorze na samym brzegu puszczała po 52 px, a druga strona nie).
/// Pasmo działa w obie strony: kursor **za** krawędzią dalej niż to pasmo
/// („carry-through”) zwalnia latch i krawędź przestaje przyciągać, więc dock
/// przejeżdża na sąsiedni monitor. Próg liczy się od krawędzi (`area`), nie od
/// pozycji okna — dzięki temu wspólna granica M1/M2 zachowuje się jak każda inna.
///
/// Latch jest konieczny, bo kapsuła po przyciągnięciu na bok obraca się i jej
/// boki zmieniają oś: snap wywołany samym bokiem (kursor setki pikseli dalej)
/// traci odstęp kapsuły w następnej klatce i natychmiast się zwalniał. Latch nie
/// zależy od rozmiaru kapsuły — trzyma krawędź, dopóki kursor nie cofnie się
/// o `DRAG_SNAP_LEAVE_PX` za punkt przyciągnięcia.
///
/// Wejście bez zmian: nową krawędź wybiera `dist` = mniejszy z odstępów (kursor,
/// bok kapsuły) ≤ `DRAG_SNAP_ENTER_PX`, a spośród dopasowanych — **najbliższa**
/// (`nearest_edge_within`, ten sam wybór co w `snapped_edge`), więc narożnik nie
/// przeskakuje na krawędź tylko dlatego, że jest pierwsza w kolejności.
///
/// `rect` to bryła okna z ostatniej klatki — z niej liczy się tylko ten długi bok
/// kapsuły, który leży na krawędzi `area` (patrz `capsule_edge_gaps`).
fn snapped_edge_at_cursor(
    cursor: (i32, i32),
    area: (i32, i32, u32, u32),
    scale_factor: f64,
    grip: f64,
    rect: (i32, i32, u32, u32),
    hold: Option<(Edge, i32)>,
    current: Edge,
) -> Edge {
    let enter = (DRAG_SNAP_ENTER_PX * scale_factor).round() as i32;
    let leave = (DRAG_SNAP_LEAVE_PX * scale_factor).round() as i32;

    // Dock musi być na monitorze, do którego należy `area`. Kursor przechodzi
    // granicę ekranów wcześniej niż okno, a wtedy np. `Left` sąsiedniego
    // monitora leży kilka pikseli od kursora (`area` zaczyna się tuż za oknem)
    // i wygrywa z krawędzią, na której dock naprawdę stoi.
    if !rect_overlaps_area(rect, area) {
        return Edge::Floating;
    }

    let capsule = capsule_edge_gaps(
        cursor,
        grip,
        rect,
        area,
        (CAPSULE_FLUSH_TOLERANCE_PX as f64 * scale_factor).round().max(1.0) as i32,
    );

    // Krawędź trzymana z latchem mierzona jest **wyłącznie kursorem**: po
    // przyklejeniu jej bok leży na krawędzi `area`, więc metryka kapsuły (odstęp
    // 0) nigdy by jej nie puściła. Zwolnienie należy do latcha — kotwicą jest
    // odstęp kursora z chwili przyciągnięcia.
    let latched_now =
        current != Edge::Floating && matches!(hold, Some((edge, _)) if edge == current);

    let dist = |edge: Edge| -> i32 {
        let cursor_gap = cursor_edge_gap(cursor, area, edge);
        // Kursor wyraźnie poza `area` po tej stronie: użytkownik przejeżdża
        // **za** krawędź (np. na sąsiedni monitor), a nie do niej. Bez tego
        // ujemny odstęp kursora („bliżej niż zero”) natychmiast przyciągał z
        // powrotem do właśnie opuszczonej krawędzi i dock nie dawał się
        // przenieść na drugi ekran.
        if cursor_gap < -enter {
            return i32::MAX;
        }
        if latched_now && edge == current {
            return cursor_gap;
        }
        let capsule_gap = match edge {
            Edge::Left => capsule[0],
            Edge::Right => capsule[1],
            Edge::Top => capsule[2],
            Edge::Bottom => capsule[3],
            Edge::Floating => i32::MAX,
        };
        cursor_gap.min(capsule_gap)
    };

    // Latch: punkt przyciągnięcia + `leave` to próg zwolnienia krawędzi.
    //
    // Kotwica nigdy nie jest bliżej krawędzi niż `enter`. Snap potrafi zacząć
    // się od boku kapsuły, gdy kursor jest **na samej krawędzi** (kotwica 0):
    // przy `Left` pierwszy dojeżdża lewy bok kapsuły pod uchwytem, przy `Right`
    // — prawy bok, setki pikseli za kursorem. Bez dolnej granicy ten sam gest
    // trzymał `Right` (kotwica 500), a `Left` puszczał po `leave` pikselach od
    // brzegu (53 px w pomiarze z żywej aplikacji). Po obrocie kapsuła nie mierzy
    // już tego boku (`capsule_edge_gaps` → `i32::MAX`), więc latch jest jedynym
    // trzymaniem i musi być symetryczny dla obu krawędzi.
    //
    // Pasmo latcha jest **symetryczne**: kursor może odejść od punktu
    // przyciągnięcia o `latched + leave` w głąb `area` (zwolnienie „po cofnięciu”)
    // i tyle samo **na zewnątrz** — to „carry-through”. Dopiero dalej latch
    // puszcza, a krawędź przestaje przyciągać (`dist` odrzuca `cursor_gap <
    // -enter`), więc dock jedzie za kursorem na sąsiedni monitor i tam łapie
    // krawędź monitora, na którym już jest bryła okna (`pick_area`).
    if current != Edge::Floating {
        let latched = match hold {
            Some((edge, gap)) if edge == current => gap.max(enter),
            _ => 0,
        };
        let band = latched.saturating_add(leave);
        let gap = cursor_edge_gap(cursor, area, current);
        if (-band..=band).contains(&gap) {
            return current;
        }
    }
    nearest_edge_within(dist, enter)
}

/// Nowy stan latcha po klatce: świeży przy `Floating → krawędź` (albo przy
/// zmianie krawędzi), zachowany gdy krawędź się nie zmieniła, czyszczony przy
/// powrocie do `Floating` (kolejna sesja startuje z `None`).
fn next_hold(
    edge: Edge,
    current: Edge,
    hold: Option<(Edge, i32)>,
    cursor: Option<(i32, i32)>,
    area: (i32, i32, u32, u32),
) -> Option<(Edge, i32)> {
    if edge == Edge::Floating {
        return None;
    }
    if edge == current {
        if let Some((held, gap)) = hold {
            if held == edge {
                return Some((held, gap));
            }
        }
    }
    cursor.map(|cursor| (edge, cursor_edge_gap(cursor, area, edge)))
}

/// Czy bryła okna zachodzi na `area` (choć jednym pikselem).
///
/// Dodatkowa straż przed przyciąganiem do krawędzi monitora, na którym docka
/// nie ma: `area` wybiera `pick_area` po bryle (kursor bywa o kilka klatek
/// wcześniej za granicą ekranów), ale przy zerowym pokryciu decyduje kursor.
fn rect_overlaps_area(rect: (i32, i32, u32, u32), area: (i32, i32, u32, u32)) -> bool {
    let (rx, ry) = (rect.0, rect.1);
    let (rw, rh) = (rect.2 as i32, rect.3 as i32);
    let (left, top, area_w, area_h) = area;
    rx < left + area_w as i32 && rx + rw > left && ry < top + area_h as i32 && ry + rh > top
}

/// Wspólny rdzeń offsetów chwytu: różnica kursora i początku bryły w wybranej
/// osi (`along` — długiej kapsuły, `!along` — poprzecznej), przycięta do jej
/// rozmiaru.
fn axis_offset(cursor: (i32, i32), origin: (i32, i32), size: (u32, u32), along: bool) -> f64 {
    let horizontal = size.0 >= size.1;
    let (delta, limit) = match (horizontal, along) {
        (true, true) => (cursor.0 - origin.0, size.0),
        (true, false) => (cursor.1 - origin.1, size.1),
        (false, true) => (cursor.1 - origin.1, size.1),
        (false, false) => (cursor.0 - origin.0, size.0),
    };
    (delta as f64).clamp(0.0, limit as f64)
}

/// Offset chwytu: jak daleko od początku osi **długiej** docka użytkownik go
/// złapał (piksele fizyczne). Zapamiętywany na starcie sesji przeciągania.
fn grip_offset(cursor: (i32, i32), origin: (i32, i32), size: (u32, u32)) -> f64 {
    axis_offset(cursor, origin, size, true)
}

/// Offset chwytu w osi **poprzecznej** (piksele fizyczne) — pozycja kursora
/// względem początku krótszego boku. Potrzebny dopiero przy oderwaniu od
/// krawędzi: bez niego dock stanąłby obok kursora o własną szerokość.
fn grab_cross_offset(cursor: (i32, i32), origin: (i32, i32), size: (u32, u32)) -> f64 {
    axis_offset(cursor, origin, size, false)
}

/// Offsety chwytu (`grip`, `grab_cross`) dla **nowej** sesji przeciągania.
///
/// Sesja powstaje na pierwszej delcie, czyli już po pierwszym kroku ruchu, a
/// geometria okna tego kroku nie widziała (latch trzymał dock przy krawędzi).
/// Kursor z tej chwili jest więc przesunięty o `delta` względem punktu
/// `pointerdown`; offsety liczone wprost z niego były zaniżone dokładnie o ten
/// krok (objaw: dock po oderwaniu stawał 20 px od punktu chwytu). Punkt chwytu
/// odtwarzamy z pierwszej delty i dopiero z niego liczymy oba offsety.
fn session_grip_offsets(
    cursor: (i32, i32),
    delta: (f64, f64),
    scale_factor: f64,
    origin: (i32, i32),
    size: (u32, u32),
) -> (f64, f64) {
    let pointer_down = (
        (cursor.0 as f64 - delta.0 * scale_factor).round() as i32,
        (cursor.1 as f64 - delta.1 * scale_factor).round() as i32,
    );
    (
        grip_offset(pointer_down, origin, size),
        grab_cross_offset(pointer_down, origin, size),
    )
}

/// Offset chwytu po zmianie orientacji: ten sam punkt kapsuły zostaje pod
/// kursorem, przeliczony proporcjonalnie na nowy dłuższy bok i przycięty do
/// niego (dock nie może wystawić poza własną długość).
fn reorient_grip(grip: f64, old_long: f64, new_long: f64) -> f64 {
    let scaled = if old_long > 0.0 && new_long > 0.0 {
        grip * new_long / old_long
    } else {
        grip
    };
    scaled.clamp(0.0, new_long.max(0.0))
}

/// To samo dla osi **poprzecznej**: po obrocie nowy krótszy bok ma inny
/// rozmiar, więc offset przelicza się proporcjonalnie do niego i wraca pod
/// kursor (inaczej dock po oderwaniu skacze w poprzek).
fn reorient_cross(cross: f64, old_cross: f64, new_cross: f64) -> f64 {
    reorient_grip(cross, old_cross, new_cross)
}

/// Geometria docka przy przyciąganiu **w trakcie przeciągania**, liczona od
/// kursora i zapamiętanego offsetu chwytu.
///
/// `None` — kursor nie jest w strefie żadnej krawędzi (`snapped_edge_at_cursor`
/// → `Floating`); wywołujący zostawia wtedy dotychczasową wirtualną pozycję.
///
/// Po zmianie orientacji pozycja w osi wzdłużnej to `kursor − offset chwytu`
/// (offset przeliczony na nowy dłuższy bok), a oś poprzeczna jest przyklejana do
/// krawędzi przez `compute_snap_position`. Bez tego dock obracał się wokół
/// własnego rogu i skakał o setki pikseli w jednej klatce. Zwracana para `f64`
/// to (być może przeliczone) offsety: osi długiej i poprzecznej — sesja zapisuje
/// je na kolejne klatki, bo po oderwaniu pozycja liczy się z obu.
///
/// `rect` to bryła okna z poprzedniej klatki — z niej `snapped_edge_at_cursor`
/// bierze długi bok dociśnięty do krawędzi, a ten rozmiar rozstrzyga o ewentualnej
/// zmianie orientacji (nie `outer_size`, które potrafi zwrócić jeszcze poprzednią).
#[allow(clippy::too_many_arguments)]
fn snapped_drag_geometry(
    cursor: (i32, i32),
    grip: f64,
    grab_cross: f64,
    hold: Option<(Edge, i32)>,
    current_edge: Edge,
    rect: (i32, i32, u32, u32),
    scale: f32,
    scale_factor: f64,
    area: (i32, i32, u32, u32),
    extra_long: i32,
) -> Option<(Edge, i32, i32, u32, u32, f64, f64)> {
    let edge = snapped_edge_at_cursor(cursor, area, scale_factor, grip, rect, hold, current_edge);
    if edge == Edge::Floating {
        return None;
    }

    // Efektywna skala docelowej krawędzi: po obrocie dłuższy bok może nie
    // mieścić się na ekranie. Clamp tylko do geometrii — `dock_scale` w configu
    // zostaje bez zmian.
    let scale = fit_dock_scale(
        edge,
        scale,
        scale_factor,
        extra_long,
        false,
        area,
        current_game_trim(),
    );

    let (new_w, new_h) = dock_physical_size(edge, scale, scale_factor, extra_long);
    let mut grip = grip;
    let mut grab_cross = grab_cross;
    let current_size = (rect.2, rect.3);
    if (current_size.0 < current_size.1) != is_vertical(edge) {
        let old_long = current_size.0.max(current_size.1) as f64;
        grip = reorient_grip(grip, old_long, new_w.max(new_h) as f64);
        // Oś poprzeczna zamieniła się z długą: offset trzyma ten sam punkt
        // kapsuły pod kursorem, więc przelicza się na nowy krótszy bok.
        let old_cross = current_size.0.min(current_size.1) as f64;
        grab_cross = reorient_cross(grab_cross, old_cross, new_w.min(new_h) as f64);
    }

    // Oś wzdłużna: Y dla krawędzi pionowych, X dla poziomych.
    let along = match edge {
        Edge::Left | Edge::Right => (cursor.1 as f64 - grip).round() as i32,
        _ => (cursor.0 as f64 - grip).round() as i32,
    };
    let pos = match edge {
        Edge::Left | Edge::Right => (cursor.0, along),
        _ => (along, cursor.1),
    };

    let (x, y, width, height) =
        compute_snap_position(edge, scale, scale_factor, pos, area, extra_long);
    let (x, y, width, height) = clamp_bounds_to_area(
        x,
        y,
        width,
        height,
        capsule_area(edge, area, scale, scale_factor),
    );
    Some((edge, x, y, width, height, grip, grab_cross))
}

/// Stan sesji przeciągania między klatkami — część **czysta** `drag_delta`
/// (bez okna), więc testowalna sekwencją delt.
///
/// `pos` to wirtualna baza (piksele fizyczne, `f64` — patrz `DragSession`),
/// `rect` — bryła okna z ostatniej klatki (`x, y, w, h`; to ona, a nie odczyt
/// `outer_size`, daje rozmiar i orientację kolejnej klatce).
#[derive(Debug, Clone, Copy, PartialEq)]
struct DragFrame {
    pos: (f64, f64),
    grip: f64,
    /// Offset chwytu w osi poprzecznej (piksele fizyczne) — z niego liczy się
    /// pozycja w klatce oderwania od krawędzi.
    grab_cross: f64,
    edge: Edge,
    hold: Option<(Edge, i32)>,
    rect: (i32, i32, u32, u32),
}

/// Jedna klatka przeciągania sterowanego z frontendu: nowy stan sesji i geometria
/// do `SetWindowPos`.
///
/// Semantyka przyklejenia:
/// * po przyciągnięciu **obie** osie wirtualnej bazy idą za geometrią przyklejoną
///   (nie tylko oś poprzeczna). Inaczej kolejna klatka wracała na „tor delt”
///   (x=561 zamiast 0), a zwolnienie latcha przenosiło okno o setki pikseli;
/// * przy `Floating` rozmiar bierze się z **ostatnio zastosowanej orientacji**
///   (`prev.rect`), nie z `outer_size` — system potrafi zwrócić jeszcze poprzednią
///   orientację i dock wracał do poziomu w środku gestu;
/// * rozmiar i orientacja z `prev.rect` decydują też o przeliczeniu offsetu
///   chwytu przy obrocie, więc kapsuła zostaje pod kursorem;
/// * w klatce **oderwania** (`prev.edge != Floating`, kursor już poza pasmem
///   latcha) pozycja liczy się z kursora i **obu** offsetów, a wynik idzie do
///   bazy wirtualnej — inaczej droga przebyta w latchu przepadała i dock ruszał
///   się tylko o deltę ostatniej klatki.
///
/// `rect` w stanie jest **żądaniem** tej aplikacji (nie odczytem z systemu), więc
/// klatki są w pełni deterministyczne — test może je odtworzyć bez okna.
#[allow(clippy::too_many_arguments)]
fn drag_frame_geometry(
    prev: &DragFrame,
    delta: (f64, f64),
    scale_factor: f64,
    cursor: Option<(i32, i32)>,
    scale: f32,
    area: (i32, i32, u32, u32),
    monitors: &[(i32, i32, u32, u32)],
    extra_long: i32,
) -> (DragFrame, (Edge, i32, i32, u32, u32)) {
    // Delty są logiczne — na piksele fizyczne przelicza je `scale_factor`
    // monitora **pod kursorem**.
    let base = (
        prev.pos.0 + delta.0 * scale_factor,
        prev.pos.1 + delta.1 * scale_factor,
    );
    let virtual_pos = (base.0.round() as i32, base.1.round() as i32);

    let mut grip_after = prev.grip;
    let mut cross_after = prev.grab_cross;
    // Krawędź wspólna z sąsiednim monitorem też przyciąga — dock staje na
    // prawej krawędzi M1 nawet wtedy, gdy za nią jest M2. Przejazd na drugi
    // ekran umożliwia „carry-through” w `snapped_edge_at_cursor`: latch puszcza,
    // gdy kursor wyjedzie za krawędź o próg histerezy.
    let snapped = cursor.and_then(|cursor| {
        snapped_drag_geometry(
            cursor,
            prev.grip,
            prev.grab_cross,
            prev.hold,
            prev.edge,
            prev.rect,
            scale,
            scale_factor,
            area,
            extra_long,
        )
    });
    // Czy pozycja tej klatki pochodzi z kursora (snap albo oderwanie) — wtedy
    // baza wirtualna musi iść za wynikiem, a nie za łańcuchem delt.
    let mut from_cursor = false;
    let (edge, x, y, width, height) = match snapped {
        Some((edge, x, y, w, h, grip, cross)) => {
            grip_after = grip;
            cross_after = cross;
            from_cursor = true;
            (edge, x, y, w, h)
        }
        // Kursor poza strefą (albo za krawędzią — „carry-through”).
        None => match cursor {
            // Klatka **oderwania** od krawędzi: wirtualna baza stoi przyklejona
            // do krawędzi, więc liczenie od niej gubiło całą drogę przebytą
            // w latchu. Pozycję wyznacza kursor i oba offsety wg orientacji
            // ostatniej klatki (`prev.rect`): poziomo `(x − grip, y − cross)`,
            // pionowo `(x − cross, y − grip)`.
            Some(cursor) if prev.edge != Edge::Floating => {
                let raw = if prev.rect.2 <= prev.rect.3 {
                    (
                        cursor.0 as f64 - prev.grab_cross,
                        cursor.1 as f64 - prev.grip,
                    )
                } else {
                    (
                        cursor.0 as f64 - prev.grip,
                        cursor.1 as f64 - prev.grab_cross,
                    )
                };
                let (x, y, w, h) = clamp_bounds_to_desk(
                    raw.0.round() as i32,
                    raw.1.round() as i32,
                    prev.rect.2.max(1),
                    prev.rect.3.max(1),
                    monitors,
                );
                from_cursor = true;
                (Edge::Floating, x, y, w, h)
            }
            // Pływający dock jedzie za wirtualną bazą w bieżącej orientacji
            // (`prev.rect`), przycięty do wirtualnego biurka — może przejechać
            // na sąsiedni monitor.
            Some(_) => {
                let (x, y, w, h) = clamp_bounds_to_desk(
                    virtual_pos.0,
                    virtual_pos.1,
                    prev.rect.2.max(1),
                    prev.rect.3.max(1),
                    monitors,
                );
                (Edge::Floating, x, y, w, h)
            }
            // Brak kursora (np. sesja bez pulpitu) — dawna ścieżka od bryły okna.
            None => compute_drag_target(
                virtual_pos,
                (prev.rect.2, prev.rect.3),
                scale,
                scale_factor,
                area,
                monitors,
                extra_long,
            ),
        },
    };

    // Twardy clamp — ostatnia linia obrony, wspólna dla wszystkich ścieżek
    // (snap, wirtualna baza, brak kursora). Przy `Floating` bryła musi zostać na
    // wirtualnym biurku (unia monitorów), więc dock może wyjechać z M1 na M2;
    // przy klejeniu — w obrębie `area`, z jedynym dopuszczonym wystawaniem
    // przezroczystego zapasu kapsuły na osi długiej dla `top`/`bottom`
    // (`capsule_area`), bo widoczna kapsuła musi dojść do krawędzi ekranu.
    let (x, y, width, height) = match edge {
        Edge::Floating => clamp_bounds_to_desk(x, y, width, height, monitors),
        snapped => clamp_bounds_to_area(
            x,
            y,
            width,
            height,
            capsule_area(snapped, area, scale, scale_factor),
        ),
    };

    let mut next = DragFrame {
        pos: base,
        grip: grip_after,
        grab_cross: cross_after,
        edge,
        hold: next_hold(edge, prev.edge, prev.hold, cursor, area),
        rect: (x, y, width, height),
    };
    if edge != Edge::Floating || from_cursor {
        // Baza wirtualna = geometria wynikowa. Przy przyklejeniu w **obu**
        // osiach, przy oderwaniu w obu też: inaczej kolejna klatka `Floating`
        // liczy od zaschniętej bazy przy krawędzi i skok wraca.
        next.pos = (x as f64, y as f64);
    }
    (next, (edge, x, y, width, height))
}

/// Zapisuje pozycję docka po przeciągnięciu i zwraca wynikową krawędź.
///
/// Gdy dock upuszczono blisko krawędzi obszaru roboczego (próg
/// `DOCK_SNAP_PX`), w configu zapisywane są `edge` **oraz obie osie** —
/// `compute_position` bierze z nich pozycję wzdłuż krawędzi (`x` dla
/// `top`/`bottom`, `y` dla `left`/`right`; obie przycięte do `work_area`).
/// Druga oś nie może zostać ze starego trybu, więc jest nadpisywana faktyczną,
/// przyciętą pozycją okna. Dzięki temu `compute_position` odtwarza dokładnie to
/// miejsce po zmianie `slots`/`dock_scale`, a nie środek krawędzi. Zwrócona
/// krawędź pozwala wywołującemu przełożyć okno i powiadomić frontend tylko przy
/// zmianie.
///
/// To ścieżka **fallbacku** (natywne przeciąganie, start aplikacji) — krawędź
/// liczy z bryły okna. Przeciąganie sterowane z frontendu zna pozycję kursora,
/// więc podaje krawędź jawnie (`save_drag_position_for`).
pub fn save_drag_position(window: &Window) -> Result<Edge, AppError> {
    save_drag_position_for(window, None)
}

/// `save_drag_position` z jawną krawędzią: `Some(edge)` pomija próg liczony
/// z bryły okna (clamp pozycji przy krawędzi ekranu nie może zmieniać krawędzi —
/// dock 464 px szerokości dociśnięty do prawej bywa 15 px od niej i obracałby
/// się o 90° mimo kursora 470 px od brzegu).
fn save_drag_position_for(window: &Window, forced: Option<Edge>) -> Result<Edge, AppError> {
    let pos = window
        .outer_position()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać pozycji okna docka: {e}")))?;

    let monitor = current_monitor_or_first(window)?;
    let area = monitor.work_area();
    let scale_factor = monitor.scale_factor();
    let layout = dock_layout_settings();
    let area_tuple = (
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
    );

    // Docelowa krawędź zależy tylko od bryły okna, więc wyznaczamy ją **przed**
    // skalą. Kolejność jest istotna: `fit_dock_scale` (a za nim
    // `capsule_area`/`DOCK_CAPSULE_PAD`) liczy się dla krawędzi, do której dock
    // naprawdę trafia, a nie dla tej z configu — przy upuszczeniu `bottom`-docka
    // przy prawej krawędzi clamp z niewłaściwej orientacji ucinał kapsułę.
    let frame_size = window.outer_size().ok();
    let edge = match forced {
        Some(edge) => edge,
        None => snapped_edge(
            pos,
            PhysicalSize::new(
                frame_size.map(|size| size.width.max(1)).unwrap_or(1),
                frame_size.map(|size| size.height.max(1)).unwrap_or(1),
            ),
            area_tuple,
            scale_factor,
        ),
    };

    // Skala efektywna **docelowej** krawędzi (zapisana w configu może nie
    // mieścić się na ekranie; configu nie ruszamy).
    let scale = effective_dock_scale(
        edge,
        &layout,
        window,
        scale_factor,
        last_extra_long(),
        area_tuple,
    );

    // Rozmiar po rotacji: najpewniej z okna, a gdy się nie uda — z docelowej
    // krawędzi i efektywnej skali.
    let (width, height) = match frame_size {
        Some(size) => (size.width as i32, size.height as i32),
        None => {
            let (w, h) = dock_physical_size(edge, scale, scale_factor, last_extra_long());
            (w as i32, h as i32)
        }
    };

    // Zakres zapisu: dla `Floating` wirtualne biurko (dock może stać na dwóch
    // monitorach), dla przyklejonych krawędzi **widoczna kapsuła** (oś X przy
    // `top`/`bottom`) — zapisana pozycja musi odpowiadać miejscu, w którym
    // kapsuła naprawdę stanęła; bez tego clamp ucinałby ją o przezroczysty zapas.
    let bounds = match edge {
        Edge::Floating => desk_area(&monitor_rects(window)).unwrap_or(area_tuple),
        snapped => capsule_area(snapped, area_tuple, scale, scale_factor),
    };
    let (left, top, area_w, area_h) = bounds;
    let x = clamp_to(pos.x, left, left + area_w as i32 - width);
    let y = clamp_to(pos.y, top, top + area_h as i32 - height);

    let patch = dock_position_patch(edge, x, y, height > width);

    crate::config::set_config(patch)
        .map_err(|e| AppError::Msg(format!("Nie udało się zapisać pozycji docka: {e}")))?;
    Ok(edge)
}

/// Patch configu po upuszczeniu/przyklejeniu docka: `edge`, **obie** osie
/// i orientacja kapsuły (`dock_vertical`).
///
/// Zapis obu osi jest celowy: przy `top`/`bottom` używane jest `x`, a `y` jest
/// przeliczane z krawędzi (i odwrotnie), ale zapis tylko jednej osi zostawiał
/// w `widget_config.json` **martwą** drugą współrzędną z poprzedniego trybu.
/// `compute_snap_position` czyta przy przyklejeniu tylko oś wzdłuż krawędzi,
/// a `Floating` obie — więc świeża, przycięta pozycja obu osi jest bezpieczniejsza
/// niż zerowanie (niepsująca powrotu do trybu pływającego).
///
/// `vertical` to faktyczna orientacja okna w chwili upuszczenia. Dla
/// przyklejonych krawędzi wynika ona z `edge` (i jest tam ignorowana przy
/// odczycie), ale zapis trzyma config zgodny z tym, co widać — po powrocie do
/// `Floating` dock wstaje w ostatniej orientacji.
fn dock_position_patch(edge: Edge, x: i32, y: i32, vertical: bool) -> serde_json::Value {
    serde_json::json!({
        "x": x,
        "y": y,
        "edge": edge.as_str(),
        "dock_vertical": vertical,
    })
}

/// Czysta funkcja licząca rozmiar i pozycję docka po przyklejeniu do krawędzi
/// (piksele fizyczne).
///
/// `pos` to lewy-górny róg okna po upuszczeniu, a `area` — `(left, top, width,
/// height)` obszaru roboczego monitora. Rozmiar bierze się z orientacji
/// krawędzi (`base_size` × skala × DPI), oś przyklejana jest wyrównywana
/// **dokładnie do `work_area`** (bez `DOCK_MARGIN`), a **druga oś zostaje tam,
/// gdzie użytkownik upuścił okno** — dock wolno przesuwać wzdłuż krawędzi
/// i po puszczeniu nie wraca na środek. Przycinanie liczone jest dla widocznej
/// **kapsuły**, nie dla okna: dla `Top`/`Bottom` okno bywa szersze od kapsuły
/// o `DOCK_CAPSULE_PAD` z każdej strony (`capsule_area`), więc okno może
/// wystawać poza `work_area`, ale kapsuła kończy się na krawędzi. Dla
/// `Left`/`Right` okno i kapsuła pokrywają się na osi X. `Floating` zachowuje
/// `pos` bez wyrównywania (przycięte do obszaru roboczego, żeby dock nie
/// wyjechał za ekran).
pub(crate) fn compute_snap_position(
    edge: Edge,
    scale: f32,
    scale_factor: f64,
    pos: (i32, i32),
    area: (i32, i32, u32, u32),
    extra_long: i32,
) -> (i32, i32, u32, u32) {
    let area = capsule_area(edge, area, scale, scale_factor);
    let (left, top, area_w, area_h) = area;
    let right = left + area_w as i32;
    let bottom = top + area_h as i32;

    let (width, height) = dock_physical_size(edge, scale, scale_factor, extra_long);
    let w = width as i32;
    let h = height as i32;

    let min_x = left;
    let max_x = right - w;
    let min_y = top;
    let max_y = bottom - h;

    // Pozycja „wolnej” osi — dokładnie tam, gdzie upuszczono okno (przycięta
    // do `work_area`, żeby kapsuła nie wystawała poza ekran).
    let free_x = clamp_to(pos.0, min_x, max_x);
    let free_y = clamp_to(pos.1, min_y, max_y);

    match edge {
        Edge::Left => (clamp_to(left, min_x, max_x), free_y, width, height),
        Edge::Right => (clamp_to(right - w, min_x, max_x), free_y, width, height),
        Edge::Top => (free_x, clamp_to(top, min_y, max_y), width, height),
        Edge::Bottom => (free_x, clamp_to(bottom - h, min_y, max_y), width, height),
        Edge::Floating => (free_x, free_y, width, height),
    }
}

/// Przykleja dock do krawędzi **bez przeskoku** wzdłuż niej.
///
/// W przeciwieństwie do `layout_dock` (który centruje okno w osi długiej) ta
/// funkcja wyrównuje tylko oś prostopadłą do krawędzi, a pozycję wzdłuż
/// krawędzi zostawia tam, gdzie użytkownik upuścił okno. Poza ustawieniem
/// rozmiaru i pozycji rejestruje pozycję jako programową, żeby wywołany przez
/// nią `WindowEvent::Moved` nie został potraktowany jako przeciągnięcie.
pub fn snap_to_edge(window: &Window, edge: Edge) -> Result<(), AppError> {
    let pos = window
        .outer_position()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać pozycji okna docka: {e}")))?;

    let monitor = current_monitor_or_first(window)?;
    let area = monitor.work_area();
    let layout = dock_layout_settings();

    // Efektywna skala: clamp tylko do geometrii (config zostaje nietknięty).
    let scale = fit_dock_scale(
        edge,
        layout.scale,
        monitor.scale_factor(),
        last_extra_long(),
        layout.vertical.unwrap_or(false),
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        ),
        current_game_trim(),
    );

    let (x, y, width, height) = compute_snap_position(
        edge,
        scale,
        monitor.scale_factor(),
        (pos.x, pos.y),
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        ),
        last_extra_long(),
    );

    // Programowa zmiana pozycji — zdarzenia `Moved`, które wywoła, nie mogą
    // zostać potraktowane jako przeciągnięcie (pętla przyklejania).
    let bounds = capsule_area(
        edge,
        (
            area.position.x,
            area.position.y,
            area.size.width,
            area.size.height,
        ),
        scale,
        monitor.scale_factor(),
    );
    apply_dock_bounds(window, bounds, x, y, width, height, begin_layout())
}

/// Przykleja dock do krawędzi, do której właśnie dojechał kursor — **w trakcie
/// przeciągania**, bez czekania na puszczenie przycisku myszy.
///
/// Krawędź wyznacza `snapped_edge` (ten sam próg `DOCK_SNAP_PX`, co przy
/// upuszczeniu), a geometrię `compute_snap_position` — czyli wyrównywana jest
/// tylko oś prostopadła do krawędzi, druga zostaje tam, gdzie jest kursor.
///
/// Zwraca `Ok(Some(edge))` wyłącznie wtedy, gdy geometria naprawdę się zmieniła;
/// `Ok(None)` oznacza „nic nie robimy” — dock jest już przyklejony do tej samej
/// krawędzi (różnica ≤ `SNAP_NOOP_TOLERANCE_PX`) albo jest poza strefą
/// przyciągania. Pływający dock obsługuje dopiero `save_drag_position` po
/// upuszczeniu, żeby okno nie skakało przy każdym wyjeździe ze strefy.
///
/// Przed zmianą geometrii uzbraja strażnik `SNAPPING` i rejestruje pozycję jako
/// programową — `WindowEvent::Moved` wywołany tą zmianą nie jest przeciągnięciem.
pub fn snap_during_drag(window: &Window) -> Result<Option<Edge>, AppError> {
    let pos = window
        .outer_position()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać pozycji okna docka: {e}")))?;

    let monitor = current_monitor_or_first(window)?;
    let area = monitor.work_area();
    let scale_factor = monitor.scale_factor();
    let area_tuple = (
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
    );

    let layout = dock_layout_settings();
    // Efektywna skala zapisanej krawędzi — config zostaje bez zmian.
    let edge_scale = fit_dock_scale(
        layout.edge,
        layout.scale,
        scale_factor,
        last_extra_long(),
        layout.vertical.unwrap_or(false),
        area_tuple,
        current_game_trim(),
    );
    // Rozmiar bieżącej orientacji — decyduje o odległości od krawędzi.
    let (cur_w, cur_h) = match window.outer_size() {
        Ok(size) => (size.width, size.height),
        Err(_) => dock_physical_size(layout.edge, edge_scale, scale_factor, last_extra_long()),
    };

    let edge = snapped_edge(
        pos,
        PhysicalSize::new(cur_w.max(1), cur_h.max(1)),
        area_tuple,
        scale_factor,
    );

    if edge == Edge::Floating {
        return Ok(None);
    }

    // Skala docelowej krawędzi: po obrocie dłuższy bok może już nie mieścić się
    // na ekranie, więc clamp liczymy dla `edge`, nie dla krawędzi z configu.
    let scale = fit_dock_scale(
        edge,
        layout.scale,
        scale_factor,
        last_extra_long(),
        layout.vertical.unwrap_or(false),
        area_tuple,
        current_game_trim(),
    );

    let (x, y, width, height) = compute_snap_position(
        edge,
        scale,
        scale_factor,
        (pos.x, pos.y),
        area_tuple,
        last_extra_long(),
    );

    // „Bez zmian” tylko wtedy, gdy okno ma już **docelową** geometrię
    // z `compute_snap_position` i config wskazuje tę samą krawędź. Wcześniejsze
    // porównanie z bieżącym rozmiarem (`cur_w`/`cur_h`) plus brak sprawdzenia
    // krawędzi zwracało `Ok(None)` po błędnym obrocie — bez zapisu nowej
    // krawędzi i bez emisji zdarzenia, więc dock zostawał przycięty aż do
    // następnego przeciągnięcia.
    let unchanged = layout.edge == edge
        && (x - pos.x).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (y - pos.y).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (width as i32 - cur_w as i32).abs() <= SNAP_NOOP_TOLERANCE_PX
        && (height as i32 - cur_h as i32).abs() <= SNAP_NOOP_TOLERANCE_PX;
    if unchanged {
        return Ok(None);
    }

    apply_dock_bounds(
        window,
        capsule_area(edge, area_tuple, scale, scale_factor),
        x,
        y,
        width,
        height,
        begin_layout(),
    )?;
    Ok(Some(edge))
}

/// Stan docka po programowym przesunięciu — zwrotka komendy `dock_drag_delta`.
///
/// Wszystkie współrzędne są w pikselach **fizycznych** (jak `outer_position`/
/// `outer_size`), `edge` to `"top" | "bottom" | "left" | "right" | "floating"`,
/// a `orientation` — `"horizontal" | "vertical"` (pionowa kapsuła przy
/// `left`/`right`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DockDragState {
    pub edge: String,
    pub orientation: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// Sesja przeciągania sterowanego z frontendu: „wirtualna” pozycja docka
/// (piksele fizyczne) i czas ostatniej delty.
///
/// Wirtualna pozycja akumuluje delty **także wtedy**, gdy dock stoi przyklejony
/// do krawędzi (jego rzeczywista pozycja się wtedy nie zmienia). Bez tego dock
/// zostawał 48 px (próg `DOCK_SNAP_PX`) za kursorem i przeskakiwał przy
/// opuszczeniu strefy przyciągania.
///
/// Pozycja jest `f64`, bo delty z frontendu są logiczne i po przeliczeniu przez
/// `scale_factor` wypadają ułamkowe: zaokrąglanie każdej delty osobno gubiło
/// ruch wolniejszy niż pół piksela na klatkę (dock nieruchomiał przy DPI 1.25
/// i wyższym). Zaokrąglamy dopiero wynik.
///
/// `grip` to offset chwytu (piksele fizyczne) wzdłuż dłuższego boku docka,
/// wyliczony raz na starcie sesji z pozycji kursora i pozycji okna. Dzięki niemu
/// po zmianie orientacji dock wraca pod kursor, a nie obraca się wokół własnego
/// rogu. `edge` to krawędź trzymana w tej chwili — stan histerezy
/// (`snapped_edge_at_cursor`). `hold` to latch histerezy: krawędź i odstęp
/// **kursora** od niej w chwili przyciągnięcia (`Floating → krawędź`); dzięki
/// niemu obrót kapsuły nie zwalnia przyklejenia.
///
/// Pola stanu trzyma `DragFrame` (czysta część `drag_frame_geometry`); sesja
/// dokłada tylko czas ostatniej delty.
struct DragSession {
    frame: DragFrame,
    at: std::time::Instant,
}

/// Bieżąca sesja przeciągania z frontendu (`None` = brak przeciągania).
static DRAG_SESSION: std::sync::Mutex<Option<DragSession>> = std::sync::Mutex::new(None);

/// Kiedy zakończyło się przeciąganie sterowane z frontendu (`dock_drag_end`).
///
/// Windows dostarcza `WindowEvent::Moved` z opóźnieniem, więc po puszczeniu
/// przycisku przychodzą jeszcze zdarzenia z ostatnich klatek gestu. Bez tego
/// znacznika trafiały do ścieżki fallbacku (`probe_dock_edge`/
/// `save_dropped_dock_position`), która wyznacza krawędź z **bryły okna**:
/// dock dociśnięty przez clamp do prawej krawędzi (15 px od brzegu) obracał się
/// o 90°, mimo że kursor był 470 px od niej. Przeciąganie z frontendu zapisuje
/// krawędź z kursora (`end_drag`), więc te późne zdarzenia są ignorowane.
static DRAG_SETTLED_AT: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Jak długo (ms) po `dock_drag_end` ignorować `Moved` w ścieżce fallbacku.
/// Dłużej niż `DOCK_SAVE_DELAY_MS` (600 ms) w `lib.rs`, żeby opóźniony zapis po
/// upuszczeniu nie zdążył nadpisać krawędzi wyznaczonej z kursora.
const DRAG_SETTLE_MS: u128 = 900;

/// Po jakim czasie (ms) bez delty sesja przeciągania wygasa sama — zabezpieczenie
/// przed zawieszonym frontem, żeby `WindowEvent::Moved` nie był ignorowany
/// wiecznie.
const DRAG_SESSION_TIMEOUT_MS: u128 = 1200;

/// Czy trwa przeciąganie sterowane z frontendu (`dock_drag_delta` bez
/// `dock_drag_end` od maks. `DRAG_SESSION_TIMEOUT_MS`).
pub(crate) fn is_drag_session_active() -> bool {
    let mut guard = DRAG_SESSION
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match guard.as_ref() {
        Some(session) if session.at.elapsed().as_millis() <= DRAG_SESSION_TIMEOUT_MS => true,
        Some(_) => {
            *guard = None;
            false
        }
        None => false,
    }
}

/// Czy właśnie zakończyło się przeciąganie sterowane z frontendu (maks.
/// `DRAG_SETTLE_MS` temu).
///
/// Takie zdarzenia `Moved` nie mogą już wyznaczać krawędzi z bryły okna —
/// krawędź zapisał `end_drag` z pozycji kursora.
pub(crate) fn is_drag_settling() -> bool {
    let mut guard = DRAG_SETTLED_AT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match *guard {
        Some(at) if at.elapsed().as_millis() <= DRAG_SETTLE_MS => true,
        Some(_) => {
            *guard = None;
            false
        }
        None => false,
    }
}

/// Orientacja kapsuły wyliczona z geometrii okna (dłuższy bok = oś docka).
fn orientation_of(width: u32, height: u32) -> &'static str {
    if width > height {
        "horizontal"
    } else {
        "vertical"
    }
}

/// Czysta funkcja: geometria docka po przesunięciu wirtualnej pozycji.
///
/// `virtual_pos` to lewy-górny róg docka w pikselach fizycznych (po dodaniu
/// delt, także gdy dock stoi przyklejony), `current_size` — bieżący rozmiar
/// okna (używany do wyznaczenia odległości od krawędzi i zachowany przy
/// `Floating`). Krawędź wyznacza `snapped_edge` (próg `DOCK_SNAP_PX`), a
/// geometrię przyklejenia — `compute_snap_position`: wyrównywana jest **tylko**
/// oś prostopadła do krawędzi, druga zostaje tam, gdzie jest kursor. Dawniej
/// używane tu `compute_position` centrowało dock wzdłuż krawędzi, przez co
/// okno uciekało spod kursora i przeskakiwało po wyjściu ze strefy
/// przyciągania. Wynik jest przycinany do `work_area` monitora przy klejeniu,
/// a przy `Floating` do unii monitorów (`clamp_bounds_to_desk`).
pub(crate) fn compute_drag_target(
    virtual_pos: (i32, i32),
    current_size: (u32, u32),
    scale: f32,
    scale_factor: f64,
    area: (i32, i32, u32, u32),
    monitors: &[(i32, i32, u32, u32)],
    extra_long: i32,
) -> (Edge, i32, i32, u32, u32) {
    let edge = snapped_edge(
        PhysicalPosition::new(virtual_pos.0, virtual_pos.1),
        PhysicalSize::new(current_size.0.max(1), current_size.1.max(1)),
        area,
        scale_factor,
    );

    // Efektywna skala docelowej krawędzi (odczytowa, bez zapisu configu).
    let vertical = edge == Edge::Floating && current_size.1 > current_size.0;
    let scale = fit_dock_scale(
        edge,
        scale,
        scale_factor,
        extra_long,
        vertical,
        area,
        current_game_trim(),
    );

    let (x, y, width, height) = match edge {
        Edge::Floating => (
            virtual_pos.0,
            virtual_pos.1,
            current_size.0.max(1),
            current_size.1.max(1),
        ),
        snapped => {
            compute_snap_position(snapped, scale, scale_factor, virtual_pos, area, extra_long)
        }
    };

    // Pływający dock wolno zostawić w dowolnym miejscu wirtualnego biurka
    // (może przejechać na drugi monitor), przyklejony — tylko w obrębie
    // monitora, na którym stoi: tam okno i kapsuła pokrywają się z `work_area`.
    let (x, y, width, height) = match edge {
        Edge::Floating => clamp_bounds_to_desk(x, y, width, height, monitors),
        snapped => clamp_bounds_to_area(
            x,
            y,
            width,
            height,
            capsule_area(snapped, area, scale, scale_factor),
        ),
    };
    (edge, x, y, width, height)
}

/// Przesuwa dock o deltę **logiczną** (własne przeciąganie sterowane z frontu).
///
/// Delta jest przeliczana na piksele fizyczne `scale_factor` monitora, na którym
/// jest **bryła okna** (`pick_area` — największe pokrycie z `prev.rect`; kursor
/// tylko jako fallback). Krawędź wybiera **kursor i bok kapsuły**
/// (`snapped_edge_at_cursor`, histereza `DRAG_SNAP_ENTER_PX`/`DRAG_SNAP_LEAVE_PX`),
/// a geometrię po
/// przyklejeniu — `snapped_drag_geometry`: oś poprzeczna trafia do krawędzi,
/// a oś wzdłużna to `kursor − offset chwytu`, więc przy zmianie orientacji dock
/// zostaje pod kursorem. Gdy kursor jest poza strefą, dock jedzie za wirtualną
/// bazą w orientacji z ostatniej klatki (`drag_frame_geometry`), a bez kursora
/// obowiązuje `compute_drag_target`.
///
/// Jedno `SetWindowPos` na wywołanie — bez pętli samo-naprawy: przy płynnym
/// przeciąganiu kolejna klatka i tak ustawia geometrię, a powtarzanie prób w
/// trakcie ruchu dawało widoczne „skakanie”. Pozycja wynikowa jest zapisywana
/// jako programowa (i wirtualna), więc `WindowEvent::Moved` wywołany tą zmianą
/// nie jest traktowany jako ruch użytkownika — to jedyna ścieżka aktualizacji
/// pozycji na klatkę (obsługa `Moved` jest wtedy wyciszona).
pub fn drag_delta(window: &Window, dx: f64, dy: f64) -> Result<DockDragState, AppError> {
    let pos = window
        .outer_position()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać pozycji okna docka: {e}")))?;
    let size = window
        .outer_size()
        .map_err(|e| AppError::Msg(format!("Nie udało się pobrać rozmiaru okna docka: {e}")))?;

    // Z pamięci, nie z dysku: `dock_drag_delta` przychodzi na każdy
    // `pointermove`, a `get_config()` czyta plik. Cache unieważnia każdy zapis
    // configu w procesie (np. zmiana skali w panelu ustawień).
    let layout = dock_layout_cached();
    let cursor = cursor_position();

    // Stan sesji: kontynuacja poprzedniej klatki (jeśli sesja żyje) albo nowa
    // sesja od bieżącej pozycji i rozmiaru okna. Offset chwytu liczymy **raz**,
    // na starcie sesji (kursor − róg okna), żeby po obrocie dock wrócił pod
    // kursor; krawędź i latch histerezy z poprzedniej klatki są jej stanem.
    let prev = {
        let guard = DRAG_SESSION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match guard.as_ref() {
            Some(session) if session.at.elapsed().as_millis() <= DRAG_SESSION_TIMEOUT_MS => {
                session.frame
            }
            _ => {
                let (grip, grab_cross) = match cursor {
                    Some(cursor) => session_grip_offsets(
                        cursor,
                        (dx, dy),
                        // Monitor sesji jest liczony niżej (z `prev.rect`), ale
                        // offsety potrzebne są już tutaj — skala okna wystarcza.
                        window.scale_factor().unwrap_or(1.0),
                        (pos.x, pos.y),
                        (size.width, size.height),
                    ),
                    // Bez kursora nie ma czego trzymać — środek obu osi.
                    None => (
                        size.width.max(size.height) as f64 / 2.0,
                        size.width.min(size.height) as f64 / 2.0,
                    ),
                };
                DragFrame {
                    pos: (pos.x as f64, pos.y as f64),
                    grip,
                    grab_cross,
                    // Nowa sesja startuje bez latcha (`hold: None`).
                    edge: layout.edge,
                    hold: None,
                    rect: (pos.x, pos.y, size.width, size.height),
                }
            }
        }
    };

    // Monitor bierzemy z **bryły okna** (`prev.rect`), nie z kursora: kursor
    // przechodzi granicę ekranów wcześniej niż okno, a wtedy `Left` sąsiedniego
    // monitora przyciągał dock stojący jeszcze na poprzednim ekranie. `work_area`
    // i `scale_factor` dotyczą więc ekranu, na którym dock naprawdę jest.
    let monitor = pick_monitor(window, prev.rect, cursor)?;
    let scale_factor = monitor.scale_factor();
    let area = monitor.work_area();
    let area_tuple = (
        area.position.x,
        area.position.y,
        area.size.width,
        area.size.height,
    );

    // Cała decyzja o krawędzi, geometrii i nowej bazie wirtualnej — czysta
    // funkcja, więc sekwencję klatek da się odtworzyć w testach bez okna.
    // `monitors` to unia biurek: pływający dock może przejechać na inny ekran.
    let monitors = monitor_rects(window);
    let (frame, (edge, x, y, width, height)) = drag_frame_geometry(
        &prev,
        (dx, dy),
        scale_factor,
        cursor,
        layout.scale,
        area_tuple,
        &monitors,
        last_extra_long(),
    );

    // Orientacja zmieniona w trakcie gestu (obrót przy snapie) — od razu do
    // configu, żeby przetrwała restart także wtedy, gdy upuszczenie nie dojdzie.
    if orientation_of(prev.rect.2, prev.rect.3) != orientation_of(width, height) {
        persist_dock_vertical(height > width);
    }

    {
        let mut guard = DRAG_SESSION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(DragSession {
            frame,
            at: std::time::Instant::now(),
        });
    }

    record_programmatic_position((x, y));
    set_bounds_atomic(window, x, y, width, height)?;
    // System mógł zaokrąglić geometrię (DPI) — zapisujemy też faktyczną
    // pozycję, żeby `Moved` nie wyglądał na ruch użytkownika.
    if let Ok(actual) = window.outer_position() {
        record_programmatic_position((actual.x, actual.y));
    }

    Ok(DockDragState {
        edge: edge.as_str().to_string(),
        orientation: orientation_of(width, height).to_string(),
        x,
        y,
        width,
        height,
    })
}

/// Kończy przeciąganie sterowane z frontendu i utrwala pozycję w configu.
///
/// Czyści sesję przeciągania, zapisuje bieżącą pozycję jako programową (żeby
/// końcowy `Moved` nie był przeciągnięciem) i zapisuje pozycję **z krawędzią,
/// którą wyznaczył kursor i boki kapsuły** w ostatniej klatce (`snapped_edge_at_cursor`) —
/// nie z bryły okna, bo ta po clampie do work area kłamie (dock dociśnięty do
/// prawej bywa 15 px od niej, mimo kursora setki pikseli dalej). Dodatkowo
/// oznacza chwilę zakończenia, żeby opóźnione `Moved` nie wróciły do progu
/// liczonego z bryły. Zwraca krawędź wynikową — wywołujący emituje
/// `fl:dock-edge`.
pub fn end_drag(window: &Window) -> Result<Edge, AppError> {
    let held_edge = {
        let mut guard = DRAG_SESSION
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.take().map(|session| session.frame.edge)
    };
    if let Ok(pos) = window.outer_position() {
        record_programmatic_position((pos.x, pos.y));
    }
    // Znacznik „gest skończony" **przed** zapisem: `save_drag_position_for`
    // nie generuje zdarzeń, ale kolejny `Moved` z tego samego gestu już tu nie
    // wróci (fallback liczy krawędź z bryły okna).
    {
        let mut guard = DRAG_SETTLED_AT
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = Some(std::time::Instant::now());
    }
    save_drag_position_for(window, held_edge)
}

/// Pokazuje dock na wskazanym monitorze (lub bieżącym) i ustawia jego pozycję.
///
/// Okno **nie** dostaje fokusa (`set_focus` celowo pominięte), aby dock nie
/// odbierał go innym aplikacjom.
pub fn show_dock(window: &Window, monitor_index: Option<usize>) -> Result<(), AppError> {
    let monitor = match monitor_index {
        Some(idx) => window
            .available_monitors()
            .map_err(|e| AppError::Msg(format!("Nie udało się pobrać listy monitorów: {e}")))?
            .into_iter()
            .nth(idx)
            .ok_or_else(|| AppError::Msg(format!("Nie znaleziono monitora o indeksie {idx}")))?,
        None => window
            .current_monitor()
            .map_err(|e| AppError::Msg(format!("Nie udało się pobrać bieżącego monitora: {e}")))?
            .ok_or_else(|| AppError::Msg("Nie wykryto bieżącego monitora".to_string()))?,
    };

    // Ponowne pokazanie zachowuje aktualne wydłużenie (np. otwarte pole szukania) —
    // bez tego okno wracałoby do 960 px i przycinało pole.
    let layout_result = layout_on_monitor(window, &monitor, last_extra_long());
    // Dock pokazuje się nawet przy trwałym mismatchu geometrii (inaczej byłby
    // niewidoczny bez informacji dla użytkownika); błąd layoutu wraca jednak do
    // frontendu, żeby odróżnił sukces od porażki.
    window
        .show()
        .map_err(|e| AppError::Msg(format!("Nie udało się pokazać docka: {e}")))?;
    layout_result
}

/// Asynchroniczny wariant `show_dock` dla komend Tauri.
///
/// Pozycjonowanie (z pętlą samo-naprawy i `sleep` w `apply_dock_bounds`) idzie
/// na pulę `blocking`, żeby nie blokować wątku głównego. `Window::show` jest
/// bezpieczne z dowolnego wątku (Tauri samo dyspozycjonuje je na wątek główny),
/// a kolejność „najpierw geometria, potem pokazanie” zostaje zachowana, bo
/// `spawn_blocking(...).await` czeka na zakończenie. Trwały mismatch geometrii
/// wraca jako `Err` (okno jest już widoczne) — frontend odróżnia sukces od
/// porażki po wyniku komendy.
pub async fn show_dock_async(
    window: &Window,
    monitor_index: Option<usize>,
) -> Result<(), AppError> {
    let window = window.clone();
    tauri::async_runtime::spawn_blocking(move || show_dock(&window, monitor_index))
        .await
        .map_err(|e| AppError::Msg(format!("Nie udało się pokazać docka: {e}")))?
}

/// Ukrywa dock.
pub fn hide_dock(window: &Window) -> Result<(), AppError> {
    window
        .hide()
        .map_err(|e| AppError::Msg(format!("Nie udało się ukryć docka: {e}")))
}

/// Ustawia rozmiar i pozycję okna wyszukiwania obok docka (bez `show()`).
///
/// Popup jest przyklejony do krawędzi zajmowanej przez dock: dla `top`/`bottom`
/// stoi nad/pod dockiem wyśrodkowany w poziomie, dla `left`/`right` stoi obok
/// docka wyśrodkowany w pionie. Krawędź bierzemy z configu tym samym trybem, co
/// `compute_position` (`floating` → `bottom`). Rozmiar to `SEARCH_W×SEARCH_H`
/// pikseli logicznych przeliczonych przez `scale_factor` monitora docka, a
/// pozycja jest przycinana do `work_area` z marginesem `SEARCH_GAP`, żeby popup
/// nie wyjechał za ekran na małym monitorze.
pub fn place_search_popup(dock: &WebviewWindow, popup: &WebviewWindow) -> tauri::Result<()> {
    let dock_pos = dock.outer_position()?;
    let dock_size = dock.outer_size()?;

    // Monitor docka; przy braku — pierwszy dostępny, a gdy i tego nie ma,
    // zostajemy bez `work_area` (popup bez przycinania do ekranu).
    let monitor = match dock.current_monitor()? {
        Some(monitor) => Some(monitor),
        None => dock.available_monitors()?.into_iter().next(),
    };
    let scale_factor = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let work_area = monitor.as_ref().map(|m| {
        (
            m.work_area().position.x,
            m.work_area().position.y,
            m.work_area().size.width,
            m.work_area().size.height,
        )
    });

    let layout = dock_layout_settings();
    let edge = match layout.edge {
        // `floating` (dock przeciągnięty) traktujemy jak przyklejony do dołu.
        Edge::Floating => Edge::Bottom,
        other => other,
    };

    let (x, y, popup_w, popup_h) = compute_search_rect(
        edge,
        (dock_pos.x, dock_pos.y),
        (dock_size.width, dock_size.height),
        scale_factor,
        work_area,
    );

    popup.set_size(Size::Physical(PhysicalSize::new(popup_w, popup_h)))?;
    popup.set_position(Position::Physical(PhysicalPosition::new(x, y)))?;
    Ok(())
}

/// Czyste obliczenie geometrii popupu wyszukiwania w **pikselach fizycznych**.
///
/// `edge` to krawędź docka (`Floating` sprowadzony do `Bottom`), `dock_pos` /
/// `dock_size` — bryła okna docka, `work_area` — obszar roboczy monitora
/// (`None` = brak monitora, popup bez przycinania). Zwraca `(x, y, w, h)`.
///
/// Popup stoi po zewnętrznej stronie docka, wyśrodkowany na jego długim boku.
/// Przycinanie do `work_area` (z marginesem `SEARCH_GAP`) jest **zawsze**
/// aktywne, gdy znamy obszar roboczy — przy `SEARCH_H = 470` popup nie mieści
/// się już między dockiem a krawędzią na niskim ekranie, więc clamp decyduje
/// o tym, czy popup zostaje w całości widoczny.
fn compute_search_rect(
    edge: Edge,
    dock_pos: (i32, i32),
    dock_size: (u32, u32),
    scale_factor: f64,
    work_area: Option<(i32, i32, u32, u32)>,
) -> (i32, i32, u32, u32) {
    let (dock_x, dock_y) = dock_pos;

    let gap = (SEARCH_GAP * scale_factor) as i32;
    let popup_w = ((SEARCH_W * scale_factor) as u32).max(1);
    let popup_h = ((SEARCH_H * scale_factor) as u32).max(1);
    let popup_w_i = popup_w as i32;
    let popup_h_i = popup_h as i32;

    let dock_w = dock_size.0 as i32;
    let dock_h = dock_size.1 as i32;

    let (mut x, mut y) = match edge {
        Edge::Top => (dock_x + (dock_w - popup_w_i) / 2, dock_y + dock_h + gap),
        Edge::Left => (dock_x + dock_w + gap, dock_y + (dock_h - popup_h_i) / 2),
        Edge::Right => (dock_x - popup_w_i - gap, dock_y + (dock_h - popup_h_i) / 2),
        // `Bottom` (oraz sprowadzony do niego `Floating`) — popup nad dockiem.
        Edge::Bottom | Edge::Floating => {
            (dock_x + (dock_w - popup_w_i) / 2, dock_y - popup_h_i - gap)
        }
    };

    if let Some((area_x, area_y, area_w, area_h)) = work_area {
        let left = area_x + gap;
        let top = area_y + gap;
        let right = area_x + area_w as i32 - gap - popup_w_i;
        let bottom = area_y + area_h as i32 - gap - popup_h_i;
        x = clamp_to(x, left, right);
        y = clamp_to(y, top, bottom);
    }

    (x, y, popup_w, popup_h)
}

/// Prostokąt kotwicy tooltipa w **logicznych** pikselach okna docka
/// (`getBoundingClientRect` elementu: kafel, przycisk lupy, zębatki, powrotu).
///
/// Wystarczy sam środek prostokąta: tooltip stoi po zewnętrznej stronie docka,
/// a prostokąt wyznacza tylko pozycję wzdłuż jego osi (pion: `y`, poziom: `x`).
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct TooltipAnchor {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Czysta funkcja licząca rozmiar i pozycję tooltipa (piksele fizyczne).
///
/// `dock` to `(x, y, szerokość, wysokość)` okna docka, a `anchor` to prostokąt
/// najechanego elementu (kafel albo przycisk docka) w **logicznych** pikselach
/// okna docka (`None` → wyśrodkowanie względem docka). Tooltip stoi zawsze po
/// zewnętrznej stronie docka, w stałej odległości `TOOLTIP_GAP_PX` pikseli
/// **fizycznych**: dla docka pionowego (`left`/`right`) obok kapsuły, dla
/// poziomego (`top`/`bottom`/`floating`) pod dockiem, a gdy nie mieści się
/// w `work_area` — nad nim. Wzdłuż osi jest wyśrodkowany na kotwicy. Wynik jest
/// przycinany do `work_area` z marginesem `TOOLTIP_GAP_PX`.
///
/// `tip_w` to szerokość zmierzonej pigułki tytułu w pikselach **logicznych**
/// (frontend mierzy ją w dokumencie docka). Jest przycinana do
/// [`TOOLTIP_MIN_W`]…[`TOOLTIP_MAX_W`] i skalowana przez `scale_factor`, dzięki
/// czemu pigułka stoi dokładnie `TOOLTIP_GAP_PX` od krawędzi kapsuły. Gdy
/// frontend nie zgłosił szerokości, wołający podaje [`TOOLTIP_W`].
pub(crate) fn compute_tooltip_position_for(
    edge: Edge,
    dock: (i32, i32, i32, i32),
    scale_factor: f64,
    anchor: Option<TooltipAnchor>,
    tip_w: f64,
    area: Option<(i32, i32, u32, u32)>,
) -> (i32, i32, u32, u32) {
    let (dock_x, dock_y, dock_w, dock_h) = dock;
    let gap = (TOOLTIP_GAP_PX as f64 * scale_factor).round() as i32;
    // Zaokrąglenie w górę: przy niecałkowitym DPI (125–150%) obcięcie w dół
    // zostawiało okno o ułamek piksela węższe od pigułki i `truncate` rysował
    // wielokropek nawet na krótkim tytule.
    let tip_w =
        ((tip_w.clamp(TOOLTIP_MIN_W, TOOLTIP_MAX_W) * scale_factor).ceil() as u32).max(1);
    let tip_h = ((TOOLTIP_H * scale_factor) as u32).max(1);
    let tip_w_i = tip_w as i32;
    let tip_h_i = tip_h as i32;

    // Środek kotwicy w fizycznych pikselach okna docka.
    let anchor_cx = anchor.map(|a| dock_x + ((a.x + a.width / 2.0) * scale_factor).round() as i32);
    let anchor_cy = anchor.map(|a| dock_y + ((a.y + a.height / 2.0) * scale_factor).round() as i32);

    // `floating` (dock przeciągnięty) traktujemy jak przyklejony do dołu.
    let edge = match edge {
        Edge::Floating => Edge::Bottom,
        other => other,
    };

    let (mut x, mut y) = match edge {
        // Dock pionowy: tooltip leży poziomo obok kapsuły.
        Edge::Left | Edge::Right => {
            let x = if edge == Edge::Left {
                dock_x + dock_w + gap
            } else {
                dock_x - tip_w_i - gap
            };
            let y = match anchor_cy {
                Some(cy) => cy - tip_h_i / 2,
                None => dock_y + (dock_h - tip_h_i) / 2,
            };
            (x, y)
        }
        // Dock poziomy: po zewnętrznej stronie krawędzi, a gdy brak miejsca —
        // po przeciwnej (dół ↔ góra).
        Edge::Top | Edge::Bottom | Edge::Floating => {
            let x = match anchor_cx {
                Some(cx) => cx - tip_w_i / 2,
                None => dock_x + (dock_w - tip_w_i) / 2,
            };
            let below = dock_y + dock_h + gap;
            let above = dock_y - tip_h_i - gap;
            let (preferred, fallback) = if edge == Edge::Top {
                (above, below)
            } else {
                (below, above)
            };
            let fits = match area {
                Some((_, top, _, area_h)) => match edge {
                    Edge::Top => preferred >= top + gap,
                    _ => preferred + tip_h_i <= top + area_h as i32 - gap,
                },
                None => true,
            };
            (x, if fits { preferred } else { fallback })
        }
    };

    if let Some((left, top, area_w, area_h)) = area {
        x = clamp_to(x, left + gap, left + area_w as i32 - gap - tip_w_i);
        y = clamp_to(y, top + gap, top + area_h as i32 - gap - tip_h_i);
    }

    (x, y, tip_w, tip_h)
}

/// Wariant zgodny ze starą sygnaturą: `anchor_x`/`anchor_y` to **środek**
/// elementu w logicznych pikselach okna docka (bez rozmiaru). Używany przez
/// testy; ścieżka produkcyjna przechodzi przez [`compute_tooltip_position_for`].
#[cfg(test)]
pub(crate) fn compute_tooltip_position(
    edge: Edge,
    dock: (i32, i32, i32, i32),
    scale_factor: f64,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
    area: Option<(i32, i32, u32, u32)>,
) -> (i32, i32, u32, u32) {
    let anchor = match (anchor_x, anchor_y) {
        (None, None) => None,
        (x, y) => Some(TooltipAnchor {
            x: x.unwrap_or(0.0),
            y: y.unwrap_or(0.0),
            width: 0.0,
            height: 0.0,
        }),
    };
    compute_tooltip_position_for(edge, dock, scale_factor, anchor, TOOLTIP_W, area)
}

/// Ustawia rozmiar i pozycję okna tooltipa przy docku (bez `show()`).
///
/// `anchor` to prostokąt najechanego elementu (kafel albo przycisk docka)
/// w pikselach **logicznych** okna docka; `anchor_x`/`anchor_y` to starszy
/// wariant — sam środek elementu. Gdy podano `anchor`, punkty są ignorowane.
/// Brak obu oznacza wyśrodkowanie względem docka. `tip_w` to szerokość
/// pigułki tytułu w pikselach **logicznych** (frontend mierzy ją w dokumencie
/// docka); `None` → fallback [`TOOLTIP_W`].
pub fn place_tooltip(
    dock: &WebviewWindow,
    tooltip: &WebviewWindow,
    anchor_x: Option<f64>,
    anchor_y: Option<f64>,
    anchor: Option<TooltipAnchor>,
    tip_w: Option<f64>,
) -> tauri::Result<()> {
    let dock_pos = dock.outer_position()?;
    let dock_size = dock.outer_size()?;

    // Monitor docka; przy braku — pierwszy dostępny, a gdy i tego nie ma,
    // zostajemy bez `work_area` (tooltip bez przycinania do ekranu).
    let monitor = match dock.current_monitor()? {
        Some(monitor) => Some(monitor),
        None => dock.available_monitors()?.into_iter().next(),
    };
    let scale_factor = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let work_area = monitor.as_ref().map(|m| m.work_area());
    let area = work_area.map(|a| (a.position.x, a.position.y, a.size.width, a.size.height));

    let layout = dock_layout_settings();
    let rect = anchor.or_else(|| match (anchor_x, anchor_y) {
        (None, None) => None,
        (x, y) => Some(TooltipAnchor {
            x: x.unwrap_or(0.0),
            y: y.unwrap_or(0.0),
            width: 0.0,
            height: 0.0,
        }),
    });
    let (x, y, width, height) = compute_tooltip_position_for(
        layout.edge,
        (
            dock_pos.x,
            dock_pos.y,
            dock_size.width as i32,
            dock_size.height as i32,
        ),
        scale_factor,
        rect,
        tip_w.unwrap_or(TOOLTIP_W),
        area,
    );

    tooltip.set_size(Size::Physical(PhysicalSize::new(width, height)))?;
    tooltip.set_position(Position::Physical(PhysicalPosition::new(x, y)))?;
    Ok(())
}

/// Czysta funkcja licząca rozmiar i pozycję menu kontekstowego docka
/// (piksele fizyczne).
///
/// Wejście jest identyczne jak w [`compute_tooltip_position_for`] (`edge`,
/// geometria okna docka, `scale_factor`, kotwica w **logicznych** pikselach
/// okna docka i `work_area`), ale rozmiar bierze się z `size` — para
/// (szerokość, wysokość) w pikselach **logicznych** zgłoszona przez frontend.
/// Rozmiar treści jest podnoszony do [`MENU_MIN_W`]×[`MENU_MIN_H`], żeby pusta
/// treść nie zwinęła okna do zera. Do okna dodaje się przezroczysty margines
/// cienia [`MENU_SHADOW_PAD`] z każdej strony (× `scale_factor`), a pozycja
/// okna jest o ten pad skorygowana, żeby widoczny panel stał dokładnie tam,
/// gdzie stoi menu względem docka/kotwicy. Okno (z cieniem) jest przycinane do
/// `work_area` z marginesem [`MENU_GAP_PX`].
///
/// Menu stoi po **zewnętrznej** stronie docka (pion: obok kapsuły, poziom: pod
/// dockiem, a gdy się nie mieści — nad nim), wyśrodkowane na kotwicy wzdłuż osi
/// docka.
pub(crate) fn compute_dock_menu_position_for(
    edge: Edge,
    dock: (i32, i32, i32, i32),
    scale_factor: f64,
    anchor: Option<TooltipAnchor>,
    size: (f64, f64),
    area: Option<(i32, i32, u32, u32)>,
) -> (i32, i32, u32, u32) {
    let (dock_x, dock_y, dock_w, dock_h) = dock;
    let gap = MENU_GAP_PX;
    let pad = (MENU_SHADOW_PAD * scale_factor).round() as i32;
    let menu_w = (((size.0.max(MENU_MIN_W) + 2.0 * MENU_SHADOW_PAD) * scale_factor) as u32).max(1);
    let menu_h = (((size.1.max(MENU_MIN_H) + 2.0 * MENU_SHADOW_PAD) * scale_factor) as u32).max(1);
    let menu_w_i = menu_w as i32;
    let menu_h_i = menu_h as i32;

    // Środek kotwicy w fizycznych pikselach okna docka.
    let anchor_cx = anchor.map(|a| dock_x + ((a.x + a.width / 2.0) * scale_factor).round() as i32);
    let anchor_cy = anchor.map(|a| dock_y + ((a.y + a.height / 2.0) * scale_factor).round() as i32);

    // `floating` (dock przeciągnięty) traktujemy jak przyklejony do dołu.
    let edge = match edge {
        Edge::Floating => Edge::Bottom,
        other => other,
    };

    let (mut x, mut y) = match edge {
        // Dock pionowy: menu stoi obok kapsuły, wyśrodkowane na kaflu.
        Edge::Left | Edge::Right => {
            // Pozycja okna skorygowana o `pad`, żeby widoczny panel (bez
            // marginesu cienia) stał 5 px od docka.
            let x = if edge == Edge::Left {
                dock_x + dock_w + gap - pad
            } else {
                dock_x - menu_w_i - gap + pad
            };
            let y = match anchor_cy {
                Some(cy) => cy - menu_h_i / 2,
                None => dock_y + (dock_h - menu_h_i) / 2,
            };
            (x, y)
        }
        // Dock poziomy: pod dockiem, a gdy brak miejsca (wyższe menu po
        // rozwinięciu podmenu) — nad nim.
        Edge::Top | Edge::Bottom | Edge::Floating => {
            let x = match anchor_cx {
                Some(cx) => cx - menu_w_i / 2,
                None => dock_x + (dock_w - menu_w_i) / 2,
            };
            let below = dock_y + dock_h + gap - pad;
            let above = dock_y - menu_h_i - gap + pad;
            let (preferred, fallback) = if edge == Edge::Top {
                (above, below)
            } else {
                (below, above)
            };
            let fits = match area {
                Some((_, top, _, area_h)) => match edge {
                    Edge::Top => preferred >= top + gap,
                    _ => preferred + menu_h_i <= top + area_h as i32 - gap,
                },
                None => true,
            };
            (x, if fits { preferred } else { fallback })
        }
    };

    if let Some((left, top, area_w, area_h)) = area {
        x = clamp_to(x, left + gap, left + area_w as i32 - gap - menu_w_i);
        y = clamp_to(y, top + gap, top + area_h as i32 - gap - menu_h_i);
    }

    (x, y, menu_w, menu_h)
}

/// Ustawia rozmiar i pozycję okna menu kontekstowego przy docku (bez `show()`).
///
/// `anchor` to prostokąt klikniętego kafla/przycisku w pikselach **logicznych**
/// okna docka (`None` → wyśrodkowanie względem docka), a `size` to rozmiar
/// **treści** menu (szerokość, wysokość) w pikselach **logicznych** — bez
/// marginesu cienia, który Rust dolicza sam ([`MENU_SHADOW_PAD`]). Menu można
/// wołać wielokrotnie z tym samym `anchor` po zmianie rozmiaru treści — pozycja
/// jest przeliczana od nowa, więc okno rośnie w stronę przeciwną do docka
/// i nadal mieści się w `work_area`.
pub fn place_dock_menu(
    dock: &WebviewWindow,
    menu: &WebviewWindow,
    anchor: Option<TooltipAnchor>,
    size: (f64, f64),
) -> tauri::Result<()> {
    let dock_pos = dock.outer_position()?;
    let dock_size = dock.outer_size()?;

    // Monitor docka; przy braku — pierwszy dostępny, a gdy i tego nie ma,
    // zostajemy bez `work_area` (menu bez przycinania do ekranu).
    let monitor = match dock.current_monitor()? {
        Some(monitor) => Some(monitor),
        None => dock.available_monitors()?.into_iter().next(),
    };
    let scale_factor = monitor.as_ref().map(|m| m.scale_factor()).unwrap_or(1.0);
    let work_area = monitor.as_ref().map(|m| m.work_area());
    let area = work_area.map(|a| (a.position.x, a.position.y, a.size.width, a.size.height));

    let layout = dock_layout_settings();
    let (x, y, width, height) = compute_dock_menu_position_for(
        layout.edge,
        (
            dock_pos.x,
            dock_pos.y,
            dock_size.width as i32,
            dock_size.height as i32,
        ),
        scale_factor,
        anchor,
        size,
        area,
    );

    menu.set_size(Size::Physical(PhysicalSize::new(width, height)))?;
    menu.set_position(Position::Physical(PhysicalPosition::new(x, y)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Obszar roboczy 1920×1080 na monitorze zaczynającym się w (0,0).
    const AREA: (i32, i32, u32, u32) = (0, 0, 1920, 1080);

    /// Bryła okna `(x, y, w, h)`, jaką zajęłaby kapsuła pod kursorem: oś długa
    /// z offsetu chwytu (przycięta do `area`), oś poprzeczna wyśrodkowana na
    /// kursorze. W testach wyboru krawędzi bryła ma znaczenie tylko wtedy, gdy
    /// leży **dokładnie** na krawędzi `area` (długi bok dociśnięty do brzegu).
    fn implied_rect(
        cursor: (i32, i32),
        grip: f64,
        size: (u32, u32),
        area: (i32, i32, u32, u32),
    ) -> (i32, i32, u32, u32) {
        let (left, top, area_w, area_h) = area;
        let (w, h) = (size.0.max(1) as i32, size.1.max(1) as i32);
        if w >= h {
            (
                clamp_to(
                    (cursor.0 as f64 - grip).round() as i32,
                    left,
                    left + area_w as i32 - w,
                ),
                cursor.1 - h / 2,
                size.0,
                size.1,
            )
        } else {
            (
                cursor.0 - w / 2,
                clamp_to(
                    (cursor.1 as f64 - grip).round() as i32,
                    top,
                    top + area_h as i32 - h,
                ),
                size.0,
                size.1,
            )
        }
    }

    #[test]
    fn bottom_centers_horizontally() {
        let (x, y, w, h) = compute_position(Edge::Bottom, 1.0, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (960, 132));
        assert_eq!(x, (1920 - 960) / 2);
        assert_eq!(y, 1080 - 132, "przyklejony dock dotyka work_area");
    }

    #[test]
    fn top_centers_horizontally() {
        let (x, y, w, h) = compute_position(Edge::Top, 1.0, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (960, 132));
        assert_eq!(x, (1920 - 960) / 2);
        assert_eq!(y, 0, "przyklejony dock dotyka work_area");
    }

    #[test]
    fn left_is_vertical_capsule() {
        let (x, y, w, h) = compute_position(Edge::Left, 1.0, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (132, 960), "pionowa kapsuła ma zamienione boki");
        assert_eq!(x, 0, "przyklejony dock dotyka work_area");
        assert_eq!(y, (1080 - 960) / 2);
    }

    #[test]
    fn right_is_vertical_capsule() {
        let (x, y, w, h) = compute_position(Edge::Right, 1.0, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (132, 960), "pionowa kapsuła ma zamienione boki");
        assert_eq!(x, 1920 - 132, "przyklejony dock dotyka work_area");
        assert_eq!(y, (1080 - 960) / 2);
    }

    #[test]
    fn snapped_edges_touch_work_area_on_every_side() {
        // Odstęp od krawędzi `work_area` musi wynosić 0 (margines należy tylko
        // do `Floating`) — także przy niezerowej skali i DPI.
        let cases = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right];
        for edge in cases {
            for (scale, dpi) in [(1.0f32, 1.0f64), (0.5, 2.0), (1.3, 1.5)] {
                let (x, y, w, h) = compute_position(edge, scale, dpi, None, None, AREA, 0);
                let gap = match edge {
                    Edge::Top => y,
                    Edge::Bottom => 1080 - (y + h as i32),
                    Edge::Left => x,
                    Edge::Right => 1920 - (x + w as i32),
                    Edge::Floating => unreachable!(),
                };
                assert_eq!(
                    gap, 0,
                    "edge={:?} scale={scale} dpi={dpi}: dock odstaje o {gap} px",
                    edge
                );
            }
        }
    }

    #[test]
    fn corners_snap_to_the_nearest_edge_not_the_first_match() {
        // Upuszczenie w narożniku lewy-górny: `Left` mieści się w progu (30 px),
        // ale `Top` jest bliżej (10 px) — wybiera najbliższą, nie `Left` z
        // kolejności Left→Right→Top→Bottom.
        let edge = snapped_edge(
            PhysicalPosition::new(30, 10),
            PhysicalSize::new(480, 66),
            AREA,
            1.0,
        );
        assert_eq!(edge, Edge::Top, "najbliższa krawędź wygrywa z kolejnością");

        // Narożnik prawy-dolny — analogicznie `Right` (10 px) przed `Bottom` (20).
        let edge = snapped_edge(
            PhysicalPosition::new(1920 - 480 - 10, 1080 - 66 - 20),
            PhysicalSize::new(480, 66),
            AREA,
            1.0,
        );
        assert_eq!(edge, Edge::Right, "bliższa krawędź, nie Bottom");

        // Remis (20 vs 20) rozstrzyga deterministyczny tie-break: `Left`.
        let edge = snapped_edge(
            PhysicalPosition::new(20, 20),
            PhysicalSize::new(480, 66),
            AREA,
            1.0,
        );
        assert_eq!(edge, Edge::Left, "remis → kolejność Left→Right→Top→Bottom");

        // Poza strefą przyciągania nadal `Floating`.
        let edge = snapped_edge(
            PhysicalPosition::new(400, 400),
            PhysicalSize::new(480, 66),
            AREA,
            1.0,
        );
        assert_eq!(edge, Edge::Floating);
    }

    #[test]
    fn dock_position_patch_never_keeps_a_stale_axis() {
        // Po `save_drag_position_for` config nie może trzymać starej drugiej
        // współrzędnej: patch zawsze niesie obie osie (świeżą, przyciętą pozycję).
        for edge in [
            Edge::Top,
            Edge::Bottom,
            Edge::Left,
            Edge::Right,
            Edge::Floating,
        ] {
            let patch = dock_position_patch(edge, 640, 1014, false);
            assert_eq!(
                patch.get("edge").and_then(|v| v.as_str()),
                Some(edge.as_str())
            );
            assert_eq!(
                patch.get("x").and_then(|v| v.as_i64()),
                Some(640),
                "edge={edge:?}"
            );
            assert_eq!(
                patch.get("y").and_then(|v| v.as_i64()),
                Some(1014),
                "edge={edge:?}"
            );
            assert_eq!(
                patch.get("dock_vertical").and_then(|v| v.as_bool()),
                Some(false),
                "edge={edge:?}: patch zawsze niesie orientację"
            );
        }

        // `Top`/`Bottom`: świeże `y` (dla `Top` realne 0, dla `Bottom` dolna
        // krawędź) zamiast starej wartości z trybu pływającego.
        let top = dock_position_patch(Edge::Top, 300, 0, false);
        assert_eq!(top.get("y").and_then(|v| v.as_i64()), Some(0));
        let bottom = dock_position_patch(Edge::Bottom, 700, 1080 - 66, false);
        assert_eq!(bottom.get("y").and_then(|v| v.as_i64()), Some(1014));

        // `Left`/`Right`: świeże `x` (0 / prawa krawędź), nie stary `x`.
        let left = dock_position_patch(Edge::Left, 0, 120, false);
        assert_eq!(left.get("x").and_then(|v| v.as_i64()), Some(0));
        let right = dock_position_patch(Edge::Right, 1920 - 66, 300, false);
        assert_eq!(right.get("x").and_then(|v| v.as_i64()), Some(1854));
    }

    #[test]
    fn floating_fallback_keeps_dock_margin() {
        // `Floating` bez `x`/`y` liczy pozycję jak `Bottom`, ale nadal z marginesem.
        let floating = compute_position(Edge::Floating, 1.0, 1.0, None, None, AREA, 0);
        let bottom = compute_position(Edge::Bottom, 1.0, 1.0, None, None, AREA, 0);
        assert_eq!(floating.0, bottom.0);
        assert_eq!(floating.2, bottom.2);
        assert_eq!(floating.3, bottom.3);
        assert_eq!(floating.1, bottom.1 - DOCK_MARGIN, "margines zostaje");
        // Samo `x` też nie wystarcza — nadal fallback do Bottom z marginesem.
        let half = compute_position(Edge::Floating, 1.0, 1.0, Some(10), None, AREA, 0);
        assert_eq!(half, floating);
    }

    #[test]
    fn floating_uses_configured_xy() {
        let (x, y, w, h) =
            compute_position(Edge::Floating, 1.0, 1.0, Some(100), Some(200), AREA, 0);
        assert_eq!((x, y, w, h), (100, 200, 960, 132));
    }

    #[test]
    fn floating_vertical_keeps_drop_position_between_monitors() {
        // Regresja: pionowy dock puszczony w pasie M1/M2 (1883 = 22 px na M2).
        // `layout_frame` nie może go przyciąć szerokością poziomej bryły
        // (1920 − 488 = 1432); pozycja z configu jest autorytatywna, a zakresem
        // jest wirtualne biurko (0..3840), więc `apply_dock_bounds` nic nie zmienia.
        let desk = (0, 0, 3840, 1080);
        let saved = layout_frame(
            Edge::Floating,
            0.5,
            1.0,
            Some(1883),
            Some(221),
            true,
            AREA,
            0,
        );
        assert_eq!(
            saved,
            (1883, 221, 66, 480),
            "pionowa bryła zostaje pod kursorem"
        );
        assert_eq!(
            clamp_bounds_to_area(saved.0, saved.1, saved.2, saved.3, desk),
            saved,
            "pozycja mieści się w biurku, więc bez przesunięcia"
        );

        // Przyklejone krawędzie liczone jak dotąd (prawa = 1920 − szerokość).
        let right = layout_frame(Edge::Right, 0.5, 1.0, None, Some(221), true, AREA, 0);
        assert_eq!(right, (1920 - 66, 221, 66, 480));

        // Niepełny config (brak `y`) → dotychczasowy fallback bez zmian.
        let half = layout_frame(Edge::Floating, 0.5, 1.0, Some(1883), None, true, AREA, 0);
        let fallback = compute_position(Edge::Floating, 0.5, 1.0, Some(1883), None, AREA, 0);
        assert_eq!((half.0, half.1), (fallback.0, fallback.1));
    }

    #[test]
    fn snapped_edge_uses_saved_along_edge_position() {
        // Pozycja wzdłuż krawędzi zapisana po przeciągnięciu zamiast środka.
        let (x, y, w, h) = compute_position(Edge::Bottom, 0.5, 1.0, Some(1200), None, AREA, 0);
        assert_eq!((x, y, w, h), (1200, 1080 - 66, 480, 66));

        let (x, y, w, h) = compute_position(Edge::Left, 0.5, 1.0, None, Some(40), AREA, 0);
        assert_eq!((x, y, w, h), (0, 40, 66, 480));

        // Stary config bez zapisanej pozycji → wyśrodkowanie (fallback).
        let (x, _, _, _) = compute_position(Edge::Bottom, 0.5, 1.0, None, None, AREA, 0);
        assert_eq!(x, (1920 - 480) / 2);

        // Oś nie tej krawędzi jest ignorowana: `y` nie odrywa poziomego docka
        // od dołu, `x` nie odrywa pionowego od lewej.
        let (_, y, _, _) = compute_position(Edge::Bottom, 0.5, 1.0, None, Some(300), AREA, 0);
        assert_eq!(y, 1080 - 66);
        let (x, _, _, _) = compute_position(Edge::Left, 0.5, 1.0, Some(300), None, AREA, 0);
        assert_eq!(x, 0);
    }

    #[test]
    fn saved_along_edge_position_is_clamped_to_work_area() {
        // Wartość z configu po zmianie rozdzielczości/monitora nie może
        // wypchnąć docka za ekran ani pod pasek zadań. Clamp liczy **widoczną
        // kapsułę**, więc okno może wystawać o przezroczysty zapas (`pad`).
        let pad = capsule_pad_long(0.5, 1.0);
        let (x, _, _, _) = compute_position(Edge::Bottom, 0.5, 1.0, Some(5000), None, AREA, 0);
        assert_eq!(
            x,
            1920 - 480 + pad,
            "kapsuła dokłada się do prawej krawędzi"
        );
        let (x, _, _, _) = compute_position(Edge::Bottom, 0.5, 1.0, Some(-300), None, AREA, 0);
        assert_eq!(x, -pad, "kapsuła dokłada się do lewej krawędzi");

        let (_, y, _, _) = compute_position(Edge::Right, 0.5, 1.0, None, Some(5000), AREA, 0);
        assert_eq!(y, 1080 - 480, "pion: przycięcie wzdłuż krawędzi bez zmian");
        let (_, y, _, _) = compute_position(Edge::Right, 0.5, 1.0, None, Some(-300), AREA, 0);
        assert_eq!(y, 0, "pion: przycięcie wzdłuż krawędzi bez zmian");
    }

    #[test]
    fn scale_1_3_resizes_and_repositions() {
        let (x, y, w, h) = compute_position(Edge::Bottom, 1.3, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), ((960.0 * 1.3) as u32, (132.0 * 1.3) as u32));
        assert_eq!(x, (1920 - w as i32) / 2);
        assert_eq!(y, 1080 - h as i32);
    }

    #[test]
    fn scale_0_7_resizes_and_repositions() {
        let (x, y, w, h) = compute_position(Edge::Top, 0.7, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), ((960.0 * 0.7) as u32, (132.0 * 0.7) as u32));
        assert_eq!(x, (1920 - w as i32) / 2);
        assert_eq!(y, 0);
    }

    #[test]
    fn scale_0_5_gives_half_size_dock() {
        // Docelowa „mniejsza skala”: okno 960×132 schodzi do 480×66.
        let (x, y, w, h) = compute_position(Edge::Bottom, 0.5, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (480, 66));
        assert_eq!(x, (1920 - 480) / 2);
        assert_eq!(y, 1080 - 66);

        // Pionowa kapsuła przy 50%: boki zamienione i przeskalowane.
        let (_, _, w, h) = compute_position(Edge::Left, 0.5, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (66, 480));
    }

    #[test]
    fn scale_0_45_is_the_lower_bound() {
        // Dolna granica 0.45 — rozmiar liczony tak samo jak w implementacji
        // (mnożenie f32, obcięcie do u32), żeby nie zależeć od zaokrąglenia.
        let expected_w = (960.0f32 * DOCK_SCALE_MIN) as u32;
        let expected_h = (132.0f32 * DOCK_SCALE_MIN) as u32;
        let (x, y, w, h) = compute_position(Edge::Bottom, DOCK_SCALE_MIN, 1.0, None, None, AREA, 0);
        assert_eq!((w, h), (expected_w, expected_h));
        assert!(w > 1 && h > 1, "dock nie może skurczyć się do paska 1 px");
        assert_eq!(x, (1920 - w as i32) / 2);
        assert_eq!(y, 1080 - h as i32, "Bottom dotyka work_area");

        // `dock_scale` z configu: 72% → 0.45, niżej przycinane do granicy.
        assert_eq!(normalize_dock_scale(72), DOCK_SCALE_MIN);
        assert_eq!(normalize_dock_scale(71), DOCK_SCALE_MIN);
        assert_eq!(normalize_dock_scale(10), DOCK_SCALE_MIN);
        assert_eq!(normalize_dock_scale(0), DOCK_SCALE_MIN);
        // Górna granica i wartości ujemne/przesadzone.
        assert_eq!(normalize_dock_scale(208), DOCK_SCALE_MAX);
        assert_eq!(normalize_dock_scale(999), DOCK_SCALE_MAX);
        assert_eq!(normalize_dock_scale(-20), DOCK_SCALE_MIN);
    }

    #[test]
    fn dock_scale_percent_maps_by_160() {
        // 80% → 0.5, czyli okno 960×132 schodzi do 480×66.
        assert_eq!(normalize_dock_scale(80), 0.5);
        assert_eq!(DOCK_SCALE_DEFAULT, normalize_dock_scale(80));
        // 100% → 0.625 (nie 1.0 — dzielnik to 160, nie 100).
        assert_eq!(normalize_dock_scale(100), 0.625);
        assert_eq!(DOCK_SCALE_MAX, normalize_dock_scale(208));
        assert_eq!(DOCK_SCALE_MIN, normalize_dock_scale(72));

        let (_, _, w, h) = compute_position(
            Edge::Bottom,
            normalize_dock_scale(80),
            1.0,
            None,
            None,
            AREA,
            0,
        );
        assert_eq!((w, h), (480, 66));
    }

    #[test]
    fn preview_effective_scale_clamps_by_screen_height() {
        // 208% (=1.30) na 1080p z dłuższym bokiem 1018 px po przeskalowaniu
        // 2.08 → 2117 px: nie mieści się, więc limit to (1920-24)/(1018*2.08).
        let scale = preview_effective_scale(
            Edge::Bottom,
            208,
            1018,
            false,
            (0, 0, 1920, 1080),
            2.08,
        );
        let expected = (1920.0_f32 - 24.0) / (1018.0 * 2.08);
        assert!(
            (scale - expected).abs() < 1e-4,
            "oczekiwano {expected}, dostałem {scale}"
        );
        assert!(scale < DOCK_SCALE_MAX);
    }

    #[test]
    fn preview_effective_scale_keeps_scale_that_fits() {
        // 80% (=0.5) mieści się na 3840×1080 z zapasem — skala wraca bit w bit.
        let scale = preview_effective_scale(
            Edge::Bottom,
            80,
            924,
            false,
            (0, 0, 3840, 1080),
            2.08,
        );
        assert_eq!(scale, 0.5);
    }

    #[test]
    fn preview_effective_scale_uses_height_for_vertical_edges() {
        // Lewa krawędź: długi bok na osi Y, więc limit bierze wysokość (1080),
        // a nie szerokość (1920) — mimo że dock jest szerszy niż ekran.
        let scale = preview_effective_scale(
            Edge::Left,
            208,
            5000,
            false,
            (0, 0, 1920, 1080),
            2.08,
        );
        let expected = (1080.0_f32 - 24.0) / (5000.0 * 2.08);
        assert!(
            (scale - expected).abs() < 1e-4,
            "oczekiwano {expected} (z wysokości), dostałem {scale}"
        );
    }

    #[test]
    fn fit_dock_scale_keeps_dock_inside_work_area() {
        // Pionowy dock: długi bok 960 px, 130% na 1080p to 1248 px — nie mieści
        // się, więc skala musi zejść tak, by został margines 24 px.
        let fitted = fit_dock_scale(Edge::Left, DOCK_SCALE_MAX, 1.0, 0, false, AREA, 0);
        assert!(fitted < DOCK_SCALE_MAX, "skala 130% musi zostać przycięta");
        let (_, height) = dock_physical_size_trimmed(Edge::Left, fitted, 1.0, 0, 0);
        assert!(
            height as i32 <= AREA.3 as i32 - DOCK_FIT_MARGIN_PX,
            "wysokość fizyczna {height} px przekracza obszar roboczy bez marginesu"
        );
        // Prawa krawędź mierzy to samo (długi bok na osi Y).
        assert_eq!(
            fit_dock_scale(Edge::Right, DOCK_SCALE_MAX, 1.0, 0, false, AREA, 0),
            fitted
        );
        // DPI nie może być liczone drugi raz: limit dotyczy pikseli fizycznych.
        let hdpi = fit_dock_scale(Edge::Left, DOCK_SCALE_MAX, 1.5, 0, false, AREA, 0);
        let (_, height_physical) = dock_physical_size_trimmed(Edge::Left, hdpi, 1.5, 0, 0);
        assert!(
            height_physical as i32 <= AREA.3 as i32 - DOCK_FIT_MARGIN_PX,
            "przy DPI 150% wysokość {height_physical} px wychodzi poza ekran"
        );

        // Skala, która się mieści (0.5 → 480 px), wraca bit w bit — bez przycięcia.
        // Przy `trim` = 0 to dokładnie `dock_physical_size` (globalny trim bywa
        // zmieniany przez inne testy, więc porównanie idzie przez wariant jawny).
        let kept = fit_dock_scale(Edge::Left, 0.5, 1.0, 0, false, AREA, 0);
        assert_eq!(kept, 0.5);
        assert_eq!(
            dock_physical_size_trimmed(Edge::Left, kept, 1.0, 0, 0),
            dock_physical_size_trimmed(Edge::Left, 0.5, 1.0, 0, 0)
        );
        // 0.8 z `extra_long` = 0 też się mieści (768 px < 1056) — bez zmiany.
        assert_eq!(
            fit_dock_scale(Edge::Bottom, 0.8, 1.0, 0, false, AREA, 0),
            0.8
        );
    }

    #[test]
    fn physical_size_never_drops_below_one_pixel() {
        // Skrajnie mała skala i DPI: `u32` nie może wyjść 0 (okno by zniknęło).
        let (w, h) = dock_physical_size(Edge::Bottom, DOCK_SCALE_MIN, 0.001, 0);
        assert_eq!((w, h), (1, 1));
        let (w, h) = dock_physical_size(Edge::Left, 0.0, 0.0, 0);
        assert_eq!((w, h), (1, 1));
    }

    #[test]
    fn extra_long_still_works_at_half_scale() {
        // Wydłużenie dłuższego boku działa przed mnożeniem przez skalę —
        // bez dotykania wspólnego `LAST_EXTRA_LONG` (reszta testów go używa).
        assert_eq!(base_size(Edge::Bottom, 112, 0), (960 + 112, 132));
        let (x, y, w, h) = compute_position(Edge::Bottom, 0.5, 1.0, None, None, AREA, 112);
        assert_eq!((w, h), ((960 + 112) / 2, 66));
        assert_eq!(x, (1920 - w as i32) / 2);
        assert_eq!(y, 1080 - 66);
        // Pionowa kapsuła: wydłuża się wysokość.
        let (_, _, w, h) = compute_position(Edge::Right, 0.5, 1.0, None, None, AREA, 112);
        assert_eq!((w, h), (66, (960 + 112) / 2));
    }

    #[test]
    fn monitor_scale_factor_multiplies_physical_size() {
        // 150% DPI: rozmiar fizyczny rośnie, żeby zachować te same piksele CSS.
        let (x, y, w, h) = compute_position(Edge::Bottom, 1.0, 1.5, None, None, AREA, 0);
        assert_eq!((w, h), (1440, 198));
        assert_eq!(x, (1920 - 1440) / 2);
        assert_eq!(
            y,
            1080 - 198,
            "DPI nie dodaje marginesu przyklejonemu dockowi"
        );

        // Pionowa kapsuła przy 150%: boki zamienione i przeskalowane.
        let (_, _, w, h) = compute_position(Edge::Right, 1.0, 1.5, None, None, AREA, 0);
        assert_eq!((w, h), (198, 1440));
    }

    #[test]
    fn oversize_dock_is_clamped_to_work_area_corner() {
        // Obszar węższy niż dock — widoczna kapsuła nie może wyjechać poza
        // lewą krawędź; okno wystaje tylko o przezroczysty zapas.
        let small: (i32, i32, u32, u32) = (0, 0, 400, 400);
        let (x, y, w, _) = compute_position(Edge::Bottom, 1.0, 1.0, None, None, small, 0);
        assert_eq!(w, 960);
        assert_eq!(
            x,
            -capsule_pad_long(1.0, 1.0),
            "kapsuła na 0, okno o zapas dalej"
        );
        assert_eq!(y, 400 - 132);
    }

    #[test]
    fn floating_xy_clamped_to_work_area() {
        let (x, y, w, h) =
            compute_position(Edge::Floating, 1.0, 1.0, Some(5000), Some(-10), AREA, 0);
        assert_eq!((w, h), (960, 132));
        assert_eq!(x, 1920 - 960);
        assert_eq!(y, 0);
    }

    #[test]
    fn extra_long_stretches_the_long_side_only() {
        // Pozioma kapsuła: rośnie szerokość, wysokość bez zmian.
        let (x, y, w, h) = compute_position(Edge::Bottom, 1.0, 1.0, None, None, AREA, 112);
        assert_eq!((w, h), (960 + 112, 132));
        assert_eq!(x, (1920 - (960 + 112)) / 2);
        assert_eq!(y, 1080 - 132);

        // Pionowa kapsuła: dłuższy bok to wysokość.
        let (_, _, w, h) = compute_position(Edge::Left, 1.0, 1.0, None, None, AREA, 112);
        assert_eq!((w, h), (132, 960 + 112));
    }

    #[test]
    fn extra_long_is_scaled_and_clamped() {
        // Dodatek jest mnożony przez `scale_factor` monitora (tu: 200% DPI).
        let (_, _, w, _) = compute_position(Edge::Bottom, 1.0, 2.0, None, None, AREA, 100);
        assert_eq!(w, (960 + 100) * 2);

        // Wartości ujemne i powyżej limitu przycinane do 0..=1440 (logiczne).
        let (_, _, w, _) = compute_position(Edge::Bottom, 1.0, 1.0, None, None, AREA, -50);
        assert_eq!(w, 960);
        let (_, _, w, _) = compute_position(Edge::Bottom, 1.0, 1.0, None, None, AREA, 10_000);
        assert_eq!(w, (960 + DOCK_EXTRA_LONG_MAX) as u32);
    }

    #[test]
    fn extra_long_memory_clamps_and_feeds_base_size() {
        // `Some(..)` jest przycinane i zapamiętywane, a `base_size` bierze to,
        // co siedzi w atomiku — bez potrzeby tworzenia okna Tauri.
        assert_eq!(resolve_extra_long(Some(10_000)), DOCK_EXTRA_LONG_MAX);
        assert_eq!(last_extra_long(), DOCK_EXTRA_LONG_MAX);
        assert_eq!(
            base_size(Edge::Bottom, last_extra_long(), 0),
            (DOCK_LONG_SIDE + DOCK_EXTRA_LONG_MAX, DOCK_SHORT_SIDE)
        );
        // Zapamiętane wydłużenie skaluje się razem z dockiem (tu: 50%).
        assert_eq!(
            dock_physical_size(Edge::Bottom, 0.5, 1.0, last_extra_long()),
            (((DOCK_LONG_SIDE + DOCK_EXTRA_LONG_MAX) / 2) as u32, 66)
        );

        // `None` nie zmienia pamięci (reapply po `show_dock` / zmianie `edge`).
        let remembered = last_extra_long();
        assert_eq!(resolve_extra_long(None), remembered);
        assert_eq!(last_extra_long(), remembered);

        // Wartość ujemna wraca do bazy; pionowa kapsuła wydłuża wysokość.
        assert_eq!(resolve_extra_long(Some(-5)), 0);
        assert_eq!(
            base_size(Edge::Left, last_extra_long(), 0),
            (DOCK_SHORT_SIDE, DOCK_LONG_SIDE)
        );
    }

    #[test]
    fn snap_keeps_dropped_position_along_the_edge() {
        // Poziomy dock: oś wzdłuż krawędzi zostaje tam, gdzie upuszczono.
        let (x, y, w, h) = compute_snap_position(Edge::Bottom, 1.0, 1.0, (700, 900), AREA, 0);
        assert_eq!((w, h), (960, 132));
        assert_eq!(x, 700, "dock nie może przeskoczyć w poziomie");
        assert_eq!(y, 1080 - 132, "przyklejenie dotyka work_area");

        // Górna krawędź — ta sama zasada.
        let (x, y, _, _) = compute_snap_position(Edge::Top, 1.0, 1.0, (300, 50), AREA, 0);
        assert_eq!((x, y), (300, 0));
    }

    #[test]
    fn snap_keeps_dropped_position_for_vertical_edges() {
        // Pionowa kapsuła: y (wzdłuż krawędzi) bez zmian, x przy krawędzi.
        let (x, y, w, h) = compute_snap_position(Edge::Left, 1.0, 1.0, (10, 100), AREA, 0);
        assert_eq!((w, h), (132, 960));
        assert_eq!(x, 0, "przyklejenie dotyka work_area");
        assert_eq!(y, 100, "dock nie może przeskoczyć w pionie");

        // Upuszczenie niżej jest przycinane do obszaru roboczego (1080-960).
        let (_, y, _, _) = compute_snap_position(Edge::Left, 1.0, 1.0, (10, 200), AREA, 0);
        assert_eq!(y, 1080 - 960);

        let (x, y, _, _) = compute_snap_position(Edge::Right, 1.0, 1.0, (1800, 80), AREA, 0);
        assert_eq!(x, 1920 - 132);
        assert_eq!(y, 80);
    }

    #[test]
    fn snap_keeps_dropped_position_near_the_end_and_clamps_to_work_area() {
        // Upuszczenie przy samym końcu krawędzi: pozycja zostaje, ale okno jest
        // przycinane do `work_area` (dla kapsuły — o przezroczysty zapas).
        let pad = capsule_pad_long(1.0, 1.0);
        let (x, y, w, _) = compute_snap_position(Edge::Bottom, 1.0, 1.0, (5000, 1000), AREA, 0);
        assert_eq!(
            x + w as i32,
            1920 + pad,
            "prawa krawędź okna tylko o zapas dalej"
        );
        assert_eq!(y, 1080 - 132);

        // Lewy koniec krawędzi — symetrycznie, bez wyjazdu za ekran.
        let (x, _, _, _) = compute_snap_position(Edge::Top, 1.0, 1.0, (-5000, 10), AREA, 0);
        assert_eq!(x, -pad, "lewa krawędź okna tylko o zapas dalej");

        // Pion: upuszczenie pod dolnym końcem krawędzi przycina do 1080 - h.
        let (x, y, _w, h) = compute_snap_position(Edge::Left, 1.0, 1.0, (0, 5000), AREA, 0);
        assert_eq!(x, 0);
        assert_eq!(y, 1080 - h as i32, "dolny koniec krawędzi przycięty");

        // `Floating` zachowuje pozycję (tylko przyciętą).
        let (x, y, _, _) = compute_snap_position(Edge::Floating, 1.0, 1.0, (5000, -50), AREA, 0);
        assert_eq!((x, y), (1920 - 960, 0));
    }

    #[test]
    fn snap_on_monitor_seam_keeps_dock_on_cursor_monitor() {
        // Styk M1/M2: kursor po lewej stronie granicy 1920, pozycja wyliczona na
        // 1916 — dock 59×432 zostaje na krawędzi **M1** (x = 1920 − 59), a nie
        // przeskakuje na lewą krawędź M2.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let edge = snapped_edge_at_cursor(
            (1916, 500),
            m1,
            1.0,
            30.0,
            (1916 - 30, 500, 59, 432),
            None,
            Edge::Floating,
        );
        assert_eq!(edge, Edge::Right, "krawędź monitora pod kursorem");

        let (x, y, w, h) = compute_snap_position(edge, 0.45, 1.0, (1916, 500), m1, 0);
        assert_eq!((x, w), (1920 - 59, 59), "dock przy prawej krawędzi M1");
        assert_eq!((y, h), (500, 432), "pozycja wzdłuż krawędzi zachowana");

        // Monitor wybiera **bryła** (1927 px² na M1 vs 25 px² na M2), nie kursor
        // bliżej granicy — inaczej dock złapałby lewą krawędź sąsiada (1920).
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        assert_eq!(
            pick_area((1886, 500, 59, 432), Some((1916, 500)), &[m1, m2]),
            Some(m1)
        );
    }

    #[test]
    fn snap_keeps_capsule_inside_work_area() {
        // Po snapie widoczna kapsuła mieści się w `work_area` na każdej krawędzi
        // i przy każdym mieszczącym się `extra_long` — także po upuszczeniu
        // kursorem daleko poza ekranem.
        let area = (0, 0, 1920, 1080);
        let pad = capsule_pad_long(1.0, 1.0);
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            for extra in [0, 20, 100] {
                let (x, y, w, h) =
                    compute_snap_position(edge, 1.0, 1.0, (5000, -5000), area, extra);
                let (cx, cw) = match edge {
                    Edge::Top | Edge::Bottom => (x + pad, w as i32 - 2 * pad),
                    _ => (x, w as i32),
                };
                let (cy, ch) = (y, h as i32);
                assert!(
                    cx >= 0 && cx + cw <= 1920,
                    "{edge:?} extra={extra}: kapsuła wystaje w poziomie ({cx}..{})",
                    cx + cw
                );
                assert!(
                    cy >= 0 && cy + ch <= 1080,
                    "{edge:?} extra={extra}: kapsuła wystaje w pionie ({cy}..{})",
                    cy + ch
                );
            }
        }
    }

    #[test]
    fn capsule_flush_tolerance_attracts_bottom_without_top_flap() {
        let area = (0, 0, 1920, 1046);
        // Kapsuła 3 px nad dolną krawędzią (zaokrąglenie po `SetWindowPos`),
        // kursor kilkaset pikseli od każdej krawędzi — przyciąga `Bottom`
        // wyłącznie dzięki tolerancji długiego boku.
        assert_eq!(
            snapped_edge_at_cursor(
                (1400, 700),
                area,
                1.0,
                9.0,
                (700, 1046 - 66 - 3, 480, 66),
                None,
                Edge::Floating
            ),
            Edge::Bottom,
            "kilka px nad krawędzią nadal przyciąga"
        );

        // Okno wypełnia całą wysokość: oba długie boki leżą na krawędzi, więc
        // decyduje kursor — bez skakania góra↔dół.
        let flat = (0, 0, 1920, 132);
        let full = (700, 0, 480, 132);
        assert_eq!(
            snapped_edge_at_cursor((960, 72), flat, 1.0, 9.0, full, None, Edge::Floating),
            Edge::Bottom,
            "kursor bliżej dołu przy oknie na całej wysokości"
        );
        assert_eq!(
            snapped_edge_at_cursor((960, 60), flat, 1.0, 9.0, full, None, Edge::Floating),
            Edge::Top,
            "kursor bliżej góry przy oknie na całej wysokości"
        );
    }

    #[test]
    fn floating_vertical_follows_window_aspect() {
        // Brak `dock_vertical` → proporcje okna (jak `windowVertical` we froncie).
        assert!(!floating_vertical(None, (960, 132)));
        assert!(floating_vertical(None, (132, 960)));
        // Zapisany config wygrywa z proporcjami (`settings.dockVertical ?? …`).
        assert!(floating_vertical(Some(true), (960, 132)));
        assert!(!floating_vertical(Some(false), (132, 960)));
    }

    #[test]
    fn extra_long_stretches_vertical_capsule_height() {
        // Raport S5a: w pionie kapsuła rośnie o `extra_long`; sprawdzamy rozmiar
        // okna (dłuższy bok = wysokość) na obu osiach skali.
        for (scale, sf) in [(0.5f32, 1.0f64), (1.0, 1.0), (1.0, 1.25)] {
            let factor = scale * sf as f32;
            let (w0, h0) = dock_physical_size_trimmed(Edge::Left, scale, sf, 0, 0);
            let (w1, h1) = dock_physical_size_trimmed(Edge::Left, scale, sf, 20, 0);
            assert_eq!(w0, w1, "grubość docka bez zmian");
            assert_eq!(h0, (960.0f32 * factor) as u32);
            assert_eq!(h1, (980.0f32 * factor) as u32);
            assert!(h1 > h0, "extra_long wydłuża pionową kapsułę");
        }
    }

    #[test]
    fn tooltip_anchors_to_tile_and_sits_below_horizontal_dock() {
        // Dock poziomy 480×66 w (480, 900); kafel w logicznym x=100.
        let (x, y, w, h) = compute_tooltip_position(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            Some(100.0),
            None,
            Some(AREA),
        );
        assert_eq!((w, h), (TOOLTIP_W as u32, 30));
        assert_eq!(
            x,
            480 + 100 - TOOLTIP_W as i32 / 2,
            "tooltip wyśrodkowany na kaflu"
        );
        assert_eq!(y, 900 + 66 + 8, "pod dockiem");
    }

    #[test]
    fn tooltip_flips_above_when_no_room_below() {
        let (_, y, _, _) = compute_tooltip_position(
            Edge::Bottom,
            (480, 1000, 480, 66),
            1.0,
            Some(240.0),
            None,
            Some(AREA),
        );
        assert_eq!(y, 1000 - 30 - 8, "brak miejsca pod dockiem → nad nim");
    }

    #[test]
    fn tooltip_centers_on_dock_without_anchor() {
        let (x, _, _, _) = compute_tooltip_position(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            None,
            None,
            Some(AREA),
        );
        assert_eq!(x, 480 + (480 - TOOLTIP_W as i32) / 2);
    }

    #[test]
    fn tooltip_stands_beside_vertical_dock() {
        // Dock pionowy `left` w (24, 60), kafel w logicznym y=300.
        let (x, y, w, h) = compute_tooltip_position(
            Edge::Left,
            (24, 60, 66, 960),
            1.0,
            None,
            Some(300.0),
            Some(AREA),
        );
        assert_eq!((w, h), (TOOLTIP_W as u32, 30));
        assert_eq!(x, 24 + 66 + 8);
        assert_eq!(y, 60 + 300 - 15);

        // `right`: tooltip po lewej stronie docka.
        let (x, _, _, _) = compute_tooltip_position(
            Edge::Right,
            (1830, 60, 66, 960),
            1.0,
            None,
            Some(300.0),
            Some(AREA),
        );
        assert_eq!(x, 1830 - TOOLTIP_W as i32 - 8);
    }

    #[test]
    fn tooltip_is_clamped_to_work_area() {
        // Dock pionowy przy prawej krawędzi — tooltip nie może wyjść za ekran.
        let (x, _, _, _) = compute_tooltip_position(
            Edge::Left,
            (1700, 60, 66, 960),
            1.0,
            None,
            Some(0.0),
            Some(AREA),
        );
        assert_eq!(x, 1920 - 8 - TOOLTIP_W as i32);
    }

    #[test]
    fn tooltip_scales_with_monitor_dpi() {
        let (_, _, w, h) = compute_tooltip_position(
            Edge::Bottom,
            (960, 1400, 960, 132),
            2.0,
            Some(480.0),
            None,
            Some((0, 0, 3840, 2160)),
        );
        assert_eq!((w, h), ((TOOLTIP_W * 2.0) as u32, 60));
    }

    #[test]
    fn tooltip_anchors_to_rect_center_on_vertical_dock() {
        // Dock pionowy `left`; prostokąt kafla/przycisku (0, 280, 66, 40) →
        // środek y = 300. Tooltip tuż obok kapsuły, nie daleko od docka.
        let (x, y, w, h) = compute_tooltip_position_for(
            Edge::Left,
            (24, 60, 66, 960),
            1.0,
            Some(TooltipAnchor {
                x: 0.0,
                y: 280.0,
                width: 66.0,
                height: 40.0,
            }),
            TOOLTIP_W,
            Some(AREA),
        );
        assert_eq!((w, h), (TOOLTIP_W as u32, 30));
        assert_eq!(x, 24 + 66 + 8);
        assert_eq!(y, 60 + 300 - 15);
    }

    #[test]
    fn tooltip_anchors_to_rect_center_on_horizontal_dock() {
        // Dock przy dolnej krawędzi; prostokąt (60, 0, 80, 66) → środek x = 100.
        let (x, y, _, _) = compute_tooltip_position_for(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            Some(TooltipAnchor {
                x: 60.0,
                y: 0.0,
                width: 80.0,
                height: 66.0,
            }),
            TOOLTIP_W,
            Some(AREA),
        );
        assert_eq!(x, 480 + 100 - TOOLTIP_W as i32 / 2);
        assert_eq!(y, 900 + 66 + 8);
    }

    #[test]
    fn tooltip_gap_scales_with_dpi() {
        let (_, y, _, _) = compute_tooltip_position_for(
            Edge::Bottom,
            (960, 1800, 960, 132),
            2.0,
            Some(TooltipAnchor {
                x: 80.0,
                y: 0.0,
                width: 160.0,
                height: 66.0,
            }),
            TOOLTIP_W,
            Some((0, 0, 3840, 2160)),
        );
        assert_eq!(y, 1800 + 132 + 16, "8 px logicznych → 16 fizycznych @2x");
    }

    #[test]
    fn tooltip_on_top_dock_falls_back_below_at_screen_edge() {
        // Dock przy górnej krawędzi: nad nim nie ma miejsca → tooltip pod nim.
        let (x, y, _, _) = compute_tooltip_position_for(
            Edge::Top,
            (480, 0, 480, 66),
            1.0,
            Some(TooltipAnchor {
                x: 60.0,
                y: 0.0,
                width: 80.0,
                height: 66.0,
            }),
            TOOLTIP_W,
            Some(AREA),
        );
        assert_eq!(x, 480 + 100 - TOOLTIP_W as i32 / 2);
        assert_eq!(y, 66 + 8);
    }

    #[test]
    fn tooltip_floating_sits_at_dock_window() {
        let (x, y, _, _) = compute_tooltip_position_for(
            Edge::Floating,
            (700, 500, 480, 66),
            1.0,
            Some(TooltipAnchor {
                x: 200.0,
                y: 0.0,
                width: 100.0,
                height: 66.0,
            }),
            TOOLTIP_W,
            Some(AREA),
        );
        assert_eq!(x, 700 + 250 - TOOLTIP_W as i32 / 2);
        assert_eq!(y, 500 + 66 + 8);
    }

    /// Nowy kontrakt T1: szerokość okna bierze się z pigułki tytułu, więc jej
    /// prawa krawędź stoi dokładnie `TOOLTIP_GAP_PX` od krawędzi kapsuły.
    #[test]
    fn tooltip_width_from_pill_keeps_gap_on_right_dock() {
        let dock_x = 1800;
        let (x, y, w, h) = compute_tooltip_position_for(
            Edge::Right,
            (dock_x, 60, 66, 960),
            1.0,
            Some(TooltipAnchor {
                x: 0.0,
                y: 280.0,
                width: 66.0,
                height: 40.0,
            }),
            120.0,
            Some(AREA),
        );
        assert_eq!((w, h), (120, 30));
        assert_eq!(
            x + w as i32,
            dock_x - 8,
            "prawa krawędź pigułki 8 px od kapsuły"
        );
        assert_eq!(y, 60 + 300 - 15);
    }

    /// Szerokość spoza zakresu jest przycinana do [`TOOLTIP_MIN_W`]/[`TOOLTIP_MAX_W`].
    #[test]
    fn tooltip_width_is_clamped_to_bounds() {
        let dock = (1800, 60, 66, 960);
        let area = Some(AREA);
        let (_, _, narrow, _) =
            compute_tooltip_position_for(Edge::Right, dock, 1.0, None, 10.0, area);
        let (_, _, wide, _) =
            compute_tooltip_position_for(Edge::Right, dock, 1.0, None, 2000.0, area);
        assert_eq!(narrow, 56);
        assert_eq!(wide, 260);
    }

    /// Niecałkowite DPI (150%): szerokość fizyczna jest zaokrąglana **w górę**,
    /// bo obcięcie w dół dawało okno o ułamek piksela węższe od pigułki
    /// i `truncate` pokazywał wielokropek na krótkim tytule.
    #[test]
    fn tooltip_width_rounds_up_at_fractional_dpi() {
        let (_, _, w, _) = compute_tooltip_position_for(
            Edge::Right,
            (1800, 60, 66, 960),
            1.5,
            None,
            65.0,
            Some(AREA),
        );
        assert_eq!(w, 98, "ceil(65 × 1.5) = ceil(97.5)");
    }

    /// Logika rozpoznawania ruchu programowego: tolerancja
    /// ±`PROGRAMMATIC_TOLERANCE_PX`, jednorazowe zużycie wpisu. Wszystkie
    /// przypadki w jednym teście, żeby uniknąć interferencji między wątkami
    /// testowymi (wspólny `static`).
    #[test]
    fn programmatic_position_detection_is_one_shot_with_tolerance() {
        // Czyścimy ewentualny stan pozostały po poprzednich przebiegach.
        while take_programmatic_position().is_some() {}

        // Dokładne trafienie → true i jednorazowe zużycie.
        record_programmatic_position((100, 200));
        assert!(is_programmatic((100, 200)));
        assert!(
            !is_programmatic((100, 200)),
            "zapis powinien zostać zużyty po pierwszym trafieniu"
        );

        // Tolerancja ±16 px na każdej osi.
        assert_eq!(PROGRAMMATIC_TOLERANCE_PX, 16);
        record_programmatic_position((100, 200));
        assert!(is_programmatic((116, 184)));
        record_programmatic_position((100, 200));
        assert!(is_programmatic((84, 216)));

        // Poza tolerancją → brak trafienia, zapis NIE jest zużywany.
        record_programmatic_position((100, 200));
        assert!(!is_programmatic((117, 200)));
        assert!(!is_programmatic((100, 217)));
        assert!(
            is_programmatic((100, 200)),
            "zapis powinien przetrwać nietrafione porównanie"
        );

        // take_programmatic_position zwraca i czyści najnowszy zapis.
        record_programmatic_position((7, 9));
        assert_eq!(take_programmatic_position(), Some((7, 9)));
        assert_eq!(take_programmatic_position(), None);

        // Brak zapisu → is_programmatic zawsze false.
        assert!(!is_programmatic((0, 0)));
    }

    #[test]
    fn clamp_bounds_keeps_dock_inside_work_area() {
        // Dock wyjeżdża za prawą i dolną krawędź — pozycja dociśnięta do środka.
        assert_eq!(
            clamp_bounds_to_area(1900, 1000, 960, 132, AREA),
            (1920 - 960, 1080 - 132, 960, 132)
        );
        // Poza ekranem z lewej/góry — dociśnięty do (0,0).
        assert_eq!(
            clamp_bounds_to_area(-40, -10, 960, 132, AREA),
            (0, 0, 960, 132)
        );
        // Monitor przesunięty w prawo (drugi ekran) — clamp liczy się od `left`.
        let second: (i32, i32, u32, u32) = (1920, 0, 1280, 720);
        assert_eq!(
            clamp_bounds_to_area(0, 0, 480, 66, second),
            (1920, 0, 480, 66)
        );
    }

    #[test]
    fn self_heal_target_has_edge_orientation_and_fits_work_area() {
        // Cel samo-naprawy po obrocie bottom → left: rozmiar z orientacji
        // krawędzi, pozycja przycięta do obszaru roboczego monitora.
        let (x, y, w, h) = compute_snap_position(Edge::Left, 0.5, 2.0, (3000, -50), AREA, 0);
        let (x, y, w, h) = clamp_bounds_to_area(x, y, w, h, AREA);
        assert_eq!((w, h), (66 * 2, 480 * 2), "pionowa kapsuła po obrocie");
        assert!(x >= 0 && y >= 0, "lewy-górny róg w obszarze roboczym");
        assert!(
            x + w as i32 <= AREA.2 as i32 && y + h as i32 <= AREA.3 as i32,
            "dock nie może wystawać poza ekran"
        );
    }

    #[test]
    fn drag_keeps_dock_pinned_inside_snap_zone() {
        // Dock poziomy 480×66 przyklejony do dołu (y = 1080 - 66): drobna
        // delta w prawo nie odrywa go od krawędzi — pozycja bez zmian.
        let (edge, x, y, w, h) =
            compute_drag_target((720, 1014), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!(edge, Edge::Bottom);
        assert_eq!((x, y, w, h), (720, 1014, 480, 66));
    }

    #[test]
    fn drag_to_left_edge_rotates_to_vertical_capsule() {
        // Ten sam dock dojechał blisko lewej krawędzi → obrót na pion. Wzdłuż
        // krawędzi zostaje tam, gdzie jest kursor (400), a nie w środku (300).
        let (edge, x, y, w, h) =
            compute_drag_target((10, 400), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!(edge, Edge::Left);
        assert_eq!((w, h), (66, 480), "pionowa kapsuła po obrocie");
        assert_eq!(x, 0, "przyklejenie dotyka work_area");
        assert_eq!(y, 400, "pozycja wzdłuż krawędzi zostaje pod kursorem");
    }

    #[test]
    fn drag_edge_comes_from_cursor_not_window_body() {
        // Poziomy dock 480×66 przy dolnej krawędzi, bryła okna już 20 px od
        // prawej, ale kursor trzyma lewy koniec (offset chwytu 9 px), więc jest
        // ~490 px od prawej — krawędź NIE może się przełączyć na `Right`.
        let dock_x = 1920 - 480 - 20;
        let cursor = (dock_x + 9, 1040);
        assert_eq!(
            snapped_edge_at_cursor(
                cursor,
                AREA,
                1.0,
                9.0,
                implied_rect(cursor, 9.0, (480, 66), AREA),
                None,
                Edge::Bottom
            ),
            Edge::Bottom,
            "bryła okna nie decyduje o krawędzi"
        );

        // Kursor 20 px od prawej (i daleko od dołu) — przełącza na `Right`.
        assert_eq!(
            snapped_edge_at_cursor(
                (1900, 900),
                AREA,
                1.0,
                9.0,
                implied_rect((1900, 900), 9.0, (480, 66), AREA),
                None,
                Edge::Bottom
            ),
            Edge::Right
        );
    }

    #[test]
    fn drag_edge_hysteresis_holds_current_edge_until_cursor_leaves() {
        // Dock trzyma `Right`; uchwyt na prawym końcu (offset 480), więc prawa
        // krawędź kapsuły wypada pod kursorem: 45 px w głąb (dolna krawędź jest
        // bliżej, 20 px) — histereza nie pozwala wrócić na `Bottom`.
        assert_eq!(
            snapped_edge_at_cursor(
                (1920 - 45, 1060),
                AREA,
                1.0,
                480.0,
                implied_rect((1920 - 45, 1060), 480.0, (480, 66), AREA),
                None,
                Edge::Right
            ),
            Edge::Right
        );
        // 60 px od prawej — próg opuszczenia (52) przekroczony, wchodzi `Bottom`.
        assert_eq!(
            snapped_edge_at_cursor(
                (1920 - 60, 1060),
                AREA,
                1.0,
                480.0,
                implied_rect((1920 - 60, 1060), 480.0, (480, 66), AREA),
                None,
                Edge::Right
            ),
            Edge::Bottom
        );
    }

    #[test]
    fn drag_at_corner_holds_current_edge_and_picks_nearest_new_one() {
        // Narożnik lewy-górny: `Left` (30) i `Top` (10) oba w progu wejścia.
        // Trzymany `Top` mieści się w `DRAG_SNAP_LEAVE_PX` — zostaje, bez
        // migotania krawędzi w trakcie przeciągania.
        assert_eq!(
            snapped_edge_at_cursor(
                (30, 10),
                AREA,
                1.0,
                9.0,
                implied_rect((30, 10), 9.0, (480, 66), AREA),
                None,
                Edge::Top
            ),
            Edge::Top
        );
        // Ten sam narożnik, ale trzymany `Left` — też zostaje (histereza).
        assert_eq!(
            snapped_edge_at_cursor(
                (30, 10),
                AREA,
                1.0,
                9.0,
                implied_rect((30, 10), 9.0, (480, 66), AREA),
                None,
                Edge::Left
            ),
            Edge::Left
        );
        // Bez trzymanej krawędzi nowy wybór to najbliższa, nie pierwsza.
        assert_eq!(
            snapped_edge_at_cursor(
                (30, 10),
                AREA,
                1.0,
                9.0,
                implied_rect((30, 10), 9.0, (480, 66), AREA),
                None,
                Edge::Floating
            ),
            Edge::Top
        );
    }

    #[test]
    fn capsule_side_reaching_the_edge_snaps_before_the_cursor_arrives() {
        // Poziomy dock 960×132, uchwyt w środku (offset 480): kursor 200 px od
        // krawędzi, ale bok kapsuły już wystaje poza ekran (clamp do `area`) —
        // snap następuje bez dojeżdżania kursorem do samej krawędzi.
        assert_eq!(
            snapped_edge_at_cursor(
                (1920 - 200, 540),
                AREA,
                1.0,
                480.0,
                implied_rect((1920 - 200, 540), 480.0, (960, 132), AREA),
                None,
                Edge::Floating
            ),
            Edge::Right,
            "decyduje prawy bok kapsuły, nie kursor"
        );
    }

    #[test]
    fn capsule_end_snaps_on_every_side() {
        // Symetria: pionowa kapsuła 132×960 — końce przy górze i dole.
        for (cursor, expected) in [((960, 200), Edge::Top), ((960, 1080 - 200), Edge::Bottom)] {
            assert_eq!(
                snapped_edge_at_cursor(
                    cursor,
                    AREA,
                    1.0,
                    480.0,
                    implied_rect(cursor, 480.0, (132, 960), AREA),
                    None,
                    Edge::Floating
                ),
                expected,
                "kursor {cursor:?}: decyduje koniec kapsuły"
            );
        }
        // Pozioma kapsuła 960×132 — to samo w osi X (lewo/prawo).
        for (cursor, expected) in [((200, 540), Edge::Left), ((1920 - 200, 540), Edge::Right)] {
            assert_eq!(
                snapped_edge_at_cursor(
                    cursor,
                    AREA,
                    1.0,
                    480.0,
                    implied_rect(cursor, 480.0, (960, 132), AREA),
                    None,
                    Edge::Floating
                ),
                expected,
                "kursor {cursor:?}: decyduje koniec kapsuły"
            );
        }
    }

    #[test]
    fn capsule_far_from_edges_keeps_floating_and_hysteresis_window() {
        // Kursor i kapsuła daleko od wszystkich krawędzi → brak przyciągania.
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 540),
                AREA,
                1.0,
                240.0,
                implied_rect((960, 540), 240.0, (480, 66), AREA),
                None,
                Edge::Floating
            ),
            Edge::Floating,
            "środek ekranu: ani kursor, ani kapsuła nie są w strefie"
        );
        // Histereza bez zmian: trzymany `Bottom` (oś poprzeczna — tu rządzi
        // kursor) zostaje do `DRAG_SNAP_LEAVE_PX`...
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 1080 - 40),
                AREA,
                1.0,
                240.0,
                implied_rect((960, 1080 - 40), 240.0, (480, 66), AREA),
                None,
                Edge::Bottom
            ),
            Edge::Bottom,
            "40 px ≤ leave (52) — krawędź trzymana"
        );
        // ...a po przekroczeniu progu opuszczenia nic nie jest w zasięgu `enter`.
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 1080 - 60),
                AREA,
                1.0,
                240.0,
                implied_rect((960, 1080 - 60), 240.0, (480, 66), AREA),
                None,
                Edge::Bottom
            ),
            Edge::Floating,
            "60 px > leave, a kapsuła też daleko"
        );
    }

    #[test]
    fn capsule_latch_keeps_the_edge_after_rotation() {
        // Poziomy dock 516×59, uchwyt przy lewym końcu (offset 9): prawy bok
        // kapsuły jest już przy krawędzi, gdy kursor ma ~500 px do niej.
        let cursor = (1920 - 500, 520);
        let first = snapped_edge_at_cursor(
            cursor,
            AREA,
            1.0,
            9.0,
            implied_rect(cursor, 9.0, (516, 59), AREA),
            None,
            Edge::Floating,
        );
        assert_eq!(first, Edge::Right, "enter od boku kapsuły");

        // Kolejna klatka: kapsuła jest już pionowa (59×516), kursor nadal 500 px
        // od krawędzi — latch trzyma `Right`, nie ma powrotu do `Floating`.
        let hold = Some((first, cursor_edge_gap(cursor, AREA, first)));
        assert_eq!(
            snapped_edge_at_cursor(
                cursor,
                AREA,
                1.0,
                9.0,
                implied_rect(cursor, 9.0, (59, 516), AREA),
                hold,
                first
            ),
            Edge::Right,
            "obrót kapsuły nie zwalnia przyklejenia"
        );
        // Latch jest stanem, nie jednorazówką — trzyma też w kolejnych klatkach.
        assert_eq!(
            snapped_edge_at_cursor(
                cursor,
                AREA,
                1.0,
                9.0,
                implied_rect(cursor, 9.0, (59, 516), AREA),
                hold,
                Edge::Right
            ),
            Edge::Right
        );
    }

    #[test]
    fn capsule_latch_releases_only_after_cursor_leaves_the_anchor() {
        let cursor = (1920 - 500, 520);
        let hold = Some((Edge::Right, cursor_edge_gap(cursor, AREA, Edge::Right)));
        // Cofnięcie o 40 px: nadal w oknie latcha (500 + leave 52).
        assert_eq!(
            snapped_edge_at_cursor(
                (cursor.0 - 40, cursor.1),
                AREA,
                1.0,
                9.0,
                implied_rect((cursor.0 - 40, cursor.1), 9.0, (59, 516), AREA),
                hold,
                Edge::Right
            ),
            Edge::Right,
            "540 ≤ 500 + leave (52)"
        );
        // 60 px za punkt przyciągnięcia: próg zwolnienia przekroczony.
        assert_eq!(
            snapped_edge_at_cursor(
                (cursor.0 - 60, cursor.1),
                AREA,
                1.0,
                9.0,
                implied_rect((cursor.0 - 60, cursor.1), 9.0, (59, 516), AREA),
                hold,
                Edge::Right
            ),
            Edge::Floating,
            "560 > 552 — latch zwolniony"
        );
    }

    #[test]
    fn capsule_latch_holds_left_after_rotation_symmetrically_to_right() {
        // Krok 5 z żywej aplikacji: pozioma kapsuła 516×59 dojeżdża lewym bokiem
        // do `left = 0`; dock obraca się na `Left`, a kursor jest 53 px od brzegu.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let cursor = (53, 520);
        let grip = 30.0; // uchwyt ~30 px od lewego końca kapsuły

        let first = snapped_edge_at_cursor(
            cursor,
            area,
            1.0,
            grip,
            implied_rect(cursor, grip, (516, 59), area),
            None,
            Edge::Floating,
        );
        assert_eq!(first, Edge::Left, "lewy bok kapsuły w strefie wejścia");

        // Kolejna klatka: kapsuła jest już pionowa (59×516) — `capsule_edge_gaps`
        // nie mierzy już jej końców, więc krawędź trzyma wyłącznie latch.
        let hold = next_hold(first, Edge::Floating, None, Some(cursor), area);
        assert_eq!(
            snapped_edge_at_cursor(
                cursor,
                area,
                1.0,
                grip,
                implied_rect(cursor, grip, (59, 516), area),
                hold,
                first
            ),
            Edge::Left,
            "obrót kapsuły nie zwalnia przyklejenia"
        );
        assert_eq!(
            snapped_edge_at_cursor(
                cursor,
                area,
                1.0,
                grip,
                implied_rect(cursor, grip, (59, 516), area),
                hold,
                Edge::Left
            ),
            Edge::Left,
            "latch trzyma też w kolejnych klatkach"
        );

        // Symetria: ten sam gest w prawo (uchwyt 486 px od lewego końca, więc
        // prawy bok kapsuły dojeżdża pierwszy) trzyma `Right` tak samo.
        let right_cursor = (1920 - 53, 520);
        let right_first = snapped_edge_at_cursor(
            right_cursor,
            area,
            1.0,
            486.0,
            implied_rect(right_cursor, 486.0, (516, 59), area),
            None,
            Edge::Floating,
        );
        assert_eq!(right_first, Edge::Right);
        let right_hold = next_hold(right_first, Edge::Floating, None, Some(right_cursor), area);
        assert_eq!(
            snapped_edge_at_cursor(
                right_cursor,
                area,
                1.0,
                486.0,
                implied_rect(right_cursor, 486.0, (59, 516), area),
                right_hold,
                right_first
            ),
            Edge::Right
        );
    }

    #[test]
    fn latch_anchor_floors_at_enter_after_touching_the_edge() {
        // Pomiar z żywej aplikacji: kursor doszedł do samej lewej krawędzi
        // (kotwica latcha = 0), dock obrócił się na `Left`, a potem kursor cofnął
        // się do 53 px. Bez dolnej granicy kotwicy `Left` puszczał (`Floating`),
        // gdy `Right` trzymał — bo tam kotwicą był bok kapsuły setki px dalej.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let grip = 30.0;

        let at_edge = (0, 520);
        let first = snapped_edge_at_cursor(
            at_edge,
            area,
            1.0,
            grip,
            implied_rect(at_edge, grip, (516, 59), area),
            None,
            Edge::Floating,
        );
        assert_eq!(first, Edge::Left);
        let hold = next_hold(first, Edge::Floating, None, Some(at_edge), area);
        assert_eq!(hold, Some((Edge::Left, 0)), "kotwica na samym brzegu");

        let back = (53, 520);
        assert_eq!(
            snapped_edge_at_cursor(
                back,
                area,
                1.0,
                grip,
                implied_rect(back, grip, (59, 516), area),
                hold,
                Edge::Left
            ),
            Edge::Left,
            "kotwica 0 + leave (52) nie może zwalniać krawędzi po 53 px"
        );
        // Dopiero `enter` (32) + `leave` (52) od brzegu zwalnia krawędź.
        assert_eq!(
            snapped_edge_at_cursor(
                (85, 520),
                area,
                1.0,
                grip,
                implied_rect((85, 520), grip, (59, 516), area),
                hold,
                Edge::Left
            ),
            Edge::Floating
        );
    }

    #[test]
    fn drag_frame_sequence_pins_left_edge_and_keeps_it() {
        // Sekwencja klatek `dock_drag_delta` bez okna (`drag_frame_geometry`):
        // poziomy dock 480×66 (na żywo 516×59), kursor na x = 53 → `Left` i okno
        // na `x = 0`. Kolejne klatki z małą deltą nie mogą wrócić na tor wirtualny
        // (objaw z żywej aplikacji: x = 19 px od brzegu przez cały gest).
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let (scale, sf) = (0.5_f32, 1.0_f64);

        let mut frame = DragFrame {
            pos: (20.0, 487.0),
            grip: 30.0,
            grab_cross: 33.0,
            edge: Edge::Floating,
            hold: None,
            rect: (20, 487, 480, 66),
        };

        // Klatka 1: kursor i lewy bok kapsuły w strefie wejścia → snap i obrót.
        let (next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            sf,
            Some((53, 520)),
            scale,
            area,
            &[area],
            0,
        );
        assert_eq!(geom.0, Edge::Left, "snap na lewą krawędź");
        assert_eq!(
            (geom.1, geom.3, geom.4),
            (0, 66, 480),
            "pionowa kapsuła na x = 0"
        );
        frame = next;
        assert_eq!(
            frame.pos,
            (0.0, geom.2 as f64),
            "baza wirtualna przestawiona w obu osiach"
        );

        // Klatki 2-3: drobne delty — krawędź i pozycja stają, bez teleportu.
        for (delta, cursor) in [((2.0, 1.0), (55, 521)), ((2.0, 0.0), (57, 521))] {
            let (next, geom) =
                drag_frame_geometry(&frame, delta, sf, Some(cursor), scale, area, &[area], 0);
            assert_eq!(geom.0, Edge::Left, "krawędź utrzymana do końca gestu");
            assert_eq!(geom.1, 0, "okno zostaje na x = 0 (kursor {cursor:?})");
            frame = next;
        }
    }

    #[test]
    fn drag_frame_sequence_pins_right_edge_and_keeps_it() {
        // Lustro lewej: poziomy 480×66 dojeżdża prawym bokiem do 1920, gdy kursor
        // jest jeszcze 53 px od brzegu (uchwyt przy prawym końcu kapsuły).
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let (scale, sf) = (0.5_f32, 1.0_f64);

        let mut frame = DragFrame {
            pos: (1400.0, 487.0),
            grip: 450.0,
            grab_cross: 33.0,
            edge: Edge::Floating,
            hold: None,
            rect: (1400, 487, 480, 66),
        };

        let (next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            sf,
            Some((1867, 520)),
            scale,
            area,
            &[area],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "snap od prawego boku kapsuły");
        assert_eq!(
            (geom.1, geom.3, geom.4),
            (1920 - 66, 66, 480),
            "pionowa kapsuła doklejona do prawej"
        );
        frame = next;

        for (delta, cursor) in [((-3.0, 0.0), (1864, 520)), ((-3.0, 0.0), (1861, 520))] {
            let (next, geom) =
                drag_frame_geometry(&frame, delta, sf, Some(cursor), scale, area, &[area], 0);
            assert_eq!(geom.0, Edge::Right, "krawędź utrzymana (kursor {cursor:?})");
            assert_eq!(geom.1, 1920 - 66, "okno zostaje przy prawej krawędzi");
            frame = next;
        }
    }

    #[test]
    fn drag_frame_sequence_pins_bottom_edge_and_keeps_it() {
        // Oś pionowa: pionowa kapsuła 66×480 dojeżdża do dołu → pozioma 480×66
        // doklejona do `y = 974`, kursor 53 px nad nią.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let (scale, sf) = (0.5_f32, 1.0_f64);

        let mut frame = DragFrame {
            pos: (700.0, 300.0),
            grip: 30.0,
            grab_cross: 30.0,
            edge: Edge::Floating,
            hold: None,
            rect: (700, 300, 66, 480),
        };

        let (next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            sf,
            Some((730, 987)),
            scale,
            area,
            &[area],
            0,
        );
        assert_eq!(geom.0, Edge::Bottom, "snap na dolną krawędź");
        assert_eq!(
            (geom.1, geom.2, geom.3, geom.4),
            (700, 1040 - 66, 480, 66),
            "pozioma kapsuła przyklejona do dołu, w miejscu kursora"
        );
        frame = next;

        for (delta, cursor) in [((0.0, 2.0), (730, 989)), ((0.0, 2.0), (730, 990))] {
            let (_next, geom) =
                drag_frame_geometry(&frame, delta, sf, Some(cursor), scale, area, &[area], 0);
            assert_eq!(
                geom.0,
                Edge::Bottom,
                "krawędź utrzymana (kursor {cursor:?})"
            );
            assert_eq!(geom.2, 1040 - 66, "okno zostaje przy dolnej krawędzi");
        }
    }

    #[test]
    fn drag_frame_floating_keeps_the_snapped_orientation() {
        // Przy `Floating` rozmiar musi pochodzić z ostatniej (przyklejonej)
        // orientacji, nie z odczytu `outer_size`: pionowa kapsuła 66×480 po
        // zwolnieniu latcha jedzie dalej jako pionowa, a clamp liczy się dla niej.
        // Pozycja w klatce oderwania idzie z kursora i obu offsetów (x = kursor −
        // `grab_cross`, y = kursor − `grip`) i od razu trafia do bazy wirtualnej.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1040);
        let frame = DragFrame {
            pos: (0.0, 230.0),
            grip: 70.0,
            grab_cross: 16.0,
            edge: Edge::Left,
            hold: Some((Edge::Left, 45)),
            rect: (0, 230, 66, 480),
        };

        let (next, geom) = drag_frame_geometry(
            &frame,
            (200.0, 0.0),
            1.0,
            Some((300, 300)),
            0.5,
            area,
            &[area],
            0,
        );
        assert_eq!(
            geom.0,
            Edge::Floating,
            "kursor 300 px od brzegu zwalnia latch"
        );
        assert_eq!((geom.3, geom.4), (66, 480), "orientacja zostaje pionowa");
        assert_eq!(
            (geom.1, geom.2),
            (300 - 16, 300 - 70),
            "pozycja z kursora i obu offsetów, nie z bazy przy krawędzi"
        );
        assert_eq!(
            next.pos,
            (284.0, 230.0),
            "klatka oderwania też synchronizuje bazę z geometrią"
        );
    }

    #[test]
    fn drag_detach_from_bottom_follows_the_cursor() {
        // DCK-42/43: dock przyklejony do dołu, kursor odjeżdża w górę o 50 px
        // w latchu (pasmo `leave` = 52), a szósta klatka zwalnia krawędź.
        // Droga przebyta w latchu nie może przepaść: przy `Floating` pozycja to
        // `(kursor.x − grip, kursor.y − grab_cross)` i to samo ląduje w bazie
        // wirtualnej, więc kolejna klatka nie wraca pod krawędź.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let mut frame = DragFrame {
            pos: (423.0, 980.0),
            grip: 30.0,
            grab_cross: 33.0,
            edge: Edge::Bottom,
            hold: Some((Edge::Bottom, 33)),
            rect: (423, 980, 1074, 66),
        };
        let mut cursor = (453, 1013);

        // Klatki 1-5: kursor 10 px wyżej za każdą deltą, latch trzyma `Bottom`.
        for step in 1..=5 {
            cursor.1 += -10;
            let (next, geom) = drag_frame_geometry(
                &frame,
                (0.0, -10.0),
                1.0,
                Some(cursor),
                0.5,
                area,
                &[area],
                0,
            );
            assert_eq!(geom.0, Edge::Bottom, "klatka {step}: latch trzyma do 50 px");
            assert_eq!(geom.1, 423, "klatka {step}: x = kursor.x − grip");
            assert_eq!(geom.2, 1046 - geom.4 as i32, "klatka {step}: dół na krawędzi");
            frame = next;
        }

        // Klatka 6: 62 px od punktu przyciągnięcia (> 52) → oderwanie.
        cursor.1 += -12;
        let (next, geom) = drag_frame_geometry(
            &frame,
            (0.0, -12.0),
            1.0,
            Some(cursor),
            0.5,
            area,
            &[area],
            0,
        );
        assert_eq!(geom.0, Edge::Floating, "62 px za pasmem latcha — odklejenie");
        assert_eq!(geom.1, 423, "oś wzdłużna pod kursorem");
        assert_eq!(
            geom.2, 918,
            "y = kursor.y (951) − grab_cross (33), cała droga latcha zachowana"
        );
        assert_eq!(
            next.pos,
            (423.0, 918.0),
            "baza wirtualna idzie za geometrią oderwania"
        );

        // Klatka kontrolna: dalej `Floating` liczy od bazy, bez skoku w tył.
        let (_, geom) = drag_frame_geometry(
            &next,
            (0.0, -10.0),
            1.0,
            Some((cursor.0, cursor.1 - 10)),
            0.5,
            area,
            &[area],
            0,
        );
        assert_eq!((geom.0, geom.1, geom.2), (Edge::Floating, 423, 908));
    }

    #[test]
    fn drag_detach_from_right_keeps_the_along_axis() {
        // Lustro osi pionowej: pionowa kapsuła przy prawej krawędzi, kursor
        // odjeżdża w lewo o 50 px w latchu, potem o 12 px. Punkt chwytu na osi
        // wzdłużnej (`y = kursor.y − grip`) i poprzecznej (`x = kursor.x −
        // grab_cross`) ma zostać pod kursorem także po oderwaniu.
        let area: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let mut frame = DragFrame {
            pos: (1854.0, 300.0),
            grip: 200.0,
            grab_cross: 16.0,
            edge: Edge::Right,
            hold: Some((Edge::Right, 50)),
            rect: (1854, 300, 66, 480),
        };
        let mut cursor = (1870, 500);

        for step in 1..=5 {
            cursor.0 += -10;
            let (next, geom) = drag_frame_geometry(
                &frame,
                (-10.0, 0.0),
                1.0,
                Some(cursor),
                0.5,
                area,
                &[area],
                0,
            );
            assert_eq!(geom.0, Edge::Right, "klatka {step}: latch trzyma do 50 px");
            assert_eq!(
                geom.2, 300,
                "klatka {step}: oś wzdłużna = kursor.y − grip"
            );
            frame = next;
        }

        cursor.0 += -12;
        let (next, geom) = drag_frame_geometry(
            &frame,
            (-12.0, 0.0),
            1.0,
            Some(cursor),
            0.5,
            area,
            &[area],
            0,
        );
        assert_eq!(geom.0, Edge::Floating, "62 px od krawędzi — odklejenie");
        assert_eq!(
            geom.1, 1792,
            "x = kursor.x (1808) − grab_cross (16), bez straty drogi"
        );
        assert_eq!(geom.2, 300, "oś wzdłużna zostaje pod kursorem");
        assert_eq!(next.pos, (1792.0, 300.0));
    }

    #[test]
    fn session_grip_offsets_come_from_the_pointer_down_point() {
        // Pierwsza delta sesji niesie ruch od `pointerdown`, którego latch nie
        // pokazał na oknie (krok 4 px w żywym teście: top 920 zamiast 900).
        // Kursor (453, 993) po kroku −20 w Y to chwyt z punktu (453, 1013).
        assert_eq!(
            session_grip_offsets((453, 993), (0.0, -20.0), 1.0, (423, 980), (1074, 66)),
            (30.0, 33.0),
            "poziomo: x − origin.x, poprzeczna z punktu `pointerdown` (nie 13)"
        );
        // Pion: krok −20 w X, chwyt z (1870, 500) — grip po Y, cross po X.
        assert_eq!(
            session_grip_offsets((1850, 500), (-20.0, 0.0), 1.0, (1854, 300), (66, 480)),
            (200.0, 16.0)
        );
        // Bez ruchu (delta 0) offsety liczą się wprost z kursora — jak dotąd.
        assert_eq!(
            session_grip_offsets((453, 1013), (0.0, 0.0), 1.0, (423, 980), (1074, 66)),
            (30.0, 33.0)
        );
    }

    /// Bryła okna musi mieścić się w `area`; `pad` to jedyny dopuszczony
    /// przezroczysty zapas kapsuły (oś długa `top`/`bottom`).
    fn assert_inside(rect: (i32, i32, u32, u32), area: (i32, i32, u32, u32), pad: i32) {
        let (x, y, w, h) = rect;
        let (left, top, area_w, area_h) = area;
        assert!(x >= left - pad, "lewa krawędź {x} poza `area`");
        assert!(
            x + w as i32 <= left + area_w as i32 + pad,
            "prawa krawędź {} poza `area`",
            x + w as i32
        );
        assert!(y >= top, "górna krawędź {y} poza `area`");
        assert!(
            y + h as i32 <= top + area_h as i32,
            "dolna krawędź {} poza `area`",
            y + h as i32
        );
    }

    #[test]
    fn drag_frame_cannot_leave_the_area_to_the_right_or_bottom() {
        // Twardy clamp wspólny dla wszystkich ścieżek `drag_frame_geometry`:
        // delta 5000 px i kursor poza ekranem kończą się na ostatniej pozycji,
        // w której okno się jeszcze mieści (pion, poziom, `Floating`, brak
        // kursora, krawędź dociskana).
        let scale = 0.5_f32;
        let pad = capsule_pad_long(scale, 1.0);
        let cases = [
            (Edge::Floating, (340, 250, 59, 516), Some((5000, 5000)), 0),
            (Edge::Floating, (340, 250, 516, 59), Some((5000, 5000)), 0),
            (Edge::Floating, (340, 250, 59, 516), None, 0),
            (Edge::Bottom, (700, 924, 516, 59), Some((5000, 5000)), pad),
            (Edge::Right, (1861, 250, 59, 516), Some((1900, 900)), 0),
        ];

        for (edge, rect, cursor, _allowed_pad) in cases {
            let frame = DragFrame {
                pos: (rect.0 as f64, rect.1 as f64),
                grip: 30.0,
                grab_cross: 30.0,
                edge,
                hold: None,
                rect,
            };
            for delta in [(5000.0, 5000.0), (-5000.0, -5000.0)] {
                let (_next, geom) =
                    drag_frame_geometry(&frame, delta, 1.0, cursor, scale, AREA, &[AREA], 0);
                // Zapas na osi długiej wolno mieć tylko kapsule poziomej
                // dociskanej do `top`/`bottom` — okno jest tam przezroczyste.
                let allowed = match geom.0 {
                    Edge::Top | Edge::Bottom => pad,
                    _ => 0,
                };
                assert_inside((geom.1, geom.2, geom.3, geom.4), AREA, allowed);
            }
        }
    }

    #[test]
    fn rightward_drag_on_one_monitor_never_picks_the_left_edge() {
        // Zdrowy przypadek z żywej aplikacji: pionowy dock 59×516 @ x = 340,
        // ciągły ruch w prawo 1680 px. `Left` nie może wypaść w żadnej klatce,
        // a bryła zawsze mieści się w `area`.
        let mut frame = DragFrame {
            pos: (340.0, 250.0),
            grip: 30.0,
            grab_cross: 50.0,
            edge: Edge::Floating,
            hold: None,
            rect: (340, 250, 59, 516),
        };
        let mut cursor_x = 370;
        for step in 1..=14 {
            cursor_x += 120;
            let (next, geom) = drag_frame_geometry(
                &frame,
                (120.0, 0.0),
                1.0,
                Some((cursor_x, 300)),
                0.5,
                AREA,
                &[AREA],
                0,
            );
            assert_ne!(
                geom.0,
                Edge::Left,
                "klatka {step} (kursor {cursor_x}): ruch w prawo nie może dać `Left`"
            );
            assert_inside((geom.1, geom.2, geom.3, geom.4), AREA, 0);
            frame = next;
        }
    }

    #[test]
    fn rightward_drag_ignores_the_next_monitors_left_edge() {
        // Monitor 2 zaczyna się na x = 1920. Kursor przechodzi granicę wcześniej
        // niż okno: dock stoi jeszcze na monitorze 1 (x = 1861, prawy bok 1920),
        // a kursor jest już na 1930. `Left` monitora 2 leży wtedy 10 px od
        // kursora i wygrywał — dock przeskakiwał o własną szerokość na x = 1920
        // z `edge: "left"` (pomiar z żywej aplikacji).
        let second: (i32, i32, u32, u32) = (1920, 1, 1920, 1046);
        let frame = DragFrame {
            pos: (1861.0, 250.0),
            grip: 30.0,
            grab_cross: 30.0,
            edge: Edge::Right,
            hold: Some((Edge::Right, 20)),
            rect: (1861, 250, 59, 516),
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((1930, 300)),
            0.5,
            second,
            &[second],
            0,
        );
        assert_ne!(
            geom.0,
            Edge::Left,
            "dock na monitorze 1 nie łapie `Left` monitora 2"
        );
        assert_eq!(
            geom.0,
            Edge::Floating,
            "brak wspólnego obszaru → bez przyciągania"
        );
    }

    #[test]
    fn pick_area_prefers_the_window_body_over_the_cursor() {
        // Dwa monitory w jednym układzie: M1 0..1920, M2 1920..3840. Pionowy
        // dock stoi na M1 (1474..1533), kursor jest już na M2 (1933): wybór
        // `area` musi iść za bryłą okna, bo inaczej `Left` M2 przyciąga okno na
        // `x = 1920` (pomiar z żywej aplikacji).
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let rect: (i32, i32, u32, u32) = (1474, 250, 59, 516);

        assert_eq!(
            pick_area(rect, Some((1933, 300)), &[m1, m2]),
            Some(m1),
            "bryła na M1 wygrywa z kursorem na M2"
        );

        // Snap liczony na wybranym `area` (M1) dociąga dock do prawej krawędzi
        // M1, czyli `x = 1920 − w`, a nie do lewej krawędzi M2 (`x = 1920`).
        let frame = DragFrame {
            pos: (1474.0, 250.0),
            grip: 30.0,
            grab_cross: 30.0,
            edge: Edge::Floating,
            hold: None,
            rect,
        };
        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((1933, 280)),
            0.5,
            m1,
            &[m1],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "krawędź z monitora bryły, nie kursora");
        assert_eq!(
            (geom.1, geom.3),
            (1920 - 66, 66),
            "pionowa kapsuła doklejona do prawej krawędzi M1"
        );
    }

    #[test]
    fn pick_area_follows_the_body_when_it_moves_to_the_second_monitor() {
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let rect: (i32, i32, u32, u32) = (2000, 250, 59, 516);

        assert_eq!(
            pick_area(rect, Some((2030, 300)), &[m1, m2]),
            Some(m2),
            "bryła i kursor na M2 → M2"
        );

        // Fallback: bryła poza oboma `area` (np. szczelina między ekranami
        // o różnej wysokości) — decyduje kursor, a bez kursora nic nie wybieramy.
        let gap: (i32, i32, u32, u32) = (1474, 2000, 59, 516);
        assert_eq!(pick_area(gap, Some((2030, 300)), &[m1, m2]), Some(m2));
        assert_eq!(pick_area(gap, None, &[m1, m2]), None);
    }

    #[test]
    fn floating_dock_can_cross_to_the_second_monitor() {
        // Pływający dock 480×66 stoi na M1 (x = 1000), kursor jedzie w prawo
        // o 1200 px. Clamp nie może przyciąć bryły do prawej krawędzi M1
        // (x = 1440), bo dock ma przejechać na M2 (1920..3840).
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let frame = DragFrame {
            pos: (1000.0, 300.0),
            grip: 240.0,
            grab_cross: 33.0,
            edge: Edge::Floating,
            hold: None,
            rect: (1000, 300, 480, 66),
        };

        let (next, geom) = drag_frame_geometry(
            &frame,
            (1200.0, 0.0),
            1.0,
            Some((2440, 333)),
            0.5,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Floating, "środek biurka → bez przyciągania");
        assert_eq!(geom.1, 2200, "x = baza wirtualna, bez cięcia do 1920");
        assert!(geom.1 > 1920, "dock wyjechał na M2 (x = {})", geom.1);
        assert_eq!((geom.2, geom.3, geom.4), (300, 480, 66));
        assert_eq!(
            next.pos,
            (2200.0, 300.0),
            "przy `Floating` baza wirtualna jedzie dalej"
        );
        // Bryła musi zostać na wirtualnym biurku (M1 + M2).
        assert_inside((geom.1, geom.2, geom.3, geom.4), (0, 0, 3840, 1046), 0);
    }

    #[test]
    fn snapping_right_on_the_second_monitor_uses_its_own_edge() {
        // Bryła (i kursor) na M2: snap w prawo liczy się od 3840, a nie od
        // prawej krawędzi M1 (1920). Pionowa kapsuła 66×480 → x = 3840 − 66.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let frame = DragFrame {
            pos: (2000.0, 250.0),
            grip: 240.0,
            grab_cross: 33.0,
            edge: Edge::Floating,
            hold: None,
            rect: (2000, 250, 480, 66),
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((3800, 283)),
            0.5,
            m2,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "prawa krawędź monitora bryły");
        assert_eq!((geom.1, geom.3), (3840 - 66, 66));
        // Oś wzdłużna pionowej kapsuły to Y: `kursor.y − offset chwytu`.
        assert_eq!(geom.2, 283 - 240, "oś wzdłużna z kursora i chwytu");
    }

    #[test]
    fn right_drag_pins_to_first_monitors_right_edge() {
        // Regresja z żywej aplikacji: M1 0..1920, M2 1920..3840, pionowy dock
        // 59 px na M1. Wspólna granica M1/M2 (1920) musi przyciągać tak samo jak
        // każda inna krawędź monitora bryły okna (`pick_area`), a nie być
        // wyłączona jako „wewnętrzna”. Kursor 1900 → kotwica z prawej krawędzi.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let frame = DragFrame {
            pos: (1740.0, 250.0),
            grip: 30.0,
            grab_cross: 50.0,
            edge: Edge::Floating,
            hold: None,
            rect: (1740, 250, 59, 432),
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((1900, 300)),
            0.45,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(
            geom.0,
            Edge::Right,
            "wspólna granica M1/M2 jest zwykłą prawą krawędzią M1"
        );
        assert_eq!(geom.3, 59, "pionowa kapsuła 59 px");
        assert_eq!(geom.1, 1920 - geom.3 as i32, "x = 1920 − w");
    }

    #[test]
    fn continuing_past_the_edge_carries_the_dock_to_the_next_monitor() {
        // Ten sam dock, trzy klatki gestu w prawo. Po przyklejeniu do 1920 latch
        // trzyma `Right` także wtedy, gdy kursor jest już na M2 (2000) — dopiero
        // wyjazd za krawędź o więcej niż pasmo latcha (`DRAG_SNAP_LEAVE_PX`,
        // z podłogą `DRAG_SNAP_ENTER_PX` na kotwicy) puszcza krawędź: dock
        // odkleja się i jedzie dalej (2100 → `Floating`, x > 1920), aż `pick_area`
        // przeskoczy na M2.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let mut frame = DragFrame {
            pos: (1740.0, 250.0),
            grip: 30.0,
            grab_cross: 39.0,
            edge: Edge::Floating,
            hold: None,
            rect: (1740, 250, 59, 432),
        };

        let (next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((1900, 300)),
            0.45,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "kursor 1900: snap do prawej M1");
        assert_eq!((geom.1, geom.3), (1920 - 59, 59));
        frame = next;

        let (next, geom) = drag_frame_geometry(
            &frame,
            (100.0, 0.0),
            1.0,
            Some((2000, 300)),
            0.45,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "kursor 2000: latch nadal trzyma");
        assert_eq!((geom.1, geom.3), (1920 - 59, 59), "okno zostaje na 1861");
        frame = next;

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (100.0, 0.0),
            1.0,
            Some((2100, 300)),
            0.45,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(
            geom.0,
            Edge::Floating,
            "kursor 2100: > pasmo latcha za krawędzią — odklejenie"
        );
        assert!(
            geom.1 > 1920,
            "dock jedzie na M2 (x = {}), nie zostaje na 1861",
            geom.1
        );
    }

    #[test]
    fn snapping_to_the_second_monitors_edges_still_works() {
        // Po przejeździe na M2 przyciąga krawędź tego monitora (3840), nie 1920.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let frame = DragFrame {
            pos: (3240.0, 250.0),
            grip: 240.0,
            grab_cross: 33.0,
            edge: Edge::Floating,
            hold: None,
            rect: (3240, 250, 480, 66),
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((3800, 283)),
            0.5,
            m2,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Right, "prawa krawędź M2");
        assert_eq!(geom.1 + geom.3 as i32, 3840, "x = 3840 − w");
    }

    #[test]
    fn left_edge_of_first_monitor_still_snaps() {
        // Lewa krawędź M1 leży na zewnętrznym obrysie biurka — zachowanie bez
        // zmian: kursor 10 px od niej przyciąga pionową kapsułę na x = 0.
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let frame = DragFrame {
            pos: (100.0, 250.0),
            grip: 30.0,
            grab_cross: 50.0,
            edge: Edge::Floating,
            hold: None,
            rect: (100, 250, 59, 432),
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((10, 300)),
            0.45,
            m1,
            &[m1, m2],
            0,
        );
        assert_eq!(geom.0, Edge::Left);
        assert_eq!(geom.1, 0, "x = 0");
    }

    #[test]
    fn body_on_first_monitor_never_grabs_second_monitors_left_edge() {
        // Ten sam przypadek co w teście pojedynczego `area`, ale z pełną listą
        // monitorów: biurko jest teraz 3840 szerokie, więc clamp nie jest jedyną
        // linią obrony — o krawędzi musi dalej decydować `pick_area` (bryła na
        // M1 → `Left` M2 leży tuż za kursorem i nie może przyciągnąć okna).
        // Dock zostaje na trzymanej prawej krawędzi M1; za nią pojedzie dopiero
        // „carry-through” (`DRAG_SNAP_LEAVE_PX` za krawędzią).
        let m1: (i32, i32, u32, u32) = (0, 0, 1920, 1046);
        let m2: (i32, i32, u32, u32) = (1920, 0, 1920, 1046);
        let rect: (i32, i32, u32, u32) = (1861, 250, 59, 516);
        let frame = DragFrame {
            pos: (1861.0, 250.0),
            grip: 30.0,
            grab_cross: 30.0,
            edge: Edge::Right,
            hold: Some((Edge::Right, 20)),
            rect,
        };

        let (_next, geom) = drag_frame_geometry(
            &frame,
            (0.0, 0.0),
            1.0,
            Some((1930, 300)),
            0.5,
            m1,
            &[m1, m2],
            0,
        );
        assert_ne!(geom.0, Edge::Left, "dock na M1 nie łapie `Left` M2");
        assert_eq!(
            geom.0,
            Edge::Right,
            "latch trzyma prawą krawędź M1, nie lewą M2"
        );
    }

    #[test]
    fn capsule_pressed_to_the_edge_snaps_without_the_cursor() {
        // Dock dociśnięty clampem do `work_area` (`rect` na krawędzi), kursor
        // o szerokość kapsuły dalej — sam kursor nigdy nie dojedzie do progu
        // `enter` (32 px), więc musi decydować długi bok bryły.
        assert_eq!(
            snapped_edge_at_cursor(
                (45, 520),
                AREA,
                1.0,
                30.0,
                (0, 300, 66, 480),
                None,
                Edge::Floating
            ),
            Edge::Left,
            "pionowa kapsuła dociśnięta do lewej, kursor 45 px od brzegu"
        );
        assert_eq!(
            snapped_edge_at_cursor(
                (1920 - 45, 520),
                AREA,
                1.0,
                30.0,
                (1920 - 66, 300, 66, 480),
                None,
                Edge::Floating
            ),
            Edge::Right,
            "lustro przy prawej krawędzi"
        );
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 1080 - 45),
                AREA,
                1.0,
                30.0,
                (700, 1080 - 66, 480, 66),
                None,
                Edge::Floating
            ),
            Edge::Bottom,
            "pozioma kapsuła dociśnięta do dołu"
        );
        // Ta sama kapsuła 20 px od brzegu to nie snap — bryła przy ścianie nie
        // decyduje o krawędzi, gdy kursor jest daleko.
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 1080 - 45),
                AREA,
                1.0,
                240.0,
                (700, 1080 - 66 - 20, 480, 66),
                None,
                Edge::Floating
            ),
            Edge::Floating,
            "bryła 20 px od krawędzi nie wystarcza"
        );
    }

    #[test]
    fn latch_does_not_leak_into_a_new_session() {
        // Nowa sesja = `hold: None`: kursor i kapsuła daleko → `Floating`.
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 520),
                AREA,
                1.0,
                9.0,
                implied_rect((960, 520), 9.0, (516, 59), AREA),
                None,
                Edge::Floating
            ),
            Edge::Floating,
            "brak latcha i wszystko daleko — brak przyciągania"
        );
        // Stary latch nie działa, gdy `current` jest `Floating` (świeża sesja po
        // zwolnieniu) — kursor decyduje od nowa.
        let stale = Some((Edge::Right, 500));
        assert_eq!(
            snapped_edge_at_cursor(
                (960, 520),
                AREA,
                1.0,
                9.0,
                implied_rect((960, 520), 9.0, (516, 59), AREA),
                stale,
                Edge::Floating
            ),
            Edge::Floating,
            "latch nie wskrzesza krawędzi bez `current`"
        );

        // `next_hold`: punkt przyciągnięcia zapisany przy wejściu, zachowany przy
        // tej samej krawędzi, czyszczony przy powrocie do `Floating`.
        let anchor = (1920 - 500, 520);
        assert_eq!(
            next_hold(Edge::Right, Edge::Floating, None, Some(anchor), AREA),
            Some((Edge::Right, 500))
        );
        assert_eq!(
            next_hold(
                Edge::Right,
                Edge::Right,
                Some((Edge::Right, 500)),
                Some((anchor.0 - 60, anchor.1)),
                AREA
            ),
            Some((Edge::Right, 500)),
            "latch nie przesuwa się przy trzymaniu krawędzi"
        );
        assert_eq!(
            next_hold(
                Edge::Floating,
                Edge::Right,
                Some((Edge::Right, 500)),
                Some(anchor),
                AREA
            ),
            None,
            "powrót do `Floating` czyści latch"
        );
    }

    #[test]
    fn drag_orientation_change_keeps_dock_under_cursor() {
        // Poziomy 480×66 przy dole, kursor 20 px od prawej: obrót na `Right`.
        // Oś wzdłużna nowej kapsuły to Y — dock ma stanąć tak, żeby ten sam
        // punkt uchwytu był pod kursorem (y = kursor.y − offset), bez skoku.
        for grip in [9.0_f64, 28.0] {
            let cursor = (1900, 500);
            let (edge, x, y, w, h, grip_after, _) = snapped_drag_geometry(
                cursor,
                grip,
                33.0,
                None,
                Edge::Bottom,
                (1900 - grip as i32, 1080 - 66, 480, 66),
                0.5,
                1.0,
                AREA,
                0,
            )
            .expect("kursor 20 px od prawej krawędzi jest w strefie przyciągania");

            assert_eq!(edge, Edge::Right);
            assert_eq!((w, h), (66, 480), "pionowa kapsuła po obrocie");
            assert_eq!(x, 1920 - 66, "oś poprzeczna przyklejona do krawędzi");
            assert!(
                (grip_after - grip).abs() <= 40.0,
                "offset chwytu nie może się rozjechać przy obrocie ({grip_after} vs {grip})"
            );
            let offset_after = (cursor.1 - y) as f64;
            assert!(
                (offset_after - grip).abs() <= 40.0,
                "dock ma zostać pod kursorem: offset {offset_after} vs zapamiętany {grip}"
            );
        }
    }

    #[test]
    fn drag_edge_ignores_clamped_window_body_near_screen_edge() {
        // Dock `Bottom` 464×59 na work area 1920×1046, uchwyt 9 px od lewej,
        // kursor (1450, 1040) — 6 px od dolnej krawędzi. Wyliczone x to 1441,
        // więc prawa krawędź bryły wypada 15 px od brzegu ekranu i próg liczony
        // od bryły okna (`DOCK_SNAP_PX` = 48) wskazywał `Right`. Decyduje
        // kursor: `Bottom`, pozycja wzdłuż krawędzi bez clampowania.
        let area = (0, 0, 1920, 1046);
        let scale = 0.4834_f32; // 960 → 464 px, 132 → 63 px
        for grip in [9.0_f64, 28.0] {
            let cursor = (1450, 1040);
            let (edge, x, y, w, h, _, _) = snapped_drag_geometry(
                cursor,
                grip,
                33.0,
                None,
                Edge::Bottom,
                (1450 - grip as i32, 1046 - 59, 464, 59),
                scale,
                1.0,
                area,
                0,
            )
            .expect("kursor 6 px od dolnej krawędzi jest w strefie przyciągania");

            assert_eq!(edge, Edge::Bottom, "clamp pozycji nie zmienia krawędzi");
            assert_eq!(w, 464, "orientacja pozioma zachowana");
            assert_eq!(x, 1450 - grip as i32, "x = kursor − offset chwytu");
            assert_eq!(y, 1046 - h as i32, "dół przyklejony do work area");
            assert!(
                x + w as i32 <= 1920,
                "pozycja mieści się w work area — żaden clamp nie zadziałał"
            );
        }

        // Ten sam gest dalej w prawo: pozycja faktycznie przycięta do work area
        // (1691 → prawa krawędź kapsuły), a krawędź nadal `Bottom`.
        let (edge, x, _, _, _, _, _) = snapped_drag_geometry(
            (1700, 1040),
            9.0,
            33.0,
            None,
            Edge::Bottom,
            (1691, 1046 - 59, 464, 59),
            scale,
            1.0,
            area,
            0,
        )
        .expect("kursor przy dolnej krawędzi");
        assert_eq!(edge, Edge::Bottom);
        assert_eq!(
            x,
            1920 - 464 + capsule_pad_long(scale, 1.0),
            "clamp do prawej krawędzi kapsuły, nie obrót"
        );
    }

    #[test]
    fn drag_away_from_edges_stays_floating_with_size_intact() {
        // Środek ekranu: brak przyciągania → pozycja wirtualna i dotychczasowy
        // rozmiar (bez obrotu).
        let (edge, x, y, w, h) =
            compute_drag_target((700, 400), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!(edge, Edge::Floating);
        assert_eq!((x, y, w, h), (700, 400, 480, 66));

        // Poza obszarem roboczym (ujemny odstęp) liczy się jak strefa
        // przyciągania — dock wraca do prawej krawędzi, obrócony na pion,
        // a wzdłuż krawędzi jest dociśnięty do góry obszaru roboczego.
        let (edge, x, y, w, h) =
            compute_drag_target((5000, -100), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!(edge, Edge::Right);
        assert_eq!((w, h), (66, 480));
        assert_eq!((x, y), (1920 - 66, 0));
    }

    #[test]
    fn drag_vertical_capsule_to_bottom_edge_rotates_back() {
        // Pionowa kapsuła 66×480 dojechała do dolnej krawędzi → pozioma,
        // w miejscu kursora (900), nie w środku ekranu.
        let (edge, x, y, w, h) =
            compute_drag_target((900, 590), (66, 480), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!(edge, Edge::Bottom);
        assert_eq!((w, h), (480, 66));
        assert_eq!((x, y), (900, 1080 - 66));
    }

    #[test]
    fn drag_follows_cursor_along_the_edge() {
        // Kolejne klatki przeciągania po dolnej krawędzi: dock sunie za
        // kursorem (x), nie wraca na środek ekranu.
        let (edge, x, _, _, _) =
            compute_drag_target((400, 1014), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!((edge, x), (Edge::Bottom, 400));

        let (edge, x, _, _, _) =
            compute_drag_target((1300, 1030), (480, 66), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!((edge, x), (Edge::Bottom, 1300));

        // To samo w pionie przy prawej krawędzi (y z kursora, nie ze środka).
        let (edge, _, y, _, _) =
            compute_drag_target((1900, 120), (66, 480), 0.5, 1.0, AREA, &[AREA], 0);
        assert_eq!((edge, y), (Edge::Right, 120));
    }

    #[test]
    fn drag_target_respects_second_monitor_area() {
        // Obszar roboczy drugiego monitora — clamp liczony od jego `left`,
        // a pozycja wzdłuż krawędzi z kursora (130), nie ze środka (120).
        let second: (i32, i32, u32, u32) = (1920, 0, 1280, 720);
        let (edge, x, y, w, h) =
            compute_drag_target((1930, 130), (480, 66), 0.5, 1.0, second, &[second], 0);
        assert_eq!(edge, Edge::Left);
        assert_eq!((x, y, w, h), (1920, 130, 66, 480));
    }

    #[test]
    fn orientation_follows_returned_geometry() {
        assert_eq!(orientation_of(480, 66), "horizontal");
        assert_eq!(orientation_of(66, 480), "vertical");
    }

    #[test]
    fn dock_vertical_flag_defaults_to_false_and_reads_only_booleans() {
        // Stary config (brak klucza) musi dać poziomy dock. Wartość, która nie
        // jest booleanem (`"true"` jako string, liczba), też spada do `false`
        // zamiast wywracać parsowanie.
        assert!(!parse_dock_vertical(&serde_json::json!({})));
        assert!(!parse_dock_vertical(
            &serde_json::json!({ "edge": "floating" })
        ));
        assert!(!parse_dock_vertical(
            &serde_json::json!({ "dock_vertical": "yes" })
        ));
        assert!(!parse_dock_vertical(
            &serde_json::json!({ "dock_vertical": null })
        ));
        assert!(parse_dock_vertical(
            &serde_json::json!({ "dock_vertical": true })
        ));
        assert!(!parse_dock_vertical(
            &serde_json::json!({ "dock_vertical": false })
        ));

        // Patch zapisuje dokładnie ten klucz (bool), którym potem czyta parser.
        let patch = dock_vertical_patch(true);
        assert_eq!(
            patch.get("dock_vertical").and_then(|v| v.as_bool()),
            Some(true)
        );
        assert!(parse_dock_vertical(&patch));
    }

    #[test]
    fn floating_orientation_from_config_only_applies_to_floating_dock() {
        // `compute_position` liczy dla `Floating` zawsze rozmiar poziomy;
        // pionowa kapsuła z configu (`dock_vertical`) wraca dopiero tutaj.
        let horizontal = (100, 200, 480, 66);
        assert_eq!(
            apply_floating_orientation(Edge::Floating, false, 0.5, 1.0, 0, horizontal),
            horizontal,
            "bez `dock_vertical` geometria bez zmian"
        );
        assert_eq!(
            apply_floating_orientation(Edge::Floating, true, 0.5, 1.0, 0, horizontal),
            (100, 200, 66, 480),
            "pionowa kapsuła, lewy-górny róg zachowany"
        );
        // Przyklejone krawędzie ignorują pole — orientacja wynika z `edge`.
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            assert_eq!(
                apply_floating_orientation(edge, true, 0.5, 1.0, 0, horizontal),
                horizontal,
                "edge={edge:?}: orientacja z krawędzi"
            );
        }
    }

    #[test]
    fn dock_menu_sits_below_horizontal_dock_and_flips_above_when_too_tall() {
        // Dock poziomy 480×66 w (480, 900); kafel w logicznym x=100, szeroki 40.
        // Niskie menu (180) mieści się pod dockiem.
        let (x, y, w, h) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 600, 480, 66),
            1.0,
            Some(TooltipAnchor {
                x: 100.0,
                y: 10.0,
                width: 40.0,
                height: 24.0,
            }),
            (240.0, 180.0),
            Some(AREA),
        );
        let pad = MENU_SHADOW_PAD as i32;
        assert_eq!((w, h), (320, 260), "okno = treść 240×180 + 2×40 cienia");
        assert_eq!(x + pad, 480 + 100 + 20 - 120, "panel wyśrodkowany na kaflu");
        assert_eq!(y + pad, 600 + 66 + 5, "panel pod dockiem");

        // To samo menu po rozwinięciu podmenu Steam (360) już się nie mieści —
        // rośnie w górę, nad dock.
        let (_, y, _, _) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            None,
            (240.0, 360.0),
            Some(AREA),
        );
        assert_eq!(
            y + pad,
            900 - 360 - 5,
            "brak miejsca pod dockiem → panel nad nim"
        );
    }

    #[test]
    fn dock_menu_is_clamped_to_work_area() {
        // Menu wyższe niż ekran: nie mieści się ani pod, ani nad dockiem —
        // pozycja przycięta do górnej krawędzi obszaru roboczego.
        let (_, y, _, h) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            None,
            (240.0, 1200.0),
            Some(AREA),
        );
        assert_eq!(
            h,
            1200 + 2 * MENU_SHADOW_PAD as u32,
            "okno = treść 1200 + 2×40 cienia"
        );
        assert_eq!(y, 5, "przycięte do work_area z marginesem");
    }

    #[test]
    fn dock_menu_has_minimum_size_for_empty_content() {
        // Frontend potrafi zgłosić 0×0 w pierwszej klatce — okno nie może zniknąć.
        let (_, _, w, h) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.0,
            None,
            (0.0, 0.0),
            Some(AREA),
        );
        let pad2 = 2 * MENU_SHADOW_PAD as u32;
        assert_eq!(
            (w, h),
            (MENU_MIN_W as u32 + pad2, MENU_MIN_H as u32 + pad2),
            "minimalna treść + margines cienia"
        );
    }

    #[test]
    fn dock_menu_scales_with_monitor_dpi() {
        let (_, _, w, h) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 900, 480, 66),
            1.5,
            None,
            (200.0, 120.0),
            Some(AREA),
        );
        assert_eq!(
            (w, h),
            (420, 300),
            "treść + 2×40 cienia, logiczne × scale_factor"
        );
    }

    #[test]
    fn dock_menu_stands_beside_vertical_dock_at_anchor_center() {
        // Dock pionowy `right` w (1854, 60, 66, 960), kafel w logicznym y=300.
        let (x, y, w, h) = compute_dock_menu_position_for(
            Edge::Right,
            (1854, 60, 66, 960),
            1.0,
            Some(TooltipAnchor {
                x: 4.0,
                y: 300.0,
                width: 58.0,
                height: 40.0,
            }),
            (200.0, 160.0),
            Some(AREA),
        );
        let pad = MENU_SHADOW_PAD as i32;
        assert_eq!((w, h), (280, 240), "okno = treść 200×160 + 2×40 cienia");
        assert_eq!(x, 1854 - 280 - 5 + 40, "okno skorygowane o pad");
        assert_eq!(
            x + w as i32 - pad,
            1854 - 5,
            "widoczny panel po lewej stronie docka"
        );
        assert_eq!(y, 260, "okno wyśrodkowane na kotwicy");
        assert_eq!(y + pad + 80, 60 + 320, "środek panelu na kotwicy");
    }

    #[test]
    fn dock_menu_window_has_shadow_padding_kept_inside_work_area() {
        // Okno menu ma przezroczysty margines cienia z każdej strony:
        // okno = treść + 2 × MENU_SHADOW_PAD na obu osiach, a widoczny panel
        // (okno bez marginesu) stoi w całości wewnątrz work_area.
        let pad = MENU_SHADOW_PAD as i32;
        let (x, y, w, h) = compute_dock_menu_position_for(
            Edge::Bottom,
            (480, 600, 480, 66),
            1.0,
            None,
            (240.0, 180.0),
            Some(AREA),
        );
        assert_eq!(
            (w, h),
            (240 + 2 * MENU_SHADOW_PAD as u32, 180 + 2 * MENU_SHADOW_PAD as u32),
            "okno = treść + 2×40 w każdej osi"
        );
        assert_eq!(w as i32 - 2 * pad, 240, "widoczny panel szeroki 240");
        assert_eq!(h as i32 - 2 * pad, 180, "widoczny panel wysoki 180");
        assert!(x + pad >= 5, "panel nie wystaje w lewo");
        assert!(y + pad >= 5, "panel nie wystaje w górę");
        assert!(x + w as i32 - pad <= 1920 - 5, "panel nie wystaje w prawo");
        assert!(y + h as i32 - pad <= 1080 - 5, "panel nie wystaje w dół");
    }

    /// Wspólny sprawdzian regresji „rozmiar z nowej krawędzi”: dla każdej
    /// kombinacji skali docka i `scale_factor` cel przeciągania musi trafić w
    /// `target` i wziąć rozmiar **wyłącznie** z `dock_physical_size` tej
    /// krawędzi. `old_size` to rozmiar okna sprzed zmiany orientacji — gdyby
    /// `compute_drag_target` przeciekał go do wyniku, asercja `(w, h)` padnie
    /// dokładnie na błędzie 464×59 przy krawędzi pionowej.
    fn assert_drag_target_uses_edge_size(
        target: Edge,
        old_size: (u32, u32),
        virtual_pos: (i32, i32),
        extra_long: i32,
    ) {
        for scale in [0.45f32, 0.8] {
            for sf in [1.0f64, 1.25] {
                let (edge, _, _, w, h) = compute_drag_target(
                    virtual_pos,
                    old_size,
                    scale,
                    sf,
                    AREA,
                    &[AREA],
                    extra_long,
                );
                assert_eq!(
                    edge, target,
                    "scale={scale} sf={sf}: trafiono w złą krawędź"
                );
                let expected = dock_physical_size(target, scale, sf, extra_long);
                assert_ne!(
                    expected, old_size,
                    "scale={scale} sf={sf}: przypadek testowy nie odróżnia starej orientacji"
                );
                assert_eq!(
                    (w, h),
                    expected,
                    "scale={scale} sf={sf}: rozmiar nie może pochodzić ze starej \
                     orientacji {:?} przy krawędzi {:?}",
                    old_size,
                    target
                );
            }
        }
    }

    #[test]
    fn drag_target_bottom_to_left_uses_new_edge_size() {
        // Okno było poziome (464×59), kursor dojeżdża do lewej krawędzi.
        assert_drag_target_uses_edge_size(Edge::Left, (464, 59), (0, 500), 0);
    }

    #[test]
    fn drag_target_left_to_top_uses_new_edge_size() {
        // Okno było pionowe (59×464), kursor dojeżdża do górnej krawędzi.
        assert_drag_target_uses_edge_size(Edge::Top, (59, 464), (500, 0), 0);
    }

    #[test]
    fn drag_target_top_to_right_uses_new_edge_size() {
        // Okno było poziome (464×59), kursor dojeżdża do prawej krawędzi.
        assert_drag_target_uses_edge_size(Edge::Right, (464, 59), (1456, 500), 0);
    }

    #[test]
    fn drag_target_right_to_bottom_uses_new_edge_size() {
        // Okno było pionowe (59×464), kursor dojeżdża do dolnej krawędzi.
        assert_drag_target_uses_edge_size(Edge::Bottom, (59, 464), (500, 616), 0);
    }

    #[test]
    fn horizontal_dock_capsule_touches_the_right_work_area_edge() {
        // Okno docka (960×132) jest szersze od widocznej kapsuły (924×116) o
        // `DOCK_CAPSULE_PAD` z każdej strony. Clamp liczy się dla kapsuły, więc
        // okno może wystawać poza `work_area`, a kapsuła staje **dokładnie** na
        // bocznej krawędzi (wcześniej zostawała kilkanaście px przed nią).
        for (scale, dpr) in [(0.5f32, 1.0f64), (1.0, 1.0), (1.0, 1.25), (0.45, 1.5)] {
            let pad = capsule_pad_long(scale, dpr);
            assert!(pad > 0, "scale={scale} dpr={dpr}: zapas musi być widoczny");
            // W trakcie przeciągania (`compute_snap_position`), upuszczenie przy
            // prawym końcu krawędzi…
            let (x, _, w, _) =
                compute_snap_position(Edge::Bottom, scale, dpr, (5000, 1000), AREA, 0);
            assert_eq!(
                x + w as i32 - pad,
                1920,
                "scale={scale} dpr={dpr}: kapsuła musi dotykać prawej krawędzi"
            );
            assert_eq!(x + w as i32, 1920 + pad, "okno wystaje tylko o zapas");
            // …i po restarcie z configu (`compute_position`) — ta sama pozycja.
            let (rx, _, rw, _) = compute_position(Edge::Bottom, scale, dpr, Some(x), None, AREA, 0);
            assert_eq!(
                rx + rw as i32 - pad,
                1920,
                "scale={scale} dpr={dpr}: zapisana pozycja odtwarza klejnot przy krawędzi"
            );

            // Lewa strona: kapsuła na 0, okno o zapas dalej.
            let (lx, _, _, _) = compute_position(Edge::Top, scale, dpr, Some(-5000), None, AREA, 0);
            assert_eq!(lx + pad, 0, "scale={scale} dpr={dpr}: lewa krawędź kapsuły");
        }

        // Pion (left/right) bez zmian: okno dotyka `work_area` jak dotąd.
        let (lx, _, _, _) = compute_position(Edge::Left, 1.0, 1.0, None, Some(200), AREA, 0);
        assert_eq!(
            lx, 0,
            "pionowa kapsuła przykleja się oknem, zachowanie bez zmian"
        );
        let (_, ry, _, _) = compute_position(Edge::Right, 0.5, 1.0, None, Some(5000), AREA, 0);
        assert_eq!(ry, 1080 - 480, "pion: przycięcie wzdłuż krawędzi bez zmian");
    }

    #[test]
    fn extra_long_clamp_is_identical_in_dock_physical_size() {
        // Ujemne i ponadlimitowe `extra_long` muszą dać ten sam rozmiar co
        // odpowiednio 0 i `DOCK_EXTRA_LONG_MAX` — na każdej krawędzi.
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            for (scale, sf) in [(0.45f32, 1.0f64), (0.8, 1.25)] {
                assert_eq!(
                    dock_physical_size(edge, scale, sf, -50),
                    dock_physical_size(edge, scale, sf, 0),
                    "edge={edge:?} scale={scale} sf={sf}: ujemne extra_long musi być przycięte do 0"
                );
                assert_eq!(
                    dock_physical_size(edge, scale, sf, 2000),
                    dock_physical_size(edge, scale, sf, DOCK_EXTRA_LONG_MAX),
                    "edge={edge:?} scale={scale} sf={sf}: extra_long > max musi być przycięte do max"
                );
            }
        }
    }

    #[test]
    fn trim_shortens_capsule_by_tile_steps() {
        // Frontend liczy `trim`; backend tylko go stosuje — 2 kafle mniej.
        let (w, _) = base_size(Edge::Bottom, 0, -2 * DOCK_TILE_STEP);
        assert_eq!(w, DOCK_LONG_SIDE - 2 * DOCK_TILE_STEP);
        let (_, h) = base_size(Edge::Left, 0, -2 * DOCK_TILE_STEP);
        assert_eq!(h, DOCK_LONG_SIDE - 2 * DOCK_TILE_STEP);
        // Brak skrócenia → pełna długość (dawne zachowanie przy `count = 0`).
        assert_eq!(base_size(Edge::Bottom, 0, 0).0, DOCK_LONG_SIDE);
    }

    #[test]
    fn trim_never_shrinks_capsule_below_one_tile() {
        // Skrajne `trim` (np. 12 slotów, 1 gra) → dolna granica = chrom + kafel.
        let (w, _) = base_size(Edge::Bottom, 0, -100_000);
        assert_eq!(w, DOCK_MIN_LONG_SIDE);
        assert_eq!(w - 2 * DOCK_CAPSULE_PAD, DOCK_CAPSULE_MIN_LONG);
    }

    #[test]
    fn set_trim_clamps_and_is_idempotent() {
        // Statyk jest globalny, ale test przywraca stan początkowy.
        let previous = current_game_trim();
        assert_eq!(set_trim(-2 * DOCK_TILE_STEP), -2 * DOCK_TILE_STEP);
        assert_eq!(current_game_trim(), -2 * DOCK_TILE_STEP);
        assert_eq!(set_trim(-100_000), DOCK_MIN_LONG_SIDE - DOCK_LONG_SIDE);
        assert_eq!(set_trim(50), 0);
        set_trim(previous);
    }

    #[test]
    fn shrink_keeps_dock_pressed_to_right_edge() {
        let trim = -3 * DOCK_TILE_STEP;
        let pad = capsule_pad_long(1.0, 1.0);
        // Okno stało przy prawej krawędzi (pozycja zapisana dla pełnej długości).
        let pinned_x = AREA.2 as i32 + pad - DOCK_LONG_SIDE;
        let (x, _, w, _) =
            compute_position_with_trim(Edge::Bottom, 1.0, 1.0, Some(pinned_x), None, AREA, 0, trim);
        assert_eq!(
            x + w as i32 - pad,
            AREA.2 as i32,
            "skrócenie nie może odkleić kapsuły od prawej krawędzi"
        );

        // Brak zapisanej pozycji → środek zostaje środkiem.
        let (cx, _, cw, _) =
            compute_position_with_trim(Edge::Bottom, 1.0, 1.0, None, None, AREA, 0, trim);
        assert_eq!(cx + cw as i32 / 2, AREA.2 as i32 / 2);
    }

    #[test]
    fn shrink_keeps_vertical_dock_pressed_to_bottom() {
        let trim = -3 * DOCK_TILE_STEP;
        let pinned_y = AREA.3 as i32 - DOCK_LONG_SIDE;
        let (x, y, w, h) = compute_position_with_trim(
            Edge::Right,
            1.0,
            1.0,
            None,
            Some(pinned_y),
            AREA,
            0,
            trim,
        );
        assert_eq!(
            y + h as i32,
            AREA.3 as i32,
            "skrócenie nie może odkleić pionowego docka od dolnej krawędzi"
        );
        assert_eq!(x + w as i32, AREA.2 as i32);
    }

    /// Dock przy prawej krawędzi (132×960 na monitorze 1920×1080): popup
    /// 520×470 stoi **po lewej** od docka, wyśrodkowany w pionie i w całości
    /// w `work_area`.
    #[test]
    fn search_popup_hugs_right_edge_at_full_height() {
        let work_area = Some(AREA);
        let (x, y, w, h) = compute_search_rect(
            Edge::Right,
            (1920 - 132, 60),
            (132, 960),
            1.0,
            work_area,
        );

        assert_eq!((w, h), (SEARCH_W as u32, SEARCH_H as u32));
        assert_eq!(h, 470, "kategoria Dock mieści się bez pionowego scrolla");
        assert_eq!(x, 1920 - 132 - SEARCH_W as i32 - 8, "popup tuż obok docka");
        assert_eq!(y, 60 + (960 - 470) / 2);

        // W całości w `work_area` (z marginesem `SEARCH_GAP`).
        assert!(x >= 8);
        assert!(x + w as i32 <= 1920 - 8);
        assert!(y >= 8);
        assert!(y + h as i32 <= 1080 - 8);
    }

    /// Niski ekran (work_area 1920×600) i dock przy dolnej krawędzi: popup
    /// 470 px nie mieści się nad dockiem, więc clamp przycina go do góry
    /// `work_area` zamiast wypchnąć poza ekran.
    #[test]
    fn search_popup_is_clamped_to_work_area() {
        let work_area = Some((0, 0, 1920, 600));
        let dock_y = 600 - 132;
        let (x, y, w, h) =
            compute_search_rect(Edge::Bottom, (0, dock_y), (960, 132), 1.0, work_area);

        assert_eq!(h, 470);
        assert_eq!(y, 8, "clamp do work_area + SEARCH_GAP");
        assert_eq!(x, (960 - w as i32) / 2, "wyśrodkowany względem docka");
        assert!(x >= 8 && x + w as i32 <= 1920 - 8);
    }

    /// Brak monitora (`work_area = None`) — pozycja bez przycinania, ale
    /// rozmiar nadal z `SEARCH_W`/`SEARCH_H`.
    #[test]
    fn search_popup_without_work_area_keeps_size() {
        let (x, y, w, h) = compute_search_rect(Edge::Bottom, (0, 1000), (960, 132), 1.0, None);

        assert_eq!((w, h), (SEARCH_W as u32, SEARCH_H as u32));
        assert_eq!(y, 1000 - 470 - 8);
        assert_eq!(x, (960 - 520) / 2);
    }

    /// Jedno źródło prawdy: rozmiar startowy okna `dock-search` w
    /// `tauri.conf.json` musi zgadzać się ze `SEARCH_W`/`SEARCH_H`, żeby
    /// pierwsza klatka przed `place_search_popup` miała już docelową wysokość.
    #[test]
    fn search_popup_config_matches_constants() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json");
        let window = conf["app"]["windows"]
            .as_array()
            .expect("app.windows")
            .iter()
            .find(|w| w["label"] == "dock-search")
            .expect("okno dock-search w tauri.conf.json");

        assert_eq!(window["width"].as_f64(), Some(SEARCH_W));
        assert_eq!(window["height"].as_f64(), Some(SEARCH_H));
    }
}
