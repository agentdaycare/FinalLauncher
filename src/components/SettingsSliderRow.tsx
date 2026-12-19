/** Suwak liczbowy: etykieta nad wierszem `flex items-center gap-3` + wartość po prawej.
 *  Wspólny dla sekcji Dock i Biblioteka w oknie ustawień.
 *  `compact` (T4, 2026-12-11): etykieta i wartość w jednej linii nad suwakiem,
 *  mniejsze odstępy — tylko kategoria Dock w oknie głównym. Tor suwaka zostaje
 *  natywny (wspólne klasy), więc `compact` zmienia wyłącznie układ i typografię. */
export function SliderRow({
  label,
  min,
  max,
  step,
  value,
  format,
  onChange,
  compact = false,
}: {
  label: string;
  min: number;
  max: number;
  step: number;
  value: number;
  format: (v: number) => string;
  onChange: (v: number) => void;
  compact?: boolean;
}) {
  if (compact) {
    return (
      <div className="flex flex-col gap-0.5">
        <div className="flex items-baseline justify-between gap-3 pl-0.5">
          <span className="text-xs font-medium text-ink">{label}</span>
          <span className="shrink-0 whitespace-nowrap text-xs tabular-nums text-muted">
            {format(value)}
          </span>
        </div>
        <input
          type="range"
          min={min}
          max={max}
          step={step}
          value={value}
          onChange={(e) => onChange(Number(e.target.value))}
          className="w-full min-w-0 accent-accent"
          aria-label={label}
        />
      </div>
    );
  }
  return (
    <div className="flex flex-col gap-1.5">
      <span className="pl-0.5 text-sm font-medium text-ink">{label}</span>
      <div className="flex items-center gap-3">
        <input
          type="range"
          min={min}
          max={max}
          step={step}
          value={value}
          onChange={(e) => onChange(Number(e.target.value))}
          className="min-w-0 flex-1 accent-accent"
          aria-label={label}
        />
        <span className="w-12 shrink-0 whitespace-nowrap text-right text-sm tabular-nums text-muted">
          {format(value)}
        </span>
      </div>
    </div>
  );
}
