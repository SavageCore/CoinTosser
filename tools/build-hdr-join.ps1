# Regenerates the runtime join body from the standalone pixel shader probe.
# Ported from LarpSandwich_Native 165078c (tools/build-hdr-join.ps1), itself self-locating;
# adapted only in how dxc is found and treated: Sandwich pins dxc 1.10 and requires it on PATH,
# whereas this tree's tools/pack-builder discovers dxc ($DXC, else the newest Windows Kits
# x64 dxc, else PATH) and this machine has only Kits' 1.9. A version other than the pinned one
# is warned about, not refused: the generated header line names the compiler actually used, and
# `emit::join`'s tests are what proves its text is still read whole. The committed
# hdr_join.ll is Sandwich's (made with the pinned dxc); regenerate only to change the join.
# Set DXC to name the compiler directly.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
if ($env:DXC) {
    $dxc = $env:DXC
} else {
    $kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
    $found = Get-ChildItem $kits -Directory -ErrorAction SilentlyContinue |
        ForEach-Object { Join-Path $_.FullName 'x64\dxc.exe' } |
        Where-Object { Test-Path $_ } | Sort-Object
    if ($found) { $dxc = $found[-1] }
    else { $dxc = (Get-Command dxc).Source }
}
$pinned = '1.10(5607-b6a4228f)(1.10.2611.19)'
$version = (& $dxc --version) -join ' '
if ($LASTEXITCODE -ne 0) { throw "DXC did not answer --version: $version" }
$tag = $version.Trim()
if (-not $version.Contains($pinned)) {
    Write-Warning "DXC $pinned pin not met (found $version); the join parser's tests must pass on the output, or keep the committed hdr_join.ll"
}

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("larp-hdr-join-" + [Guid]::NewGuid())
New-Item -ItemType Directory $tmp | Out-Null
Push-Location (Join-Path $root 'shaders/hdr')
try {
    $ir = Join-Path $tmp 'probe.ll'
    & $dxc -T ps_6_0 -E main -HV 2021 -O3 -Gis -Fc $ir -Fo (Join-Path $tmp 'probe.dxil') join_probe.hlsl
    if ($LASTEXITCODE -ne 0) { throw "DXC exited with $LASTEXITCODE" }
    $source = Get-Content $ir
    $resources = $source | Where-Object { $_ -match '^; \S+\s+(cbuffer|sampler|texture|UAV)\s+\S+\s+\S+\s+(CB|S|T|U)\d+' }
    $inside = $false
    $body = foreach ($line in $source) {
        if ($line -match '^define void @main') { $inside = $true }
        if ($inside) {
            $line = ($line -replace '  ; [A-Za-z_0-9]+\(.*$', '' -replace ' *; preds = .*$', '').TrimEnd()
            if ($line) { $line }
        }
        if ($inside -and $line -eq '}') { break }
    }
    if (!$body -or $body -cmatch ' fast ') { throw 'Missing function or unexpected fast-math flags' }
    $lines = @("; dxc $tag | -T ps_6_0 -E main -HV 2021 -O3 -Gis") + $resources + $body
    $out = Join-Path $root 'crates/larp-shader/src/emit/join/hdr_join.ll'
    [IO.File]::WriteAllText($out, (($lines -join [char]10) + [char]10))
}
finally {
    Pop-Location
    Remove-Item -Recurse -Force $tmp
}
