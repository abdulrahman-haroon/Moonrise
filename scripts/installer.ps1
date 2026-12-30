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
Invoke-Step npx.cmd tauri build --config src-tauri/tauri.installer.conf.json
Get-ChildItem "$repo\target\release\bundle\nsis\*.exe" | ForEach-Object FullName
