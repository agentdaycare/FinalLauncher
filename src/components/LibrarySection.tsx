/**
 * Sekcja „Biblioteka" w oknie ustawień:
 * - lista ścieżek platform (pole tekstowe + Wykryj / Przeglądaj… / Test).
 * Ścieżki czytane z configu (`platform_paths`), zapis on blur przez
 * `set_platform_path`; błędy backendu → komunikat w UI, nie w konsoli.
 */
import { useEffect, useRef, useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import {
  PLATFORM_PATH_KEYS,
  detectPlatformPath,
  getPlatformPaths,
  setPlatformPath,
  testPlatformPath,
  type PlatformPathKey,
  type PlatformPaths,
} from "../lib/api";
import { t } from "../lib/i18n";

/** Komunikat per platforma: kolor kropki/tekstu + klucz i18n. */
type RowStatus = {
  ok: boolean;
  msg: "testOk" | "testFail" | "detectOk" | "detectFail" | "saveError";
};

/** Jeden wiersz platformy: nazwa + pole ścieżki + 4 akcje. */
function PlatformRow({
  platform,
  path,
  draft,
  detected,
  busy,
  status,
  onDraft,
  onDetect,
  onBrowse,
  onTest,
  onSave,
  onSavePress,
  onBlur,
}: {
  platform: PlatformPathKey;
  /** Ścieżka zapisana w configu ("" = brak wpisu). */
  path: string;
  draft: string;
  /** Wynik cichej detekcji dla platformy bez zapisanej ścieżki (badge „auto"). */
  detected?: string;
  busy: boolean;
  status: RowStatus | null;
  onDraft: (v: string) => void;
  onDetect: () => void;
  onBrowse: () => void;
  onTest: () => void;
  onSave: () => void;
  /** `onMouseDown` na „Zapisz": czyści `dirty`, żeby blur pola nie zapisał drugi raz. */
  onSavePress: () => void;
  onBlur: () => void;
}) {
  // Źródło wartości: zapis w configu → „ręczna"; samo wykrycie → „auto".
  const source: "auto" | "manual" | null = path
    ? "manual"
    : detected && draft === detected
      ? "auto"
      : null;
  // Puste pole nie może po cichu usuwać wpisu: przy istniejącej ścieżce „Zapisz"
  // jest zablokowany, dopóki użytkownik czegoś nie wpisze.
  const draftClean = draft.trim();
  const emptyRemoval = draftClean === "" && path !== "";
  const saveDisabled = busy || draftClean === path || emptyRemoval;
  // Aktywna wartość pola: stan testu „testing" nakłada się na busy.
  const cls =
    "h-7 min-w-0 flex-1 rounded-md border bg-panel px-2 text-xs text-ink outline-none " +
    "placeholder:text-muted focus:border-accent " +
    (status && !status.ok ? "border-danger" : "border-line-strong");
  // shrink-0 + whitespace-nowrap: etykiety („Przeglądaj…") nie łamią się ani nie
  // kurczą; trzy przyciski + gap-1.5 mieszczą się w ~190 px, wiersz 414 px OK.
  const btn =
    "shrink-0 whitespace-nowrap rounded-md border border-line-strong px-1.5 py-1 text-hint text-muted transition-colors " +
    "hover:border-line-strong hover:text-ink disabled:pointer-events-none disabled:opacity-60";
  return (
    <div className="flex flex-col gap-1 rounded-lg border border-line bg-panel-deep p-2.5">
      {/* Nagłówek wiersza: nazwa platformy + wynik ostatniego testu */}
      <div className="flex h-4 items-center gap-1.5 pl-0.5">
        <span className="text-sm font-medium text-ink">
          {t(`settings.library.platform.${platform}`)}
        </span>
        {source && (
          <span className="rounded-sm border border-line px-1 text-[9px] uppercase tracking-[0.4px] text-muted">
            {t(`settings.library.source.${source}`)}
          </span>
        )}
        {status && (
          <>
            <span
              aria-hidden="true"
              className={`h-1.5 w-1.5 rounded-full ${status.ok ? "bg-success" : "bg-danger"}`}
            />
            <span className={`text-status ${status.ok ? "text-success" : "text-danger"}`}>
              {t(`settings.library.${status.msg}`)}
            </span>
          </>
        )}
      </div>
      <div className="flex items-center gap-1.5">
        <input
          type="text"
          value={draft}
          onChange={(e) => onDraft(e.target.value)}
          onBlur={onBlur}
          placeholder={t("settings.library.autoDetect")}
          aria-label={t(`settings.library.platform.${platform}`)}
          className={cls}
        />
        <button type="button" className={btn} disabled={busy} onClick={onDetect}>
          {t("settings.library.detect")}
        </button>
        <button type="button" className={btn} disabled={busy} onClick={onBrowse}>
          {t("settings.library.browse")}
        </button>
        <button type="button" className={btn} disabled={busy} onClick={onTest}>
          {t("settings.library.test")}
        </button>
        <button
          type="button"
          className={btn}
          disabled={saveDisabled}
          onMouseDown={onSavePress}
          onClick={onSave}
        >
          {t("settings.library.save")}
        </button>
      </div>
    </div>
  );
}

/**
 * Cała sekcja: suwak TTL + edytor ścieżek. Stan `null` = ładowanie z configu.
 * `hideHeader` — kategoria „Ścieżki platform" w Ustawieniach ma już tytuł
 * w nawigacji, więc nagłówek „Biblioteka" dublowałby go; poza dialogiem
 * (domyślnie) nagłówek zostaje bez zmian.
 */
export default function LibrarySection({ hideHeader = false }: { hideHeader?: boolean }) {
  const [paths, setPaths] = useState<PlatformPaths | null>(null); // zapisane wartości
  const [drafts, setDrafts] = useState<Partial<Record<PlatformPathKey, string>>>({}); // pola tekstowe
  const [busy, setBusy] = useState<Partial<Record<PlatformPathKey, boolean>>>({}); // blokada przycisków
  const [statuses, setStatuses] = useState<Partial<Record<PlatformPathKey, RowStatus>>>({});
  // Cicha detekcja dla platform bez zapisanej ścieżki (badge „auto"); nie zapisuje configu.
  const [detected, setDetected] = useState<Partial<Record<PlatformPathKey, string>>>({});
  // Flaga „użytkownik realnie edytował pole": tylko wtedy blur zapisuje.
  const dirty = useRef<Partial<Record<PlatformPathKey, boolean>>>({});
  // Licznik „wersji" statusu per platforma: zapis (blur) czyści status tylko,
  // jeśli od jego startu nikt go nie nadpisał — inaczej klik w „Test" tuż po
  // zmianie pola kasowałby świeży wynik testu (zaobserwowany brak feedbacku).
  const statusSeq = useRef<Partial<Record<PlatformPathKey, number>>>({});

  /** Ustawia status wiersza, unieważniając oczekujące czyszczenie z zapisu. */
  const putStatus = (platform: PlatformPathKey, s: RowStatus) => {
    statusSeq.current[platform] = (statusSeq.current[platform] ?? 0) + 1;
    setStatuses((st) => ({ ...st, [platform]: s }));
  };

  // Wczytanie ścieżek z configu; pola startują od zapisanych wartości. Dla
  // platform bez wpisu robimy cichą detekcję (bez statusu i bez zapisu) — wynik
  // wypełnia pole i daje badge „auto", dopóki użytkownik go nie zapisze.
  useEffect(() => {
    let alive = true;
    void getPlatformPaths().then(async (loadedPaths) => {
      if (!alive) return;
      setPaths(loadedPaths);
      setDrafts({ ...loadedPaths });
      const missing = PLATFORM_PATH_KEYS.filter((p) => !loadedPaths[p]);
      if (missing.length === 0) return;
      const results = await Promise.allSettled(missing.map((p) => detectPlatformPath(p)));
      if (!alive) return;
      const found: Partial<Record<PlatformPathKey, string>> = {};
      for (let i = 0; i < missing.length; i += 1) {
        const result = results[i];
        if (result.status === "fulfilled" && result.value) found[missing[i]] = result.value;
      }
      setDetected(found);
      setDrafts((d) => {
        const next = { ...d };
        // Pole w międzyczasie wypełnione przez użytkownika zostaje bez zmian.
        for (const p of PLATFORM_PATH_KEYS) {
          if (!next[p] && found[p]) next[p] = found[p];
        }
        return next;
      });
    });
    return () => {
      alive = false;
    };
  }, []);

  /** Zapisuje wartość `value` dla platformy; `""` usuwa wpis. Optymistycznie,
   *  błąd backendu → powrót do poprzedniej ścieżki + komunikat w wierszu.
   *  Zwraca sukces (`true` także, gdy nie było czego zapisywać) — `runTest`
   *  przerywa po nieudanym zapisie auto-detekcji.
   *  `manageBusy=false` dla wywołań w środku dłuższej akcji (Test po detekcji). */
  const savePath = async (
    platform: PlatformPathKey,
    value: string,
    manageBusy = true,
  ): Promise<boolean> => {
    const clean = value.trim();
    if ((paths?.[platform] ?? "") === clean) return true;
    const prev = paths;
    setPaths((p) => ({ ...p, [platform]: clean || undefined }));
    if (manageBusy) setBusy((b) => ({ ...b, [platform]: true }));
    const seq = statusSeq.current[platform] ?? 0; // stan statusu na start zapisu
    try {
      await setPlatformPath(platform, clean || null);
      // Ścieżka się zmieniła — stary wynik testu przestaje być aktualny,
      // ale nie kasujemy statusu, jeśli ktoś w międzyczasie ustawił nowy.
      if ((statusSeq.current[platform] ?? 0) === seq) {
        setStatuses((s) => {
          const next = { ...s };
          delete next[platform];
          return next;
        });
      }
      return true;
    } catch {
      setPaths(prev);
      putStatus(platform, { ok: false, msg: "saveError" });
      return false;
    } finally {
      if (manageBusy) setBusy((b) => ({ ...b, [platform]: false }));
    }
  };

  /** Wykryj: backend → ewentualny zapis; brak wyniku → komunikat. */
  const detect = async (platform: PlatformPathKey) => {
    if (busy[platform]) return;
    setBusy((b) => ({ ...b, [platform]: true }));
    try {
      const found = await detectPlatformPath(platform);
      if (found) {
        dirty.current[platform] = false;
        setDrafts((d) => ({ ...d, [platform]: found }));
        // Udane wykrycie → zielony badge „Wykryto". putStatus (nie setStatuses)
        // unieważnia oczekujące czyszczenie z zapisu; błąd zapisu nadpisze go
        // komunikatem saveError.
        putStatus(platform, { ok: true, msg: "detectOk" });
        await savePath(platform, found);
      } else {
        // Brak wyniku → zawsze widoczny stan „Nie wykryto" (czerwony).
        putStatus(platform, { ok: false, msg: "detectFail" });
      }
    } finally {
      setBusy((b) => ({ ...b, [platform]: false }));
    }
  };

  /** Przeglądaj…: systemowy wybór katalogu → wstawienie do pola + zapis. */
  const browse = async (platform: PlatformPathKey) => {
    if (busy[platform]) return;
    setBusy((b) => ({ ...b, [platform]: true }));
    try {
      const dir = await open({ directory: true });
      if (typeof dir === "string" && dir.trim()) {
        dirty.current[platform] = false;
        setDrafts((d) => ({ ...d, [platform]: dir }));
        await savePath(platform, dir);
      } // anulowanie dialogu → cicho, bez komunikatu
    } catch {
      // Dialog niedostępny (np. dev w przeglądarce) — komunikat zamiast crashu.
      putStatus(platform, { ok: false, msg: "saveError" });
    } finally {
      setBusy((b) => ({ ...b, [platform]: false }));
    }
  };

  /** Test: walidacja AKTUALNEJ wartości pola (draft) przez backend → zielony/
   *  czerwony wskaźnik; wynik ustawiany zawsze, niezależnie od trwającego zapisu.
   *  Puste pole → najpierw auto-detekcja (jak „Wykryj": wpis do pola + zapis),
   *  potem test wykrytej ścieżki; brak wyniku detekcji → `detectFail` (nie test). */
  const runTest = async (platform: PlatformPathKey) => {
    if (busy[platform]) return;
    setBusy((b) => ({ ...b, [platform]: true }));
    try {
      let path = (drafts[platform] ?? "").trim();
      if (!path) {
        const found = await detectPlatformPath(platform);
        if (!found) {
          putStatus(platform, { ok: false, msg: "detectFail" });
          return;
        }
        dirty.current[platform] = false;
        setDrafts((d) => ({ ...d, [platform]: found }));
        // Zapis nieudany → saveError zostaje w wierszu; nie testujemy
        // ścieżki, której config nie przyjął.
        const saved = await savePath(platform, found, false);
        if (!saved) return;
        path = found;
      }
      const ok = await testPlatformPath(platform, path);
      putStatus(platform, { ok, msg: ok ? "testOk" : "testFail" });
    } finally {
      setBusy((b) => ({ ...b, [platform]: false }));
    }
  };

  return (
    <section className={"flex flex-col gap-3 " + (hideHeader ? "mt-0" : "mt-4")}>
      {!hideHeader && (
        <h3 className="m-0 pl-0.5 text-xs font-semibold uppercase tracking-[0.6px] text-muted">
          {t("settings.librarySection")}
        </h3>
      )}
      {/* Ścieżki platform: wiersze czekają na odczyt configu */}
      <div className="flex flex-col gap-1.5">
        <span className="pl-0.5 text-sm font-medium text-ink">
          {t("settings.library.pathsSection")}
        </span>
        {paths !== null &&
          PLATFORM_PATH_KEYS.map((p) => (
            <PlatformRow
              key={p}
              platform={p}
              path={paths[p] ?? ""}
              draft={drafts[p] ?? ""}
              detected={detected[p]}
              busy={busy[p] ?? false}
              status={statuses[p] ?? null}
              onDraft={(v) => {
                dirty.current[p] = true;
                setDrafts((d) => ({ ...d, [p]: v }));
              }}
              onDetect={() => void detect(p)}
              onBrowse={() => void browse(p)}
              onTest={() => void runTest(p)}
              onSavePress={() => {
                // mousedown przed blur: blur nie zapisze drugi raz.
                dirty.current[p] = false;
              }}
              onSave={() => {
                dirty.current[p] = false;
                void savePath(p, drafts[p] ?? "");
              }}
              onBlur={() => {
                // Blur zapisuje tylko realną edycję użytkownika — samo
                // wykrycie (auto) nie trafia do configu bez decyzji.
                if (!dirty.current[p]) return;
                dirty.current[p] = false;
                // Ten sam warunek co `saveDisabled`: puste pole przy
                // istniejącym wpisie nie usuwa go po cichu.
                const v = (drafts[p] ?? "").trim();
                if (v === "" && (paths[p] ?? "") !== "") return;
                void savePath(p, drafts[p] ?? "");
              }}
            />
          ))}
      </div>
    </section>
  );
}
