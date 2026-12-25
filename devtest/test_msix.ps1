# Installs the Store package on a throwaway Windows machine (CI), runs it with
# mockmatch.ps1 as the game, and checks what a package can break. It trusts a
# test certificate and writes to AppData, so it only runs in CI.
#
# usage: test_msix.ps1 <package.msix> <folder for logs and screenshots>
param([Parameter(Mandatory)][string]$Msix, [Parameter(Mandatory)][string]$Out)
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

# PowerShell 7 can't load Windows' package commands itself.
Import-Module Appx -UseWindowsPowerShell -WarningAction SilentlyContinue

try { Set-DisplayResolution -Width 1920 -Height 1080 -Force } catch { Write-Host "resolution: $_" }

# --- sign and install
$bin = (Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" | Select-Object -Last 1).FullName
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($Msix)
$r = New-Object IO.StreamReader ($zip.GetEntry("AppxManifest.xml").Open())
$id = ([xml]$r.ReadToEnd()).Package.Identity; $r.Dispose(); $zip.Dispose()
$signed = "$Out\signed.msix"
Copy-Item $Msix $signed
$cert = New-SelfSignedCertificate -Type Custom -Subject $id.Publisher -KeyUsage DigitalSignature -FriendlyName test `
    -CertStoreLocation Cert:\CurrentUser\My -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
Export-Certificate -Cert $cert -FilePath "$env:RUNNER_TEMP\test.cer" | Out-Null
Import-Certificate "$env:RUNNER_TEMP\test.cer" -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
& $bin sign /fd SHA256 /sha1 $cert.Thumbprint $signed | Out-Null
if ($LASTEXITCODE) { throw "signtool failed" }

# Finals Replay's settings, for the app to pick up: the mock game, a folder on
# its own, and an engine that works without a graphics card.
$rec = "$env:RUNNER_TEMP\recordings"
$old = New-Item -ItemType Directory -Force "$env:APPDATA\FinalsReplay"
@{ player_name = "Ranger"; quality = "low"; record_audio = $false; record_mic = $false; mic_device = ""; recordings_dir = $rec
   storage_cap_gb = 5; game_process = "powershell.exe"; diagnostics = $false; chunk_seconds = 30; close_to_tray = $true
   capture_engine = "standard"; engine_default = 1; start_with_windows = $true; setup_done = $true } |
    ConvertTo-Json | Set-Content "$old\settings.json"

Add-AppxPackage $signed
$pkg = Get-AppxPackage $id.Name
Check "installs" ($null -ne $pkg) $pkg.PackageFullName
$private = "$env:LOCALAPPDATA\Packages\$($pkg.PackageFamilyName)\LocalCache\Roaming\VSHUB Clips"
$log = "$private\logs\app.log"
$aumid = "shell:AppsFolder\$($pkg.PackageFamilyName)!App"

# --- run
Start-Process explorer.exe $aumid
Check "starts" (Wait 30 { Get-Process vshub-clips -ErrorAction Ignore })
Check "knows it runs from the package" (Wait 15 { (Test-Path $log) -and (Select-String -Quiet "from the Store package" $log) })
Start-Sleep 12
Screenshot "started"
$p = Get-Process vshub-clips
Check "opens its window" ($p.MainWindowHandle -ne 0) $p.MainWindowTitle
Check "loads the page (WebView2)" ($null -ne (Get-Process msedgewebview2 -ErrorAction Ignore))
Check "settings are in the package's private folder" (Test-Path "$private\settings.json")
Check "settings are not in AppData itself" (-not (Test-Path "$env:APPDATA\VSHUB Clips\settings.json"))
$own = Get-Content "$private\settings.json" -Raw -ErrorAction Ignore
Check "Finals Replay's settings carried over" ($own -match "Ranger")
$run = (Get-ItemProperty "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -ErrorAction Ignore)."VSHUB Clips"
Check "no Run entry" ($null -eq $run)
$task = "HKCU:\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\$($pkg.PackageFamilyName)\VshubClipsStartup"
$state = (Get-ItemProperty $task -ErrorAction Ignore).State
Check "start with Windows is on" ($state -eq 2) "state $state"

# --- a second launch brings the same app back, no second one
Start-Process explorer.exe $aumid
Start-Sleep 5
Check "runs only once" (@(Get-Process vshub-clips).Count -eq 1)

# --- record the mock match
$mock = Start-Process -PassThru powershell.exe "-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File `"$PSScriptRoot\mockmatch.ps1`""
Start-Sleep 25
Screenshot "recording"
$got = Wait 100 { Get-ChildItem "$rec\chunks\*.mp4" -ErrorAction Ignore | Where-Object Length -gt 100kb }
Check "records video into the recordings folder" $got ((Get-ChildItem "$rec\chunks" -ErrorAction Ignore | ForEach-Object { "$($_.Name) $($_.Length)" }) -join ", ")

# --- uninstall
Get-Process vshub-clips -ErrorAction Ignore | Stop-Process -Force
Stop-Process $mock -Force -ErrorAction Ignore
Start-Sleep 3
Copy-Item $log "$Out\app.log" -ErrorAction Ignore
Write-Host "----- app.log"
Get-Content $log -ErrorAction Ignore
Write-Host "-----"
Remove-AppxPackage $pkg.PackageFullName
Check "uninstalls" ($null -eq (Get-AppxPackage $id.Name))
Check "leaves no settings behind" (-not (Test-Path $private))
Check "keeps the recordings" (Test-Path $rec)

if ($failed) { throw "failed: $($failed -join '; ')" }
