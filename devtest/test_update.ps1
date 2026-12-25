# Updates an installed version with a newer installer on a throwaway Windows
# machine (CI), the way a player does it: a double click, with the app open.
# Then checks that nothing asked about uninstalling and nothing was lost. It
# installs programs and writes to AppData, so it only runs in CI.
#
# usage: test_update.ps1 <old setup.exe> <new setup.exe> <folder for screenshots>
param([Parameter(Mandatory)][string]$Old, [Parameter(Mandatory)][string]$New, [Parameter(Mandatory)][string]$Out)
$ErrorActionPreference = "Stop"
if (-not $env:CI) { throw "This changes the machine it runs on: only for CI." }
$Out = (New-Item -ItemType Directory -Force $Out).FullName
$failed = @()
function Check([string]$what, [bool]$ok, [string]$detail = "") {
    Write-Host ("{0}  {1}  {2}" -f $(if ($ok) { "ok  " } else { "FAIL" }), $what, $detail)
    if (-not $ok) { $script:failed += $what }
}
function Screenshot([string]$name) {
    Add-Type -AssemblyName System.Windows.Forms, System.Drawing
    $b = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $bmp = New-Object Drawing.Bitmap $b.Width, $b.Height
    [Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
    $bmp.Save("$Out\$name.png")
}
# Waits up to $s seconds for something to be true.
function Wait([int]$s, [scriptblock]$until) {
    for ($i = 0; $i -lt $s; $i++) { if (& $until) { return $true }; Start-Sleep 1 }
    [bool](& $until)
}

# Every window of a process with all the text in it, and a way to press a button.
Add-Type @"
using System; using System.Text; using System.Collections.Generic; using System.Runtime.InteropServices;
public static class Win {
  delegate bool Each(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumWindows(Each f, IntPtr l);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr p, Each f, IntPtr l);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern IntPtr SendMessageTimeoutW(IntPtr h, uint m, IntPtr w, StringBuilder l, uint f, uint t, out IntPtr r);
  [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
  static string Text(IntPtr h) { var s = new StringBuilder(2000); IntPtr r; SendMessageTimeoutW(h, 0x0D, (IntPtr)2000, s, 2, 500, out r); return s.ToString(); }
  public static List<string> Texts(uint pid) {
    var all = new List<string>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) { all.Add(Text(h)); EnumChildWindows(h, (c, m) => { if (IsWindowVisible(c)) all.Add(Text(c)); return true; }, IntPtr.Zero); } return true; }, IntPtr.Zero);
    return all;
  }
  public static bool Press(uint pid, string button) {
    bool hit = false;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p); if (p == pid && IsWindowVisible(h)) EnumChildWindows(h, (c, m) => { if (!hit && Text(c).Replace("&", "") == button) { hit = true; PostMessageW(c, 0xF5, IntPtr.Zero, IntPtr.Zero); } return true; }, IntPtr.Zero); return true; }, IntPtr.Zero);
    return hit;
  }
}
"@

$dir = "$env:LOCALAPPDATA\VSHUB Clips"
$exe = "$dir\vshub-clips.exe"
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\VSHUB Clips"
$run = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
$conf = "$env:APPDATA\VSHUB Clips"
$rec = "$env:RUNNER_TEMP\recordings"
$links = "$([Environment]::GetFolderPath('Desktop'))\VSHUB Clips.lnk", "$([Environment]::GetFolderPath('Programs'))\VSHUB Clips.lnk"
$newVersion = (Get-Item $New).VersionInfo.ProductVersion.Trim()
$name = [IO.Path]::GetFileNameWithoutExtension($New)

# WebView2's debugging port, to put data in the app and read it back. Set as a
# policy, because an app started as administrator, as in CI, ignores the
# environment variable.
$policy = "HKLM:\Software\Policies\Microsoft\Edge\WebView2\AdditionalBrowserArguments"
New-Item -Force $policy | Out-Null
Set-ItemProperty $policy "vshub-clips.exe" "--remote-debugging-port=9222"
# Every real Windows has this key; the CI machine starts without it.
if (-not (Test-Path $run)) { New-Item -Force $run | Out-Null }

function StartApp { Start-Process $exe }
function StopApp { Get-Process vshub-clips -ErrorAction Ignore | Stop-Process -Force; Start-Sleep 4 }
# Double-clicks an installer, presses OK on what it asks, and returns every text it showed.
function RunSetup([string]$shot) {
    $seen = [Collections.Generic.HashSet[string]]::new(); $script:uninstalled = $false
    Start-Process $New
    $quiet = 0; $shots = 0
    for ($i = 0; $i -lt 480 -and $quiet -lt 12; $i++) {
        $ps = @(Get-Process $name -ErrorAction Ignore)
        if (Get-Process | Where-Object { $_.Name -match '^(uninstall|Un_|Un)$|^Un_[A-Z]' }) { $script:uninstalled = $true }
        $quiet = if ($ps) { 0 } else { $quiet + 1 }
        foreach ($p in $ps) {
            $texts = [Win]::Texts($p.Id) | Where-Object { $_ }
            $fresh = @($texts | Where-Object { $seen.Add($_) })
            if ($fresh -and $shots -lt 8) { $shots++; Screenshot "$shot-$shots" }
            if ($texts -match "stay as they are|nothing was changed") { Start-Sleep -Milliseconds 300; [void][Win]::Press($p.Id, "OK") }
        }
        Start-Sleep -Milliseconds 250
    }
    if ($quiet -lt 12) { $script:failed += "$shot never finished"; Get-Process $name -ErrorAction Ignore | Stop-Process -Force }
    Write-Host "--- $shot showed:"; $seen | ForEach-Object { Write-Host "    $($_ -replace '\s+', ' ')" }
    $seen
}

# --- the old version, with a player's data in it
New-Item -ItemType Directory -Force $conf, "$rec\clips" | Out-Null
Set-Content "$rec\clips\kept.mp4" "not really a clip"
@{ player_name = "Ranger"; quality = "low"; record_audio = $false; record_mic = $false; mic_device = ""; recordings_dir = $rec
   storage_cap_gb = 37; game_process = "nothing.exe"; diagnostics = $false; chunk_seconds = 30; close_to_tray = $true
   capture_engine = "standard"; engine_default = 1; start_with_windows = $true; setup_done = $true } |
    ConvertTo-Json | Set-Content "$conf\settings.json"
Start-Process -Wait $Old "/S"
$oldVersion = (Get-ItemProperty $key).DisplayVersion
Check "the old version is installed" ((Test-Path $exe) -and $oldVersion -ne $newVersion) $oldVersion
StartApp
node "$PSScriptRoot\test_update.mjs" put
Check "data stored in the old version" ($LASTEXITCODE -eq 0)
if ($LASTEXITCODE) {
    Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Select-Object -First 1 | ForEach-Object { Write-Host $_.CommandLine }
    Get-Content "$conf\logs\app.log" -Tail 20 -ErrorAction Ignore
}
Start-Sleep 12 # WebView2 writes to disk a little later
Screenshot "old"
Check "the app is open" ($null -ne (Get-Process vshub-clips -ErrorAction Ignore))
Check "starts with Windows" ((Get-ItemProperty $run)."VSHUB Clips" -match "vshub-clips")
$made = $links | ForEach-Object { (Get-Item $_).CreationTimeUtc }
$settings = Get-Content "$conf\settings.json" -Raw | ConvertFrom-Json

# --- the update
$began = Get-Date
$texts = RunSetup "update"
Check "asks to update from the old version" ([bool]($texts -match "from $([regex]::Escape($oldVersion)) to $([regex]::Escape($newVersion))"))
Check "never mentions uninstalling" (-not ($texts -match "ninstall"))
Check "never runs an uninstaller" (-not $uninstalled)
Check "the new version is installed" ((Get-ItemProperty $key).DisplayVersion -eq $newVersion -and (Get-Item $exe).VersionInfo.ProductVersion.Trim() -eq $newVersion) (Get-Item $exe).VersionInfo.ProductVersion
Check "opens the app again" (Wait 20 { Get-Process vshub-clips -ErrorAction Ignore | Where-Object StartTime -gt $began })
Start-Sleep 6
Screenshot "updated"
Check "shortcuts are untouched" (-not (Compare-Object $made ($links | ForEach-Object { (Get-Item $_ -ErrorAction Ignore).CreationTimeUtc })))
Check "still starts with Windows" ((Get-ItemProperty $run)."VSHUB Clips" -match "vshub-clips")
$after = Get-Content "$conf\settings.json" -Raw | ConvertFrom-Json
$changed = @($settings.PSObject.Properties | Where-Object { "$($after.($_.Name))" -ne "$($_.Value)" } | ForEach-Object Name)
Check "settings are the same" ($after.player_name -eq "Ranger" -and -not $changed) "$changed"
Check "clips are still there" (Test-Path "$rec\clips\kept.mp4")
StopApp; StartApp
node "$PSScriptRoot\test_update.mjs" check
Check "color, reel, editor and layouts are still there" ($LASTEXITCODE -eq 0)

# --- the same installer once more, and an installer older than what's installed
$texts = RunSetup "again"
Check "installs the same version again in place" ([bool]($texts -match "already installed") -and -not ($texts -match "ninstall") -and -not $uninstalled)
StopApp
Set-ItemProperty $key DisplayVersion "99.0.0"
$stamp = (Get-Item $exe).LastWriteTimeUtc
$texts = RunSetup "older"
Check "an older installer changes nothing" ([bool]($texts -match "nothing was changed") -and (Get-ItemProperty $key).DisplayVersion -eq "99.0.0" -and (Get-Item $exe).LastWriteTimeUtc -eq $stamp)
Set-ItemProperty $key DisplayVersion $newVersion
StartApp
node "$PSScriptRoot\test_update.mjs" check
Check "the data is still there after both" ($LASTEXITCODE -eq 0)

# --- uninstalling on purpose keeps the data unless asked
StopApp
Start-Process -Wait "$dir\uninstall.exe" "/S"
Check "uninstalls" (Wait 20 { -not (Test-Path $exe) })
Check "uninstalling keeps the data" ((Test-Path "$env:LOCALAPPDATA\io.vshub.clips\EBWebView") -and (Test-Path "$conf\settings.json") -and (Test-Path "$rec\clips\kept.mp4"))

if ($failed) { throw "failed: $($failed -join '; ')" }
