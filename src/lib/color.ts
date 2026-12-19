/**
 * Kolor wiodący z obrazu (okładka/ikona) — bez zależności, przez canvas.
 * Używane do tła kafelka, gdy brak okładki: gradient z koloru ikony .exe.
 */

const SAMPLE = 32;

interface Bucket {
  r: number;
  g: number;
  b: number;
  weight: number;
}

/** Ładuje obraz do <img> (działa też dla data URL). Rzuca przy błędzie dekodowania. */
function loadImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.decoding = "async";
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("Nie udało się zdekodować obrazu"));
    img.src = src;
  });
}

/** Prostokątne podobieństwo kolorów do zgrubnego grupowania (bez kmeans). */
function bucketKey(r: number, g: number, b: number): number {
  return ((r >> 4) << 8) | ((g >> 4) << 4) | (b >> 4);
}

/**
 * Dominujący kolor obrazu jako `rgb(...)`.
 * Pomija piksele przezroczyste, prawie czarne i prawie białe — ikony exe mają dużo tła.
 */
export async function dominantColor(src: string): Promise<string | null> {
  if (typeof document === "undefined") return null;

  let img: HTMLImageElement;
  try {
    img = await loadImage(src);
  } catch {
    return null;
  }

  const canvas = document.createElement("canvas");
  canvas.width = SAMPLE;
  canvas.height = SAMPLE;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) return null;

  ctx.clearRect(0, 0, SAMPLE, SAMPLE);
  ctx.drawImage(img, 0, 0, SAMPLE, SAMPLE);

  let data: Uint8ClampedArray;
  try {
    data = ctx.getImageData(0, 0, SAMPLE, SAMPLE).data;
  } catch {
    return null;
  }

  const buckets = new Map<number, Bucket>();
  for (let i = 0; i < data.length; i += 4) {
    const a = data[i + 3]!;
    if (a < 128) continue;
    const r = data[i]!;
    const g = data[i + 1]!;
    const b = data[i + 2]!;
    const max = Math.max(r, g, b);
    const min = Math.min(r, g, b);
    if (max < 40 || min > 225) continue; // czarne/białe tło
    // Kolorowe i średnio jasne piksele ważą więcej niż szare.
    const saturation = (max - min) / max;
    const weight = 0.25 + saturation;
    const key = bucketKey(r, g, b);
    const acc = buckets.get(key);
    if (acc) {
      acc.r += r * weight;
      acc.g += g * weight;
      acc.b += b * weight;
      acc.weight += weight;
    } else {
      buckets.set(key, { r: r * weight, g: g * weight, b: b * weight, weight });
    }
  }

  if (buckets.size === 0) return null;

  let best: Bucket | null = null;
  for (const bucket of buckets.values()) {
    if (!best || bucket.weight > best.weight) best = bucket;
  }
  if (!best) return null;

  const r = Math.round(best.r / best.weight);
  const g = Math.round(best.g / best.weight);
  const b = Math.round(best.b / best.weight);
  return `rgb(${r} ${g} ${b})`;
}

/** Tło kafelka: gradient z koloru wiodącego do ciemnego panelu. */
export function gradientFrom(color: string): string {
  return `linear-gradient(160deg, color-mix(in srgb, ${color} 55%, transparent) 0%, color-mix(in srgb, ${color} 18%, transparent) 45%, rgb(17 20 24 / 0.92) 100%)`;
}
