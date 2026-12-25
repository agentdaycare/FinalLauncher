# FinalLauncher

**One launcher for all your games on Windows.** FinalLauncher gathers the games from your installed launchers (Steam, Epic Games, EA, GOG, Battle.net, Ubisoft, Amazon Games, itch.io, Rockstar, Xbox, Minecraft, Paradox and more) into one clean library. It shows covers and icons, launches any game with a single click, and keeps a handy dock floating above your other windows (it hides automatically while a game is in fullscreen).

Built with Tauri v2 (Rust) + React + TypeScript + Tailwind CSS. Per-user NSIS installer — no administrator rights needed.

---

## ⬇️ Download & install (English)

### **[Download FinalLauncher 0.1.47 for Windows →](https://github.com/agentdaycare/FinalLauncher/releases/download/v0.1.47/FinalLauncher_0.1.47_x64-setup.exe)**

All versions and releases: **[Releases page →](https://github.com/agentdaycare/FinalLauncher/releases)**

**Don't know GitHub? It's simple:**
1. Click the big download link above — the file `FinalLauncher_0.1.47_x64-setup.exe` will be saved to your *Downloads* folder. (The *Releases page* link is only for when you want an older version or patch notes.)
2. Double-click the downloaded file and follow the installer.
3. Launch FinalLauncher from the Start Menu or Desktop shortcut.

Good to know:
- **Windows 10/11 x64.** WebView2 runtime is downloaded automatically if it's missing.
- If Windows SmartScreen shows a warning ("Windows protected your PC"), click **More info → Run anyway** — the installer is not signed with a paid certificate yet.
- Installs to `%LOCALAPPDATA%\FinalLauncher` for the current user; shortcuts are added to Start Menu and Desktop.
- **Updates are automatic:** FinalLauncher checks for a newer version by itself and installs it with one click ("Install update" — no installer window, the app simply restarts in the new version). Manual check: *Settings → General → Check for updates*.
- Uninstalling keeps your game library and settings by default.

### Screenshots

![FinalLauncher — main window](screenshots/main-en.png)

*Main window — all your games in one library, with covers, launcher filters and search.*

![FinalLauncher — dock pinned at the top of the screen](screenshots/dock-en.png)

*Dock pinned at the top of the screen — a compact floating strip of game icons.*

### The dock

The dock is FinalLauncher's signature feature. Close the main window with **×** and instead of quitting, the app turns into a compact floating capsule of game icons that stays **on top of your other windows** — it automatically hides when a game goes fullscreen, so it never covers your gameplay.

- **Stays out of your way:** the dock hides itself automatically while a game is fullscreen and comes back as soon as you return to your desktop.
- **Pin it anywhere:** attach it to the top, bottom, left or right edge of the screen, or drag it off the edge and let it float wherever you want.
- **Fits any library:** if there are more games than fit in the capsule, scroll or use the arrows to cycle through them.
- **Search and settings built in:** find a game straight from the dock and open the dock's own settings popup without opening the full window.
- Click an icon to launch a game; use the grid button to return to the full library window.

### Features

- One library for **Steam, Epic Games, EA, GOG, Battle.net, Ubisoft, Amazon Games, itch.io, Rockstar, Xbox, Minecraft, Paradox** and other launchers — detected automatically.
- Automatic artwork: covers, icons and backgrounds (local game files, Steam CDN, SteamGridDB and more), with the option to set your own images.
- One-click launch, recently played, search, launcher filters and a configurable grid.
- **Steam account switcher:** switch between Steam accounts with one click from the account switcher menu (Steam restarts on the chosen account), and **assign a specific Steam account to a game — launching that game switches the account automatically.**
- Themes: colour palettes, background styles and intensities, dock size and behaviour.
- Interface in **Polish and English**.

### Build from source

Requirements: Node.js 20+, Rust (stable, MSVC), Visual Studio Build Tools.

```powershell
npm install
npm run tauri dev                        # development mode
npm run tauri build -- --bundles nsis    # NSIS installer in src-tauri\target\release\bundle\nsis\
```

Checks before committing:

```powershell
npm run build
cd src-tauri; $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"; cargo check; cargo test
```

Version bump (all manifests + warning if `CHANGELOG.md` has no entry):

```powershell
powershell -NoProfile -File scripts\bump-version.ps1 -Version 0.1.47
```

---

## ⬇️ Pobierz i zainstaluj (Polski)

### **[Pobierz FinalLauncher 0.1.47 dla Windows →](https://github.com/agentdaycare/FinalLauncher/releases/download/v0.1.47/FinalLauncher_0.1.47_x64-setup.exe)**

Wszystkie wersje i wydania: **[Strona wydań (Releases) →](https://github.com/agentdaycare/FinalLauncher/releases)**

**Nie znasz GitHuba? To proste:**
1. Kliknij duży link „Pobierz” powyżej — plik `FinalLauncher_0.1.47_x64-setup.exe` zapisze się w folderze *Pobrane*. (Link do *strony wydań* służy tylko wtedy, gdy chcesz starszą wersję albo listę zmian.)
2. Kliknij dwukrotnie pobrany plik i przejdź przez instalator.
3. Uruchom FinalLauncher ze skrótu w Menu Start albo na Pulpicie.

Dobrze wiedzieć:
- **Windows 10/11 x64.** Runtime WebView2 jest pobierany automatycznie, jeśli go brakuje.
- Jeśli Windows SmartScreen pokaże ostrzeżenie („Windows chronił Twój komputer”), kliknij **Więcej informacji → Uruchom mimo to** — instalator nie jest jeszcze podpisany płatnym certyfikatem.
- Instaluje się w `%LOCALAPPDATA%\FinalLauncher` dla bieżącego użytkownika; skróty trafiają do Menu Start i na Pulpit.
- **Aktualizacje są automatyczne:** FinalLauncher sam sprawdza, czy jest nowsza wersja, i instaluje ją jednym kliknięciem („Zainstaluj aktualizację” — bez okna instalatora, aplikacja po prostu wraca w nowej wersji). Ręczne sprawdzenie: *Ustawienia → Ogólne → Sprawdź aktualizacje*.
- Odinstalowanie domyślnie zostawia bibliotekę gier i ustawienia.

### Zrzuty ekranu

![FinalLauncher — okno główne](screenshots/main-en.png)

*Okno główne — wszystkie gry w jednej bibliotece, z okładkami, filtrami launcherów i wyszukiwaniem.*

![FinalLauncher — dock przypięty u góry ekranu](screenshots/dock-en.png)

*Dock przypięty u góry ekranu — kompaktowy, pływający pasek ikon gier.*

### Dock

Dock to znak rozpoznawczy FinalLaunchera. Zamknij okno główne przyciskiem **×**, a zamiast zamykać aplikację zmieni się ona w kompaktową, pływającą kapsułę z ikonami gier, która zostaje **na wierzchu innych okien** — automatycznie chowa się, gdy gra działa na pełnym ekranie, więc nigdy nie zasłania rozgrywki.

- **Nie przeszkadza w grze:** dock automatycznie chowa się, gdy gra działa na pełnym ekranie, i wraca, gdy wrócisz do pulpitu.
- **Przypnij gdzie chcesz:** do górnej, dolnej, lewej albo prawej krawędzi ekranu; oderwij od krawędzi i przeciągnij w dowolne miejsce, żeby swobodnie pływał.
- **Pomieści każdą bibliotekę:** jeśli gier jest więcej niż mieści się w kapsule, przewijaj ją kółkiem albo strzałkami.
- **Wyszukiwanie i ustawienia pod ręką:** znajdź grę prosto z docka i otwórz jego własne ustawienia bez otwierania pełnego okna.
- Kliknij ikonę, żeby uruchomić grę; przycisk siatki wraca do pełnego okna biblioteki.

### Funkcje

- Jedna biblioteka dla **Steam, Epic Games, EA, GOG, Battle.net, Ubisoft, Amazon Games, itch.io, Rockstar, Xbox, Minecraft, Paradox** i innych launcherów — wykrywanych automatycznie.
- Automatyczne grafiki: okładki, ikony i tła (z plików gry, Steam CDN, SteamGridDB i innych), z możliwością ustawienia własnych obrazów.
- Uruchamianie jednym kliknięciem, ostatnio grane, wyszukiwanie, filtry launcherów i konfigurowalna siatka.
- **Przełącznik kont Steam:** jednym kliknięciem w menu przełączania zmieniasz aktywne konto Steam (Steam restartuje się na wybrane konto) oraz **przypisujesz konkretne konto Steam do gry — uruchomienie tej gry automatycznie przełącza konto.**
- Motywy: palety kolorów, typy i intensywność tła, rozmiar i zachowanie docka.
- Interfejs po **polsku i angielsku**.

### Budowa ze źródeł

Wymagania: Node.js 20+, Rust (stable, MSVC), Visual Studio Build Tools.

```powershell
npm install
npm run tauri dev                        # tryb deweloperski
npm run tauri build -- --bundles nsis    # instalator NSIS w src-tauri\target\release\bundle\nsis\
```

Bramki przed commitem:

```powershell
npm run build
cd src-tauri; $env:Path = "$env:USERPROFILE\.cargo\bin;$env:Path"; cargo check; cargo test
```

Podbicie wersji (wszystkie manifesty + ostrzeżenie o braku wpisu w `CHANGELOG.md`):

```powershell
powershell -NoProfile -File scripts\bump-version.ps1 -Version 0.1.47
```

---

## License / Licencja

[MIT](LICENSE) © 2026 AgentDaycare
