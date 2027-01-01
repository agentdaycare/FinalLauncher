# Patch notes — FinalLauncher

Format: [Keep a Changelog](https://keepachangelog.com/pl/1.1.0/), wersjonowanie [SemVer](https://semver.org/lang/pl/).
Każda nowa wersja instalatora = nowy wpis na górze. Wpis piszemy z perspektywy użytkownika, nie commita.

## [0.1.49] — 2027-01-01

### Poprawione
- **Dymek z nazwą gry na docku już nie wisi na ekranie.** Czasem po zjechaniu kursorem z kafla etykieta zostawała widoczna aż do następnego najechania (zdarzało się zwłaszcza przy pierwszym najechaniu po starcie albo przy szybkim ruchu między kaflami). Teraz każde żądanie pokazania i ukrycia dymka jest numerowane, a okno dymka chowa się zawsze po stronie aplikacji — starsze żądanie nie może już „wskrzesić" dymka ani zgubić polecenia ukrycia.
- **Ikony na docku nie przeskakują już po uruchomieniu gry.** Dock układa gry alfabetycznie (przypięte zostają na początku, w kolejności ustawionej ręcznie), a nie od ostatnio uruchamianej — start gry nie zmienia już pozycji kafli na taśmie.
- **Kafelek w bibliotece nie jest już ucinany u góry po najechaniu.** W pierwszym rzędzie siatki kafel unosił się pod krawędź przewijanego obszaru i górna krawędź (z zaokrągleniem i ramką) znikała — teraz nad pierwszym rzędem jest zapas, więc podniesienie widać w całości (dotyczy też obwódki fokusa z klawiatury).

## [0.1.47] — 2026-12-25

### Poprawione
- **Fortnite nie chciał się uruchomić z FinalLaunchera.** Sam plik `FortniteBootstrapper.exe` nie startuje gry, gdy zostanie uruchomiony bezpośrednio. FinalLauncher uruchamia teraz gry Epic z pełnym adresem ze skrótu przez klienta Epic (`com.epicgames.launcher://apps/…?action=launch`), a dopiero gdy to zawiedzie — bezpośrednio plik gry.
- **Kafelek Discord (aplikacja z Epic) nie dostaje już złej okładki.** Dla aplikacji instalowanych przez Epic jako AppProxy (katalog z `AppProxy.ini`, np. Discord) FinalLauncher nie pobiera automatycznie grafik ze SteamGridDB — kafelek korzysta z lokalnej ikony albo z ręcznie ustawionej okładki.

## [0.1.46] — 2026-12-25

### Poprawione
- **Fortnite nie uruchamiał się z FinalLaunchera.** Katalog `.egstore` Fortnite zawiera kilka manifestów — FinalLauncher brał pierwszy z brzegu, wskazujący nieaktualny `FortniteLauncher.exe`. Teraz wybiera najnowszy manifest (czyli `FortniteBootstrapper.exe`), więc „Graj” znowu uruchamia grę.

## [0.1.45] — 2026-12-25

### Poprawione
- **Fortnite znikał po aktualizacji Epic Games Launcher.** Nowy launcher Epic nie zapisuje już manifestów `.item` z listą gier, a Fortnite w niestandardowej bibliotece (`C:\EpicGames\Fortnite`) ma tylko `.egstore`. FinalLauncher dodatkowo czyta listę instalacji Epic (`LauncherInstalled.dat`) i odnajduje gry w bibliotekach użytkownika, także poza domyślnymi ścieżkami.

## [0.1.44] — 2026-12-25

### Poprawione
- **Ikona gry The Witcher 3: Wild Hunt — Remastered.** Gra ma teraz właściwą ikonę na docku i w bibliotece zamiast inicjałów „TW” — FinalLauncher odnajduje plik gry także w podkatalogach `bin\x64`, `bin\x64_dx11` i `bin\x64_dx12`.

### Zmienione
- **Ustawienia docka bez wyboru krawędzi.** Zniknęła opcja „Krawędź” (Góra/Dół/Lewo/Prawo/Swobodny) — dock sam przyciąga się do krawędzi ekranu tam, gdzie go przeciągniesz.

## [0.1.43] — 2026-12-22

### Dodane
- **Wykrywanie Minecraft (Java Edition).** Zainstalowana gra z Minecraft Launchera pojawia się w bibliotece jako kafel „Minecraft” (jeden, niezależnie od liczby pobranych wersji); „Graj” otwiera Minecraft Launcher. Niedokończone wersje (bez pliku gry) są pomijane.
- **Wykrywanie Minecraft for Windows (Bedrock).** Zainstalowana gra ze Sklepu Microsoft (wersja próbna też) pojawia się jako kafel „Minecraft for Windows”; „Graj” uruchamia ją bezpośrednio. Java i Bedrock to dwa osobne kafle.

### Zmienione
- **Ikona aktualizacji na górnym pasku.** Gdy jest nowsza wersja FinalLauncher, obok przycisku „Ustawienia” pojawia się przycisk „Aktualizacja” z wersją — jedno kliknięcie pobiera i instaluje aktualizację z podglądem postępu. Zastępuje dotychczasowy pasek powiadomienia.

## [0.1.42] — 2026-12-22

### Zmienione
- **Nowy identyfikator aplikacji AgentDaycare.** Wewnętrzny identyfikator instalacji
  i danych pomocniczych (profil podglądu, logi) to teraz
  `com.agentdaycare.finallauncher`. Biblioteka, ustawienia i zapisane konta zostają
  bez zmian.

## [0.1.41] — 2026-12-21

### Zmienione
- **Wydawca i licencja pod nazwą AgentDaycare.** Instalator i aplikacja pokazują
  wydawcę „AgentDaycare”, a licencja MIT jest podpisana
  „© 2026 AgentDaycare”.

## [0.1.40] — 2026-12-20

### Zmienione
- **Nowe repozytorium na GitHubie.** FinalLauncher jest teraz wydawany pod adresem
  `github.com/agentdaycare/FinalLauncher`; aktualizacje w aplikacji są sprawdzane
  z nowego repozytorium.

## [0.1.39] — 2026-12-19

### Poprawione
- **Wydanie testowe kanału aktualizacji** — weryfikacja cichej instalacji aktualizacji
  (bez okna instalatora) z poziomu aplikacji 0.1.38 (bez zmian funkcjonalnych
  względem 0.1.38).

## [0.1.38] — 2026-12-19

### Zmienione
- **Instalacja aktualizacji bez okna instalatora.** Po kliknięciu „Zainstaluj aktualizację”
  aktualizacja instaluje się w tle (wcześniej na kilka sekund pojawiało się okno
  z paskiem postępu). Postęp pobierania i instalacji nadal widać w aplikacji, a po
  zakończeniu FinalLauncher sam wraca w nowej wersji.

## [0.1.37] — 2026-12-19

### Poprawione
- **Wydanie testowe kanału aktualizacji** — weryfikacja instalacji aktualizacji z poziomu
  aplikacji (bez zmian funkcjonalnych względem 0.1.36).

## [0.1.36] — 2026-12-19

### Dodane
- **Aktualizacja jednym kliknięciem.** Gdy aplikacja wykryje nowszą wersję, przycisk
  „Zainstaluj aktualizację” (w pasku u góry albo w Ustawieniach → Ogólne) pobiera
  podpisany instalator z postępem pobierania, uruchamia cichą instalację i po jej
  zakończeniu FinalLauncher wraca już w nowej wersji. „Otwórz wydanie” nadal otwiera
  stronę pobierania w przeglądarce.

## [0.1.35] — 2026-12-19

### Dodane
- **Sprawdzanie, czy jest nowsza wersja FinalLauncher.** W Ustawieniach → Ogólne jest
  sekcja „Aktualizacje” z przyciskiem „Sprawdź aktualizacje”. Aplikacja pokazuje, że masz
  najnowszą wersję albo numer nowej wersji z przyciskiem „Otwórz wydanie”, który otwiera
  stronę pobierania w przeglądarce.
- **Ciche sprawdzanie po starcie.** Kilka sekund po uruchomieniu aplikacja sprawdza w tle
  wydania i przy dostępnej nowej wersji pokazuje dyskretny pasek z numerem wersji i
  przyciskiem „Otwórz wydanie”. Brak internetu niczego nie zakłóca.

## [0.1.34] — 2026-12-19

### Poprawione
- **Czytelne teksty w instalatorze i deinstalatorze.** Strona końcowa ma już tylko
  „Uruchom FinalLauncher” (bez pustego pola wyboru), deinstalator pokazuje polską etykietę
  usuwania profilu WebView2 i logów (biblioteka zostaje), a przy aktualizacji strona wyboru ma
  pełne polskie opisy.
- **Ścieżka instalacji w dokumentacji zgodna z instalatorem** — aplikacja instaluje się
  w `%LOCALAPPDATA%\FinalLauncher`, a nie w `%LOCALAPPDATA%\Programs\FinalLauncher`.

## [0.1.33] — 2026-12-19

### Poprawione
- **Właściwa ikona gier Epic, których launcherem jest wrapper wydawcy** (np. „Panic Room:
  Duchy Przeszłości” miało logo GameXP zamiast okładki gry). Ikona jest teraz brana
  z pliku `.ico` w katalogu gry, a nie z exe launchera; stare, błędnie wygenerowane
  ikony są automatycznie odświeżane przy pierwszym odczycie.

## [0.1.32] — 2026-12-19

### Poprawione
- **Ikony gier Epic wykrytych przez `.egstore` (np. „Panic Room: Duchy Przeszłości”).**
  Gra jest widoczna w bibliotece i na docku, ale ikona się nie tworzyła, bo szukanie
  pliku gry używało innego skanu niż główny skan biblioteki. Teraz oba korzystają
  z tego samego wykrywania (manifesty `.item` + fallback `.egstore`).
- **Ikony gier EA** pobierane z pliku gry również wtedy, gdy klient EA nie jest
  wykryty (gra znana z wpisu odinstalowania) — ten sam rozjazd skanów.

## [0.1.31] — 2026-12-19

### Poprawione
- **Ikony gier na docku.** Wpisy Epic typu „Zawartość: …” (LEGO Fortnite, Fortnite:
  Ratowanie świata) mają teraz ikonę z pliku gry (także na kafelkach biblioteki).
- **Overwatch i gry Battle.net nie tracą ikony offline** — ikona jest wyciągana
  z pliku gry, zamiast czekać na pobranie z sieci.
- **Uszkodzona lub niedostępna ikona pokazuje inicjały** zamiast złamanego obrazka.

## [0.1.30] — 2026-12-19

### Poprawione
- **Widok „Ukryte gry” z Ulubionymi pokazuje właściwy komunikat.** Gdy „Ukryte gry”
  połączysz z „Ulubionymi” lub „Ostatnio granymi” i nic nie pasuje, pusty widok mówi
  „Brak ukrytych gier” zamiast „Brak ulubionych gier” / „Brak ostatnio granych”.
- **Przezroczyste okładki mają tło kafelka zamiast czarnego.** Miniatura okładki
  z przezroczystością (PNG) jest nakładana na kolor powierzchni kafelka.
- **Uszkodzona miniatura jest tworzona od nowa** zamiast pokazywać pusty kafelek.
  Przygotowano też miniatury grafik Hero i Header (na razie wewnętrznie, pod przyszłe UI).

## [0.1.29] — 2026-12-18

### Dodane
- **Przywracanie ukrytych gier z rozwijanego menu filtrów.** W menu przy „Wszystkie
  launchery” na końcu listy jest teraz pozycja „Ukryte gry” — po zaznaczeniu siatka
  pokazuje wyłącznie ukryte gry, żeby można było je przywrócić: PPM na kafelku → „Pokaż”.
  Pozycja jest schowana w rozwijanym menu (nie na pasku), działa razem z wyszukiwaniem
  i wyborem launcherów; „Wyczyść filtry” w pustym widoku zdejmuje też ten filtr.

## [0.1.27] — 2026-12-18

### Poprawione
- **Klawiatura w dużej bibliotece dociera do każdej gry.** Tab wchodzi do siatki gier
  na aktywnym kafelku, a strzałki (←/→/↑/↓ oraz Home/End) przenoszą fokus po całej
  bibliotece — także po kafelkach chwilowo poza ekranem, dosuwając widok. Enter nadal
  uruchamia grę; przycisk „▶ Graj” na nakładce nie jest już osobnym przystankiem Tab.
- **Fokus nie zostaje na kafelku poza ekranem.** Gdy przewiniesz bibliotekę kółkiem,
  a zaznaczony wcześniej klawiszami kafelek zniknie z widoku, Enter nie uruchomi
  niewidocznej gry — Tab wraca do widocznej części siatki. Po zmianie ulubionych lub
  historii gier nawigacja strzałkami startuje z aktualnego układu listy.

## [0.1.25] — 2026-12-18

### Poprawione
- **Miniatury od razu po pobraniu okładki.** Gdy brakującą okładkę aplikacja pobiera
  w tle, kafel od razu korzysta z miniatury zamiast pełnego obrazu.
- **Miniatura nie zostaje nieaktualna**, jeśli grafika gry zmieni się w trakcie jej
  tworzenia; sprawdzanie istniejących miniatur jest szybsze (bez pełnego odczytu obrazu).

## [0.1.24] — 2026-12-18

### Zmienione
- **Okładki i ikony wczytują się lżej.** Kafle biblioteki, karta „Ostatnio grane”
  i ikony w docku korzystają z mniejszych wersji grafik tworzonych automatycznie
  obok oryginałów (przy pierwszym użyciu; bez psucia jakości, animowane GIF-y bez
  zmian). Pełna grafika zostaje w edytorze okładek.
- **Pasek przewijania nie dotyka już treści** — siatka biblioteki i lista wyników
  wyszukiwarki docka mają 8 px odstępu od paska, gdy ten jest widoczny; przy krótkiej
  liście bez paska układ bez zmian.

## [0.1.23] — 2026-12-18

### Zmienione
- **Duża biblioteka gier wczytuje się lżej.** Siatka w oknie głównym i lista wyników
  w wyszukiwarce docka tworzą teraz tylko widoczne kafelki i wiersze (z niewielkim
  zapasem podczas przewijania), zamiast wszystkich naraz — mniej pamięci i szybsze
  otwieranie przy setkach gier. Wygląd, przewijanie, klikanie i skróty klawiszowe
  bez zmian.

## [0.1.22] — 2026-12-18

### Zmienione
- **Ukryte okna oddają pamięć RAM.** Gdy biblioteka jest schowana do docka, a wyszukiwarka
  i menu docka są zamknięte, ich ukryte widoki przechodzą w tryb oszczędzania pamięci
  i są wstrzymywane (mniejszy working set, mniejsze zużycie zasobów w tle). Po ponownym
  otwarciu budzą się tuż przed pokazaniem i wracają w tym samym stanie (biblioteka:
  to samo przewinięcie i zawartość), w podobnym czasie co wcześniej.

## [0.1.20] — 2026-12-18

### Zmienione
- **Menu kontekstowe docka i okno wyszukiwania zwalniają pamięć, gdy długo nie są
  używane.** Po zamknięciu (Esc, klik poza oknem, wybór pozycji menu) okno zostaje
  jeszcze przez chwilę w pogotowiu, żeby ponowne otwarcie było natychmiastowe. Jeśli
  przez ok. 2 minuty nie zostanie użyte, jest zamykane na dobre i zwalnia pamięć;
  następne otwarcie odtwarza je od nowa i działa tak samo jak wcześniej. Przejście do
  biblioteki zwalnia je od razu.
- **Dymek z nazwą gry w docku bez zmian** — nadal pojawia się od razu i zostaje pod ręką.

## [0.1.18] — 2026-12-17

### Zmienione
- **Tryb dock zużywa mniej pamięci RAM.** Gdy aplikacja działa jako dock (start w trybie
  docka albo powrót do docka), okno główne biblioteki nie jest już tworzone w tle, dopóki
  go nie otworzysz. Pierwsze otwarcie biblioteki pokazuje ją od razu w pełnej treści,
  a kolejne przełączenia dock ↔ biblioteka są natychmiastowe i zachowują stan okna
  (przewinięcie, filtry, wpisane frazy).
- **Lżejszy podręczny cache ikon i okładek** — aplikacja trzyma w pamięci mniej danych,
  bez widocznej zmiany wyglądu kafelków ani dłuższego wczytywania okładek.

## [0.1.17] — 2026-12-17

### Naprawione
- **Dymek z nazwą gry w docku nie miga już i pokazuje właściwą grę.** Gdy element
  docka miał fokus (np. po użyciu menu kontekstowego kafla), a kursorem najechano
  na inny kafel, dymek znikał i wracał z poprzednią nazwą. Teraz pojawia się raz,
  z aktualną nazwą, i znika dopiero po zjechaniu kursorem z docka.

## [0.1.16] — 2026-12-16

### Naprawione
- **Wyszukiwanie w docku wraca na początek listy przy zmianie frazy.** Gdy wpiszesz
  lub skasujesz znak w polu szukania docka, taśma docka cofa się na pierwszą pozycję,
  a zaznaczenie na liście wyników wraca na górę — strzałki i Enter działają od nowa.
- **„Duch” przeciąganego kafla docka ma zaokrąglony narożnik jak kafel w spoczynku.**
  Podczas przeciągania przypiętej gry narożniki nie wyglądają już inaczej niż na
  nieruchomym kaflu (squircle zamiast zwykłego zaokrąglenia).
- **Podgląd ikony w oknie zmiany grafiki** ma taki sam squircle narożnik jak kafel docka.

## [0.1.15] — 2026-12-16

### Naprawione
- **Menu docka pokazuje właściwą akcję przypięcia.** Dla gry przypiętej do docku
  pozycja nazywa się teraz „Odepnij” (zamiast „Przypnij do docku”), a dla
  nieprzypiętej „Przypnij do docku” — także gdy gra została przypięta w głównym
  oknie, po zmianie z poziomu docka i po restarcie aplikacji.
- **Cień menu kontekstowego docka nie jest już ucięty.** Wokół zaokrąglonego panelu
  widać pełny, miękki cień zamiast prostokątnej ciemnej plamy; menu stoi w tym
  samym miejscu względem kafla co wcześniej.

## [0.1.14] — 2026-12-16

### Naprawione
- **Dock: ostatnio uruchomiona gra to zwykły kafel taśmy.** Nieprzypięta aktywna gra
  nie stoi już w stałym miejscu przed przypiętymi — przewija się razem z resztą gier
  (kółkiem i strzałkami) i nie dubluje się. Przypięta zostaje w grupie przypiętych.
- **Usuwanie ulubionych działa także przy ostatnim ulubionym.** Po usunięciu ostatniej
  gry z ulubionych zmiana zapisuje się od razu i nie wraca po odświeżeniu.
- **Logo źródła zamiast „O” na kafelkach.** Gry z itch.io, Battle.net, Xbox, Amazon,
  Rockstar, Riot, Paradox, Minecraft i Roblox mają na kafelku logo swojej platformy;
  litera zostaje tylko dla nieznanych źródeł.

## [0.1.13] — 2026-12-16

### Naprawione
- **Dock: aktywna gra nie „przypina się” przy przewijaniu.** Ostatnio uruchomiona gra,
  jeśli nie jest przypięta, ma teraz stałe miejsce na górze docka i nie przeskakuje już
  między taśmą a listą przypiętych przy kręceniu kółkiem ani strzałkami. Przypięta
  zostaje w grupie przypiętych, bez duplikatu.
- **Animowane okładki GIF nie obciążają już procesora bez powodu.** GIF w kafelku lub
  nagłówku odtwarza się dopiero po najechaniu na niego kursorem (przy aktywnym oknie);
  w spoczynku pokazuje statyczną pierwszą klatkę. Na dwurdzeniowej maszynie zużycie
  procesora spadło z ok. 4–7% do zera. Gdy ten sam GIF pojawia się w kilku miejscach,
  animuje się tylko jedno z nich.

### Zmienione
- **Mniejsze zużycie pamięci w tle.** Okna pomocnicze docka (wyszukiwarka, podpowiedź
  z nazwą gry, menu kontekstowe) tworzą się dopiero przy pierwszym użyciu — zamiast
  trzymać od startu trzy ukryte widoki WebView.

## [0.1.12] — 2026-12-15

### Dodane
- **Oficjalne grafiki gier EA bez tokenu.** Gry z EA app (m.in. skate., Battlefield 6,
  The Sims 4, EA SPORTS FC) dostają oficjalny key art 16:9 z katalogu EA (1280×720 na
  kafelek, 1920×1080 na tło) zamiast okładki ze Steam CDN.

### Naprawione
- **Niska rozdzielczość pierwszej okładki gier spoza Steam (np. EA).** Pierwsze pobranie
  grafiki próbuje teraz wariantu 920×430 (`header_2x`), a nie tylko 460×215.

## [0.1.11] — 2026-12-15

### Naprawione
- **Animowane okładki GIF:** po utracie fokusu okładka nie znika, gdy nie uda się
  wyciąć pierwszej klatki (pokazuje wtedy oryginalną grafikę); pamięć podręczna klatek
  ma limit.
- **Dopasowanie tytułów w wyszukiwarce Steam** nie wybiera już sequela zamiast gry
  bazowej (np. „Aion 2” zamiast „Aion: The Tower of Eternity”).
- **Zapytania do sklepu Epic mają twardy limit czasu** — zawieszony `curl` jest
  przerywany po 22 sekundach.

## [0.1.10] — 2026-12-15

### Naprawione
- **Zła okładka gry skate. (EA).** Wyszukiwanie w Steam nie brało już pierwszego wyniku
  w ciemno — tytuł jest weryfikowany, więc „skate.” dostaje własną grafikę, a nie okładkę
  gry „Skate Story”.
- **Oficjalne grafiki Epic Games Store.** Zapytanie do sklepu Epic idzie przez systemowy
  `curl` (wbudowany klient HTTP był blokowany przez Cloudflare), więc polskie tytuły
  (np. „Panic Room Duchy Przeszłości”) dostają okładkę z CDN Epic.

### Zmienione
- **Animowane okładki GIF oszczędzają zasoby.** Odtwarzają się tylko wtedy, gdy okno
  FinalLauncher ma fokus; po przejściu na inne okno lub pulpit pokazują statyczną klatkę.

## [0.1.9] — 2026-12-15

### Naprawione
- **Oficjalne grafiki Epic dla gier z polskim tytułem.** Gdy gra w bibliotece ma polską
  nazwę (np. „Panic Room Duchy Przeszłości”), FinalLauncher ponawia zapytanie do Epic
  w polskiej lokalizacji i dopasowuje polski tytuł okładki.

## [0.1.8] — 2026-12-15

### Naprawione
- **Oficjalne grafiki Epic dla gier z polskim tytułem.** Dopasowanie po nazwie technicznej
  gry (AppName z manifestu Epic) sprawia, że np. „Panic Room Duchy Przeszłości” dostaje
  okładkę z CDN Epic Games Store zamiast fallbacku ze Steam.
- **Skaner gier EA app:** pomija dodatki/DLC i klienta EA, wykrywa gry nawet bez
  katalogu klienta EA (na podstawie wpisów instalacji) i przenosi stare wpisy biblioteki
  (ulubione, ukryte, ostatnio grane).

## [0.1.7] — 2026-12-15

### Naprawione
- **Gry z EA app nie pojawiały się w bibliotece.** FinalLauncher czyta teraz wpisy
  instalacji EA app (rejestr Uninstall / EAInstaller oraz metadane `installerdata.xml`),
  dzięki czemu gry takie jak Skate są wykrywane. Stary skan Origina zostaje jako zapas.

## [0.1.6] — 2026-12-15

### Dodane
- **Oficjalne grafiki gier z GOG, Epic Games Store i itch.io.** Kafelki i nagłówki gier
  pobierają teraz okładki z CDN-ów producentów (GOG gamesdb, Epic Games Store, okładki
  z receipts itch.io) — bez klucza SteamGridDB i bez wyszukiwania po tytule na Steamie.
  Obsługiwane są również animowane okładki GIF z itch.io; cache i kaskada zapasowa
  działają jak dotychczas.

## [0.1.5] — 2026-12-15

### Dodane
- **Grafiki gier Battle.net z oficjalnego CDN Blizzarda.** Kafelki i nagłówki gier z
  Battle.net (m.in. Warcraft Rumble, World of Warcraft, Diablo IV, Hearthstone, StarCraft II)
  pobierają teraz oficjalne grafiki z CDN Blizzarda — bez klucza SteamGridDB i bez
  wyszukiwania po tytule na Steamie. Cache i kaskada zapasowa działają jak dotychczas.

## [0.1.4] — 2026-12-15

### Dodane
- **Wykrywanie gier zainstalowanych z Battle.net.** FinalLauncher czyta wpisy deinstalacji
  Blizzarda (rejestr Uninstall): nazwę gry z `DisplayName`, katalog i plik `.exe` z
  `InstallLocation`/`DisplayIcon`, a identyfikator z parametru `--uid=`. Klient Battle.net
  jest pomijany. Dzięki temu w bibliotece pojawia się m.in. Warcraft Rumble.

## [0.1.3] — 2026-12-15

### Naprawione
- **Gry z Epic Games nie pojawiały się w bibliotece, gdy launcher nie miał katalogu
  `ProgramData\Epic\EpicGamesLauncher\Data\Manifests`.** FinalLauncher czyta teraz także
  manifest w katalogu zainstalowanej gry (`.egstore\*.manifest`) i skanuje domyślne
  biblioteki Epic (`%USERPROFILE%\Epic Games`, `Program Files\Epic Games`). Nazwę gry
  i skrót uruchomienia bierze ze skrótu `.url`, a gdy go nie ma — z nazwy katalogu.

### Dodane
- **Wykrywanie gier zainstalowanych z itch.io** — skan katalogu `%APPDATA%\itch\apps`
  (klient itch 26.x): tytuł i plik wykonywalny czytane z `.itch\receipt.json.gz`,
  z awaryjnym wyszukaniem `.exe` w katalogu gry.

## [0.1.2] — 2026-12-13

### Zmienione
- Skan rejestru i skrótów nie blokuje już innych zapytań: migawka budowana jest poza blokadą,
  a panel „Status połączonych launcherów" nie czeka, aż system sprawdzi wszystkie wpisy.
  Ścieżki sieciowe (`\\...`) są pomijane — martwy udział potrafi zawiesić sprawdzanie pliku.
- Katalogi instalacji z `%ProgramFiles%`/`%LOCALAPPDATA%` w wartości rejestru są rozwijane,
  zamiast być traktowane jak literalna nazwa.

### Naprawione
- Dopasowanie po nazwie pliku (`itch.exe`, `steam.exe`) wymaga teraz zgodności z wydawcą wpisu —
  wcześniej mógł trafić w plik zupełnie innego programu.

## [0.1.1] — 2026-12-13

### Naprawione
- **itch.io nie był wykrywany.** Instalator itch.io kładzie aplikację w wersjonowanym
  katalogu `%LOCALAPPDATA%\itch\app-<wersja>\itch.exe`, a launcher szukał tylko
  `%LOCALAPPDATA%\itch\itch.exe`. Teraz wybierany jest najnowszy `app-*`, dodatkowo
  sprawdzany jest `%LOCALAPPDATA%\Programs\itch`.

### Dodane
- **Wykrywanie launcherów z systemu**, nie tylko ze sztywnych ścieżek. Nowe źródła, w tej kolejności:
  1. lista „Aplikacje i funkcje" (klucze `Uninstall`: HKLM 64-bit, HKLM 32-bit, HKCU) —
     nazwa, wydawca, katalog instalacji, ikona;
  2. `App Paths` (to, co Windows sam rozwiązuje przy uruchamianiu);
  3. skróty Menu Start (per-user i all-users, także zagnieżdżone).
  Sztywne ścieżki zostały jako ostatni fallback, a każdy kandydat jest sprawdzany na dysku —
  wpis bez pliku nie liczy się jako zainstalowany launcher.
- Zabezpieczenie przed fałszywym trafieniem dla generycznych nazw plików
  (np. Rockstar `Launcher.exe`) — dopasowanie po samej nazwie nie jest już używane bez wydawcy.

## [0.1.0] — 2026-12-13

### Dodane
- Pierwsze wydanie z instalatorem NSIS (per-user, bez uprawnień administratora).
- Instalacja do `%LOCALAPPDATA%\FinalLauncher`.
