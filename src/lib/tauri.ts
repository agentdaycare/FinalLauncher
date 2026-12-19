/**
 * Bezpieczne wołania Tauri — w dev w czystej przeglądarce API nie istnieje,
 * więc wszystko jest strzeżone i nie rzuca.
 */
export function hasTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

async function currentWindow() {
  const { getCurrentWindow } = await import("@tauri-apps/api/window");
  return getCurrentWindow();
}

export async function minimizeWindow(): Promise<void> {
  if (!hasTauri()) return;
  await currentWindow().then((w) => w.minimize());
}

export async function closeWindow(): Promise<void> {
  if (!hasTauri()) return;
  await currentWindow().then((w) => w.close());
}

export async function toggleMaximizeWindow(): Promise<void> {
  if (!hasTauri()) return;
  await currentWindow().then((w) => w.toggleMaximize());
}

export async function isWindowMaximized(): Promise<boolean> {
  if (!hasTauri()) return false;
  return currentWindow().then((w) => w.isMaximized());
}

/** Subskrypcja zmiany rozmiaru okna (także maksymalizacja/przywrócenie). */
export async function onWindowResized(cb: () => void): Promise<() => void> {
  if (!hasTauri()) return () => {};
  const win = await currentWindow();
  return win.onResized(() => cb());
}
