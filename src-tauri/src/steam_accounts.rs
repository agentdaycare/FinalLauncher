//! Obsługa kont Steam: odczyt `loginusers.vdf`, przełączanie, restart.

use std::fs;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use winreg::enums::HKEY_CURRENT_USER;
use winreg::RegKey;

use crate::error::AppError;
use crate::launchers::steam::{
    detect_steam_path, library_dirs, vdf_get, vdf_get_map, Vdf, VdfParser,
};
use crate::models::SteamAccount;

/// Klucz rejestru Steam w gałęzi bieżącego użytkownika.
const STEAM_REG_KEY: &str = r"Software\Valve\Steam";

/// Dekoduje bajty pliku VDF: usuwa BOM i toleruje niepoprawne UTF-8.
///
/// `loginusers.vdf` bywa zapisywany przez Steam w UTF-16LE z BOM (`FF FE`),
/// rzadziej w UTF-8 z BOM (`EF BB BF`). `fs::read_to_string` (UTF-8) kończył się
/// wtedy błędem. Kolejność: BOM UTF-8, UTF-16LE, UTF-16BE, a bez BOM — UTF-8
/// z zamianą niepoprawnych bajtów na znak zastępczy, nigdy błąd.
fn decode_vdf_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (pairs, _) = rest.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        return String::from_utf16_lossy(&units);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (pairs, _) = rest.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Odczytuje konta z `<steam>\config\loginusers.vdf`.
///
/// Kluczem w bloku `users` jest SteamID64 (17 cyfr); blok zawiera `AccountName`,
/// `PersonaName` i `MostRecent` (`"1"` = ostatnio używane).
pub fn read_accounts(steam: &Path) -> Result<Vec<SteamAccount>, AppError> {
    let vdf_path = steam.join("config").join("loginusers.vdf");
    let bytes = fs::read(&vdf_path).map_err(|e| {
        AppError::Msg(format!(
            "Nie można odczytać pliku '{}': {}",
            vdf_path.display(),
            e
        ))
    })?;
    let text = decode_vdf_bytes(&bytes);

    let root = VdfParser::new(&text).parse().ok_or_else(|| {
        AppError::Msg(format!(
            "Plik '{}' ma zbyt głębokie zagnieżdżenie VDF",
            vdf_path.display()
        ))
    })?;
    let users = vdf_get_map(&root, "users").ok_or_else(|| {
        AppError::Msg(format!(
            "Brak bloku 'users' w pliku '{}'",
            vdf_path.display()
        ))
    })?;

    let mut accounts = Vec::new();
    for (steam_id64, block) in users.iter() {
        if !is_valid_steam_id64(steam_id64) {
            continue;
        }
        let fields = match block {
            Vdf::Map(fields) => fields,
            Vdf::Text(_) => continue,
        };
        let account_name = match vdf_get(fields, "AccountName") {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => continue,
        };
        let persona_name = match vdf_get(fields, "PersonaName") {
            Some(name) if !name.is_empty() => name.to_string(),
            _ => account_name.clone(),
        };
        let most_recent = vdf_get(fields, "MostRecent") == Some("1");
        accounts.push(SteamAccount {
            steam_id64: steam_id64.clone(),
            account_name,
            persona_name,
            most_recent,
        });
    }
    Ok(accounts)
}

/// Waliduje SteamID64: dokładnie 17 cyfr.
fn is_valid_steam_id64(s: &str) -> bool {
    s.len() == 17 && s.bytes().all(|b| b.is_ascii_digit())
}

/// Ustawia w rejestrze konto do automatycznego logowania.
///
/// `AutoLoginUser` przyjmuje **nazwę konta** (nie SteamID). Gdy `account_name`
/// jest `None`/puste, nazwa jest wyszukiwana po `steam_id64` w `loginusers.vdf`.
pub fn set_auto_login_user(steam_id64: &str, account_name: Option<&str>) -> Result<(), AppError> {
    let name = match account_name.filter(|n| !n.is_empty()) {
        Some(name) => name.to_string(),
        None => {
            let steam = crate::launchers::steam::detect_steam_path()
                .ok_or_else(|| AppError::Msg("Nie znaleziono instalacji Steam".to_string()))?;
            read_accounts(&steam)?
                .into_iter()
                .find(|a| a.steam_id64 == steam_id64)
                .map(|a| a.account_name)
                .ok_or_else(|| {
                    AppError::Msg(format!("Nie znaleziono konta Steam o ID '{steam_id64}'"))
                })?
        }
    };
    write_auto_login_user(&name)
}

/// Zapisuje `AutoLoginUser` i `RememberPassword` w `HKCU\Software\Valve\Steam`.
fn write_auto_login_user(account_name: &str) -> Result<(), AppError> {
    let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(STEAM_REG_KEY)
        .map_err(|e| {
            AppError::Msg(format!(
                "Nie można otworzyć klucza rejestru 'HKCU\\{}': {}",
                STEAM_REG_KEY, e
            ))
        })?;

    let name = account_name.to_string();
    key.set_value("AutoLoginUser", &name).map_err(|e| {
        AppError::Msg(format!(
            "Nie można zapisać 'AutoLoginUser' w 'HKCU\\{}': {}",
            STEAM_REG_KEY, e
        ))
    })?;
    key.set_value("RememberPassword", &1u32).map_err(|e| {
        AppError::Msg(format!(
            "Nie można zapisać 'RememberPassword' w 'HKCU\\{}': {}",
            STEAM_REG_KEY, e
        ))
    })?;
    Ok(())
}

/// Dzieli tekst na wiersze, zachowując oryginalne zakończenia (`\r\n`, `\n` albo brak).
fn split_lines_keep(text: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' {
            let mut end = i;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            out.push((&text[start..end], &text[end..i + 1]));
            start = i + 1;
        }
        i += 1;
    }
    if start < bytes.len() {
        out.push((&text[start..], ""));
    }
    out
}

/// Zwraca pierwszy token w cudzysłowie z wiersza VDF.
fn first_quoted(line: &str) -> Option<&str> {
    let start = line.find('"')? + 1;
    let end = line[start..].find('"')? + start;
    Some(&line[start..end])
}

/// Sprawdza, czy wiersz jest kluczem-blokiem: `"<SteamID64>"` (17 cyfr).
fn quoted_steam_id(line: &str) -> Option<&str> {
    first_quoted(line).filter(|s| is_valid_steam_id64(s))
}

/// Odczytuje wartość wiersza VDF postaci `"Klucz"<separator>"wartość"`.
fn quoted_value_for_key(line: &str, key: &str) -> Option<String> {
    let rest = line.trim_start();
    let needle = format!("\"{key}\"");
    let after_key = rest.strip_prefix(needle.as_str())?;
    let after_quote = after_key.trim_start().strip_prefix('"')?;
    let end = after_quote.find('"')?;
    Some(after_quote[..end].to_string())
}

/// Podmienia wartość `"0"`/`"1"` w wierszu VDF, zachowując wcięcie i separator.
///
/// Zwraca `None`, gdy wiersz nie zaczyna się od klucza `key` albo wartość jest inna.
fn replace_quoted_value(line: &str, key: &str, new_value: &str) -> Option<String> {
    let indent_len = line.len() - line.trim_start().len();
    let rest = &line[indent_len..];
    let needle = format!("\"{key}\"");
    let after_key = rest.strip_prefix(needle.as_str())?;
    let value_start = indent_len + needle.len() + after_key.find('"')? + 1;
    let value_len = line[value_start..].find('"')?;
    let value = &line[value_start..value_start + value_len];
    if value != "0" && value != "1" {
        return None;
    }
    Some(format!(
        "{}{}{}",
        &line[..value_start],
        new_value,
        &line[value_start + value_len..]
    ))
}

/// Fragment między kluczem a wartością w wierszu VDF (np. `\t\t`).
fn separator_after_key<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.trim_start();
    let needle = format!("\"{key}\"");
    let after_key = rest.strip_prefix(needle.as_str())?;
    let sep_len = after_key.find('"')?;
    Some(&after_key[..sep_len])
}

/// Ustawia `MostRecent` w tekstowym `loginusers.vdf`: `1` dla wskazanego konta,
/// `0` dla pozostałych (Steam przy starcie z `-silent` bierze konto z `MostRecent`).
///
/// Dopasowanie konta po `"AccountName"` jest bez wielkości liter i z `trim`.
/// Brakujące pole `MostRecent` jest wstawiane do bloku konta docelowego.
/// Zwraca `None`, gdy konto nie występuje w pliku albo nic by się nie zmieniło.
/// Oryginalne zakończenia wierszy i wcięcia są zachowane.
fn rewrite_most_recent(text: &str, account_name: &str) -> Option<String> {
    let target = account_name.trim();
    if target.is_empty() {
        return None;
    }
    let lines = split_lines_keep(text);

    // Krok 1: mapa wiersz -> indeks bloku użytkownika (klucz = SteamID64) + nazwy kont.
    let mut block_of: Vec<Option<usize>> = vec![None; lines.len()];
    let mut block_names: Vec<Option<String>> = Vec::new();
    // Wiersz z `AccountName` danego bloku — punkt wstawienia brakującego `MostRecent`.
    let mut account_line: Vec<Option<usize>> = Vec::new();
    let mut has_most_recent: Vec<bool> = Vec::new();
    let mut stack: Vec<Option<usize>> = Vec::new();
    let mut pending_key = false;

    for (i, (line, _)) in lines.iter().enumerate() {
        let trimmed = line.trim();
        if quoted_steam_id(trimmed).is_some() {
            pending_key = true;
        }
        let mut in_quote = false;
        for ch in trimmed.chars() {
            match ch {
                '"' => in_quote = !in_quote,
                '{' if !in_quote => {
                    let block = if pending_key {
                        pending_key = false;
                        block_names.push(None);
                        account_line.push(None);
                        has_most_recent.push(false);
                        Some(block_names.len() - 1)
                    } else {
                        None
                    };
                    stack.push(block);
                }
                '}' if !in_quote => {
                    stack.pop();
                    pending_key = false;
                }
                _ => {}
            }
        }
        let current = stack.iter().rev().flatten().next().copied();
        block_of[i] = current;
        if let Some(block) = current {
            if let Some(name) = quoted_value_for_key(trimmed, "AccountName") {
                if block_names[block].is_none() {
                    block_names[block] = Some(name);
                    account_line[block] = Some(i);
                }
            }
            if quoted_value_for_key(trimmed, "MostRecent").is_some() {
                has_most_recent[block] = true;
            }
        }
    }

    // Krok 2: blok docelowy (pierwsze konto o pasującej nazwie).
    let target_block = block_names.iter().position(|name| match name {
        Some(value) => value.trim().eq_ignore_ascii_case(target),
        None => false,
    })?;

    // Krok 3: przepisanie `MostRecent` z zachowaniem reszty pliku.
    // Gdy pole w bloku docelowym nie istnieje, wstawiamy je po wierszu `AccountName`.
    let insert = if has_most_recent[target_block] {
        None
    } else {
        let anchor = account_line[target_block]?;
        let anchor_line = lines[anchor].0;
        let indent: String = anchor_line
            .chars()
            .take_while(|c| c.is_whitespace())
            .collect();
        let sep = separator_after_key(anchor_line, "AccountName").unwrap_or("\t\t");
        Some((
            anchor,
            format!("{indent}\"MostRecent\"{sep}\"1\""),
            lines[anchor].1,
        ))
    };
    let nl = lines
        .iter()
        .map(|(_, ending)| *ending)
        .find(|ending| !ending.is_empty())
        .unwrap_or("\n");

    let mut changed = false;
    let mut out = String::with_capacity(text.len() + 32);
    for (i, (line, ending)) in lines.iter().enumerate() {
        let mut new_line = (*line).to_string();
        if let Some(block) = block_of[i] {
            let want = if block == target_block { "1" } else { "0" };
            if let Some(replaced) = replace_quoted_value(line, "MostRecent", want) {
                if replaced != *line {
                    new_line = replaced;
                    changed = true;
                }
            }
        }
        out.push_str(&new_line);
        match &insert {
            Some((anchor, field, anchor_ending)) if *anchor == i => {
                // Wiersz-wzorzec bez zakończenia (EOF): nowe pole dostaje domyślne `nl`.
                if anchor_ending.is_empty() {
                    out.push_str(nl);
                    out.push_str(field);
                } else {
                    out.push_str(anchor_ending);
                    out.push_str(field);
                    out.push_str(anchor_ending);
                }
                changed = true;
            }
            _ => out.push_str(ending),
        }
    }

    if changed {
        Some(out)
    } else {
        None
    }
}

/// Sprawdza, czy w treści `loginusers.vdf` istnieje konto o podanej nazwie.
///
/// Pozwala odróżnić „konto nieznane" od „konto znalezione, ale `MostRecent` już ustawione".
fn account_in_vdf(text: &str, account_name: &str) -> bool {
    let target = account_name.trim();
    if target.is_empty() {
        return false;
    }
    split_lines_keep(text).iter().any(|(line, _)| {
        matches!(
            quoted_value_for_key(line, "AccountName"),
            Some(name) if name.trim().eq_ignore_ascii_case(target)
        )
    })
}

/// Czy po zapisie `MostRecent` faktycznie wskazuje konto docelowe.
///
/// Prawdziwe, gdy konto istnieje, a funkcja przepisująca nie widzi już nic do
/// zmiany (czyli w bloku docelowym jest `"1"`, a w pozostałych `"0"`).
fn most_recent_is_current(text: &str, account_name: &str) -> bool {
    account_in_vdf(text, account_name) && rewrite_most_recent(text, account_name).is_none()
}

/// Ustawia `MostRecent` w `<steam>\config\loginusers.vdf` dla podanego konta.
///
/// Przed zapisem tworzy `loginusers.vdf.bak` (tylko gdy jeszcze nie istnieje);
/// brak kopii nie blokuje zapisu, ale trafia do logu jako ostrzeżenie.
/// Po zapisie plik jest ponownie czytany i weryfikowany — jeśli cel nie został
/// osiągnięty, zwracany jest `Err` (brak cichego sukcesu).
pub fn set_most_recent(steam: &Path, account_name: &str) -> Result<(), AppError> {
    let vdf_path = steam.join("config").join("loginusers.vdf");
    let bytes = fs::read(&vdf_path).map_err(|e| {
        AppError::Msg(format!(
            "Nie można odczytać pliku '{}': {}",
            vdf_path.display(),
            e
        ))
    })?;
    let text = decode_vdf_bytes(&bytes);

    let Some(updated) = rewrite_most_recent(&text, account_name) else {
        if most_recent_is_current(&text, account_name) {
            log_switch(&format!(
                "most_recent: ustawiono <{}> (bez zmian)",
                account_name.trim()
            ));
            return Ok(());
        }
        let msg = if account_in_vdf(&text, account_name) {
            format!(
                "Nie można ustawić 'MostRecent' dla konta '{}' w pliku '{}'",
                account_name.trim(),
                vdf_path.display()
            )
        } else {
            format!(
                "Konto '{}' nie występuje w pliku '{}'",
                account_name.trim(),
                vdf_path.display()
            )
        };
        log_switch(&format!("most_recent: BŁĄD — {msg}"));
        return Err(AppError::Msg(msg));
    };

    let backup = vdf_path.with_file_name("loginusers.vdf.bak");
    if !backup.exists() {
        match fs::copy(&vdf_path, &backup) {
            Ok(_) => log_switch(&format!(
                "most_recent: kopia zapasowa -> {}",
                backup.display()
            )),
            Err(e) => log_switch(&format!(
                "most_recent: OSTRZEŻENIE — nie udało się utworzyć kopii '{}': {e}",
                backup.display()
            )),
        }
    }

    if let Err(e) = crate::config::write_atomic(&vdf_path, &updated) {
        let msg = format!("Nie można zapisać pliku '{}': {}", vdf_path.display(), e);
        log_switch(&format!("most_recent: BŁĄD — {msg}"));
        return Err(AppError::Msg(msg));
    }

    // Weryfikacja po zapisie: plik na dysku musi mieć `MostRecent` ustawione na cel.
    let saved = fs::read_to_string(&vdf_path).map_err(|e| {
        AppError::Msg(format!(
            "Nie można zweryfikować pliku '{}': {}",
            vdf_path.display(),
            e
        ))
    })?;
    if !most_recent_is_current(&saved, account_name) {
        let msg = format!(
            "'MostRecent' dla konta '{}' nie zostało zapisane w pliku '{}'",
            account_name.trim(),
            vdf_path.display()
        );
        log_switch(&format!("most_recent: BŁĄD — {msg}"));
        return Err(AppError::Msg(msg));
    }
    log_switch(&format!("most_recent: ustawiono <{account_name}>"));
    Ok(())
}

/// Odczytuje z rejestru nazwę konta ustawionego do automatycznego logowania.
pub fn current_steam_account() -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu.open_subkey(STEAM_REG_KEY).ok()?;
    key.get_value::<String, _>("AutoLoginUser").ok()
}

/// Nadpisuje flagę `most_recent` na podstawie `AutoLoginUser` z rejestru.
///
/// Źródłem prawdy dla aktywnego konta jest rejestr, nie `MostRecent` w
/// `loginusers.vdf` — Steam nie zawsze zdąża go zapisać, więc flaga z pliku
/// bywa nieaktualna. Brak klucza w rejestrze ⇒ wszystkie konta mają `false`.
/// `current_steam_account()` wołane jest raz, niezależnie od liczby kont.
pub fn apply_active_account(accounts: &mut [SteamAccount]) {
    let current = current_steam_account();
    for account in accounts.iter_mut() {
        account.most_recent = is_current_account(&account.account_name, current.as_deref());
    }
}

/// Porównuje nazwę konta z `AutoLoginUser` bez względu na wielkość liter.
fn is_current_account(account_name: &str, current: Option<&str>) -> bool {
    match current {
        Some(name) => {
            let name = name.trim();
            !name.is_empty() && account_name.eq_ignore_ascii_case(name)
        }
        None => false,
    }
}

/// Wyciąga `appid` z celu `steam://rungameid/<appid>` (z ewentualnym ogonem).
fn appid_from_steam_target(target: &str) -> Option<&str> {
    let rest = target.trim().strip_prefix("steam://rungameid/")?;
    let appid = rest
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .unwrap_or_default();
    if appid.is_empty() {
        None
    } else {
        Some(appid)
    }
}

/// Odczytuje `LastOwner` (SteamID64) z `appmanifest_<appid>.acf` w bibliotekach Steam.
///
/// Zwraca `None`, gdy manifestu nie ma lub nie zawiera pola — wtedy nie ma czego
/// przełączać (gra mogła nie być współdzielona).
pub fn last_owner_of_app(steam: &Path, appid: &str) -> Option<String> {
    let file_name = format!("appmanifest_{appid}.acf");
    for lib in library_dirs(steam) {
        let path = lib.join("steamapps").join(&file_name);
        if !path.is_file() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Some(root) = VdfParser::new(&text).parse() else {
            continue;
        };
        let app_state = match root.iter().find(|(k, _)| k == "AppState") {
            Some((_, Vdf::Map(fields))) => fields,
            _ => continue,
        };
        if let Some(owner) = vdf_get(app_state, "LastOwner") {
            if !owner.is_empty() {
                return Some(owner.to_string());
            }
        }
    }
    None
}

/// Dopisuje wpis do logu w katalogu danych (`<data_dir>\steam_switch.log`).
///
/// Logowanie jest celowo "best effort" — brak katalogu lub pliku nie może
/// przerwać przełączania konta.
fn log_switch(message: &str) {
    let dir = crate::config::data_dir();
    let line = format!("[{}] {}", utc_stamp(), message);
    if let Err(err) =
        crate::logging::append_rotating(&dir.join("steam_switch.log"), crate::logging::MAX_LOG_BYTES, &line)
    {
        log::warn!("[steam_switch] zapis steam_switch.log nie powiódł się: {err}");
    }
}

/// Znacznik czasu UTC w formacie `RRRR-MM-DDTHH:MM:SSZ` (bez dodatkowych zależności).
fn utc_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Algorytm Hinnanta: dni od 1970-01-01 -> data cywilna (proleptyczny kalendarz gregoriański).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 {
        yoe + era * 400 + 1
    } else {
        yoe + era * 400
    };
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    )
}

/// Sprawdza, czy proces o podanej nazwie obrazu działa (bez migającego okna konsoli).
///
/// `pub(crate)` — używa też `launchers::launch` (diagnostyka drugiego startu),
/// żeby nie dublować wywołania `tasklist`.
///
/// Błąd `tasklist` (spawn/IO/niezerowy exit) jest propagowany: brak odpowiedzi
/// nie może być mylony z „proces nie działa” (fałszywy `false` prowadził do
/// `NothingToKill` i cichego pominięcia restartu Steam).
pub(crate) fn process_running(image_name: &str) -> Result<bool, AppError> {
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("IMAGENAME eq {image_name}"), "/NH"]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd.output().map_err(|e| {
        let msg = format!("Nie udało się sprawdzić procesu {image_name}: {e}");
        log_switch(&format!("tasklist: BŁĄD — {msg}"));
        AppError::Msg(msg)
    })?;
    if !out.status.success() {
        let msg = format!(
            "Nie udało się sprawdzić procesu {image_name}: tasklist zakończył się kodem {}",
            out.status.code().unwrap_or(-1)
        );
        log_switch(&format!("tasklist: BŁĄD — {msg}"));
        return Err(AppError::Msg(msg));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .to_ascii_lowercase()
        .contains(&image_name.to_ascii_lowercase()))
}

/// Sprawdza, czy `steam.exe` działa.
fn is_steam_running() -> Result<bool, AppError> {
    process_running("steam.exe")
}

/// Nazwy procesów Steam, które muszą zniknąć przed ponownym startem.
const STEAM_PROCESSES: [&str; 3] = ["steam.exe", "steamwebhelper.exe", "steamservice.exe"];

/// Procesy użytkownika — `steamservice.exe` (usługa SYSTEM) nie blokuje restartu.
fn user_steam_processes() -> impl Iterator<Item = &'static str> {
    STEAM_PROCESSES
        .iter()
        .copied()
        .filter(|name| !is_service_process(name))
}

/// Sprawdza, czy działa jakikolwiek proces Steam (główny lub helpery).
fn any_steam_process_running() -> Result<bool, AppError> {
    for name in user_steam_processes() {
        if process_running(name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Czeka (max `timeout`, krok 300 ms) aż znikną procesy użytkownika Steam.
fn wait_for_all_steam_exit(timeout: Duration) -> Result<bool, AppError> {
    let step = Duration::from_millis(300);
    let mut waited = Duration::ZERO;
    loop {
        let mut alive: Vec<&str> = Vec::new();
        for name in user_steam_processes() {
            if process_running(name)? {
                alive.push(name);
            }
        }
        if alive.is_empty() {
            return Ok(true);
        }
        if waited >= timeout {
            log_switch(&format!(
                "oczekiwanie na zamknięcie: nadal działają {}",
                alive.join(", ")
            ));
            return Ok(false);
        }
        std::thread::sleep(step);
        waited += step;
    }
}

/// Kody wyjścia `taskkill`, które nie oznaczają realnego problemu.
///
/// `0` — proces zabity, `128` — proces nie istniał, `255` — proces istnieje,
/// ale nie da się go zamknąć (np. `steamwebhelper.exe` chwilowo zajęty).
/// Dla przełączania konta to sytuacja best-effort: o stanie decyduje `tasklist`.
/// Dla usług Windows (np. `steamservice.exe`) kod `255` jest normalnym wynikiem —
/// usługa nie należy do użytkownika; patrz [`taskkill_verdict`].
fn is_taskkill_ok(code: i32) -> bool {
    matches!(code, 0 | 128 | 255)
}

/// Czy nazwa procesu to usługa Windows, której `taskkill /F /T` zwykle nie zamknie
/// (np. `steamservice.exe`). Usługa nie należy do procesów użytkownika, więc jej
/// kod `255` to normalna sytuacja, a nie ostrzeżenie.
fn is_service_process(name: &str) -> bool {
    name.to_ascii_lowercase().contains("steamservice")
}

/// Klasyfikacja pojedynczego wyniku `taskkill` — czysta funkcja, bez efektów ubocznych.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TaskkillVerdict {
    /// Kod `0` — proces został zamknięty.
    Killed,
    /// Kod `128` — proces nie istniał.
    Gone,
    /// Proces nie-usługi zgłosił `255` — realne ostrzeżenie.
    Uncloseable,
    /// Proces-usługa (np. `steamservice.exe`) — pomijamy po cichu, to nie problem.
    ServiceSkipped,
    /// Inny kod procesu nie-usługi — ostrzeżeniem zajmuje się wołający.
    Other(i32),
}

/// Klasyfikuje wynik `taskkill` z uwzględnieniem, czy proces jest usługą.
fn taskkill_verdict(name: &str, code: i32) -> TaskkillVerdict {
    match code {
        0 => TaskkillVerdict::Killed,
        128 => TaskkillVerdict::Gone,
        _ if is_service_process(name) => TaskkillVerdict::ServiceSkipped,
        255 => TaskkillVerdict::Uncloseable,
        other => TaskkillVerdict::Other(other),
    }
}

/// Jedna próba `taskkill /F /T /IM <name>`; zwraca kod wyjścia albo błąd spawnu.
fn run_taskkill(name: &str) -> Result<i32, AppError> {
    let mut cmd = Command::new("taskkill");
    cmd.args(["/F", "/T", "/IM", name]);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    match cmd.status() {
        Ok(status) => {
            let code = status.code().unwrap_or(-1);
            log_switch(&format!("taskkill {name}: kod wyjścia {code}"));
            match taskkill_verdict(name, code) {
                TaskkillVerdict::ServiceSkipped => log_switch(&format!(
                    "taskkill: pomijam {name} (usługa, kod {code})"
                )),
                TaskkillVerdict::Uncloseable => log_switch(&format!(
                    "taskkill: OSTRZEŻENIE — nie można zamknąć procesu {name} (kod {code}), kontynuuję"
                )),
                TaskkillVerdict::Killed
                | TaskkillVerdict::Gone
                | TaskkillVerdict::Other(_) => {}
            }
            Ok(code)
        }
        Err(e) => {
            let msg = format!("Nie można uruchomić polecenia taskkill ({name}): {e}");
            log_switch(&format!("taskkill: BŁĄD — {msg}"));
            Err(AppError::Msg(msg))
        }
    }
}

/// Decyzja „zabijać czy nie” — czysta funkcja, bez efektów ubocznych.
///
/// Zabijanie procesów Steam jest dozwolone **wyłącznie** w jawnej akcji
/// użytkownika (przełączenie konta / „restart Steam”). Wyjście aplikacji,
/// zamknięcie okna, restart launchera ani wewnętrzne ścieżki startowe
/// (`spawn_steam_stable`) nie mogą wysłać `taskkill` do Steama.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KillSteamDecision {
    /// Jawna akcja restartu i działający Steam — wolno zabijać.
    Kill,
    /// Brak jawnej akcji — nie dotykamy cudzych procesów.
    RefuseNotExplicit,
    /// Jawna akcja, ale żaden proces Steam nie działa — nie ma czego zabijać.
    NothingToKill,
}

/// Rozstrzyga, czy wolno zabić procesy Steam.
///
/// `explicit_restart` ustawia wyłącznie jawna akcja użytkownika
/// (przycisk przełączenia konta / „restart Steam”); `any_running` to stan
/// z `tasklist`.
fn kill_steam_decision(explicit_restart: bool, any_running: bool) -> KillSteamDecision {
    if !explicit_restart {
        KillSteamDecision::RefuseNotExplicit
    } else if any_running {
        KillSteamDecision::Kill
    } else {
        KillSteamDecision::NothingToKill
    }
}

/// Zamyka całe drzewo procesów Steam: `steam.exe` z `/T` oraz `steamwebhelper.exe`
/// i `steamservice.exe`, jeśli jeszcze działają.
///
/// `explicit_restart` musi być `true` **tylko** dla jawnej akcji użytkownika.
/// Przy `false` funkcja nie wysyła żadnego `taskkill` — loguje pominięcie
/// i zwraca `Ok(())`.
///
/// Kody `0`/`128`/`255` są traktowane jako best-effort (patrz [`is_taskkill_ok`]).
/// Usługi Windows (np. `steamservice.exe`) nie są traktowane jak problem: kod `255`
/// kończy się logiem INFO, bo usługa nie należy do użytkownika.
/// Ostateczny stan weryfikuje `tasklist`: dopiero gdy procesy nadal żyją po jednej
/// ponownej próbie `taskkill`, zwracany jest błąd.
fn kill_steam_processes(explicit_restart: bool) -> Result<(), AppError> {
    match kill_steam_decision(explicit_restart, any_steam_process_running()?) {
        KillSteamDecision::RefuseNotExplicit => {
            log_switch("taskkill: POMINIĘTO — brak jawnej akcji restartu Steam");
            return Ok(());
        }
        KillSteamDecision::NothingToKill => {
            log_switch("taskkill: brak żywych procesów Steam");
            return Ok(());
        }
        KillSteamDecision::Kill => {}
    }

    let mut killed: Vec<&str> = Vec::new();
    for &name in STEAM_PROCESSES.iter() {
        if name != "steam.exe" && !process_running(name)? {
            log_switch(&format!("taskkill: {name} nie działa — pominięto"));
            continue;
        }
        let code = run_taskkill(name)?;
        if code == 0 {
            killed.push(name);
        } else if !is_service_process(name) && !is_taskkill_ok(code) {
            log_switch(&format!(
                "taskkill: OSTRZEŻENIE — {name} zgłosił kod {code}, weryfikuję przez tasklist"
            ));
        }
    }

    if any_steam_process_running()? {
        log_switch("taskkill: procesy Steam nadal żyją — ponowna próba");
        for &name in STEAM_PROCESSES.iter() {
            if process_running(name)? {
                let _ = run_taskkill(name);
            }
        }
        if !wait_for_all_steam_exit(Duration::from_secs(3))? {
            let mut alive: Vec<&str> = Vec::new();
            for name in STEAM_PROCESSES.iter().copied() {
                if process_running(name)? {
                    alive.push(name);
                }
            }
            let msg = format!(
                "Procesy Steam nadal działają po taskkill /F /T: {}",
                alive.join(", ")
            );
            log_switch(&format!("taskkill: BŁĄD — {msg}"));
            return Err(AppError::Msg(msg));
        }
    }

    if killed.is_empty() {
        log_switch("taskkill: brak żywych procesów Steam");
    } else {
        log_switch(&format!("taskkill: zabite procesy — {}", killed.join(", ")));
    }
    Ok(())
}

/// Czeka (max `timeout`, krok 300 ms) aż `steam.exe` pojawi się w liście procesów.
fn wait_for_steam_start(timeout: Duration) -> Result<bool, AppError> {
    let step = Duration::from_millis(300);
    let mut waited = Duration::ZERO;
    loop {
        if is_steam_running()? {
            return Ok(true);
        }
        if waited >= timeout {
            return Ok(false);
        }
        std::thread::sleep(step);
        waited += step;
    }
}

/// Przełącza konto Steam przed startem gry, jeśli gra należy do innego konta.
///
/// Działa wyłącznie dla celu `steam://rungameid/<appid>`. Kolejność rozwiązywania
/// konta: (a) `preferred` — ręczne przypisanie z `library.json`, o ile występuje
/// w `loginusers.vdf`; (b) właściciel gry z `appmanifest_<appid>.acf`
/// (`LastOwner`) dopasowany po SteamID64; brak danych (nieznany właściciel, konto
/// spoza `loginusers.vdf`) oznacza brak przełączania i nie jest błędem.
/// Gdy rozwiązane konto jest już ustawione w rejestrze (`AutoLoginUser`), funkcja
/// zwraca `Ok(())` bez restartu Steam. Działający Steam jest zamykany i
/// uruchamiany ponownie z `-silent`; `Err` zwracany jest wtedy, gdy restart
/// Steam się nie udał albo gdy nie dało się sprawdzić stanu procesów
/// (`tasklist`) — wołający powinien wtedy przerwać start gry (inaczej
/// `steam://` dźwignąłby Steam na złym koncie).
///
/// Wszystkie kroki trafiają do `%LOCALAPPDATA%\FinalLauncher\steam_switch.log`
/// wraz ze źródłem decyzji: `preferred` / `LastOwner` / `skip (already current)`.
pub fn switch_account_for_steam_game(
    launch_target: &str,
    preferred: Option<&str>,
) -> Result<(), AppError> {
    let Some(appid) = appid_from_steam_target(launch_target) else {
        return Ok(());
    };
    let Some(steam) = detect_steam_path() else {
        log_switch(&format!(
            "appid {appid}: nie znaleziono instalacji Steam — bez przełączania"
        ));
        return Ok(());
    };
    let accounts = match read_accounts(&steam) {
        Ok(accounts) => accounts,
        Err(e) => {
            log_switch(&format!(
                "appid {appid}: nie można odczytać loginusers.vdf: {e}"
            ));
            return Ok(());
        }
    };

    // (a) Ręczne przypisanie; (b) heurystyka `LastOwner`, gdy (a) nie pasuje.
    let mut decision: Option<(usize, &'static str)> = None;
    if let Some(name) = preferred.map(str::trim).filter(|n| !n.is_empty()) {
        match accounts
            .iter()
            .position(|a| a.account_name.eq_ignore_ascii_case(name))
        {
            Some(idx) => decision = Some((idx, "preferred")),
            None => log_switch(&format!(
                "appid {appid}: przypisane konto '{name}' spoza loginusers.vdf — fallback na LastOwner"
            )),
        }
    }
    if decision.is_none() {
        match last_owner_of_app(&steam, appid) {
            Some(owner) => match accounts.iter().position(|a| a.steam_id64 == owner) {
                Some(idx) => {
                    log_switch(&format!(
                        "appid {appid}: LastOwner {owner} -> konto '{}'",
                        accounts[idx].account_name
                    ));
                    decision = Some((idx, "LastOwner"));
                }
                None => {
                    log_switch(&format!(
                        "appid {appid}: właściciel {owner} spoza loginusers.vdf — bez przełączania"
                    ));
                    return Ok(());
                }
            },
            None => {
                log_switch(&format!(
                    "appid {appid}: brak 'LastOwner' w appmanifest — bez przełączania"
                ));
                return Ok(());
            }
        }
    }
    let Some((idx, source)) = decision else {
        log_switch(&format!(
            "appid {appid}: nie ustalono konta — bez przełączania"
        ));
        return Ok(());
    };
    let account = &accounts[idx];
    if current_steam_account().is_some_and(|c| c.eq_ignore_ascii_case(&account.account_name)) {
        log_switch(&format!(
            "appid {appid}: źródło {source}, konto '{}' — skip (already current)",
            account.account_name
        ));
        return Ok(());
    }
    // Stan procesu sprawdzamy PRZED zapisem rejestru i `loginusers.vdf`: błąd
    // `tasklist` przerywa przełączenie, zamiast udawać „Steam nie działa”
    // i kończyć się fałszywym sukcesem bez restartu.
    let steam_running = any_steam_process_running()?;
    set_auto_login_user(&account.steam_id64, Some(account.account_name.as_str()))?;
    log_switch(&format!(
        "appid {appid}: źródło {source} -> AutoLoginUser = '{}'",
        account.account_name
    ));
    // Best effort: `MostRecent` musi wskazywać to samo konto, inaczej `-silent`
    // wybierze konto z pliku, a nie z rejestru. Błąd nie przerywa przełączania.
    if let Err(e) = set_most_recent(&steam, &account.account_name) {
        log_switch(&format!(
            "appid {appid}: most_recent: BŁĄD (kontynuacja) — {e}"
        ));
    }
    if steam_running {
        // Jawna akcja użytkownika: kliknął „Uruchom” dla gry innego konta —
        // tylko ta ścieżka (oraz komenda `switch_steam_account`) może restartować Steam.
        restart_steam(&steam)?;
        // Krótka chwila na podniesienie procesów pomocniczych przed `steam://rungameid/…`.
        std::thread::sleep(Duration::from_millis(1500));
    } else {
        log_switch("Steam nie działa -> spawn steam.exe");
        spawn_steam_stable(&steam)?;
        log_switch("gotowość: Steam gotowy do startu gry");
        // Krótka chwila na podniesienie procesów pomocniczych przed `steam://rungameid/…`.
        std::thread::sleep(Duration::from_millis(1500));
    }
    Ok(())
}

/// Zamyka działający Steam i uruchamia go ponownie z argumentem `-silent`.
///
/// Kolejność: `taskkill /F /T` (całe drzewo `steam.exe`, potem `steamwebhelper.exe`
/// i `steamservice.exe`) → oczekiwanie do 8 s aż znikną wszystkie procesy Steam
/// (przy porażce jednorazowe `taskkill /F` i jeszcze 2 s) → `spawn` z `current_dir`
/// ustawionym na katalog Steam → kontrola stabilności po ~3 s (jeden retry cyklu).
/// Brak działającego procesu (`taskkill` z kodem wyjścia 128) jest traktowany jako OK.
pub fn restart_steam(steam: &Path) -> Result<(), AppError> {
    let steam_exe = steam.join("steam.exe");
    log_switch(&format!("restart: steam.exe = {}", steam_exe.display()));

    kill_steam_processes(true)?;

    if !wait_for_all_steam_exit(Duration::from_secs(8))? {
        log_switch("oczekiwanie na zamknięcie: ponowne taskkill /F");
        kill_steam_processes(true)?;
        if !wait_for_all_steam_exit(Duration::from_secs(2))? {
            let msg =
                "Procesy Steam nie zamknęły się w ciągu 10 sekund — gra nie została uruchomiona"
                    .to_string();
            log_switch(&format!("oczekiwanie na zamknięcie: BŁĄD — {msg}"));
            return Err(AppError::Msg(msg));
        }
    }
    log_switch("oczekiwanie na zamknięcie: brak procesów Steam w tasklist");

    spawn_steam_stable(steam)
}

/// Uruchamia Steam i sprawdza stabilność procesu po ~3 s.
///
/// Jeśli `steam.exe` zniknie po starcie, cykl jest powtarzany raz (sam `spawn`,
/// bez żadnego `taskkill` — resztki procesów Steam zostają nietknięte); drugie
/// zniknięcie kończy się `Err` — wtedy wołający przerywa start gry.
fn spawn_steam_stable(steam: &Path) -> Result<(), AppError> {
    for attempt in 1..=2 {
        spawn_steam(steam)?;
        std::thread::sleep(Duration::from_millis(3000));
        if is_steam_running()? {
            log_switch(&format!(
                "stabilność: steam.exe żyje po 3 s (próba {attempt}) — OK"
            ));
            return Ok(());
        }
        log_switch(&format!(
            "stabilność: steam.exe zniknął po 3 s (próba {attempt})"
        ));
        if attempt == 1 && any_steam_process_running()? {
            // Brak jawnej akcji użytkownika: nie zabijamy resztek Steam.
            log_switch(
                "stabilność: resztki procesów Steam — bez taskkill (brak jawnej akcji), czekam 2 s",
            );
            let _ = wait_for_all_steam_exit(Duration::from_secs(2));
        }
    }

    let msg = "Steam zniknął po starcie (2 próby) — gra nie została uruchomiona".to_string();
    log_switch(&format!("stabilność: BŁĄD — {msg}"));
    Err(AppError::Msg(msg))
}

/// Spawnuje Steam z próbą odłączenia od joba launchera (best-effort).
///
/// Na Windows próbujemy `CREATE_BREAKAWAY_FROM_JOB`. UWAGA: na Windows 8+, gdy
/// bieżący job nie ma `JOB_OBJECT_LIMIT_BREAKAWAY_OK`, `spawn` nie zwraca
/// `ERROR_ACCESS_DENIED`, lecz dziecko ląduje w nested jobie — Steam pozostaje
/// w jobie launchera i może zostać zamknięty razem z nim. Flaga działa tylko
/// wtedy, gdy job na to pozwala; nie dajemy gwarancji odłączenia.
/// Awaria `spawn` z flagą → ponowienie z samym `CREATE_NO_WINDOW`.
fn spawn_steam_child(cmd: &mut Command) -> std::io::Result<Child> {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_BREAKAWAY_FROM_JOB);
        match cmd.spawn() {
            Ok(child) => Ok(child),
            Err(first) => {
                cmd.creation_flags(CREATE_NO_WINDOW);
                cmd.spawn().map_err(|second| {
                    std::io::Error::new(
                        second.kind(),
                        format!("breakaway: {first}; fallback: {second}"),
                    )
                })
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        cmd.spawn()
    }
}

/// Uruchamia `steam.exe -silent` i czeka, aż proces pojawi się w tasklist.
///
/// Kolejność: odłączony `spawn` z `current_dir` ustawionym na katalog Steam →
/// oczekiwanie do 15 s aż proces wstanie (jedna ponowna próba). Błąd `spawn`
/// albo brak procesu po 15 s kończy się `Err` — wywołujący przerywa start gry.
fn spawn_steam(steam: &Path) -> Result<(), AppError> {
    let steam_exe = steam.join("steam.exe");
    for attempt in 1..=2 {
        let mut cmd = Command::new(&steam_exe);
        cmd.arg("-silent").current_dir(steam);
        // Potok nie jest dziedziczony — brak zależności życiowej od launchera.
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        match spawn_steam_child(&mut cmd) {
            Ok(child) => {
                log_switch(&format!("spawn (próba {attempt}): OK, pid {}", child.id()));
                if wait_for_steam_start(Duration::from_secs(15))? {
                    log_switch(&format!(
                        "gotowość: steam.exe widoczny w tasklist (próba {attempt})"
                    ));
                    return Ok(());
                }
                log_switch(&format!(
                    "gotowość: steam.exe nie pojawił się w 15 s (próba {attempt})"
                ));
            }
            Err(e) => {
                log_switch(&format!("spawn (próba {attempt}): BŁĄD — {e}"));
            }
        }
    }

    let msg =
        "Nie udało się uruchomić Steam (spawn/gotowość) — gra nie została uruchomiona".to_string();
    log_switch(&format!("spawn: BŁĄD — {msg}"));
    Err(AppError::Msg(msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dwa konta: `alice` z `MostRecent = 0`, `bob` z `MostRecent = 1`.
    const SAMPLE: &str = "\"users\"\n{\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"alice\"\n\t\t\"PersonaName\"\t\t\"Alice\"\n\t\t\"MostRecent\"\t\t\"0\"\n\t}\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"bob\"\n\t\t\"PersonaName\"\t\t\"Bob\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t}\n}\n";

    /// Oczekiwany tekst po przełączeniu na `alice`.
    const SAMPLE_ALICE: &str = "\"users\"\n{\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"alice\"\n\t\t\"PersonaName\"\t\t\"Alice\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t}\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"bob\"\n\t\t\"PersonaName\"\t\t\"Bob\"\n\t\t\"MostRecent\"\t\t\"0\"\n\t}\n}\n";

    #[test]
    fn rewrite_sets_most_recent_for_selected_account() {
        let out = rewrite_most_recent(SAMPLE, "alice");
        assert_eq!(out.as_deref(), Some(SAMPLE_ALICE));
    }

    #[test]
    fn rewrite_is_case_insensitive_and_trims() {
        let out = rewrite_most_recent(SAMPLE, "  ALICE ");
        assert_eq!(out.as_deref(), Some(SAMPLE_ALICE));
    }

    #[test]
    fn rewrite_unknown_account_returns_none() {
        assert_eq!(rewrite_most_recent(SAMPLE, "carol"), None);
    }

    #[test]
    fn rewrite_is_idempotent() {
        let first = rewrite_most_recent(SAMPLE, "alice").expect("konto alice powinno istnieć");
        assert_eq!(first, SAMPLE_ALICE);
        assert_eq!(rewrite_most_recent(&first, "alice"), None);
        // Ponowne przełączenie w drugą stronę działa i wraca do stanu wejściowego.
        let back = rewrite_most_recent(&first, "bob").expect("konto bob powinno istnieć");
        assert_eq!(back, SAMPLE);
    }

    #[test]
    fn rewrite_preserves_crlf() {
        let crlf = SAMPLE.replace('\n', "\r\n");
        let expected = SAMPLE_ALICE.replace('\n', "\r\n");
        let out = rewrite_most_recent(&crlf, "alice").expect("konto alice powinno istnieć");
        assert_eq!(out, expected);
        assert_eq!(out.matches("\r\n").count(), crlf.matches("\r\n").count());
    }

    #[test]
    fn active_account_matches_case_insensitively() {
        assert!(is_current_account("alice", Some("Alice")));
        assert!(is_current_account("alice", Some("  ALICE ")));
        assert!(!is_current_account("alice", Some("bob")));
    }

    #[test]
    fn missing_registry_key_means_no_active_account() {
        assert!(!is_current_account("alice", None));
        assert!(!is_current_account("alice", Some("")));
    }

    #[test]
    fn taskkill_code_zero_is_ok() {
        assert!(is_taskkill_ok(0), "0 = proces zabity");
    }

    #[test]
    fn taskkill_codes_128_and_255_are_ok() {
        assert!(is_taskkill_ok(128), "128 = proces nie istniał");
        assert!(is_taskkill_ok(255), "255 = nie można zamknąć procesu");
    }

    #[test]
    fn taskkill_other_codes_fail() {
        for code in [1, 2, 5, -1] {
            assert!(!is_taskkill_ok(code), "kod {code} nie jest best-effort");
        }
    }

    #[test]
    fn steamservice_failure_is_not_a_warning() {
        for code in [1, 2, 5, 255, -1] {
            assert_eq!(
                taskkill_verdict("steamservice.exe", code),
                TaskkillVerdict::ServiceSkipped,
                "kod {code} dla usługi nie może być ostrzeżeniem"
            );
        }
    }

    #[test]
    fn steamservice_is_recognised_case_insensitively() {
        assert!(is_service_process("steamservice.exe"));
        assert!(is_service_process("SteamService.exe"));
        assert!(!is_service_process("steam.exe"));
        assert!(!is_service_process("steamwebhelper.exe"));
    }

    #[test]
    fn non_service_verdicts_unchanged() {
        assert_eq!(taskkill_verdict("steam.exe", 0), TaskkillVerdict::Killed);
        assert_eq!(taskkill_verdict("steam.exe", 128), TaskkillVerdict::Gone);
        assert_eq!(
            taskkill_verdict("steam.exe", 255),
            TaskkillVerdict::Uncloseable,
            "255 dla steam.exe nadal jest ostrzeżeniem"
        );
        assert_eq!(
            taskkill_verdict("steamwebhelper.exe", 5),
            TaskkillVerdict::Other(5)
        );
    }

    #[test]
    fn account_in_vdf_distinguishes_known_from_unknown() {
        assert!(account_in_vdf(SAMPLE, "alice"));
        assert!(account_in_vdf(SAMPLE, " BOB "));
        assert!(!account_in_vdf(SAMPLE, "carol"));
        assert!(!account_in_vdf(SAMPLE, ""));
    }

    #[test]
    fn user_steam_processes_excludes_service() {
        let names: Vec<&str> = user_steam_processes().collect();
        assert!(names.contains(&"steam.exe"));
        assert!(names.contains(&"steamwebhelper.exe"));
        assert!(
            !names.contains(&"steamservice.exe"),
            "usługa SYSTEM nie może blokować restartu"
        );
        assert!(
            !user_steam_processes().any(is_service_process),
            "lista użytkownika nie zawiera żadnej usługi"
        );
    }

    #[test]
    fn exit_or_restart_of_launcher_never_kills_steam() {
        // Wyjście/restart launchera, zamknięcie okna, tray "Zakończ", pętla
        // stabilności — żadna z tych ścieżek nie ustawia jawnej akcji.
        assert_eq!(
            kill_steam_decision(false, true),
            KillSteamDecision::RefuseNotExplicit,
            "działający Steam nie może zostać zabity przy wyjściu launchera"
        );
        assert_eq!(
            kill_steam_decision(false, false),
            KillSteamDecision::RefuseNotExplicit,
            "brak jawnej akcji = brak taskkill, nawet gdy nic nie działa"
        );
    }

    #[test]
    fn explicit_restart_kills_running_steam() {
        assert_eq!(
            kill_steam_decision(true, true),
            KillSteamDecision::Kill,
            "jawna akcja restartu może zabić działający Steam"
        );
        assert_eq!(
            kill_steam_decision(true, false),
            KillSteamDecision::NothingToKill,
            "jawna akcja bez działającego Steama nie wysyła taskkill"
        );
    }

    /// Konto `alice` bez pola `MostRecent` — audyt #19.
    const SAMPLE_NO_MOST_RECENT: &str = "\"users\"\n{\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"alice\"\n\t\t\"PersonaName\"\t\t\"Alice\"\n\t}\n}\n";

    #[test]
    fn rewrite_inserts_missing_most_recent() {
        let out = rewrite_most_recent(SAMPLE_NO_MOST_RECENT, "alice")
            .expect("brakujące pole MostRecent powinno zostać wstawione");
        assert_eq!(
            out,
            "\"users\"\n{\n\t\"76561190000000000\"\n\t{\n\t\t\"AccountName\"\t\t\"alice\"\n\t\t\"MostRecent\"\t\t\"1\"\n\t\t\"PersonaName\"\t\t\"Alice\"\n\t}\n}\n"
        );
        // Idempotencja: drugie wywołanie nic nie zmienia.
        assert_eq!(rewrite_most_recent(&out, "alice"), None);
        assert!(most_recent_is_current(&out, "alice"));
    }

    #[test]
    fn rewrite_inserts_crlf_most_recent() {
        let crlf = SAMPLE_NO_MOST_RECENT.replace('\n', "\r\n");
        let out = rewrite_most_recent(&crlf, "alice").expect("pole powinno zostać wstawione");
        assert!(out.contains("\"MostRecent\"\t\t\"1\"\r\n"));
        assert!(!out.contains("\r\r"));
    }

    #[test]
    fn set_most_recent_reports_unknown_account_and_fills_missing_field() {
        let dir = std::env::temp_dir().join(format!("fl_steam_accounts_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("config")).expect("katalog config");
        let vdf_path = dir.join("config").join("loginusers.vdf");

        fs::write(&vdf_path, SAMPLE).expect("loginusers.vdf");
        assert!(
            set_most_recent(&dir, "carol").is_err(),
            "nieznane konto nie może kończyć się cichym sukcesem"
        );

        fs::write(&vdf_path, SAMPLE_NO_MOST_RECENT).expect("loginusers.vdf bez MostRecent");
        set_most_recent(&dir, "alice").expect("zapis powinien się udać");
        let saved = fs::read_to_string(&vdf_path).expect("odczyt po zapisie");
        assert!(most_recent_is_current(&saved, "alice"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn decode_vdf_handles_utf16le_with_bom() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in SAMPLE.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_vdf_bytes(&bytes), SAMPLE);
    }

    #[test]
    fn decode_vdf_handles_utf16be_with_bom() {
        let mut bytes = vec![0xFE, 0xFF];
        for unit in SAMPLE.encode_utf16() {
            bytes.extend_from_slice(&unit.to_be_bytes());
        }
        assert_eq!(decode_vdf_bytes(&bytes), SAMPLE);
    }

    #[test]
    fn decode_vdf_strips_utf8_bom() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(SAMPLE.as_bytes());
        assert_eq!(decode_vdf_bytes(&bytes), SAMPLE);
    }

    #[test]
    fn decode_vdf_tolerates_invalid_utf8() {
        let bytes = b"\"AccountName\"\t\t\"Al\xFFce\"\n";
        let text = decode_vdf_bytes(bytes);
        assert!(text.starts_with("\"AccountName\""));
        assert!(text.contains("Al\u{FFFD}ce"), "bajt 0xFF -> znak zastępczy: {text:?}");
        assert!(text.ends_with('\n'));
    }
}
