/**
 * Karuzela taśmy docka — port mechanizmu legacy (`step_prev/step_next` +
 * `anim_offset`): pozycja kafla wynika z indeksu (`(index + j) % len`), a krok
 * animuje się wygaszanym offsetem zamiast natywnego scrolla. Dzięki modulo nie
 * ma duplikacji listy ani szwu na końcu — taśma zapętla się płynnie.
 */

/** Bok kafla taśmy w jednostkach kapsuły (`h-[86px] w-[86px]`). */
export const TILE_PX = 86;
/** `gap-2` między kaflami i wewnętrzny padding taśmy (`p-1`). */
export const GAP_PX = 8;
export const STRIP_PAD_PX = 4;
/** Krok kafla wzdłuż taśmy: bok kafla + `gap-2` (jedno miejsce na tę sumę). */
export const TILE_STEP_PX = TILE_PX + GAP_PX;
/** Startowy krok animacji (legacy 36 px) — skalowany przez `k = dockScale/160`. */
export const STEP_PX = 36;
/** Mnożnik wygaszania na klatkę (~16 ms) i próg zatrzymania (legacy). */
const DECAY = 0.55;
const STOP_PX = 1.5;

/** Indeks w zakresie `0..count-1` (także dla wartości ujemnych). */
export function wrapIndex(index: number, count: number): number {
  if (count <= 0) return 0;
  return ((index % count) + count) % count;
}

/** Ile kafli mieści się wzdłuż osi taśmy (długość treści w jednostkach kapsuły). */
export function countSlots(contentPx: number): number {
  if (contentPx <= 0) return 0;
  return Math.max(1, Math.floor((contentPx + GAP_PX) / TILE_STEP_PX));
}

/** Długość treści, jakiej wymaga `count` kafli wzdłuż taśmy (odwrotność `countSlots`). */
export function stripContentPx(count: number): number {
  if (count <= 0) return 0;
  return count * TILE_STEP_PX - GAP_PX;
}

/** Startowy offset kroku: `dir` = kierunek (1 = dalej), `k` = skala kapsuły. */
export function stepOffset(dir: -1 | 1, k: number): number {
  return dir * STEP_PX * k;
}

/** `count` kafli od `start` przez modulo — koniec listy wraca na początek. */
export function rotated<T>(list: readonly T[], start: number, count: number): T[] {
  const n = list.length;
  if (n === 0 || count <= 0) return [];
  const base = wrapIndex(start, n);
  const out: T[] = [];
  for (let j = 0; j < Math.min(count, n); j += 1) out.push(list[(base + j) % n] as T);
  return out;
}

/**
 * `count` kafli od `start` przez modulo, **z powtórzeniami** — dla taśmy
 * rysowanej z zapasem poza kadrem (`slots + 2` kafli): skrajny kafel po każdej
 * stronie jest poza clipem, więc krok animuje wyjazd ostatniego kafla pod
 * krawędź, a rotacja indeksu następuje dopiero po animacji. Różnica wobec
 * `rotated`: nie ucina listy do `list.length` (powtarza gry cyklicznie).
 */
export function rotatedRepeat<T>(list: readonly T[], start: number, count: number): T[] {
  const n = list.length;
  if (n === 0 || count <= 0) return [];
  const base = wrapIndex(start, n);
  const out: T[] = [];
  for (let j = 0; j < count; j += 1) out.push(list[(base + j) % n] as T);
  return out;
}

/**
 * Animuje dojazd taśmy: offset wygasa ×0.55 na klatkę, stop przy <1.5 px.
 * Zwraca funkcję anulującą rAF (nowy krok / unmount / zmiana orientacji).
 */
export function animateSlide(
  apply: (offset: number) => void,
  start: number,
): () => void {
  let value = start;
  let frame = 0;
  const tick = () => {
    value *= DECAY;
    if (Math.abs(value) < STOP_PX) {
      frame = 0;
      apply(0);
      return;
    }
    apply(value);
    frame = requestAnimationFrame(tick);
  };
  frame = requestAnimationFrame(tick);
  return () => {
    if (frame !== 0) cancelAnimationFrame(frame);
    frame = 0;
  };
}
