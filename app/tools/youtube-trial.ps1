# Tries a real sign-in and upload to YouTube, before any version has it. Asks
# for the Google client id and secret, passes them on for this one run and
# keeps them nowhere. Uploads one video, as private, after you type yes.
#
#   powershell -ExecutionPolicy Bypass -File app\tools\youtube-trial.ps1 [video.mp4]
param([string]$Video = "")
$ErrorActionPreference = "Stop"
# Next to this script when it was handed over by itself, else the build's.
$exe = Join-Path $PSScriptRoot "hud-replay.exe"
if (-not (Test-Path $exe)) { $exe = Join-Path $PSScriptRoot "..\target\release\hud-replay.exe" }
if (-not (Test-Path $exe)) { throw "Build it first: cargo build --release --bin hud-replay" }
try {
    $env:VSHUB_YOUTUBE_CLIENT_ID = (Read-Host "Google client id").Trim()
    $secret = Read-Host "Google client secret (doesn't show)" -AsSecureString
    $env:VSHUB_YOUTUBE_CLIENT_SECRET = [Net.NetworkCredential]::new("", $secret).Password
    if ($Video) { & $exe youtube $Video } else { & $exe youtube }
} finally {
    Remove-Item Env:VSHUB_YOUTUBE_CLIENT_ID, Env:VSHUB_YOUTUBE_CLIENT_SECRET -ErrorAction SilentlyContinue
}
