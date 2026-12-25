# Packs the built app for the Microsoft Store: an unsigned .msix, which the
# Store signs. Build the app first: `npx @tauri-apps/cli@^2 build --no-bundle`
# in app/. Needs the Windows SDK.
#
# The identity values are placeholders until the app has a Store account. The
# real ones are in Partner Center under Product management > Product identity,
# and have to match exactly.
param(
    [string]$IdentityName = "VSHUBClips.Placeholder",
    [string]$Publisher = "CN=VSHUB Clips Test",
    [string]$PublisherDisplayName = "Versus Hub",
    # Four numbers. The Store wants the first above 0 and the last to be 0.
    [string]$Version,
    [string]$Exe = "$PSScriptRoot\..\app\target\release\vshub-clips.exe",
    [string]$Out = "$PSScriptRoot\out"
)
$ErrorActionPreference = "Stop"

if (-not $Version) {
    $v = (Get-Content "$PSScriptRoot\..\app\tauri.conf.json" -Raw | ConvertFrom-Json).version
    $Version = ($v -replace "-.*") + ".0"
}
if ($Version -notmatch '^\d+\.\d+\.\d+\.0$') { throw "version $Version isn't like 1.2.3.0" }
if ($Version.StartsWith("0.")) { Write-Warning "The Store doesn't take versions that start with 0: this package is only for testing." }

$sdk = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
    Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1
if (-not $sdk) { throw "no Windows SDK found" }

if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
$layout = (New-Item -ItemType Directory "$Out\layout").FullName
Copy-Item $Exe "$layout\vshub-clips.exe"
Copy-Item "$PSScriptRoot\Assets" $layout -Recurse
Copy-Item "$PSScriptRoot\..\LICENSE" "$layout\LICENSE.txt"

$xml = Get-Content "$PSScriptRoot\Package.appxmanifest" -Raw
foreach ($name in "IdentityName", "Publisher", "PublisherDisplayName", "Version") {
    $xml = $xml.Replace("{$name}", [Security.SecurityElement]::Escape((Get-Variable $name -ValueOnly)))
}
[IO.File]::WriteAllText("$layout\AppxManifest.xml", $xml)

# The index that lets Windows pick an icon by size and theme.
$pri = "$Out\priconfig.xml"
& "$($sdk.DirectoryName)\makepri.exe" createconfig /cf $pri /dq en-US /o | Out-Null
if ($LASTEXITCODE) { throw "makepri createconfig failed" }
& "$($sdk.DirectoryName)\makepri.exe" new /pr $layout /cf $pri /mn "$layout\AppxManifest.xml" /of "$layout\resources.pri" /o | Out-Null
if ($LASTEXITCODE) { throw "makepri new failed" }

$msix = "$Out\VSHUB-Clips_${Version}_x64.msix"
& $sdk.FullName pack /d $layout /p $msix /o | Out-Null
if ($LASTEXITCODE) { throw "makeappx failed" }
(Get-Item $msix).FullName
