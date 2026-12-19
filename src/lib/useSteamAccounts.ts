/**
 * Konta Steam — wspólna logika karty B dla `SteamSwitcher` (classic) i
 * `SteamSwitcherV2` (wariant v2). Wydzielone 1:1 z `SteamSwitcher.tsx`:
 * pobranie `list_steam_accounts`, stan początkowy z mocka, przypięcia
 * (`pinned_steam_accounts`) z auto-przypięciem tylko przy świeżej instalacji,
 * przełączanie konta z blokadą „w locie" i powiadomieniem kafli gier.
 * Komponenty odpowiadają wyłącznie za wygląd.
 */
import { useEffect, useState } from "react";
import type { SteamAccount } from "../data/mock";
import { activeSteamAccount, steamAccounts as mockSteamAccounts } from "../data/mock";
import { listSteamAccounts, switchSteamAccount, STEAM_ACCOUNTS_CHANGED } from "./api";
import {
  MAX_PINNED_STEAM_ACCOUNTS,
  getPinnedSteamAccountsRaw,
  loadSettings,
  useSettings,
} from "./settings";

export interface SteamAccounts {
  /** Wszystkie konta z `loginusers.vdf` (pusty wynik = brak kont). */
  accounts: SteamAccount[];
  /** Przypięte konta w kolejności użytkownika, maks. `MAX_PINNED_STEAM_ACCOUNTS`. */
  pinned: SteamAccount[];
  /** Aktywne (lub wybrane) konto — kafelek przełączany. */
  selectedId: string;
  /** Przełączenie w toku: blokada klików. */
  switching: boolean;
  /** Brak jakichkolwiek kont → jawny pusty stan, nie mock. */
  noAccounts: boolean;
  /** Przełączenie konta (no-op dla aktywnego i przy trwającej operacji). */
  select: (id: string) => void;
}

export function useSteamAccounts(): SteamAccounts {
  const { settings, prunePinnedSteamAccounts, setPinnedSteamAccounts } = useSettings();
  const pinnedIds = settings.pinnedSteamAccounts;
  // Stan początkowy = mock (brak migotania), potem podmiana na dane backendu.
  const [accounts, setAccounts] = useState<SteamAccount[]>(mockSteamAccounts);
  const [selectedId, setSelectedId] = useState(
    activeSteamAccount?.id ?? mockSteamAccounts[0]?.id ?? "",
  );
  // „W toku”: blokada klików, brak podwójnych wywołań przełączania.
  const [switching, setSwitching] = useState(false);

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const fetched = await listSteamAccounts();
      if (cancelled) return;
      // Pusty wynik (brak kont albo błąd backendu) → jawny pusty stan, nie mock.
      setAccounts(fetched);
      setSelectedId((current) =>
        fetched.some((a) => a.id === current)
          ? current
          : (fetched.find((a) => a.active)?.id ?? fetched[0]?.id ?? ""),
      );
      // Przy pustej odpowiedzi (możliwy błąd) nie ruszamy zapisanej listy.
      if (fetched.length === 0) return;
      // Konto z listy przypiętych, którego nie ma już w `loginusers.vdf`, wypada.
      prunePinnedSteamAccounts(fetched.map((a) => a.id));
      // Auto-przypięcie tylko przy świeżej instalacji: `null` = klucza
      // `pinned_steam_accounts` nie ma w configu (`[]` = użytkownik odpiął wszystko).
      await loadSettings();
      if (cancelled || getPinnedSteamAccountsRaw() !== null) return;
      const ordered = [...fetched].sort((a, b) =>
        a.name.localeCompare(b.name, "pl", { sensitivity: "base" }),
      );
      setPinnedSteamAccounts(ordered.slice(0, MAX_PINNED_STEAM_ACCOUNTS).map((a) => a.id));
    })();
    return () => {
      cancelled = true;
    };
  }, [prunePinnedSteamAccounts, setPinnedSteamAccounts]);

  const select = (id: string) => {
    if (switching || id === selectedId) return;
    setSelectedId(id);
    setSwitching(true);
    switchSteamAccount(id, true)
      .catch(() => undefined) // błąd obsługiwany w api.ts (console.warn)
      // Po przełączeniu (także nieudanym — wtedy odczyt zwróci stary stan) informujemy
      // kafle gier, by ponownie odczytały aktywne konto.
      .then(() => window.dispatchEvent(new Event(STEAM_ACCOUNTS_CHANGED)))
      .finally(() => setSwitching(false));
  };

  const byId = new Map(accounts.map((a) => [a.id, a]));
  const pinned = pinnedIds
    .map((id) => byId.get(id))
    .filter((a): a is SteamAccount => a !== undefined)
    .slice(0, MAX_PINNED_STEAM_ACCOUNTS);

  return {
    accounts,
    pinned,
    selectedId,
    switching,
    noAccounts: accounts.length === 0,
    select,
  };
}
