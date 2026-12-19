import { useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent } from "react";
import { t } from "../lib/i18n";
import { hexToHsv, hsvToHex, normalizeHex } from "../lib/customPalette";

/**
 * Modalny picker „Własny kolor" w panelu ustawień (v2).
 *
 * Wybrany hex jest **bazą palety**, nie osobnym akcentem: `Zastosuj` woła
 * `applyCustomPalette(hex)`, a powierzchnie i poświaty gradientu derivuje
 * `customPalette.ts`. Picker jest czysto lokalny (draft hue/s/v/hex) — dopóki
 * nie klikniesz Zastosuj, ustawienia zostają nietknięte; Anuluj/X/overlay
 * zamyka bez zmian. Escape obsługuje `SettingsDialog` (zamyka picker, nie panel).
 */

/** Siatka presetów 6×3 — jedyne nowe kolory poza tokenami. */
const PRESETS: readonly string[] = [
  "#5b7cfa", "#4aa8ff", "#35c0d6", "#2fbf8f", "#6cbf3f", "#a8c93a",
  "#e0b13e", "#f08b3c", "#e5604c", "#e05278", "#d957c7", "#a970ff",
  "#7c6cff", "#5f5ae0", "#8a93a8", "#a58f7c", "#5a8f7b", "#4f6f8f",
];

/** Ile slotów „Ostatnio wybrane" (tyle samo, ile trzyma `ui_palette_recent`). */
const RECENT_SLOTS = 6;

/** Wysokość kwadratu SV w px (szerokość 100%, wysokość stała). */
const SV_HEIGHT = 150;

const SWATCH =
  "h-[28px] w-[28px] rounded-[7px] border transition-shadow focus-visible:outline focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-accent";

export default function ColorPickerDialog({
  initialHex,
  recent,
  onApply,
  onCancel,
}: {
  /** Baza bieżącej palety (`uiPaletteCustom`) — punkt startowy draftu. */
  initialHex: string;
  /** `uiPaletteRecent` — klik wypełnionego slotu ustawia draft. */
  recent: readonly string[];
  onApply: (hex: string) => void;
  onCancel: () => void;
}) {
  const initial = hexToHsv(initialHex) ?? { h: 258, s: 66, v: 94 };
  const [hue, setHue] = useState(initial.h);
  const [sat, setSat] = useState(initial.s);
  const [val, setVal] = useState(initial.v);
  /** Tekst pola HEX bez `#`, uppercase; może być chwilowo niepoprawny. */
  const [hexText, setHexText] = useState(initialHex.replace("#", "").toUpperCase());

  const svRef = useRef<HTMLDivElement>(null);
  const hueRef = useRef<HTMLDivElement>(null);

  /** Kanoniczny kolor draftu z HSV (SV/hue/presety aktualizują też HEX). */
  const draftHex = hsvToHex(hue, sat, val);
  /** Poprawność pola HEX na żywo; `Zastosuj` bierze wartość stąd, nie z HSV. */
  const parsedHex = normalizeHex(hexText);

  /** Ustawia HSV + zsynchronizowany HEX (jedno źródło prawdy dla kontrolek). */
  const setHsv = (h: number, s: number, v: number) => {
    const next = hsvToHex(h, s, v);
    setHue(h);
    setSat(s);
    setVal(v);
    setHexText(next.replace("#", "").toUpperCase());
  };

  /* --- Kwadrat SV: przeciąganie z pointer capture ------------------------- */
  const updateSv = (event: ReactPointerEvent<HTMLDivElement>) => {
    const rect = svRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0 || rect.height === 0) return;
    const x = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    const y = Math.min(1, Math.max(0, (event.clientY - rect.top) / rect.height));
    setHsv(hue, Math.round(x * 100), Math.round((1 - y) * 100));
  };

  const onSvPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    updateSv(event);
  };

  const onSvPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    updateSv(event);
  };

  const onSvPointerEnd = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };

  /* --- Suwak odcienia ----------------------------------------------------- */
  const updateHue = (event: ReactPointerEvent<HTMLDivElement>) => {
    const rect = hueRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0) return;
    const x = Math.min(1, Math.max(0, (event.clientX - rect.left) / rect.width));
    // 360° zawijamy do 359.99, żeby wskaźnik nie skakał na drugi koniec.
    setHsv(Math.min(359.99, x * 360), sat, val);
  };

  const onHuePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    updateHue(event);
  };

  const onHuePointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!event.currentTarget.hasPointerCapture(event.pointerId)) return;
    updateHue(event);
  };

  const onHuePointerEnd = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.currentTarget.hasPointerCapture(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };

  /* --- Pole HEX ----------------------------------------------------------- */
  const onHexChange = (raw: string) => {
    const cleaned = raw.replace(/[^0-9a-fA-F]/g, "").slice(0, 6).toUpperCase();
    setHexText(cleaned);
    // HSV synchronizujemy dopiero przy pełnym kolorze — inaczej 3-cyfrowy
    // shorthand przeskakiwałby w trakcie pisania szóstego znaku.
    if (cleaned.length === 6) {
      const parsed = normalizeHex(cleaned);
      const hsv = parsed ? hexToHsv(parsed) : null;
      if (hsv) {
        setHue(hsv.h);
        setSat(hsv.s);
        setVal(hsv.v);
      }
    }
  };

  const apply = () => {
    const hex = normalizeHex(hexText);
    if (hex) onApply(hex);
  };

  const selectHex = (hex: string) => {
    const hsv = hexToHsv(hex);
    if (hsv) setHsv(hsv.h, hsv.s, hsv.v);
  };

  return (
    <div
      className="absolute inset-0 z-20 grid transform-gpu place-items-center bg-black/45"
      onClick={onCancel}
    >
      <div
        role="dialog"
        aria-modal="true"
        aria-label={t("settings.colorPicker.title")}
        onClick={(event) => event.stopPropagation()}
        className="flex w-[300px] flex-col gap-3 border border-white/10 bg-panel p-4 shadow-[0_24px_60px_rgb(0_0_0/0.6)] v2-sq-lg"
      >
        {/* Nagłówek: tytuł + X (jak nagłówek panelu ustawień) */}
        <div className="flex items-center justify-between">
          <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("settings.colorPicker.title")}
          </h3>
          <button
            type="button"
            onClick={onCancel}
            aria-label={t("settings.colorPicker.cancel")}
            className="grid h-6 w-6 place-items-center rounded-md text-muted hover:bg-control hover:text-ink"
          >
            <svg viewBox="0 0 12 12" className="h-3 w-3" aria-hidden="true">
              <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
            </svg>
          </button>
        </div>

        {/* 1) Kwadrat SV: nasycenie w poziomie, jasność w pionie. */}
        <div
          ref={svRef}
          role="slider"
          aria-label={t("settings.colorPicker.title")}
          aria-valuetext={draftHex}
          tabIndex={0}
          onPointerDown={onSvPointerDown}
          onPointerMove={onSvPointerMove}
          onPointerUp={onSvPointerEnd}
          onPointerCancel={onSvPointerEnd}
          style={{
            backgroundImage:
              "linear-gradient(to top, #000, transparent), " +
              `linear-gradient(to right, #fff, hsl(${Math.round(hue)} 100% 50%))`,
            height: SV_HEIGHT,
          }}
          className="relative w-full touch-none select-none overflow-hidden rounded-md border border-white/10 v2-sq-sm"
        >
          <span
            aria-hidden="true"
            style={{ left: `${sat}%`, top: `${100 - val}%` }}
            className="pointer-events-none absolute h-[18px] w-[18px] -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_1px_4px_rgb(0_0_0/0.65)]"
          />
        </div>

        {/* 2) Suwak odcienia (0–360°). */}
        <div
          ref={hueRef}
          role="slider"
          aria-label={t("settings.colorPicker.title")}
          aria-valuemin={0}
          aria-valuemax={360}
          aria-valuenow={Math.round(hue)}
          tabIndex={0}
          onPointerDown={onHuePointerDown}
          onPointerMove={onHuePointerMove}
          onPointerUp={onHuePointerEnd}
          onPointerCancel={onHuePointerEnd}
          style={{
            backgroundImage:
              "linear-gradient(to right, #f00 0%, #ff0 17%, #0f0 33%, #0ff 50%, #00f 67%, #f0f 83%, #f00 100%)",
          }}
          className="relative h-3 w-full touch-none select-none rounded-full border border-white/10"
        >
          <span
            aria-hidden="true"
            style={{ left: `${(hue / 360) * 100}%` }}
            className="pointer-events-none absolute top-1/2 h-[18px] w-[4px] -translate-x-1/2 -translate-y-1/2 rounded-full bg-white shadow-[0_1px_3px_rgb(0_0_0/0.6)]"
          />
        </div>

        {/* 3) Pole HEX: prefix `#` + input; walidacja na żywo. */}
        <div className="flex flex-col gap-1">
          <span className="pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("settings.colorPicker.hex")}
          </span>
          <div
            className={
              "flex h-8 items-center gap-1 rounded-md border bg-panel px-2 text-value " +
              (parsedHex ? "border-white/12 focus-within:border-white/60" : "border-danger")
            }
          >
            <span aria-hidden="true" className="text-muted">
              #
            </span>
            <input
              value={hexText}
              onChange={(e) => onHexChange(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") apply();
              }}
              aria-label={t("settings.colorPicker.hex")}
              aria-invalid={!parsedHex}
              spellCheck={false}
              autoComplete="off"
              maxLength={6}
              className="min-w-0 flex-1 bg-transparent uppercase tracking-[0.06em] text-ink outline-none placeholder:text-muted"
            />
          </div>
          {!parsedHex && (
            <span role="alert" className="pl-0.5 text-xs leading-[1.4] text-danger">
              {t("settings.colorPicker.invalidHex")}
            </span>
          )}
        </div>

        {/* 4) Presety 6×3 — klik ustawia draft, nie zamyka. */}
        <div className="flex flex-col gap-1.5">
          <span className="pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("settings.colorPicker.presets")}
          </span>
          <div className="grid grid-cols-6 gap-1.5">
            {PRESETS.map((preset) => (
              <button
                key={preset}
                type="button"
                aria-label={preset}
                aria-pressed={normalizeHex(preset) === draftHex}
                onClick={() => selectHex(preset)}
                style={{ backgroundColor: preset }}
                className={
                  SWATCH +
                  " " +
                  (normalizeHex(preset) === draftHex
                    ? "border-white/15 ring-2 ring-white/70"
                    : "border-white/15 hover:border-white/40")
                }
              />
            ))}
          </div>
        </div>

        {/* 5) Ostatnio wybrane: 6 slotów, puste = dashed bez akcji. */}
        <div className="flex flex-col gap-1.5">
          <span className="pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
            {t("settings.colorPicker.recent")}
          </span>
          <div className="flex gap-1.5">
            {Array.from({ length: RECENT_SLOTS }, (_, i) => {
              const hex = recent[i];
              if (!hex) {
                return (
                  <span
                    key={`empty-${i}`}
                    aria-hidden="true"
                    className="h-[28px] w-[28px] rounded-[7px] border border-dashed border-white/10"
                  />
                );
              }
              return (
                <button
                  key={hex}
                  type="button"
                  aria-label={hex}
                  onClick={() => selectHex(hex)}
                  style={{ backgroundColor: hex }}
                  className={SWATCH + " cursor-pointer border-white/15 hover:border-white/40"}
                />
              );
            })}
          </div>
        </div>

        {/* 6) Stopka: Anuluj / Zastosuj. */}
        <div className="flex items-center justify-end gap-2 pt-0.5">
          <button
            type="button"
            onClick={onCancel}
            className="h-8 rounded-md border border-white/12 px-3 text-xs text-muted transition-colors hover:border-white/20 hover:text-ink"
          >
            {t("settings.colorPicker.cancel")}
          </button>
          <button
            type="button"
            onClick={apply}
            disabled={!parsedHex}
            className="h-8 rounded-md border border-white/25 bg-white/10 px-3 text-xs text-ink transition-colors hover:bg-white/15 disabled:pointer-events-none disabled:opacity-50"
          >
            {t("settings.colorPicker.apply")}
          </button>
        </div>
      </div>
    </div>
  );
}
