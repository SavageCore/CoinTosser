# Fetches Intel's XeSS frame-generation runtime (libxess_fg.dll + libxell.dll)
# from the XeSS SDK release on Intel's GitHub (intel/xess) into bin\xess\
# beside larp.exe, where the renderer loads them when frame_generator = xess
# is chosen in F10. They are Intel's, under the XeSS SDK licence (saved
# beside them: read it); this package does not and may not carry them, so
# each person gets them from Intel directly. Without them the game still
# runs; the xess choice then just reports they are missing. Nothing of
# Intel's is needed to build.
param(
    [string]$XessTag = 'v3.0.2',
    # Another folder for them than bin\xess\ beside larp.exe.
    [string]$To = ''
)
. (Join-Path $PSScriptRoot 'say.ps1')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest's progress bar makes it many times slower
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$bin = if ($To) { $To } else { (Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\bin')).Path 'xess') }
# The SHA-256 of the copies tested: the SDK archive, and the two DLLs and
# licence taken from it, 3.0.2.
$zipSha = '88B8A373F30E33F3558A77A93E634F11B8132FC3047EA1A8EDEEAD32B8471990'
$keep = [ordered]@{
    'libxess_fg.dll' = 'EC5E0C65E075570C6EDE72618BB666D0BE0C2E10B2EA9762C0FE8CB8E375AB27'
    'libxell.dll'    = 'D2030DCD694FDA8F2EC7E044B13E6DB8F0B56D4BA9113A5EFAD334E3F3DED8C7'
    'LICENSE.txt'    = '784BE42C39A4A4D03CF85D88E15E59D75828FCA773CE45B8DBFFFBD7EAF208DF'
}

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

Write-Output "Intel XeSS frame generation runtime ($XessTag), from github.com/intel/xess:"
$allThere = $true
foreach ($name in $keep.Keys) {
    if (-not (Test-Kept (Join-Path $bin $name) $keep[$name])) { $allThere = $false }
}
if ($allThere) {
    Write-Output "  all there already: $bin"
} else {
    $ver = $XessTag -replace '^v', ''
    $zip = Join-Path $bin 'XeSS_SDK.zip'
    $into = Join-Path $bin 'xess-unpacked'
    try {
        Get-File "https://github.com/intel/xess/releases/download/$XessTag/XeSS_SDK_$ver.zip" $zip
        $zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
        if ($zipHash -ine $zipSha) { throw "the XeSS SDK archive is not the pinned file (SHA-256 $zipHash); not unpacked" }
        Expand-Archive -Path $zip -DestinationPath $into -Force -ErrorAction Stop
        foreach ($name in $keep.Keys) {
            $found = Get-ChildItem $into -Recurse -Filter $name | Select-Object -First 1
            if (-not $found) { throw "The XeSS SDK archive has no $name." }
            $there = Join-Path $bin $name
            $part = "$there.part"
            Copy-Item -LiteralPath $found.FullName $part -Force
            $hash = (Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash
            if ($hash -ine $keep[$name]) { Remove-Item $part -Force; throw "$name is not the pinned file (SHA-256 $hash); not kept" }
            Move-Item $part $there -Force
        }
    } finally {
        Remove-Item $into -Recurse -Force -ErrorAction SilentlyContinue
        Remove-Item $zip -Force -ErrorAction SilentlyContinue
    }
}
foreach ($name in @('libxess_fg.dll', 'libxell.dll')) {
    $got = Get-Item -LiteralPath (Join-Path $bin $name) -ErrorAction SilentlyContinue
    if (-not $got -or $got.Length -lt 100KB) { throw "$name did not arrive intact." }
    Write-Output ("  {0,-16} {1:N1} MB" -f $name, ($got.Length / 1MB))
}
Write-Output "  in $bin (licence: LICENSE.txt beside them)"
Ok 'Done'
