param(
    [Parameter(Mandatory=$true)][string]$FfmpegBin,
    [string]$Models,
    [string]$Destination
)
$ErrorActionPreference = 'Stop'
if (!$Models) { $Models = Join-Path $PSScriptRoot '../CartoonLipSync/models' }
$meta = cargo metadata --locked --offline --no-deps --format-version 1 --manifest-path (Join-Path $PSScriptRoot 'Cargo.toml') | ConvertFrom-Json
if ($LASTEXITCODE -or !$meta.packages[0].version) { throw 'Cannot read package version' }
if (!$Destination) {
    $Destination = Join-Path $PSScriptRoot "outputs/local/GlitchBox-$($meta.packages[0].version)-win64"
}
$Models = (Resolve-Path -LiteralPath $Models).Path
$FfmpegBin = (Resolve-Path -LiteralPath $FfmpegBin).Path
$Destination = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($Destination)
if (Test-Path -LiteralPath $Destination) { throw 'Choose a new destination folder' }
$tools = 'ffmpeg.exe','ffprobe.exe'
$modelsToCopy = 'offline.onnx','silero-vad-6.3-sequence.onnx'
foreach ($file in $tools) {
    $bin = Get-Item -LiteralPath (Join-Path $FfmpegBin $file)
    if ($bin.Length -lt 1MB) { throw "Use the actual static binary for $file" }
}
foreach ($file in $modelsToCopy) {
    Get-Item -LiteralPath (Join-Path $Models $file) | Out-Null
}
Push-Location $PSScriptRoot
try {
    cargo build --locked --release --bin studio
    if ($LASTEXITCODE) { throw 'Build failed' }
    $target = New-Item -ItemType Directory -Path $Destination
    $assets = New-Item -ItemType Directory -Path (Join-Path $target.FullName 'models')
    Copy-Item -LiteralPath (Join-Path $meta.target_directory 'release/studio.exe') -Destination (Join-Path $target.FullName 'GlitchBox.exe')
    foreach ($file in $tools) {
        Copy-Item -LiteralPath (Join-Path $FfmpegBin $file) -Destination $target.FullName
    }
    foreach ($file in $modelsToCopy) {
        Copy-Item -LiteralPath (Join-Path $Models $file) -Destination $assets.FullName
    }
    Copy-Item -LiteralPath LICENSE-CartoonLipSync -Destination $target.FullName
    $notice = Join-Path $Models 'LICENSE.silero-vad.txt'
    if (Test-Path -LiteralPath $notice) { Copy-Item -LiteralPath $notice -Destination $assets.FullName }
    Write-Output $target.FullName
} finally {
    Pop-Location
}
