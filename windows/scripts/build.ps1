<#
.SYNOPSIS
Checks the build tools, builds Presswrite, and downloads the speech model if it's missing.

.DESCRIPTION
The finished app goes in the "app" folder: presswrite.exe, presswrite-transcribe.exe
and models\. That folder is self-contained, so you can move it anywhere.

.EXAMPLE
.\scripts\build.ps1
GPU build through Vulkan. Works with NVIDIA, AMD and Intel graphics.

.EXAMPLE
.\scripts\build.ps1 -Cpu
Builds without GPU support. Doesn't need the Vulkan SDK.
#>
param([switch] $Cpu)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$missing = @()

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = if (Test-Path $vswhere) {
    & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
}
if (-not $vs) {
    $missing += 'C++ build tools: in the Visual Studio Installer, add "Desktop development with C++"'
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    $missing += 'Rust:        winget install Rustlang.Rustup'
}
if (-not (Get-Command cmake -ErrorAction SilentlyContinue)) {
    $missing += 'CMake:       winget install Kitware.CMake'
}
# bindgen reads whisper.cpp's C header with libclang. These are the places it looks.
$libclang = @($env:LIBCLANG_PATH, "$env:ProgramFiles\LLVM\bin")
if ($vs) { $libclang += "$vs\VC\Tools\Llvm\x64\bin" }
if (-not ($libclang | Where-Object { $_ -and (Test-Path (Join-Path $_ 'libclang.dll')) })) {
    $missing += 'LLVM:        winget install LLVM.LLVM'
}
if (-not $Cpu -and -not ($env:VULKAN_SDK -and (Test-Path $env:VULKAN_SDK))) {
    $missing += 'Vulkan SDK:  winget install KhronosGroup.VulkanSDK   (or build with -Cpu)'
}
if ($missing) {
    Write-Host 'Install these, then open a new terminal and run this again:'
    $missing | ForEach-Object { Write-Host "  $_" }
    exit 1
}

# whisper.cpp's GPU build nests folders so deeply that the usual target
# folder inside the repository goes past Windows' 260-character path limit.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = "$env:SystemDrive\pw-build" }
Write-Host "Building in $env:CARGO_TARGET_DIR"

$features = if ($Cpu) { @() } else { @('--features', 'vulkan') }
Push-Location $root
try {
    # Installs the Rust version in rust-toolchain.toml if it's missing.
    rustup toolchain install
    if ($LASTEXITCODE -ne 0) { throw 'rustup toolchain install failed. The error is above.' }
    # The first build compiles whisper.cpp (and its GPU shaders) and takes a few minutes.
    cargo build --release @features
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed. The error is above.' }
} finally {
    Pop-Location
}

$app = Join-Path $root 'app'
New-Item -ItemType Directory -Force $app | Out-Null
foreach ($exe in 'presswrite.exe', 'presswrite-transcribe.exe') {
    try {
        Copy-Item -Force (Join-Path $env:CARGO_TARGET_DIR "release\$exe") $app
    } catch {
        throw "Couldn't replace $exe in $app. Quit Presswrite from its tray menu, then run this again."
    }
}
# ONNX Runtime, which runs Parakeet, is linked into the exes but needs DirectML.dll beside them.
foreach ($dll in Get-ChildItem (Join-Path $env:CARGO_TARGET_DIR 'release\*.dll')) {
    try {
        Copy-Item -Force $dll.FullName $app
    } catch {
        throw "Couldn't replace $($dll.Name) in $app. Quit Presswrite from its tray menu, then run this again."
    }
}
# Symbols, so a crash in the log names the functions involved.
foreach ($pdb in 'presswrite.pdb', 'presswrite_transcribe.pdb') {
    $path = Join-Path $env:CARGO_TARGET_DIR "release\$pdb"
    if (Test-Path $path) { Copy-Item -Force $path $app }
}

# The natural cleanup helper: the Mac's CleanupHelper.cpp with llama.cpp.
& (Join-Path $PSScriptRoot 'build-cleanup.ps1') -App $app

& (Join-Path $PSScriptRoot 'get-model.ps1')

Write-Host ''
Write-Host "Presswrite is ready in $app"
Write-Host 'Run presswrite.exe, then hold Ctrl+Shift+Space and talk.'
