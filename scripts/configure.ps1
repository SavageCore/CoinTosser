# First run: remembers the game's folder in options.ini (and game-dir.txt,
# which play.ps1 also reads), fetches the third-party runtimes the package does
# not carry (Direct3D 12, NVIDIA DLSS/Streamline), builds the shader pack
# from the game copy when it is missing, and makes bin\larp.exe.
# Started by configure.cmd. -GameDir skips the picker (automation).
# -SkipDownloads / -SkipPack skip those steps. -NoStart skips the offer to
# start the game at the end (play.cmd starts it itself).
param([string]$GameDir, [switch]$NoStart, [switch]$SkipDownloads, [switch]$SkipPack)
$ErrorActionPreference = 'Stop'
$here = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $here 'bin'
$iniFile = Join-Path $here 'options.ini'

# The add-ons unlocked by default: the Ultimate Edition and the Vice City
# Pack, by their store ids (play.ps1 falls back to this same default).
$OwnedDefault = '9PN4LLBR8RCH,9PLVSSH8849X'

. (Join-Path $PSScriptRoot 'say.ps1')

# options.ini holds `key = value` lines (`;`/`#` start a comment). Reading
# one value back, or setting one while keeping the rest of the file as it is.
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
function Set-IniOption([string]$File, [string]$Key, [string]$Value) {
    $lines = @()
    if (Test-Path -LiteralPath $File) { $lines = @(Get-Content -LiteralPath $File) }
    $done = $false
    for ($i = 0; $i -lt $lines.Count; $i++) {
        $t = ($lines[$i] -replace '[;#].*$', '').Trim()
        if ($t -match '^\s*([^=]+?)\s*=' -and $Matches[1].Trim() -eq $Key) {
            $lines[$i] = "$Key = $Value"; $done = $true
        }
    }
    if (-not $done) { $lines += "$Key = $Value" }
    $lines | Set-Content -Encoding utf8 $File
}

Head 'Game folder'

if (-not $GameDir) {
    # Start where the last folder was, if there is one.
    $start = Get-IniOption $iniFile 'game_dir'
    if (-not $start) {
        $start = Get-Content (Join-Path $here 'game-dir.txt') -TotalCount 1 -ErrorAction SilentlyContinue
    }
    try {
        Add-Type -AssemblyName System.Windows.Forms
        $pick = New-Object System.Windows.Forms.FolderBrowserDialog
        $pick.Description = 'Game folder (the one with game_scarlett_master.exe)'
        $pick.ShowNewFolderButton = $false
        if ($start -and (Test-Path $start.Trim())) { $pick.SelectedPath = $start.Trim() }
        if ($pick.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
            $GameDir = $pick.SelectedPath
        }
    } catch { }
    if (-not $GameDir) {
        $GameDir = Read-Host 'Folder of the game (the one with game_scarlett_master.exe)'
    }
}
$GameDir = $GameDir.Trim().Trim('"')
if (-not (Test-Path (Join-Path $GameDir 'game_scarlett_master.exe'))) {
    throw "no game_scarlett_master.exe in $GameDir"
}
$GameDir = (Resolve-Path $GameDir).Path
Set-IniOption $iniFile 'game_dir' $GameDir
# play.ps1 also reads its folder from game-dir.txt; keep both in step.
Set-Content -LiteralPath (Join-Path $here 'game-dir.txt') -Value $GameDir -Encoding utf8
if (-not (Get-IniOption $iniFile 'owned')) {
    Set-IniOption $iniFile 'owned' $OwnedDefault
}
Write-Output "  using: $GameDir"

if ($SkipDownloads) {
    Head 'Runtimes (Direct3D 12, DLSS, Streamline)'
    Skip 'skipped (-SkipDownloads)'
} else {
    $steps = @(
        @{ Name = 'Direct3D 12 (Agility SDK)'; Script = 'get-d3d12.ps1'; To = 'D3D12' },
        @{ Name = 'SDL3 gamepad input'; Script = 'get-sdl3.ps1'; To = '.' },
        @{ Name = 'NVIDIA DLSS'; Script = 'get-nvidia-dlss.ps1'; To = 'dlss' },
        @{ Name = 'NVIDIA Streamline'; Script = 'get-streamline.ps1'; To = 'streamline' },
        @{ Name = 'XeSS frame generation runtime'; Script = 'get-xess.ps1'; To = 'xess' }
    )
    foreach ($step in $steps) {
        Head $step.Name
        & (Join-Path $PSScriptRoot $step.Script) -To (Join-Path $bin $step.To) | ForEach-Object { "  $_" }
    }
}

Head 'Shader pack (render.pack)'
$pack = Join-Path $bin 'render.pack'
if ($SkipPack) {
    Skip 'skipped (-SkipPack)'
} elseif (Test-Path $pack) {
    Ok "already built: $pack"
} else {
    $builder = @(
        (Join-Path $here 'target\release\pack-builder.exe'),
        (Join-Path $bin 'pack-builder.exe')
    ) | Where-Object { Test-Path $_ } | Select-Object -First 1
    if ($builder) {
        $builderArgs = @($GameDir, '--out', $bin)
        $pipelines = Join-Path $bin 'render.pipelines'
        if (Test-Path $pipelines) { $builderArgs += @('--pipelines', $pipelines) }
        & $builder @builderArgs
        if ($LASTEXITCODE -ne 0) { throw "pack-builder failed (exit $LASTEXITCODE)" }
        Ok "built $pack"
    } else {
        Write-Output '  pack-builder is not built yet: cargo build --release -p pack-builder, then run configure.cmd again'
    }
}

Head 'Game program (bin\larp.exe)'
$hustler = Join-Path $bin 'hustler.exe'
if (Test-Path $hustler) {
    & $hustler pc-program (Join-Path $GameDir 'game_scarlett_master.exe') (Join-Path $bin 'larp.exe') 'd137'
    if ($LASTEXITCODE -ne 0) { throw "hustler pc-program failed (exit $LASTEXITCODE)" }
    Ok 'built bin\larp.exe'
} else {
    Write-Output '  bin\hustler.exe is missing: build first (cargo build --release --locked -p hustler-game),'
    Write-Output '  then copy hustler.exe and hustler_game.dll from target\release into bin\, and run configure.cmd again'
}

# VISE matches its profiles on the game image's size and COFF timestamp.
# The generated larp.exe carries the game's timestamp, but pc-program's
# extra sections make its image a few pages larger, so the stock profile
# never matches it and VISE waits forever. When VISE profiles are present
# and none matches this larp.exe, clone the game's profile keyed to the
# generated image (same build and hooks; title code keeps its RVAs).
Head 'VISE profile'
$profilesDir = Join-Path $bin 'profiles'
$larpExe = Join-Path $bin 'larp.exe'
if ((Test-Path $profilesDir) -and (Test-Path $larpExe)) {
    $stream = [IO.File]::OpenRead($larpExe)
    try {
        $header = New-Object byte[] 4096
        $null = $stream.Read($header, 0, $header.Length)
    } finally { $stream.Dispose() }
    $peAt = [BitConverter]::ToUInt32($header, 0x3C)
    $stamp = [BitConverter]::ToUInt32($header, $peAt + 8)
    $size = [BitConverter]::ToUInt32($header, $peAt + 24 + 56)
    $stampText = '0x{0:X8}' -f $stamp
    $matching = $null
    $profiles = @(Get-ChildItem $profilesDir -Filter '*.json')
    $parsed = @{}
    foreach ($file in $profiles) {
        try { $parsed[$file.Name] = Get-Content $file.FullName -Raw | ConvertFrom-Json } catch { }
        if ($parsed[$file.Name] -and $parsed[$file.Name].pe_image_size -eq $size -and $parsed[$file.Name].coff_timestamp -ieq $stampText) {
            $matching = $file
        }
    }
    $source = $profiles | Where-Object { $_.Name -eq '1.0.2.1.json' } | Select-Object -First 1
    if (-not $source) {
        $source = $profiles | Where-Object { $parsed[$_.Name].hooks } | Select-Object -First 1
    }
    if ($matching) {
        Ok "VISE profile already matches this larp.exe ($($matching.Name))"
    } elseif ($source) {
        $profile = Get-Content $source.FullName -Raw | ConvertFrom-Json
        $profile.executable = 'larp.exe'
        $profile.pe_image_size = $size
        $profile.coff_timestamp = $stampText
        $profile.sha256 = (Get-FileHash $larpExe -Algorithm SHA256).Hash.ToLowerInvariant()
        $clone = Join-Path $profilesDir 'hustler.json'
        $profile | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $clone -Encoding utf8
        Ok "added VISE profile for this larp.exe ($size bytes, $stampText) as hustler.json"
    } else {
        Skip 'no VISE profile to clone from'
    }
} else {
    Skip 'no VISE profiles here (install VISE, then run configure.cmd again if it needs the clone)'
}

# Which series to remember for play.cmd: X on 16 GiB+ GPUs, S below (the
# strongest GPU's memory; nvidia-smi where there is one, else X). Skipped
# under automation; either way the choice is remembered in options.ini.
function Get-GpuMemoryGiB {
    try {
        $mem = (& nvidia-smi --query-gpu=memory.total --format=csv,noheader,nounits 2>$null | Select-Object -First 1)
        if ($mem -match '^\d+$') { return [math]::Round([int64]$mem.Trim() / 1024) }
    } catch { }
    return $null
}
$seriesDefault = 'x'
try {
    $gib = Get-GpuMemoryGiB
    if ($null -ne $gib -and $gib -lt 16) { $seriesDefault = 's' }
} catch { }
$series = Get-IniOption $iniFile 'series'
if ($series -notin @('x', 's')) { $series = $seriesDefault }
if (-not (Get-IniOption $iniFile 'skip_intro')) { Set-IniOption $iniFile 'skip_intro' '1' }
$wantStart = $false
if (-not [Console]::IsInputRedirected) {
    Write-Host ''
    if ($NoStart) { Write-Host '  Which series to remember for play.cmd:' -ForegroundColor Cyan }
    else { Write-Host '  Start the game now:' -ForegroundColor Cyan }
    if ($seriesDefault -eq 'x') {
        Write-Host '    [1] Series X (recommended)' -ForegroundColor Green
        Write-Host '    [2] Series S' -ForegroundColor DarkGray
    } else {
        Write-Host '    [1] Series X' -ForegroundColor DarkGray
        Write-Host '    [2] Series S (recommended)' -ForegroundColor Green
    }
    Write-Host '    [3] Not yet' -ForegroundColor DarkGray
    $choice = (Read-Host '  Choice').Trim()
    if ($choice -eq '') { $choice = if ($seriesDefault -eq 'x') { '1' } else { '2' } }
    if ($choice -eq '1') { $series = 'x' }
    elseif ($choice -eq '2') { $series = 's' }
    Set-IniOption $iniFile 'series' $series
    if ($choice -in '1', '2') { $wantStart = $true }
    if ($wantStart -and -not $NoStart) {
        Write-Host '  starting play.cmd ...' -ForegroundColor DarkGray
        Start-Process -FilePath (Join-Path $here 'play.cmd')
    }
} else {
    Set-IniOption $iniFile 'series' $series
}
