# Starts the game as it was set up (the folder and series remembered in
# options.ini), running configure.ps1 first when the game is not set up
# yet. Started by play.cmd; anything after it on the line goes to the game
# (e.g. play.cmd -Intro keeps the intro video). options.ini
# skip_intro = 0 keeps the intro movies instead (default: skipped). While
# the game is already running from this folder, a second play.cmd stops
# at once.
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $here 'bin'
$ini = Join-Path $here 'options.ini'

# The add-ons unlocked by default when options.ini says nothing: the
# Ultimate Edition and the Vice City Pack, by their store ids.
$OwnedDefault = '9PN4LLBR8RCH,9PLVSSH8849X'

function Get-IniOption([string]$File, [string]$Key) {
    if (-not (Test-Path -LiteralPath $File)) { return $null }
    foreach ($line in Get-Content -LiteralPath $File) {
        $t = ($line -replace '[;#].*$', '').Trim()
        if ($t -match '^\s*([^=]+?)\s*=\s*(.+?)\s*$' -and $Matches[1].Trim() -eq $Key) {
            return $Matches[2].Trim().Trim("`u{FEFF}")
        }
    }
    return $null
}

function Read-Setup {
    $gameDir = Get-IniOption $ini 'game_dir'
    if (-not $gameDir -and (Test-Path -LiteralPath (Join-Path $here 'game-dir.txt'))) {
        $gameDir = (Get-Content -LiteralPath (Join-Path $here 'game-dir.txt') -TotalCount 1).Trim()
    }
    $series = Get-IniOption $ini 'series'
    $ok = $false
    if ($gameDir) {
        $ok = Test-Path -LiteralPath (Join-Path $gameDir 'game_scarlett_master.exe')
    }
    @{ GameDir = $gameDir; Series = $series; Ready = ($ok -and $series -in @('x', 's')) }
}

function Test-GameRunning {
    # The title runs inside this folder's larp.exe.
    $exe = Join-Path $bin 'larp.exe'
    @(Get-Process larp -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }).Count -gt 0
}

# Double-launch guard, before any setup: a second play.cmd while the game
# is already running from this folder just says so and stops.
if (Test-GameRunning) {
    Write-Host ''
    Write-Host '  the game is already running: close it first, then start it again' -ForegroundColor Yellow
    if (-not [Console]::IsInputRedirected) { Read-Host '  press Enter to close' }
    exit 1
}

try {
    $setup = Read-Setup
    if (-not $setup.Ready) {
        Write-Host '  setting the game up first (once) ...'
        & (Join-Path $PSScriptRoot 'configure.ps1') -NoStart
        $setup = Read-Setup
    }
    if (-not $setup.GameDir -or -not (Test-Path -LiteralPath (Join-Path $setup.GameDir 'game_scarlett_master.exe'))) {
        throw 'no game folder set: run configure.cmd and point it at the game (game_scarlett_master.exe)'
    }
    $larp = Join-Path $bin 'larp.exe'
    if (-not (Test-Path -LiteralPath $larp)) {
        throw 'bin\larp.exe is not built yet: run configure.cmd first'
    }
    $series = if ($setup.Series) { $setup.Series } else { 'x' }
    $owned = Get-IniOption $ini 'owned'
    if (-not $owned) { $owned = $OwnedDefault }
    $intro = Get-IniOption $ini 'skip_intro'
    $skipIntro = @('0', 'false', 'off', 'no') -notcontains $(if ($null -eq $intro) { '' } else { $intro.Trim().ToLowerInvariant() })
    $packFile = Join-Path $bin 'render.pack'
    $builderFile = Join-Path $bin 'pack-builder.exe'
    if ((Test-Path -LiteralPath $packFile) -and (Test-Path -LiteralPath $builderFile) -and ((Get-Item -LiteralPath $builderFile).LastWriteTime -gt (Get-Item -LiteralPath $packFile).LastWriteTime)) {
        Write-Host '  (the shader pack predates this build: run configure.cmd once to rebuild it — HDR tone mapping and the sun-shadow fixes need the new pack)' -ForegroundColor Yellow
    }

    # The launch: remembered folder and series; mods in bin\mods\ load.
    $env:LARP_GAME_DIR = $setup.GameDir
    $env:LARP_DATA_DIR = Join-Path $here 'data'
    $env:LARP_CACHE_DIR = Join-Path $here 'cache'
    $env:LARP_OWNED = $owned
    $env:LARP_RESOLUTION = '2560x1440'
    $env:LARP_PC_SCALE = '1'
    $env:LARP_DISPLAY_MODE = 'borderless'
    $env:LARP_FRAME_RATE = '120'
    $env:LARP_DSTORAGE_CACHE_GB = '15'
    if ($series -eq 's') { $env:LARP_CONSOLE = 'series-s' }

    # Developer Mode disables the DirectX shader cache fast path, so driver compiles would
    # repeat every start: turn it off when it is on. It needs administrator permission (one
    # UAC prompt); not getting it only costs the repeats, so the game starts either way.
    $devKey = 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
    $devMode = (Get-ItemProperty -Path $devKey -Name 'AllowDevelopmentWithoutDevLicense' -ErrorAction SilentlyContinue).AllowDevelopmentWithoutDevLicense
    if ($devMode -eq 1) {
        Write-Host '  Windows Developer Mode is on (it disables the DirectX shader cache): turning it off ...'
        try {
            $regKey = 'HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\AppModelUnlock'
            foreach ($name in @('AllowDevelopmentWithoutDevLicense', 'AllowAllTrustedApps')) {
                $p = Start-Process -FilePath 'reg.exe' -ArgumentList @('add', $regKey, '/v', $name, '/t', 'REG_DWORD', '/d', '0', '/f') -Verb RunAs -Wait -PassThru -ErrorAction Stop
                if ($p.ExitCode -ne 0) { throw "reg.exe exit $($p.ExitCode)" }
            }
        } catch { }
        $devMode = (Get-ItemProperty -Path $devKey -Name 'AllowDevelopmentWithoutDevLicense' -ErrorAction SilentlyContinue).AllowDevelopmentWithoutDevLicense
        if ($devMode -eq 1) {
            Write-Host '  could not turn Developer Mode off: turn it off in Windows Settings -> System -> For developers. The game starts either way; shader compiles will repeat every start.' -ForegroundColor Yellow
        } else {
            Write-Host '  Developer Mode off.'
        }
    }

    # The "no low addresses are too few" startup error (render::space) comes from forced-relocation
    # ASLR squeezing the low address space the title's allocations need: Bottom-up + high-entropy
    # ASLR on larp.exe leaves room. Apply it when no per-exe mitigation is recorded yet (one
    # administrator prompt, once); no-low-addresses-fix.cmd does the same on demand.
    $ifeo = 'HKLM:\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\larp.exe'
    if (-not (Get-ItemProperty -Path $ifeo -Name 'MitigationOptions' -ErrorAction SilentlyContinue).MitigationOptions) {
        Write-Host '  applying the low-address ASLR fix for larp.exe (one administrator prompt, once) ...'
        try {
            $shell = (Get-Command 'pwsh.exe' -ErrorAction SilentlyContinue).Source
            if (-not $shell) { $shell = 'powershell.exe' }
            $fixCmd = "Set-ProcessMitigation -Name 'larp.exe' -Enable BottomUp,HighEntropy; Set-ProcessMitigation -Name 'larp.exe' -Disable ForceRelocateImages; Set-ProcessMitigation -Name 'hustler.exe' -Enable BottomUp,HighEntropy; Set-ProcessMitigation -Name 'hustler.exe' -Disable ForceRelocateImages"
            $p = Start-Process -FilePath $shell -ArgumentList "-NoProfile -ExecutionPolicy Bypass -Command `"$fixCmd`"" -Verb RunAs -Wait -PassThru -ErrorAction Stop
            if ($p.ExitCode -ne 0) { throw "mitigation exit $($p.ExitCode)" }
        } catch { }
        if ((Get-ItemProperty -Path $ifeo -Name 'MitigationOptions' -ErrorAction SilentlyContinue).MitigationOptions) {
            Write-Host '  low-address ASLR fix applied.'
        } else {
            Write-Host '  could not apply the low-address ASLR fix: run no-low-addresses-fix.cmd once as administrator. The game starts either way.' -ForegroundColor Yellow
        }
    }

    foreach ($dir in @('data', 'cache', 'logs')) {
        $path = Join-Path $here $dir
        if (-not (Test-Path $path)) { New-Item -ItemType Directory -Path $path | Out-Null }
    }
    Push-Location $here
    try {
        if ($skipIntro) {
            & $larp -skipToIIS @args 2>&1 | Tee-Object -FilePath (Join-Path $here 'logs\play.log')
        } else {
            & $larp @args 2>&1 | Tee-Object -FilePath (Join-Path $here 'logs\play.log')
        }
        if ($LASTEXITCODE) { exit $LASTEXITCODE }
    } finally {
        Pop-Location
    }
} catch {
    Write-Host ''
    Write-Host ("  could not start the game: " + $_.Exception.Message) -ForegroundColor Yellow
    if ($_.Exception.Message -notlike '*already running*') {
        Write-Host '  (run configure.cmd, pick the game folder and a Series, then try again)'
    }
    if (-not [Console]::IsInputRedirected) { Read-Host '  press Enter to close' }
    exit 1
}
