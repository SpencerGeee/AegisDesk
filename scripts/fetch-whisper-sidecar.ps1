# Downloads the official whisper.cpp Windows whisper-server binary (+ DLLs) as the Tauri sidecar,
# the GGUF/ggml speech model and the Silero VAD ONNX model into %APPDATA%\AegisDesk\models.
# Usage: powershell -ExecutionPolicy Bypass -File scripts\fetch-whisper-sidecar.ps1 [-Model base.en-q5_1] [-Variant x64|blas-x64]
param(
  [ValidateSet("tiny.en-q5_1", "base.en-q5_1", "small.en-q5_1")] [string]$Model = "base.en-q5_1",
  [string]$Variant = "x64"
)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$root = Split-Path -Parent $PSScriptRoot
$bin = Join-Path $root "src-tauri\binaries"
$models = Join-Path $env:APPDATA "AegisDesk\models"
New-Item -ItemType Directory -Force $bin, $models | Out-Null

function Get-WithRetry($Url, $Out) {
  for ($i = 1; $i -le 5; $i++) {
    try { Invoke-WebRequest -Uri $Url -OutFile $Out -UseBasicParsing; return }
    catch { Write-Host "retry $i for $Url : $($_.Exception.Message)"; Start-Sleep -Seconds (2 * $i) }
  }
  throw "download failed: $Url"
}

$target = Join-Path $bin "whisper-server-x86_64-pc-windows-msvc.exe"
if (-not (Test-Path $target)) {
  $tmp = Join-Path $env:TEMP "aegis-whisper"
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
  New-Item -ItemType Directory -Force $tmp | Out-Null
  $zip = Join-Path $tmp "whisper.zip"
  # Not every release ships Windows binaries: take the newest one that has the asset.
  $asset = "whisper-bin-$Variant.zip"
  $rels = Invoke-RestMethod "https://api.github.com/repos/ggml-org/whisper.cpp/releases?per_page=20" -Headers @{ "User-Agent" = "aegisdesk-setup" }
  $url = $rels | ForEach-Object { $_.assets } | Where-Object { $_.name -eq $asset } | Select-Object -First 1 -ExpandProperty browser_download_url
  if (-not $url) { throw "no release with $asset found" }
  Write-Host "fetching $url"
  Get-WithRetry $url $zip
  Expand-Archive $zip -DestinationPath $tmp -Force
  $server = Get-ChildItem $tmp -Recurse -Filter "whisper-server.exe" | Select-Object -First 1
  if (-not $server) { throw "whisper-server.exe not found in release zip" }
  Copy-Item $server.FullName $target -Force
  Get-ChildItem $server.DirectoryName -Filter "*.dll" | ForEach-Object { Copy-Item $_.FullName (Join-Path $bin $_.Name) -Force }
  Write-Host "sidecar -> $target"
}

$ggml = Join-Path $models "ggml-$Model.bin"
if (-not (Test-Path $ggml)) {
  Get-WithRetry "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-$Model.bin" $ggml
  Write-Host "model -> $ggml"
}

$silero = Join-Path $models "silero_vad.onnx"
if (-not (Test-Path $silero)) {
  Get-WithRetry "https://github.com/snakers4/silero-vad/raw/master/src/silero_vad/data/silero_vad.onnx" $silero
  Write-Host "vad -> $silero"
}
Write-Host "done."
