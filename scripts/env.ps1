$ErrorActionPreference = "Stop"

function Resolve-Newest($pattern) {
    $found = Get-ChildItem $pattern -Directory -ErrorAction SilentlyContinue | Sort-Object Name | Select-Object -Last 1
    if (-not $found) { throw "Not found: $pattern" }
    $found.FullName
}

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$msvc = Resolve-Newest "$vs\VC\Tools\MSVC\*"
$sdk = Resolve-Newest "${env:ProgramFiles(x86)}\Windows Kits\10\Include\10.*"
$clang = Resolve-Newest "$env:ProgramFiles\LLVM\lib\clang\*"

$env:LIBCLANG_PATH = "$env:ProgramFiles\LLVM\bin"
$env:PATH = "$env:ProgramFiles\CMake\bin;$env:PATH"
$env:BINDGEN_EXTRA_CLANG_ARGS = @("$clang\include", "$msvc\include", "$sdk\ucrt", "$sdk\um", "$sdk\shared" |
    ForEach-Object { "-I`"$($_ -replace '\\', '/')`"" }) -join " "
$env:CMAKE_GENERATOR = "Visual Studio 17 2022"
