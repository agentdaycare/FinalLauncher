# FinalLauncher

Launcher gier dla Windows: zbiera biblioteki ze Steam, Epic Games, EA, GOG, Battle.net, Ubisoft, itch.io, Rockstar, Xbox/Minecraft i innych, pokazuje okładki i ikony, uruchamia gry jednym kliknięciem i utrzymuje czytelny dock nad uruchomioną grą.

Zbudowany na Tauri v2 (Rust) + React + TypeScript + Tailwind CSS. Instalator NSIS dla bieżącego użytkownika — nie wymaga uprawnień administratora.

## Pobieranie

Najnowszy instalator: [Releases](https://github.com/agentdaycare/FinalLauncher/releases/latest).

- Windows 10/11 x64, WebView2 (instalator pobiera runtime, jeśli go brakuje).
- Plik `FinalLauncher_<wersja>_x64-setup.exe` instaluje aplikację w `%LOCALAPPDATA%\FinalLauncher` i dodaje skróty w Menu Start i na Pulpicie.
- Odinstalowanie domyślnie zostawia bibliotekę gier i ustawienia użytkownika.
- Aplikacja sama sprawdza, czy w Releases jest nowsza wersja (Ustawienia → Ogólne → „Sprawdź aktualizacje”).

## Budowa ze źródeł

Wymagania: Node.js 20+, Rust (stable, MSVC), Visual Studio Build Tools.

```powershell
npm install
npm run tauri dev      # tryb deweloperski
npm run tauri build -- --bundles nsis   # instalator NSIS w src-tauri\target\release\bundle\nsis\
```

Bramki przed commitem:

```powershell
npm run build
cd src-tauri; $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"; cargo check; cargo test
```

Wersję podbija się jednym skryptem (wszystkie manifesty + ostrzeżenie o wpisie w `CHANGELOG.md`):

```powershell
powershell -NoProfile -File scripts\bump-version.ps1 -Version 0.1.35
```

## Licencja

Brak ustalonej licencji — wszelkie prawa zastrzeżone przez autora.
