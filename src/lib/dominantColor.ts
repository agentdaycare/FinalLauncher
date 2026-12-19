/**
 * Kolor wiodący obrazu (ikony) — liczone po stronie frontendu, bez Rusta.
 * Próbkowanie canvasa 32×32 (odsiew pikseli o niskiej chromie oraz skrajnej
 * jasności, wybór dominującego przedziału barw, uśrednienie) robi `color.ts`
 * (`dominantColor`). Ten plik dokłada to, czego brakowało przy kafelkach:
 *
 * - **cache modułowy** `Map<klucz, color | null>` — ten sam obraz (np. ikona
 *   Solidcraft w siatce i w „Ostatnio grane") jest liczony raz na sesję;
 *   wołający mogą podać lekkie, stabilne `cacheKey` (np. ścieżkę `.exe`)
 *   zamiast trzymać w kluczu pełny data URL, a bez niego kluczem jest `src`,
 * - **deduplikację** równoległych odczytów tego samego klucza (`pending`),
 * - **hook Reacta** `useDominantColor` z łańcuchem fallbacków.
 *
 * Łańcuch fallbacków (`useDominantColor`):
 * 1. kolor policzony z obrazu,
 * 2. `fallback` od konsumenta — kolor z danych gry (`game.color`, gdy pole
 *    pojawi się w `Game`; dziś przekazywany jako `tint` z `useGameCover`),
 * 3. `null` → konsument rysuje neutralną powierzchnię (`placeholderGradient()`).
 *
 * Błąd CORS / dekodowania nie rzuca wyjątku: `color.ts` łapie `getImageData`
 * i `img.onerror`, a hook dodatkowo robi `.catch(() => null)`. Wynikiem jest
 * wtedy `null`, czyli fallback niżej.
 */
import { useEffect, useState } from "react";
import { dominantColor } from "./color";

/**
 * Neutralna powierzchnia kafla bez okładki: ciemny grafit `#14161a`
 * (ta sama głębia co dół dotychczasowego template'u). Koniec gradientu
 * placeholdera i kolor, gdy nie ma żadnego koloru wiodącego.
 */
export const TILE_SURFACE = "rgb(20 22 26)";

/** Cache wyniku per klucz (`null` = próba się nie udała, nie ponawiamy w kółko). */
const cache = new Map<string, string | null>();
/** Trwające odczyty — drugi hook z tym samym kluczem czeka na ten sam wynik. */
const pending = new Map<string, Promise<string | null>>();

/** Prefiksy rozdzielają przestrzenie kluczy: `cacheKey` (np. ścieżka/ID)
 *  nie może skolidować z surowym `src` (np. data URL). */
const CACHE_KEY_PREFIX = "k:";
const SRC_KEY_PREFIX = "s:";

/** Klucz cache: lekkie `cacheKey` od wołającego (np. ścieżka `.exe`), inaczej `src`. */
function cacheKeyOf(src: string, cacheKey?: string): string {
  return cacheKey !== undefined ? CACHE_KEY_PREFIX + cacheKey : SRC_KEY_PREFIX + src;
}

function resolveColor(src: string, cacheKey?: string): Promise<string | null> {
  const key = cacheKeyOf(src, cacheKey);
  const cached = cache.get(key);
  if (cached !== undefined) return Promise.resolve(cached);
  const running = pending.get(key);
  if (running) return running;

  let job: Promise<string | null>;
  job = dominantColor(src)
    // CORS na cudzym CDN albo uszkodzony plik — kafel ma zostać, nie wybuchnąć.
    .catch(() => null)
    .then((color) => {
      // Inwalidacja w trakcie odczytu (usunięcie/zmiana gry) — nie wskrzeszaj wpisu.
      if (pending.get(key) === job) {
        pending.delete(key);
        cache.set(key, color);
      }
      return color;
    });
  pending.set(key, job);
  return job;
}

/** Ten sam cache/dedupe co hook, dla wywołań poza Reactem (np. `useGameCover`). */
export function resolveDominantColor(
  src: string,
  cacheKey?: string,
): Promise<string | null> {
  return resolveColor(src, cacheKey);
}

/** Usuwa wpis (albo cały cache bez argumentu) — np. po usunięciu gry albo
 *  zmianie ścieżki `.exe`. Trwający odczyt nie dopisze wyniku z powrotem. */
export function clearDominantColor(cacheKey?: string): void {
  if (cacheKey === undefined) {
    cache.clear();
    pending.clear();
    return;
  }
  const key = CACHE_KEY_PREFIX + cacheKey;
  cache.delete(key);
  pending.delete(key);
}

/**
 * Kolor wiodący obrazu (`src`) jako `rgb(...)`, inaczej `fallback`, inaczej `null`.
 * Bez `src` nie robi żadnej pracy — od razu zwraca `fallback`.
 * Opcjonalne `cacheKey` (np. ścieżka `.exe` / ID gry) zastępuje `src` w kluczu cache.
 */
export function useDominantColor(
  src?: string | null,
  fallback?: string | null,
  cacheKey?: string,
): string | null {
  const key = src
    ? cacheKey !== undefined
      ? CACHE_KEY_PREFIX + cacheKey
      : SRC_KEY_PREFIX + src
    : null;
  // Para (klucz, kolor) zamiast samego koloru: zmiana `src` nie może pokazać
  // w jednej klatce koloru poprzedniej ikony.
  const [resolved, setResolved] = useState<{ key: string | null; color: string | null }>({
    key,
    color: key ? (cache.get(key) ?? null) : null,
  });

  useEffect(() => {
    if (!key || !src) return;
    let alive = true;
    void resolveColor(src, cacheKey).then((color) => {
      if (alive) setResolved({ key, color });
    });
    return () => {
      alive = false;
    };
  }, [key, src, cacheKey]);

  // Odczyt cache w renderze: klucz zmieniony w tej samej klatce co render
  // dostaje kolor od razu (jeśli był już policzony), bez migotania.
  const fromImage =
    resolved.key === key ? resolved.color : key ? (cache.get(key) ?? null) : null;

  return fromImage ?? fallback ?? null;
}

/** Gradient placeholdera: kolor wiodący (delikatnie, ≤ 45%) → `TILE_SURFACE`. */
export function placeholderGradient(color?: string | null): string {
  if (!color) {
    // Bez koloru wiodącego: neutralna powierzchnia (ten sam gradient co dotąd).
    return "linear-gradient(160deg, rgb(38 41 48) 0%, rgb(20 22 26) 100%)";
  }
  // Barwa siedzi tylko w górnej części karty i szybko gaśnie w grafit —
  // „kolorowa tapeta" była odrzucona w specu §2.
  return (
    `linear-gradient(162deg, color-mix(in srgb, ${color} 45%, ${TILE_SURFACE}) 0%, ` +
    `color-mix(in srgb, ${color} 16%, ${TILE_SURFACE}) 42%, ${TILE_SURFACE} 82%)`
  );
}
