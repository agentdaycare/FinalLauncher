/**
 * Normalizacja tekstu do wyszukiwania w taśmie docka.
 *
 * Zachowanie legacy: porównujemy tylko tytuł gry, bez aliasów; wielkość liter
 * i polskie znaki nie mają znaczenia (`ł` = `l`). NFKD rozkłada diakrytyki,
 * znaki łączące są usuwane, a litery bez dekompozycji mają jawną mapę.
 */
const LETTER_MAP: Record<string, string> = {
  "ł": "l",
  "Ł": "l",
  "ø": "o",
  "Ø": "o",
  "đ": "d",
  "Đ": "d",
  "æ": "ae",
  "Æ": "ae",
  "œ": "oe",
  "Œ": "oe",
  "ß": "ss",
};

export function normalizeSearchText(text: string): string {
  return text
    .replace(/[łŁøØđĐæÆœŒß]/g, (ch) => LETTER_MAP[ch] ?? ch)
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "")
    .toLowerCase();
}
