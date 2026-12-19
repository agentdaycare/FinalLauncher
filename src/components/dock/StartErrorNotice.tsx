/**
 * Wspólny komunikat „Nie udało się uruchomić” dla trzech miejsc docka
 * (`Dock` kafel, `DockSearch` wiersz, docelowo każde miejsce ze startem gry).
 *
 * Warstwa `absolute` wewnątrz **istniejącego** kontenera: nie zmienia layoutu,
 * rozmiaru ani pozycji okna docka (kapsuła jest mała i zawsze na wierzchu).
 * Gaszenie po ~4 s robi `useStartError` (`src/lib/startError.ts`).
 */
import type { CSSProperties } from "react";
import { t } from "../../lib/i18n";

export default function StartErrorNotice({
  variant = "tile",
  style,
}: {
  /** `tile` — pełne pokrycie kafla; `row` — pigułka przy prawej krawędzi wiersza. */
  variant?: "tile" | "row";
  /** Kształt overlay'a — kafel w docku przekazuje `SQUIRCLE_CLIP_STYLE`, bo
   *  `overflow-hidden` zszedł z `<button>` (squircle przycina samą grafikę). */
  style?: CSSProperties;
}) {
  return (
    <span
      role="status"
      style={style}
      className={
        "pointer-events-none absolute z-10 flex items-center justify-center bg-panel-deep/95 px-1 text-center font-semibold leading-tight text-danger text-status " +
        (variant === "tile" ? "inset-0" : "inset-y-0 right-0 rounded-md")
      }
    >
      {t("dock.launchFailed")}
    </span>
  );
}
