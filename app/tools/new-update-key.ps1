# Makes the key that signs updates, once, on the owner's own PC. The private
# half stays in %USERPROFILE%\.tauri and is copied to the clipboard to paste
# into GitHub; the public half goes into tauri.conf.json, which turns updates on.
#
#   powershell -ExecutionPolicy Bypass -File app\tools\new-update-key.ps1
$ErrorActionPreference = "Stop"
$key = Join-Path $env:USERPROFILE ".tauri\vshub-clips.key"
$conf = Join-Path $PSScriptRoot "..\tauri.conf.json"
# Installed apps only accept updates signed with the key they were built with.
if (Test-Path $key) { throw "There's already a key at $key. A new one would cut off everyone who has the app." }
$text = [IO.File]::ReadAllText($conf)
if (-not $text.Contains('"pubkey": ""')) { throw "tauri.conf.json already has a public key." }

$env:CI = "true" # no password question
npx --yes "@tauri-apps/cli@^2" signer generate -w $key | Out-Null
if ($LASTEXITCODE -ne 0 -or -not (Test-Path "$key.pub")) { throw "The key wasn't made." }
$public = [IO.File]::ReadAllText("$key.pub").Trim()
[IO.File]::WriteAllText($conf, $text.Replace('"pubkey": ""', "`"pubkey`": `"$public`""))
Set-Clipboard ([IO.File]::ReadAllText($key).Trim())
Start-Process "https://github.com/Pescovisck/vshub-clips/settings/secrets/actions/new"

Write-Host @"

The private key is on the clipboard, and GitHub is opening in your browser:
  Name:   TAURI_SIGNING_PRIVATE_KEY
  Secret: paste (Ctrl+V)

Then keep a copy of this file somewhere safe, such as a password manager:
  $key
Without it, nobody who has the app can ever be updated again. Never share it,
not in a chat either.
"@
