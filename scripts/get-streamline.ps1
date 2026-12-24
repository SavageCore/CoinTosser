# Fetches NVIDIA Streamline (the interposer and its DLSS-G, Reflex and PCL
# plugins, with the frame-generation model) from NVIDIA's own Streamline
# SDK release into bin\streamline beside larp.exe, where skodar frame
# generation looks for them. They are NVIDIA's, under NVIDIA's licences
# (saved beside them: read them); this package does not and may not carry
# them, so each person gets them from NVIDIA directly. Without them the
# game still runs, without frame generation. The archive and each DLL are
# checked (SHA-256, and NVIDIA's signature on the DLLs) before anything is
# kept.
param(
    [string]$Tag = 'v2.14.16',
    # Another folder for them than bin\streamline beside larp.exe.
    [string]$To = ''
)
. (Join-Path $PSScriptRoot 'say.ps1')
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
$dir = if ($To) { $To } else { Join-Path (Resolve-Path (Join-Path $PSScriptRoot '..\bin')).Path 'streamline' }
$archive = "https://github.com/NVIDIA-RTX/Streamline/releases/download/$Tag/streamline-sdk-$Tag.zip"
$archiveSha = '32041E51DB0CAB709A271B72A352281B690C2ABBD669A827809401A5DD23956B'

# Name, pinned SHA-256, path inside the archive. The DLLs are signed; the licences are not.
$files = @(
    @{ Name = 'sl.interposer.dll'; Sha256 = 'B1D7395AEBD7B9722841D64DCF7433680020B6A8E421F851C16D5BA0C2182EDF'; Source = 'bin/x64/sl.interposer.dll' },
    @{ Name = 'sl.common.dll'; Sha256 = '38EEA3B4209AFC455636EA372B5933D65FCC13BECEC6C84D101DCFC4D8648F75'; Source = 'bin/x64/sl.common.dll' },
    @{ Name = 'sl.dlss_g.dll'; Sha256 = '3ED9538DF724993BEA8A050195A6A78B9C8C8A566D5B05ADE477AAB3C390E90F'; Source = 'bin/x64/sl.dlss_g.dll' },
    @{ Name = 'sl.reflex.dll'; Sha256 = '443577E869352436FF7EC8F4D9C90418D3E95368436CE219261E0F4F07A38122'; Source = 'bin/x64/sl.reflex.dll' },
    @{ Name = 'sl.pcl.dll'; Sha256 = '5698C38E722318681F215C9FE68E45B9BEDD51378ACC699D8EEE26E961E57770'; Source = 'bin/x64/sl.pcl.dll' },
    @{ Name = 'nvngx_dlssg.dll'; Sha256 = '8D59D49B36410DD6B62FEF2503A5871D347415BD85D943FA0848563A95DD50C7'; Source = 'bin/x64/nvngx_dlssg.dll' },
    @{ Name = 'license.txt'; Sha256 = '7B6F23E7D6F3AD6292F9308D2B42CDC3D82AE4E9B2ABB55F230279D83BEDD43D'; Source = 'license.txt' },
    @{ Name = '3rd-party-licenses.md'; Sha256 = 'CB251639994465F31D2178C16ACEDF1FF4F9CEF1C370A09782ED36D4C86C1DCA'; Source = '3rd-party-licenses.md' },
    @{ Name = 'nvngx_dlss.license.txt'; Sha256 = '3027F23CA5A46DD9CB8183FBD522983A86F64D7DAAC5982912BF9F214671F294'; Source = 'bin/x64/nvngx_dlss.license.txt' },
    @{ Name = 'reflex.license.txt'; Sha256 = 'EBF83C07FB3B2939908C3795D887AFDE3161C89A28BA391724EFC784CE1BDABE'; Source = 'bin/x64/reflex.license.txt' }
)

function Test-Kept([string]$Path, [string]$Sha256) {
    (Test-Path -LiteralPath $Path) -and ((Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ieq $Sha256)
}
function Test-NvidiaSigned([string]$Path) {
    $sig = Get-AuthenticodeSignature -LiteralPath $Path
    $sig.Status -eq 'Valid' -and $sig.SignerCertificate.Subject -match '^CN=NVIDIA Corporation(,|$)'
}
function Test-FileKept($File) {
    $target = Join-Path $dir $File.Name
    (Test-Kept $target $File.Sha256) -and ($File.Name -notlike '*.dll' -or (Test-NvidiaSigned $target))
}

Write-Output "NVIDIA Streamline $Tag, from github.com/NVIDIA-RTX/Streamline:"
$missing = @($files | Where-Object { -not (Test-FileKept $_) })
if (-not $missing) {
    Write-Output "  all there already: $dir"
} else {
    New-Item -ItemType Directory -Force $dir | Out-Null
    $zipPath = Join-Path $dir "streamline-sdk-$Tag.zip.part"
    try {
        if (Get-Command curl.exe -ErrorAction SilentlyContinue) {
            & curl.exe --location --fail --silent --show-error --progress-bar --output $zipPath $archive
            if ($LASTEXITCODE -ne 0) { throw "could not get $archive" }
        } else {
            Invoke-WebRequest -Uri $archive -OutFile $zipPath -UseBasicParsing -ErrorAction Stop
        }
        $hash = (Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash
        if ($hash -ine $archiveSha) { throw "the Streamline archive is not the pinned file (SHA-256 $hash); not kept" }
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = [IO.Compression.ZipFile]::OpenRead($zipPath)
        try {
            foreach ($file in $missing) {
                $entry = $zip.Entries | Where-Object FullName -eq $file.Source | Select-Object -First 1
                if (-not $entry) { throw "the archive has no $($file.Source)" }
                $target = Join-Path $dir $file.Name
                $part = "$target.part"
                [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $part, $true)
                $hash = (Get-FileHash -LiteralPath $part -Algorithm SHA256).Hash
                if ($hash -ine $file.Sha256) { Remove-Item $part -Force; throw "$($file.Name) is not the pinned file (SHA-256 $hash); not kept" }
                if ($file.Name -like '*.dll' -and -not (Test-NvidiaSigned $part)) { Remove-Item $part -Force; throw "$($file.Name) is not validly signed by NVIDIA; not kept" }
                Move-Item $part $target -Force
                Write-Output ('  {0}  {1:N1} MB' -f $file.Name, ((Get-Item $target).Length / 1MB))
            }
        } finally { $zip.Dispose() }
    } finally {
        Remove-Item $zipPath -Force -ErrorAction SilentlyContinue
    }
}
Write-Output "  in $dir (licences beside them)"
Ok 'Done'
