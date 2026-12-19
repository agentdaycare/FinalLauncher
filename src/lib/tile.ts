/**
 * Geometria kafla okładki — jedno źródło dla listy gier (`GameGrid`/`CoverTile`)
 * i karty „Ostatnio grane" (`QuickLaunch`). 208×97 px (≈460:215, proporcja
 * `header.jpg` Steam) jak w `docs/DESIGN.md`; zmiana tutaj zmienia oba miejsca.
 */
/** Szerokość kafla okładki w px (208 px — źródło to `header.jpg` Steam, 460×215 px). */
export const TILE_WIDTH = 208;
/** Wysokość kafla okładki w px (kafel 208×97 px). */
export const TILE_HEIGHT = 97;

/** Wysokość z proporcji kafla (208:97) — dla miejsc, które znają tylko szerokość. */
export const TILE_ASPECT = TILE_WIDTH / TILE_HEIGHT;

/** Szablon kolumn siatki gier: auto-fill od 208 px, nadmiar szerokości dzielony
 *  równo między kolumny (`1fr`) — kafel rośnie najwyżej o ~1/8 (208 → ~231 px),
 *  więc nie ma pustego pasa po prawej, a proporcja 208:97 zostaje (`aspectRatio`).
 *  Wcześniej stałe `208px`: ostatni rząd kończył się niedomalowaną przestrzenią. */
export const TILE_GRID_TEMPLATE = `repeat(auto-fill, minmax(${TILE_WIDTH}px, 1fr))`;

/** Odstęp siatki kafli w px — **jedna** wartość w obu osiach (skala 12 z `docs/DESIGN.md` §4).
 *  Wcześniej 16 px w obu osiach (runda 8: 16 → 12). */
export const TILE_GAP = 12;

/** Minimalna szerokość miniatury okładki w `ArtworkDialog`, w px. Kolumna akcji panelu ma
 *  ~302 px (560 − 2×16 paddingu − 2×1 ramki − 208 podglądu − 16 odstępu), więc przy
 *  `gap-2` (8 px) `minmax(140px, 1fr)` daje **2 kolumny** po ~147 px. */
export const TILE_THUMB_MIN_WIDTH = 140;
