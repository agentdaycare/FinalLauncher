/**
 * Paleta „Własny kolor" v2 (`ui_palette: "custom"`).
 *
 * Użytkownik wybiera **jeden** hex; z niego derivujemy całą paletę, więc kolor
 * nigdy nie jest osobnym akcentem obok palety — jest jej bazą:
 * - powierzchnie (`--color-app*`, `panel`, `panel-deep`, `control`) mają **stałą
 *   jasność** (ciemne, więc kontrast tekstu `ink`/`muted` zostaje bez zmian),
 *   a tylko odcień i saturacja idą za wejściem (saturacja ≤ 32%, żeby
 *   nasycony kolor nie zamienił UI w plakat),
 * - poświaty gradientu (`--v2-glow-1..3`) to triplety `"R G B"` konsumowane
 *   przez `rgb(var(--v2-glow-N) / alfa)` w `index.css`; dostają własne,
 *   bezpieczne zakresy saturacji, żeby zachować różnicę trzech świateł.
 *
 * Wartości są wstrzykiwane jako **inline vars** na `<html>` w `App.tsx`
 * (inline bije reguły `[data-palette]`, a `CUSTOM_PALETTE_VAR_NAMES` służy do
 * sprzątania przy powrocie na preset). Ten moduł jest czysty (bez DOM/React)
 * i współdzielony z `settings.ts` (`normalizeHex`) oraz pickerem (HSV).
 */

/** Maksymalna saturacja powierzchni — dalej UI przestaje być ciemne i neutralne. */
const SURFACE_MAX_SAT = 32;

/** Nazwy zmiennych CSS palety custom (kolejność = kolejność sprzątania). */
export const CUSTOM_PALETTE_VAR_NAMES = [
  "--color-app",
  "--color-app-top",
  "--color-app-mid",
  "--color-app-bottom",
  "--color-panel",
  "--color-panel-deep",
  "--color-control",
  "--v2-glow-1",
  "--v2-glow-2",
  "--v2-glow-3",
] as const;

/** HSV: `h` 0–360, `s`/`v` 0–100 (picker). */
export interface Hsv {
  h: number;
  s: number;
  v: number;
}

function clamp(value: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, value));
}

/**
 * Normalizuje hex do `#rrggbb` (lowercase). Przyjmuje `#`/bez `#`, 6 cyfr
 * i 3-cyfrowy shorthand (rozszerzany). Niepoprawny → `null`.
 */
export function normalizeHex(raw: string): string | null {
  const v = raw.trim().replace(/^#/, "");
  if (/^[0-9a-fA-F]{3}$/.test(v)) {
    const full = v
      .split("")
      .map((c) => c + c)
      .join("");
    return `#${full.toLowerCase()}`;
  }
  if (/^[0-9a-fA-F]{6}$/.test(v)) return `#${v.toLowerCase()}`;
  return null;
}

function hexToRgb(hex: string): [number, number, number] | null {
  const normalized = normalizeHex(hex);
  if (!normalized) return null;
  const n = Number.parseInt(normalized.slice(1), 16);
  return [(n >> 16) & 0xff, (n >> 8) & 0xff, n & 0xff];
}

function rgbToHex(r: number, g: number, b: number): string {
  const to = (c: number) => clamp(Math.round(c), 0, 255).toString(16).padStart(2, "0");
  return `#${to(r)}${to(g)}${to(b)}`;
}

/** RGB → HSL (`h` 0–360, `s`/`l` 0–100). */
function rgbToHsl(r: number, g: number, b: number): { h: number; s: number; l: number } {
  const rn = r / 255;
  const gn = g / 255;
  const bn = b / 255;
  const max = Math.max(rn, gn, bn);
  const min = Math.min(rn, gn, bn);
  const l = (max + min) / 2;
  const d = max - min;
  if (d === 0) return { h: 0, s: 0, l: l * 100 };
  const s = d / (1 - Math.abs(2 * l - 1));
  let h: number;
  if (max === rn) h = ((gn - bn) / d) % 6;
  else if (max === gn) h = (bn - rn) / d + 2;
  else h = (rn - gn) / d + 4;
  h *= 60;
  if (h < 0) h += 360;
  return { h, s: s * 100, l: l * 100 };
}

/** HSL → RGB (`h` 0–360, `s`/`l` 0–100). */
function hslToRgb(h: number, s: number, l: number): [number, number, number] {
  const hn = ((h % 360) + 360) % 360;
  const sn = clamp(s, 0, 100) / 100;
  const ln = clamp(l, 0, 100) / 100;
  const c = (1 - Math.abs(2 * ln - 1)) * sn;
  const x = c * (1 - Math.abs(((hn / 60) % 2) - 1));
  const m = ln - c / 2;
  let rgb: [number, number, number];
  if (hn < 60) rgb = [c, x, 0];
  else if (hn < 120) rgb = [x, c, 0];
  else if (hn < 180) rgb = [0, c, x];
  else if (hn < 240) rgb = [0, x, c];
  else if (hn < 300) rgb = [x, 0, c];
  else rgb = [c, 0, x];
  return [(rgb[0] + m) * 255, (rgb[1] + m) * 255, (rgb[2] + m) * 255];
}

/** Hex → HSV (picker); niepoprawny hex → `null`. */
export function hexToHsv(hex: string): Hsv | null {
  const rgb = hexToRgb(hex);
  if (!rgb) return null;
  const { h, s, l } = rgbToHsl(rgb[0], rgb[1], rgb[2]);
  // `rgbToHsl` zwraca s/l w 0–100; HSV liczymy na ułamkach (v = max, s = 1 - min/max).
  const lf = l / 100;
  const v = lf + (s / 100) * Math.min(lf, 1 - lf);
  const sv = v === 0 ? 0 : 2 * (1 - lf / v);
  return { h, s: clamp(sv * 100, 0, 100), v: clamp(v * 100, 0, 100) };
}

/** HSV → hex; `h` jest zawijane, `s`/`v` clampowane do 0–100. */
export function hsvToHex(h: number, s: number, v: number): string {
  const vn = clamp(v, 0, 100) / 100;
  const sn = clamp(s, 0, 100) / 100;
  const l = vn * (1 - sn / 2);
  const sl = l === 0 || l === 1 ? 0 : (vn - l) / Math.min(l, 1 - l);
  const [r, g, b] = hslToRgb(h, sl * 100, l * 100);
  return rgbToHex(r, g, b);
}

/**
 * Derivuje zmienne palety custom z jednego hexa.
 * Powierzchnie: stała jasność (ciemne) + odcień wejścia, saturacja ≤ 32%.
 * Poświaty: triplety `"R G B"` z własnymi zakresami saturacji.
 */
export function deriveCustomPalette(hex: string): Record<string, string> {
  const rgb = hexToRgb(hex);
  if (!rgb) return {};
  const { h, s } = rgbToHsl(rgb[0], rgb[1], rgb[2]);
  const surface = (lightness: number) =>
    rgbToHex(...hslToRgb(h, Math.min(s, SURFACE_MAX_SAT), lightness));
  const glow = (shift: number, minSat: number, maxSat: number, lightness: number) =>
    hslToRgb(h + shift, clamp(s, minSat, maxSat), lightness)
      .map((c) => Math.round(c))
      .join(" ");
  return {
    "--color-app": surface(6),
    "--color-app-top": surface(8),
    "--color-app-mid": surface(6),
    "--color-app-bottom": surface(4.5),
    "--color-panel": surface(9.5),
    "--color-panel-deep": surface(8),
    "--color-control": surface(13),
    "--v2-glow-1": glow(0, 18, 70, 56),
    "--v2-glow-2": glow(28, 22, 65, 50),
    "--v2-glow-3": glow(-18, 16, 55, 40),
  };
}
