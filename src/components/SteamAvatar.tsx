import { useEffect, useState } from "react";
import { getSteamAvatar } from "../lib/steamAvatars";

interface Props {
  /** `SteamAccount.id` = `steam_id64` z backendu (mock ma `acc-*` — awatara nie ma). */
  id: string;
  /** Nazwa konta — źródło inicjału, dopóki nie ma obrazka. */
  name: string;
  /** Bok kwadratu w px. Domyślnie 26 — wariant v2 podaje 34 (karta B). */
  size?: number;
  /** Dodatkowe klasy nakładane na kwadrat (domyślnie brak — classic bez zmian). */
  className?: string;
}

/** Jedno źródło wyglądu awatara konta (karta B, `SteamAccountsDialog`):
 *  kwadrat **26×26 px** (v2: 34), `rounded-md` (6 px, DESIGN §3), `object-cover`.
 *  Bok idzie inline stylem, więc każdy wołający decyduje o rozmiarze, a domyślnik
 *  zostaje pikselowo ten sam co dotąd.
 *  Inicjał renderuje się od razu w tej samej geometrii, a `<img>` go podmienia,
 *  gdy awatar dojdzie — brak pustego kwadratu i brak przesunięcia layoutu.
 *  Pobranie jest fire-and-forget (`useEffect`), a `steamAvatars.ts` cache'uje
 *  wynik na całą sesję, więc render nigdy nie woła backendu drugi raz. */
export default function SteamAvatar({ id, name, size = 26, className }: Props) {
  const [src, setSrc] = useState<string | null>(null);

  useEffect(() => {
    let cancelled = false;
    void getSteamAvatar(id).then((url) => {
      if (!cancelled && url) setSrc(url);
    });
    return () => {
      cancelled = true;
    };
  }, [id]);

  return (
    <span
      className={
        "grid flex-shrink-0 place-items-center overflow-hidden rounded-md border border-edge bg-panel text-hint font-bold text-ink" +
        (className ? " " + className : "")
      }
      style={{ width: size, height: size }}
    >
      {src ? (
        <img
          src={src}
          alt=""
          aria-hidden="true"
          draggable={false}
          className="aspect-square h-full w-full object-cover"
        />
      ) : (
        <span aria-hidden="true">{name[0]?.toUpperCase()}</span>
      )}
    </span>
  );
}
