$ErrorActionPreference = "Stop"
$repo = Split-Path $PSScriptRoot
. "$PSScriptRoot\env.ps1"

function Invoke-Step {
    & $args[0] $args[1..($args.Count - 1)]
    if ($LASTEXITCODE) { throw "$($args -join ' ') failed" }
}

Set-Location $repo
$env:CARGO_ENCODED_RUSTFLAGS = @("--remap-path-prefix=$env:USERPROFILE=user", "--remap-path-prefix=$repo=moonrise") -join [char]0x1f
Invoke-Step cargo build --release --locked -p moonrise-executor
New-Item -ItemType Directory -Force app\src-tauri\binaries | Out-Null
Copy-Item target\release\moonrise-executor.exe app\src-tauri\binaries\moonrise-executor-x86_64-pc-windows-msvc.exe
Set-Location app
Invoke-Step npm.cmd ci
$configs = @("--config", "src-tauri/tauri.installer.conf.json")
$key = "$env:USERPROFILE\.tauri\moonrise.key"
$signed = Test-Path $key
if ($signed) {
    $env:TAURI_SIGNING_PRIVATE_KEY = Get-Content $key -Raw
    $env:TAURI_SIGNING_PRIVATE_KEY_PASSWORD = ""
    $configs += "--config", "src-tauri/tauri.updater.conf.json"
}
Invoke-Step npx.cmd tauri build @configs
$version = (Get-Content src-tauri\tauri.conf.json -Raw | ConvertFrom-Json).version
$installer = "$repo\target\release\bundle\nsis\Moonrise_${version}_x64-setup.exe"
if ($signed) {
    $url = "https://github.com/abdulrahman-haroon/Moonrise/releases/download/v$version/$(Split-Path $installer -Leaf)"
    @{
        version   = $version
        platforms = @{ "windows-x86_64" = @{ url = $url; signature = (Get-Content "$installer.sig" -Raw) } }
    } | ConvertTo-Json -Depth 4 | Set-Content "$repo\target\release\bundle\nsis\latest.json"
}
$installer
