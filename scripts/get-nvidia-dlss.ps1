# Fetches NVIDIA's DLSS Super Resolution and Ray Reconstruction models
# (nvngx_dlss.dll, nvngx_dlssd.dll) from NVIDIA's own DLSS repository into
# bin\dlss beside larp.exe, where the renderer looks for them. They are
# NVIDIA's, under NVIDIA's licences (saved beside them: read them); this
# package does not and may not carry them, so each person gets them from
# NVIDIA directly. Without them the game still runs, on the title's own
# upscaler. Each file is checked against its pinned SHA-256, and the DLLs
# against NVIDIA's signature, before anything is kept.
param(
    # Another folder for them than bin\dlss beside larp.exe.
    [string]$To = ''
)
. (Join-Path $PSScriptRoot 'say.ps1')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest's progress bar makes it many times slower
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$dir = if ($To) { $To } else { Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\bin')).Path 'dlss' }
$rel = 'https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689'

# Name, pinned SHA-256, where it comes from. The DLLs are signed; the licence is not.
$files = @(
    @{ Name = 'nvngx_dlss.dll'; Sha256 = 'D00B5B0AB29C3CA101B70C3A5ECB3A01B7EF33766A3383A28A18623083E6123E'; Url = "$rel/lib/Windows_x86_64/rel/nvngx_dlss.dll" },
    @{ Name = 'nvngx_dlssd.dll'; Sha256 = 'b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee'; Url = "$rel/lib/Windows_x86_64/rel/nvngx_dlssd.dll" },
    @{ Name = 'LICENSE.txt'; Sha256 = 'D4216E39EBEF5F9B50A6712EBB37BEEB5379862A67733A9999C651F21592AAF0'; Url = "$rel/LICENSE.txt" }
)

function Test-Kept([string]$Path, [string]$Sha256) {
    (Test-Path -LiteralPath $Path) -and ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ieq $Sha256)
}
function Test-NvidiaSigned([string]$Path) {
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    $sig.Status -eq 'Valid' -and $sig.SignerCertificate.Subject -match '^CN=NVIDIA Corporation(,|$)'
}

Write-Output 'NVIDIA DLSS (Super Resolution and Ray Reconstruction), from github.com/NVIDIA/DLSS:'
New-Item -ItemType Directory -Force $dir | Out-Null
foreach ($file in $files) {
    $target = Join-Path $dir $file.Name
    $isDll = $file.Name -like '*.dll'
    if ((Test-Kept $target $file.Sha256) -and (-not $isDll -or (Test-NvidiaSigned $target))) {
        Write-Output "  $($file.Name) is already there and verified"
        continue
    }
    $part = "$target.part"
    try {
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            & curl.exe --location --fail --silent --show-error --progress-bar --output $part $file.Url
            if ($LASTEXITCODE -ne 0) { throw "could not get $($file.Url)" }
        } else {
            Invoke-WebRequest -Uri $file.Url -OutFile $part -UseBasicParsing -ErrorAction Stop
        }
        $hash = (Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash
        if ($hash -ine $file.Sha256) { throw "$($file.Name) is not the pinned file (SHA-256 $hash); not kept" }
        if ($isDll -and -not (Test-NvidiaSigned $part)) { throw "$($file.Name) is not validly signed by NVIDIA; not kept" }
        Move-Item $part $target -Force
        Write-Output ('  {0}  {1:N1} MB' -f $file.Name, ((Get-Item $target).Length / 1MB))
    } finally {
        Remove-Item $part -Force -ErrorAction SilentlyContinue
    }
}
Write-Output "  in $dir (licence: LICENSE.txt beside them)"
Ok 'Done'
