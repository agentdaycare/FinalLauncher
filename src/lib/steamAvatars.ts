/**
 * Cache awatarów Steam — **raz na sesję, per konto**.
 * `steam_avatar` czyta plik z `avatarcache` i koduje go do base64; bez cache każde
 * zamontowanie wiersza (karta B, dialog kont) wołałoby backend ponownie.
 * Trzymamy `Promise`, nie gotowy string, więc dwa równoległe montowania tego samego
 * konta czekają na jedno `invoke`. Wartość `null` (brak pliku) też jest cache'owana —
 * inicjał zostaje na stałe, bez ponawiania przy każdym renderze.
 */
import { steamAvatar } from "./api";

const cache = new Map<string, Promise<string | null>>();

export function getSteamAvatar(steamId64: string): Promise<string | null> {
  const cached = cache.get(steamId64);
  if (cached) return cached;
  const request = steamAvatar(steamId64);
  cache.set(steamId64, request);
  return request;
}
