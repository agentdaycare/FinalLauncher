# Podbija wersje aplikacji we wszystkich miejscach naraz.
# Uzycie:  powershell -NoProfile -File scripts\bump-version.ps1 -Version 0.1.2
# Podglad: powershell -NoProfile -File scripts\bump-version.ps1 -Version 0.1.2 -Check
# Uwaga: plik celowo bez polskich znakow - PowerShell 5.1 czyta UTF-8 bez BOM jako ANSI.
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [switch]$Check
)

$ErrorActionPreference = 'Stop'

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    Write-Host "BLAD: wersja musi miec format X.Y.Z (dostalem '$Version')."
    exit 1
}

$root = Split-Path -Parent $PSScriptRoot
$utf8 = New-Object System.Text.UTF8Encoding($false)

# Only = maksymalna liczba podmian (package-lock ma dalej wersje zaleznosci).
$targets = @(
    @{ Path = 'src-tauri\tauri.conf.json'; Pattern = '"version":\s*"[^"]+"';       Only = [int]::MaxValue },
    @{ Path = 'package.json';              Pattern = '"version":\s*"[^"]+"';       Only = [int]::MaxValue },
    @{ Path = 'package-lock.json';         Pattern = '"version":\s*"[^"]+"';       Only = 2 },
    @{ Path = 'src-tauri\Cargo.toml';      Pattern = '(?m)^version\s*=\s*"[^"]+"'; Only = [int]::MaxValue }
)

function Replace-First {
    param([string]$Text, [regex]$Rx, [int]$Limit, [string]$NewVersion)
    $sb = New-Object System.Text.StringBuilder
    $pos = 0
    $done = 0
    foreach ($m in $Rx.Matches($Text)) {
        if ($done -ge $Limit) { break }
        [void]$sb.Append($Text.Substring($pos, $m.Index - $pos))
        [void]$sb.Append(($m.Value -replace '\d+\.\d+\.\d+', $NewVersion))
        $pos = $m.Index + $m.Length
        $done++
    }
    [void]$sb.Append($Text.Substring($pos))
    return $sb.ToString()
}

$changed = 0
foreach ($t in $targets) {
    $full = Join-Path $root $t.Path
    if (-not (Test-Path -LiteralPath $full)) {
        Write-Host "POMINIETO (brak pliku): $($t.Path)"
        continue
    }
    $text = [System.IO.File]::ReadAllText($full)
    $rx = [regex]::new($t.Pattern)
    if (-not $rx.IsMatch($text)) {
        Write-Host "BEZ ZMIAN (wzorzec nie pasuje): $($t.Path)"
        continue
    }
    $before = ([regex]::Matches($text, $t.Pattern) | ForEach-Object { $_.Value }) -join ' | '
    $new = Replace-First -Text $text -Rx $rx -Limit $t.Only -NewVersion $Version
    if ($new -eq $text) {
        Write-Host "BEZ ZMIAN: $($t.Path)  [$before]"
        continue
    }
    $changed++
    Write-Host "OK: $($t.Path)  [$before] -> [$Version]"
    if (-not $Check) {
        [System.IO.File]::WriteAllText($full, $new, $utf8)
    }
}

if ($Check) {
    Write-Host "PODGLAD: zmieniloby sie $changed plik(ow). Nic nie zapisano."
} else {
    Write-Host "Zapisano $changed plik(ow). Dalej: npx tauri build."
}

# Bramka patch notes: kazda wersja instalatora musi miec wpis w CHANGELOG.md.
$changelog = Join-Path $root 'CHANGELOG.md'
if (-not (Test-Path -LiteralPath $changelog)) {
    Write-Host "UWAGA: brak CHANGELOG.md - dodaj patch notes dla $Version."
} elseif ([System.IO.File]::ReadAllText($changelog) -notmatch ('##\s*\[' + [regex]::Escape($Version) + '\]')) {
    Write-Host "UWAGA: brak wpisu [$Version] w CHANGELOG.md - dopisz patch notes przed buildem."
} else {
    Write-Host "CHANGELOG.md: wpis [$Version] jest."
}
