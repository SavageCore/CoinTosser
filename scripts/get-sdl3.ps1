# Fetches SDL3.dll (gamepad input: DualSense, DualShock, HID and XInput pads
# through SDL3's gamepad API) from the SDL project's own GitHub
# (libsdl-org/SDL) into bin\ beside larp.exe, where the runner preloads it
# for mods that hook SDL rumble (ImpulseTriggersVI waits for the module to
# be loaded). It is SDL's, under its zlib licence (saved beside it: read
# it); this package does not and may not carry it, so each person gets it
# from SDL directly. Without it the game still runs, with XInput pads only.
# Nothing of SDL's is needed to build.
param(
    [string]$SDLTag = 'release-3.4.22',
    # Another folder for it than bin\ beside larp.exe.
    [string]$To = ''
)
. (Join-Path $PSScriptRoot 'say.ps1')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest's progress bar makes it many times slower
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$bin = if ($To) { $To } else { (Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\bin')).Path) }
# The SHA-256 of the copies tested: SDL3.dll and its licence, 3.4.22.
$dllSha = '6CFFCF8ABEA2D0368AC7685E1E9BDF02A4F8D02BC33F623801F5898DE70C9AA1'
$licSha = '1C040B8271B37E5076359F8FD54240E371114112924D2DF81EF87C7D6A1DFDFD'

function Test-Kept([string]$Path, [string]$Sha256) {
    (Test-Path -LiteralPath $Path) -and ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ieq $Sha256)
}
function Get-File([string]$Url, [string]$To) {
    New-Item -ItemType Directory -Force (Split-Path $To) | Out-Null
    $part = "$To.part"
    if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
        & curl.exe --location --fail --silent --show-error --progress-bar --output $part $Url
        if ($LASTEXITCODE -ne 0) { Remove-Item $part -ErrorAction SilentlyContinue; throw "could not get $Url" }
    } else {
        Invoke-WebRequest -Uri $Url -OutFile $part -UseBasicParsing -ErrorAction Stop
    }
    Move-Item $part $To -Force
}

Write-Output "SDL3 gamepad input ($SDLTag), from github.com/libsdl-org/SDL:"
$there = Join-Path $bin 'SDL3.dll'
$licence = Join-Path $bin 'sdl3-license.txt'
if ((Test-Kept $there $dllSha) -and (Test-Kept $licence $licSha)) {
    Write-Output "  all there already: $bin"
} else {
    $ver = $SDLTag -replace '^release-', ''
    $zip = Join-Path $bin 'sdl3.zip'
    $into = Join-Path $bin 'sdl3-unpacked'
    try {
        Get-File "https://github.com/libsdl-org/SDL/releases/download/$SDLTag/SDL3-$ver-win32-x64.zip" $zip
        Expand-Archive -Path $zip -DestinationPath $into -Force -ErrorAction Stop
        $found = Get-ChildItem $into -Recurse -Filter 'SDL3.dll' | Select-Object -First 1
        if (-not $found) { throw 'The SDL3 archive has no SDL3.dll.' }
        $part = "$there.part"
        Copy-Item -LiteralPath $found.FullName $part -Force
        $hash = (Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash
        if ($hash -ine $dllSha) { Remove-Item $part -Force; throw "SDL3.dll is not the pinned file (SHA-256 $hash); not kept" }
        Move-Item $part $there -Force
        $lic = Get-ChildItem $into -Recurse -Filter 'LICENSE.txt' | Select-Object -First 1
        if ($lic) {
            $licPart = "$licence.part"
            Copy-Item -LiteralPath $lic.FullName $licPart -Force
            if ((Get-FileHash -LiteralPath $licPart -Algorithm SHA256).Hash -ieq $licSha) {
                Move-Item $licPart $licence -Force
            } else {
                Remove-Item $licPart -Force
                Write-Output '  (licence text differs from the pinned copy; not kept)'
            }
        }
    } finally {
        Remove-Item $into -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item $zip -Force -ErrorAction SilentlyContinue
    }
}
$got = Get-Item -LiteralPath $there -ErrorAction SilentlyContinue
if (-not $got -or $got.Length -lt 100KB) { throw 'SDL3.dll did not arrive intact.' }
Write-Output ("  SDL3.dll  {0:N1} MB" -f ($got.Length / 1MB))
Write-Output "  in $bin (licence: sdl3-license.txt beside it)"
Ok 'Done'
