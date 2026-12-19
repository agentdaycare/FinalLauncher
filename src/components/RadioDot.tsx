/**
 * Kropka wyboru (radio) — jedna definicja dla całego UI: Ustawienia i import profilu.
 *
 * Ring 16 px z obwódką 1 px → wnętrze 14 px; kropka **8 px** (parzysta) daje po
 * 3 px marginesu, więc antyaliasing przy DPR 1/1,25 nie przesuwa jej wizualnie.
 * `self-start mt-0.5` zamiast `mt-px`: ring startuje 2 px od góry i trafia w środek
 * pierwszej linii etykiety (20 px) niezależnie od wyrównania rodzica — działa też
 * w wierszach rozciąganych (`items-center`/`fill`), gdzie `mt-px` liczyłby od środka.
 */
export default function RadioDot({ checked }: { checked: boolean }) {
  return (
    <span
      aria-hidden="true"
      className={
        "self-start mt-0.5 grid h-4 w-4 flex-shrink-0 place-items-center rounded-full border transition-colors " +
        (checked ? "border-white/50" : "border-white/20")
      }
    >
      {checked && <span className="h-2 w-2 rounded-full bg-ink" />}
    </span>
  );
}
