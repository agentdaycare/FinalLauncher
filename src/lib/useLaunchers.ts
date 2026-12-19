/**
 * Launchery — wspólna logika karty C dla `LinkedLaunchers` (classic) i
 * `LinkedLaunchersV2` (wariant v2). Wydzielone 1:1 z `LinkedLaunchers.tsx`:
 * równoległe `list_launchers` + `launcher_icons_all`, placeholder z mocka na
 * pierwszy render, sortowanie (zainstalowane najpierw, potem alfabetycznie),
 * start launchera z blokadą „w locie" i stan błędu. Komponenty odpowiadają
 * wyłącznie za wygląd (logo marek: `launcherBrands.ts`).
 */
import { useEffect, useState } from "react";
import { launchers as placeholderLaunchers } from "../data/mock";
import { launcherIconsAll, launchLauncher, listLaunchers, type LauncherStatus } from "./api";

/** Pierwszy render = placeholder z mocka (brak migotania), potem `list_launchers`. */
const PLACEHOLDER: LauncherStatus[] = placeholderLaunchers.map((l) => ({
  id: l.id,
  name: l.name,
  installed: l.installed,
  exe: null,
}));

/** Kolejność panelu: najpierw zainstalowane, potem niezainstalowane; w obu grupach
 *  alfabetycznie po `name` (locale „pl", bez rozróżniania wielkości liter) — nie po `id`.
 *  Jedno miejsce sortowania: placeholder (pierwszy render) i odpowiedź backendu. */
export function sortLaunchers(list: LauncherStatus[]): LauncherStatus[] {
  return [...list].sort(
    (a, b) =>
      Number(b.installed) - Number(a.installed) ||
      a.name.localeCompare(b.name, "pl", { sensitivity: "base" }),
  );
}

export interface Launchers {
  items: LauncherStatus[];
  /** Trwa pierwsze pobranie listy (`aria-busy`). */
  loading: boolean;
  /** `"load"` = nie udało się odczytać listy, `"launch"` = nie udało się uruchomić. */
  failure: "load" | "launch" | null;
  /** Launcher w trakcie startu — blokada kolejnych klików. */
  busyId: string | null;
  /** Data URL ikony z `.exe` per `id`; pusty obiekt = wszystkie kafle na SVG/literze. */
  icons: Record<string, string>;
  /** Start launchera (no-op przy trwającym starcie). */
  launch: (id: string) => void;
}

export function useLaunchers(): Launchers {
  const [items, setItems] = useState<LauncherStatus[]>(() => sortLaunchers(PLACEHOLDER));
  const [loading, setLoading] = useState(true);
  const [failure, setFailure] = useState<"load" | "launch" | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [icons, setIcons] = useState<Record<string, string>>({});

  useEffect(() => {
    let cancelled = false;
    // Jedno wywołanie po listę i jedno po wszystkie ikony — równolegle.
    // Backend serializuje ekstrakcję ikon wewnątrz `launcher_icons_all`,
    // więc panel nie odpala N wywołań `launcher_icon` per kafel.
    Promise.all([listLaunchers(), launcherIconsAll()])
      .then(([fetched, iconMap]) => {
        if (cancelled) return;
        if (fetched.length > 0) setItems(sortLaunchers(fetched)); // pusty wynik → zostaje placeholder
        setIcons(iconMap);
        setFailure(null);
      })
      .catch(() => {
        if (!cancelled) setFailure("load");
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);

  const launch = (id: string) => {
    if (busyId !== null) return;
    setBusyId(id);
    setFailure(null);
    launchLauncher(id)
      .then((ok) => {
        if (!ok) setFailure("launch");
      })
      .finally(() => setBusyId(null));
  };

  return { items, loading, failure, busyId, icons, launch };
}
