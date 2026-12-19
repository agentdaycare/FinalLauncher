/**
 * Wirtualizacja wierszowa siatki gier `GameGrid` (czysty React, bez zależności).
 *
 * Siatka CSS zostaje nietknięta: `grid-cols-[repeat(auto-fill,minmax(260px,1fr))] gap-3`
 * (`minColumnWidth = 260`, `gap = 12`). Hook wylicza z szerokości treści kontenera
 * przewijania (clientWidth − padding poziomy — padding-right 8 px pojawia się tylko,
 * gdy jest pasek przewijania, żeby kafle nie stykały się z paskiem) liczbę kolumn
 * (ten sam wzór co CSS `auto-fill`: `floor((W + gap) / (min + gap))`), wiersze =
 * `ceil(count / cols)`, a wysokość wiersza mierzy z realnego DOM (pierwszy wyrenderowany
 * kafel, `getBoundingClientRect().height`) z fallbackiem z proporcji `aspect-video` (16:9).
 * Renderowane są tylko wiersze widoczne w viewportcie (+ `overscanRows` w górę i w dół).
 * Pełną wysokość listy utrzymują `paddingTop` i `paddingBottom` na tym samym elemencie
 * siatki — pasek przewijania ma pełny zasięg, a przy małej bibliotece (wszystko widoczne)
 * hook zwraca `virtualized: false`, zero paddingu i `scrollbarGap: 0`, więc DOM i wysokość
 * są identyczne jak bez wirtualizacji.
 *
 * Roving tabindex siatki (`GameGrid`): hook zwraca `columns` (liczba kolumn wyliczona
 * z szerokości treści — także w gałęzi „brak pomiaru" i `renderAll`) oraz `scrollToIndex`
 * (przewija kontener tak, by wiersz kafla znalazł się w viewportcie — noop bez geometrii).
 * `visibleStart`/`visibleEnd` to zakres indeksów WIDOCZNYCH w viewportcie (bez overscanu:
 * `firstVisible * cols` … `min(count, (lastVisible + 1) * cols)`), żeby `GameGrid` mógł
 * zdejmować fokus z kafli, które wyjechały poza widoczny fragment. W gałęzi „brak pomiaru"
 * zwracamy `0`/`count` (wszystko traktowane jako widoczne).
 */
import { useEffect, useLayoutEffect, useMemo, useState } from "react";

export interface UseVirtualGridOptions {
  /** Łączna liczba pozycji (gier) w siatce. */
  count: number;
  /** Minimum kolumny z `minmax(260px,1fr)` (px). */
  minColumnWidth?: number;
  /** Odstęp `gap-3` w obu osiach (px). */
  gap?: number;
  /** Liczba wierszy renderowanych ponad viewport w każdą stronę. */
  overscanRows?: number;
  /** Wysokość / szerokość kafla (`aspect-video` = 9/16) — fallback przed pomiarem DOM. */
  itemHeightRatio?: number;
}

export interface VirtualGridState {
  /** Callback ref kontenera przewijania (`overflow-y-auto`). */
  scrollRef: (node: HTMLDivElement | null) => void;
  /** Callback ref elementu siatki (grid z kaflami). */
  gridRef: (node: HTMLDivElement | null) => void;
  /** Pierwszy renderowany indeks (włącznie). */
  startIndex: number;
  /** Ostatni renderowany indeks (wyłącznie). */
  endIndex: number;
  /** Pierwszy indeks widoczny w viewportcie (bez overscanu, włącznie). */
  visibleStart: number;
  /** Indeks za ostatnim widocznym w viewportcie (bez overscanu, wyłącznie). */
  visibleEnd: number;
  /** Wysokość pustego pasa nad renderowanymi wierszami (px). */
  paddingTop: number;
  /** Wysokość pustego pasa pod renderowanymi wierszami (px). */
  paddingBottom: number;
  /** `false` = renderuj całą listę bez paddingu (mała biblioteka / brak pomiaru). */
  virtualized: boolean;
  /** `padding-right` kontenera przewijania (px): 8 gdy pasek jest widoczny, 0 gdy niepotrzebny. */
  scrollbarGap: number;
  /** Liczba kolumn wyliczona z szerokości treści (auto-fill `minmax(minColumnWidth,1fr)`), min. 1. */
  columns: number;
  /** Przewija kontener tak, by wiersz kafla `index` był w viewportcie (noop bez geometrii). */
  scrollToIndex: (index: number) => void;
}

const TOLERANCE_PX = 1.5;
/** Odstęp kafli od paska `scroll-thin` (px) — równy szerokości paska. */
const SCROLLBAR_GAP = 8;

interface ScrollMetrics {
  contentWidth: number;
  viewportHeight: number;
  scrollTop: number;
  hasScrollbar: boolean;
}

/** Pomiary kontenera przewijania: szerokość treści (bez paddingu), wysokość, scroll, pasek. */
function measureScroll(el: HTMLDivElement): ScrollMetrics {
  const cs = getComputedStyle(el);
  const paddingX = (parseFloat(cs.paddingLeft) || 0) + (parseFloat(cs.paddingRight) || 0);
  const borderX = (parseFloat(cs.borderLeftWidth) || 0) + (parseFloat(cs.borderRightWidth) || 0);
  // Klasyczny pasek zajmuje miejsce w layoucie (offsetWidth − clientWidth − borders),
  // nakładkowy (overlay) nie zmniejsza clientWidth — łapiemy go po scrollHeight.
  const scrollbarWidth = el.offsetWidth - el.clientWidth - borderX;
  return {
    contentWidth: Math.max(0, el.clientWidth - paddingX),
    viewportHeight: el.clientHeight,
    scrollTop: el.scrollTop,
    hasScrollbar: scrollbarWidth > 0.5 || el.scrollHeight > el.clientHeight + 0.5,
  };
}

export function useVirtualGrid({
  count,
  minColumnWidth = 260,
  gap = 12,
  overscanRows = 2,
  itemHeightRatio = 9 / 16,
}: UseVirtualGridOptions): VirtualGridState {
  const [scrollEl, setScrollEl] = useState<HTMLDivElement | null>(null);
  const [gridEl, setGridEl] = useState<HTMLDivElement | null>(null);
  // `contentWidth` = szerokość dostępna dla torów siatki (clientWidth − paddingX kontenera).
  const [contentWidth, setContentWidth] = useState(0);
  const [viewportHeight, setViewportHeight] = useState(0);
  const [scrollTop, setScrollTop] = useState(0);
  const [hasScrollbar, setHasScrollbar] = useState(false);
  const [measuredRowHeight, setMeasuredRowHeight] = useState<number | null>(null);

  // Wymiary kontenera przewijania + reakcja na resize / pasek / zmianę paddingu (ResizeObserver).
  useLayoutEffect(() => {
    if (!scrollEl) return;
    const read = () => {
      const m = measureScroll(scrollEl);
      setContentWidth(m.contentWidth);
      setViewportHeight(m.viewportHeight);
      setScrollTop(m.scrollTop);
      setHasScrollbar(m.hasScrollbar);
    };
    read();
    let ro: ResizeObserver | null = null;
    if (typeof ResizeObserver !== "undefined") {
      ro = new ResizeObserver(read);
      ro.observe(scrollEl);
    }
    window.addEventListener("resize", read);
    return () => {
      ro?.disconnect();
      window.removeEventListener("resize", read);
    };
  }, [scrollEl]);

  // Nasłuch przewijania z koalescencją do jednej klatki.
  useEffect(() => {
    if (!scrollEl) return;
    let raf = 0;
    const onScroll = () => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        setScrollTop(scrollEl.scrollTop);
      });
    };
    scrollEl.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      scrollEl.removeEventListener("scroll", onScroll);
      if (raf) cancelAnimationFrame(raf);
    };
  }, [scrollEl]);

  // Po każdym renderze zsynchronizuj wymiary/pasek/scrollTop z DOM (m.in. gdy przeglądarka
  // sklampuje przewinięcie po skróceniu listy filtrem bez zdarzenia scroll, albo gdy
  // pojawił się padding-right 8 px — wtedy contentWidth maleje o padding).
  useLayoutEffect(() => {
    if (!scrollEl) return;
    const m = measureScroll(scrollEl);
    setContentWidth((prev) => (prev === m.contentWidth ? prev : m.contentWidth));
    setViewportHeight((prev) => (prev === m.viewportHeight ? prev : m.viewportHeight));
    setScrollTop((prev) => (prev === m.scrollTop ? prev : m.scrollTop));
    setHasScrollbar((prev) => (prev === m.hasScrollbar ? prev : m.hasScrollbar));
  });

  // Pomiar realnej wysokości kafla z DOM (pierwszy wyrenderowany kafel).
  useLayoutEffect(() => {
    if (!gridEl) return;
    const first = gridEl.firstElementChild;
    if (!(first instanceof HTMLElement)) return;
    const h = first.getBoundingClientRect().height;
    if (h > 0 && (measuredRowHeight === null || Math.abs(h - measuredRowHeight) > 0.25)) {
      setMeasuredRowHeight(h);
    }
  }, [gridEl, contentWidth, count, measuredRowHeight]);

  return useMemo<VirtualGridState>(() => {
    const scrollbarGap = hasScrollbar ? SCROLLBAR_GAP : 0;
    // Liczba kolumn (ten sam wzór co CSS `auto-fill`), liczona przed wczesnymi returnami —
    // `GameGrid` potrzebuje jej do nawigacji strzałkami także przy braku pomiaru / renderAll.
    const cols =
      contentWidth > 0 ? Math.max(1, Math.floor((contentWidth + gap) / (minColumnWidth + gap))) : 1;
    // Brak pomiaru (pierwszy render / ukryty kontener) → renderuj wszystko, bez paddingu.
    if (count === 0 || contentWidth <= 0 || viewportHeight <= 0) {
      return {
        scrollRef: setScrollEl,
        gridRef: setGridEl,
        startIndex: 0,
        endIndex: count,
        visibleStart: 0,
        visibleEnd: count,
        paddingTop: 0,
        paddingBottom: 0,
        virtualized: false,
        scrollbarGap,
        columns: cols,
        scrollToIndex: () => {},
      };
    }
    const rows = Math.ceil(count / cols);
    const computedRowHeight = ((contentWidth - (cols - 1) * gap) / cols) * itemHeightRatio;
    // Mierzona wysokość wygrywa tylko, gdy pasuje do bieżącej szerokości (nie jest
    // pozostałością po poprzednim układzie kolumn).
    const rowHeight =
      measuredRowHeight !== null && Math.abs(measuredRowHeight - computedRowHeight) < TOLERANCE_PX
        ? measuredRowHeight
        : computedRowHeight;
    const pitch = rowHeight + gap;
    // Przewinięcie do wiersza kafla `index`: w górę gdy wiersz nad viewportem, w dół gdy pod nim.
    const scrollToIndex = (index: number) => {
      if (!scrollEl) return;
      const row = Math.floor(index / cols);
      const rowTop = row * pitch;
      const rowBottom = rowTop + rowHeight;
      let next = scrollEl.scrollTop;
      if (rowTop < scrollEl.scrollTop) {
        next = rowTop;
      } else if (rowBottom > scrollEl.scrollTop + scrollEl.clientHeight) {
        next = rowBottom - scrollEl.clientHeight;
      }
      next = Math.max(0, next);
      if (next !== scrollEl.scrollTop) {
        scrollEl.scrollTop = next;
        setScrollTop(scrollEl.scrollTop);
      }
    };
    const renderAllBase = {
      scrollRef: setScrollEl,
      gridRef: setGridEl,
      startIndex: 0,
      endIndex: count,
      paddingTop: 0,
      paddingBottom: 0,
      virtualized: false,
      scrollbarGap,
      columns: cols,
      scrollToIndex,
    };
    // Zerowa geometria wiersza → brak realnego widocznego fragmentu, traktujemy wszystko jako widoczne.
    if (!(pitch > 0)) return { ...renderAllBase, visibleStart: 0, visibleEnd: count };

    const firstVisible = Math.max(0, Math.floor(scrollTop / pitch));
    const lastVisible = Math.max(
      0,
      Math.min(rows - 1, Math.floor((scrollTop + viewportHeight - 0.01) / pitch)),
    );
    // Zakres kafli WIDOCZNYCH w viewportcie (bez overscanu) — podstawa czyszczenia fokusa w `GameGrid`.
    const visibleStart = firstVisible * cols;
    const visibleEnd = Math.min(count, (lastVisible + 1) * cols);
    const startRow = Math.max(0, Math.min(rows - 1, firstVisible) - overscanRows);
    const endRow = Math.min(rows - 1, lastVisible + overscanRows);
    const startIndex = startRow * cols;
    const endIndex = Math.min(count, (endRow + 1) * cols);
    if (startIndex <= 0 && endIndex >= count) return { ...renderAllBase, visibleStart, visibleEnd };

    const paddingTop = startRow * pitch;
    const renderedRows = endRow - startRow + 1;
    const totalHeight = rows * rowHeight + (rows - 1) * gap;
    const renderedHeight = renderedRows * rowHeight + (renderedRows - 1) * gap;
    const paddingBottom = Math.max(0, totalHeight - paddingTop - renderedHeight);
    return {
      scrollRef: setScrollEl,
      gridRef: setGridEl,
      startIndex,
      endIndex,
      visibleStart,
      visibleEnd,
      paddingTop,
      paddingBottom,
      virtualized: true,
      scrollbarGap,
      columns: cols,
      scrollToIndex,
    };
  }, [
    count,
    contentWidth,
    viewportHeight,
    scrollTop,
    hasScrollbar,
    minColumnWidth,
    gap,
    overscanRows,
    itemHeightRatio,
    measuredRowHeight,
    scrollEl,
  ]);
}
