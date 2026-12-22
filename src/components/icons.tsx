/**
 * Czyste ikony SVG inline (bez emoji, bez zewnętrznych bibliotek).
 * Wzorce: docs/projekty/propozycje_ui/GEMINI_v1.html + GEMINI_dock_v1.html.
 */

export function BrandMark({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" aria-hidden="true">
      <path d="M5 4h14v3.2H8.6v3.6h8.2V14H8.6v6H5V4z" fill="currentColor" />
    </svg>
  );
}

export function PlayIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 10 12" aria-hidden="true">
      <path d="M1.5 1v10l8-5-8-5z" fill="currentColor" />
    </svg>
  );
}

export function SearchIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <circle cx="6.5" cy="6.5" r="4.5" stroke="currentColor" strokeWidth="1.6" />
      <path d="m10 10 4 4" stroke="currentColor" strokeWidth="1.6" />
    </svg>
  );
}

/** Błąd (skan biblioteki, nieudana operacja) — trójkąt z wykrzyknikiem, ta sama
 *  grubość linii co `SearchIcon` (1.6) i bazowy viewBox 16. */
export function AlertIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M8 2.4 14 13H2L8 2.4z"
        stroke="currentColor"
        strokeWidth="1.6"
        strokeLinejoin="round"
      />
      <path d="M8 6.4v3" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
      <circle cx="8" cy="11.4" r="0.9" fill="currentColor" />
    </svg>
  );
}

export function ChevronIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M6 3.5 10.5 8 6 12.5"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function CheckIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="m3 8.5 3.2 3L13 4.5"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Pin (pinezka) — menu kontekstowe kafelka: przypnij/odepnij.
 *  `filled` = stan przypięty (łeb wypełniony `currentColor`, kolor z tokenu). */
export function PinIcon({ className, filled = false }: { className?: string; filled?: boolean }) {
  return (
    <svg
      className={className}
      viewBox="0 0 16 16"
      fill={filled ? "currentColor" : "none"}
      aria-hidden="true"
    >
      <path
        d="M5.5 2h5M6.5 2v3.4L4.6 8.4h6.8L9.5 5.4V2M8 8.5V14"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Oko — menu kontekstowe kafelka: ukryj/pokaż. Opcjonalne `off` dokłada
 *  przekreślenie (przełącznik widoczności hasła w v2); bez `off` render jest
 *  identyczny jak dotąd, więc classic nie zmienia glifu. */
export function EyeIcon({ className, off = false }: { className?: string; off?: boolean }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M1.8 8S4.2 3.9 8 3.9 14.2 8 14.2 8 11.8 12.1 8 12.1 1.8 8 1.8 8z"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
      />
      <circle cx="8" cy="8" r="2" stroke="currentColor" strokeWidth="1.5" />
      {off && (
        <path d="M2.6 2.6l10.8 10.8" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" />
      )}
    </svg>
  );
}

/** Serce — menu kontekstowe kafelka: ulubione. */
export function HeartIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M8 13.3 3.3 8.9a3 3 0 0 1 0-4.3 3 3 0 0 1 4.3 0l.4.4.4-.4a3 3 0 0 1 4.3 0 3 3 0 0 1 0 4.3L8 13.3z"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Obrazek (rama, słońce, góry) — menu kontekstowe kafelka: zmiana okładki. */
export function ImageIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <rect x="2" y="2.5" width="12" height="11" rx="1.5" stroke="currentColor" strokeWidth="1.5" />
      <circle cx="5.8" cy="5.8" r="1.1" fill="currentColor" />
      <path
        d="M2.5 11.5 6 8.5l2.5 2 2.5-2 2.5 2"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/** Strzałka w kółko (reset) — menu kontekstowe kafelka: „Przywróć domyślną" grafikę. */
export function ResetIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M8 2.8a5.2 5.2 0 1 1-5.2 5.2"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
      />
      <path
        d="M6 1.5 8.2 2.8 6 4.1"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function CaretDownIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 12 8" fill="none" aria-hidden="true">
      <path d="M1.5 1.5 6 6l4.5-4.5" stroke="currentColor" strokeWidth="1.6" strokeLinecap="round" />
    </svg>
  );
}

/* --- Launchery (ikony 48 px, siatka 3×2) --- */

export function SteamIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 32 32" aria-hidden="true">
      <circle cx="16" cy="16" r="13.5" fill="currentColor" />
      <circle cx="20" cy="11.5" r="4.6" fill="#252830" />
      <circle cx="20" cy="11.5" r="2.3" fill="currentColor" />
      <circle cx="10.5" cy="20.5" r="3.6" fill="#252830" />
      <path d="m12.5 18.5 5-5" stroke="#252830" strokeWidth="2.4" />
    </svg>
  );
}

export function EpicIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 32 32" aria-hidden="true" shapeRendering="geometricPrecision">
      <path d="M6 3h20v21l-10 5-10-5V3z" fill="currentColor" />
      {/* „EPIC” jako blokowe prostokąty: <text> rozmywał się przy skalowaniu ikony
          (viewBox 32 → 48 px); wektorowy znak graficzny pozostaje ostry w każdym rozmiarze. */}
      <g fill="#252830">
        {/* E */}
        <rect x="7" y="10" width="1.4" height="8" />
        <rect x="7" y="10" width="4" height="1.4" />
        <rect x="7" y="13.3" width="3.2" height="1.4" />
        <rect x="7" y="16.6" width="4" height="1.4" />
        {/* P */}
        <rect x="12.5" y="10" width="1.4" height="8" />
        <rect x="12.5" y="10" width="3.6" height="1.4" />
        <rect x="12.5" y="13.3" width="3.6" height="1.4" />
        <rect x="14.7" y="10" width="1.4" height="4.7" />
        {/* I */}
        <rect x="18" y="10" width="1.4" height="8" />
        {/* C */}
        <rect x="21" y="10" width="1.4" height="8" />
        <rect x="21" y="10" width="4" height="1.4" />
        <rect x="21" y="16.6" width="4" height="1.4" />
      </g>
    </svg>
  );
}

export function RockstarIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 32 32"
      aria-hidden="true"
      shapeRendering="geometricPrecision"
      textRendering="geometricPrecision"
    >
      <path d="M7 4h18v19l-9 6-9-6V4z" fill="currentColor" />
      <text x="16" y="18" textAnchor="middle" fill="#252830" fontSize="10" fontWeight="900" fontFamily="Segoe UI, Arial">
        R★
      </text>
    </svg>
  );
}

export function GogIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 32 32"
      aria-hidden="true"
      shapeRendering="geometricPrecision"
      textRendering="geometricPrecision"
    >
      <rect x="4" y="5" width="24" height="22" rx="3" fill="none" stroke="currentColor" strokeWidth="2.2" />
      <text x="16" y="16" textAnchor="middle" fill="currentColor" fontSize="8.5" fontWeight="900" fontFamily="Segoe UI, Arial">
        gog
      </text>
      <text x="16" y="23" textAnchor="middle" fill="currentColor" fontSize="5.5" fontWeight="700" fontFamily="Segoe UI, Arial">
        .com
      </text>
    </svg>
  );
}

export function EaIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 32 32"
      aria-hidden="true"
      shapeRendering="geometricPrecision"
      textRendering="geometricPrecision"
    >
      <circle cx="16" cy="16" r="13.5" fill="currentColor" />
      <text x="16" y="20" textAnchor="middle" fill="#252830" fontSize="11.5" fontWeight="900" fontStyle="italic" fontFamily="Segoe UI, Arial">
        EA
      </text>
    </svg>
  );
}

export function UbisoftIcon({ className }: { className?: string }) {
  return (
    <svg
      className={className}
      viewBox="0 0 32 32"
      aria-hidden="true"
      shapeRendering="geometricPrecision"
      textRendering="geometricPrecision"
    >
      <circle cx="16" cy="12.5" r="8.5" fill="none" stroke="currentColor" strokeWidth="2.4" />
      <circle cx="16.5" cy="13" r="3.5" fill="none" stroke="currentColor" strokeWidth="2" />
      <text x="16" y="28" textAnchor="middle" fill="currentColor" fontSize="5.2" fontWeight="800" letterSpacing="0.4" fontFamily="Segoe UI, Arial">
        UBISOFT
      </text>
    </svg>
  );
}

/* --- Badge źródła gry (template kafla, patrz TileTemplate) --- */

export function SourceBadgeIcon({
  source,
  className,
}: {
  source: string;
  className?: string;
}) {
  /** Normalizowane dopasowanie: backend/wpisy mogą podawać "Epic Games", "epic-games" itd. */
  const key = source.toLowerCase();
  if (key.includes("epic")) return <EpicIcon className={className} />;
  if (key.includes("steam")) return <SteamIcon className={className} />;
  if (key.includes("gog")) return <GogIcon className={className} />;
  if (key.includes("ea")) return <EaIcon className={className} />;
  if (key.includes("ubisoft")) return <UbisoftIcon className={className} />;
  // "battle" / "battlenet": brak ikony SVG → null (fallback tekstowy w SourceBadge).
  return null;
}

/* --- Dock (ikony 30 px w przyciskach 36 px) --- */

export function DockSearchIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 28 28" fill="none" aria-hidden="true">
      <circle cx="12.2" cy="12.2" r="7.2" stroke="currentColor" strokeWidth="2.2" />
      <path d="m17.6 17.6 5.6 5.6" stroke="currentColor" strokeWidth="2.4" strokeLinecap="round" />
    </svg>
  );
}

export function CloseIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 12 12" fill="none" aria-hidden="true">
      <path d="M2 2l8 8M10 2l-8 8" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" />
    </svg>
  );
}

export function UsersIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 30 28" fill="none" aria-hidden="true">
      <circle cx="11.5" cy="9.2" r="4.3" fill="currentColor" />
      <path d="M3.8 22.2c0-3.7 3.4-6.4 7.7-6.4s7.7 2.7 7.7 6.4v1.1H3.8v-1.1z" fill="currentColor" />
      <circle cx="19.5" cy="9.4" r="3.4" stroke="currentColor" strokeWidth="1.9" />
      <path
        d="M20.2 15.8c3.4.3 6 2.5 6 5.6v1h-4.6"
        stroke="currentColor"
        strokeWidth="1.9"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function GridIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 28 28" fill="none" aria-hidden="true">
      <rect x="4.5" y="4.5" width="7.8" height="7.8" rx="1.8" stroke="currentColor" strokeWidth="2.1" />
      <rect x="15.7" y="4.5" width="7.8" height="7.8" rx="1.8" stroke="currentColor" strokeWidth="2.1" />
      <rect x="4.5" y="15.7" width="7.8" height="7.8" rx="1.8" stroke="currentColor" strokeWidth="2.1" />
      <rect x="15.7" y="15.7" width="7.8" height="7.8" rx="1.8" stroke="currentColor" strokeWidth="2.1" />
    </svg>
  );
}

/** Zębatka — jedyny wzór zębatki w całej aplikacji (TitleBar 16 px, MainWindow 16 px,
 *  Dock 30 px). Grubość linii jest stała w jednostkach viewBox (1.8/24), więc skaluje
 *  się proporcjonalnie do rozmiaru ikony. */
export function GearIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <circle cx="12" cy="12" r="6.2" stroke="currentColor" strokeWidth="1.8" />
      <circle cx="12" cy="12" r="2.5" stroke="currentColor" strokeWidth="1.8" />
      <path
        d="M18.2 12h2M12 18.2v2M5.8 12h-2M12 5.8v-2M16.38 16.38l1.42 1.42M16.38 7.62l1.42-1.42M7.62 16.38l-1.42 1.42M7.62 7.62L6.2 6.2"
        stroke="currentColor"
        strokeWidth="2"
        strokeLinecap="round"
      />
    </svg>
  );
}

/** Ołówek — edycja/zarządzanie kontami Steam (przypinanie, kolejność, usuwanie).
 *  Stroke-only, ten sam viewBox i grubość linii co `GearIcon` (1.8/24). */
export function PencilIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <path
        d="m14.8 4.9 4.3 4.3M4.2 19.8l1-4.4 9.9-9.9a1.6 1.6 0 0 1 2.3 0l1.1 1.1a1.6 1.6 0 0 1 0 2.3l-9.9 9.9-4.4 1z"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

/* --- Tryb app/dock --- */

/** Pasek docka: poziomy prostokąt zaokrąglony + dwa punkty aplikacji w środku. */
export function DockModeIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <rect x="2.5" y="8.5" width="19" height="7" rx="3.5" stroke="currentColor" strokeWidth="1.8" />
      <circle cx="9.5" cy="12" r="1.25" fill="currentColor" />
      <circle cx="14.5" cy="12" r="1.25" fill="currentColor" />
    </svg>
  );
}

/** Strzałka w górę w okręgu — aktualizacja (przycisk topbara w `UpdateBanner`).
 *  Stroke-only, ten sam viewBox i grubość linii co `GearIcon`/`PencilIcon` (1.8/24). */
export function UpdateIcon({ className }: { className?: string }) {
  return (
    <svg className={className} viewBox="0 0 24 24" fill="none" aria-hidden="true">
      <circle cx="12" cy="12" r="9" stroke="currentColor" strokeWidth="1.8" />
      <path
        d="M12 16.5V8M8.2 11.5 12 7.7l3.8 3.8"
        stroke="currentColor"
        strokeWidth="1.8"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}
