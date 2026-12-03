<#
.SYNOPSIS
Checks the build tools, builds Presswrite, and downloads the speech model if it's missing.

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

$features = if ($Cpu) { @() } else { @('--features', 'vulkan') }
Push-Location $root
try {
    # The first build compiles whisper.cpp (and its GPU shaders) and takes a few minutes.
    cargo build --release @features
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed. The error is above.' }
} finally {
    Pop-Location
}

& (Join-Path $PSScriptRoot 'get-model.ps1')

Write-Host ''
Write-Host "Built $root\target\release\presswrite.exe"
Write-Host 'Run it, then hold Ctrl+Shift+Space and talk.'
