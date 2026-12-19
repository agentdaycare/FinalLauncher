/**
 * Squircle dla ikony kafla docka: `clipPath` w jednostkach `objectBoundingBox`,
 * nakładany na wrapper `<img>`/inicjału — sam `<button>` zostaje prostokątny
 * z `rounded-[10px]` (tło, ramka i cień hovera nie mogą być przycięte do krzywej).
 *
 * Dlaczego superelipsa, nie łuk kołowy: `border-radius` to ćwiartka okręgu, która
 * przechodzi w prostą z wyraźnym „szwem" (złamaniem krzywizny) — dokładnie to,
 * co odróżnia ikonę macOS od zwykłego `rounded`. Superelipsa
 * `|x|^n + |y|^n = 1` (n = 4,5) ma krzywiznę ciągłą na całym obwodzie i łagodne
 * przejście bok → narożnik; przy n ≈ 5 przypomina też skwarkl z iOS.
 *
 * Ścieżka policzona liczbowo (nie „na oko"): jednorazowy skrypt Node próbkował
 * t ∈ [0, 2π) w 72 krokach (co 5°), licząc
 * `x = 0.5 + 0.5·sign(cos t)·|cos t|^(2/n)`, `y = 0.5 + 0.5·sign(sin t)·|sin t|^(2/n)`
 * (parametryzacja spełniająca równanie superelipsy), zaokrąglenie do 4 miejsc.
 * Współrzędne są w 0..1, bo `clipPathUnits="objectBoundingBox"` skaluje je do kafla.
 */
import type { CSSProperties } from "react";

/** Identyfikator `clipPath` — jeden na okno docka, współdzielony przez wszystkie kafle. */
export const SQUIRCLE_CLIP_ID = "fl-squircle";

/** Styl wrappera ikony — tylko `clipPath`, bez promienia i tła (te ma `<button>`). */
export const SQUIRCLE_CLIP_STYLE: CSSProperties = { clipPath: `url(#${SQUIRCLE_CLIP_ID})` };

/** Wykładnik superelipsy; 4,5 = narożnik między „rounded" (2) a kwadratem (∞). */
export const SQUIRCLE_N = 4.5;

/** 72 punkty superelipsy `SQUIRCLE_N`, `objectBoundingBox` (0..1), 4 miejsca. */
const SQUIRCLE_PATH =
  "M 1 0.5 L 0.9992 0.669 L 0.9966 0.7296 L 0.9924 0.7742 L 0.9864 0.8104 L 0.9786 0.841 L 0.969 0.8674 L 0.9576 0.8906 L 0.9441 0.9108 L 0.9286 0.9286 L 0.9108 0.9441 L 0.8906 0.9576 L 0.8674 0.969 L 0.841 0.9786 L 0.8104 0.9864 L 0.7742 0.9924 L 0.7296 0.9966 L 0.669 0.9992 L 0.5 1 L 0.331 0.9992 L 0.2704 0.9966 L 0.2258 0.9924 L 0.1896 0.9864 L 0.159 0.9786 L 0.1326 0.969 L 0.1094 0.9576 L 0.0892 0.9441 L 0.0714 0.9286 L 0.0559 0.9108 L 0.0424 0.8906 L 0.031 0.8674 L 0.0214 0.841 L 0.0136 0.8104 L 0.0076 0.7742 L 0.0034 0.7296 L 0.0008 0.669 L 0 0.5 L 0.0008 0.331 L 0.0034 0.2704 L 0.0076 0.2258 L 0.0136 0.1896 L 0.0214 0.159 L 0.031 0.1326 L 0.0424 0.1094 L 0.0559 0.0892 L 0.0714 0.0714 L 0.0892 0.0559 L 0.1094 0.0424 L 0.1326 0.031 L 0.159 0.0214 L 0.1896 0.0136 L 0.2258 0.0076 L 0.2704 0.0034 L 0.331 0.0008 L 0.5 0 L 0.669 0.0008 L 0.7296 0.0034 L 0.7742 0.0076 L 0.8104 0.0136 L 0.841 0.0214 L 0.8674 0.031 L 0.8906 0.0424 L 0.9108 0.0559 L 0.9286 0.0714 L 0.9441 0.0892 L 0.9576 0.1094 L 0.969 0.1326 L 0.9786 0.159 L 0.9864 0.1896 L 0.9924 0.2258 L 0.9966 0.2704 L 0.9992 0.331 Z";

/**
 * Definicja `clipPath` — renderowana **raz** na górze drzewa docka.
 * SVG 0×0 z `position: absolute` i `pointer-events: none` nie łapie wskaźnika
 * (przeciąganie okna po tle kapsuły działa dalej) i nie wpływa na layout.
 */
export function SquircleClipDefs() {
  return (
    <svg
      aria-hidden="true"
      width={0}
      height={0}
      style={{ position: "absolute", width: 0, height: 0, pointerEvents: "none" }}
    >
      <defs>
        <clipPath id={SQUIRCLE_CLIP_ID} clipPathUnits="objectBoundingBox">
          <path d={SQUIRCLE_PATH} />
        </clipPath>
      </defs>
    </svg>
  );
}
