<#
.SYNOPSIS
Builds the natural cleanup helper into app\cleanup.

.DESCRIPTION
Compiles the Mac app's Sources\CleanupHelper.cpp against the llama.cpp b12110
release for Windows (CPU), and copies it there with the release's DLLs. The
release has no import libraries, so this makes them for the functions the
helper calls. Needs the Visual Studio C++ build tools; build.ps1 runs it.
#>
param([string] $App = (Join-Path (Split-Path $PSScriptRoot -Parent) 'app'))

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$source = Join-Path (Split-Path $root -Parent) 'Sources\CleanupHelper.cpp'
$build = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { "$env:SystemDrive\pw-build" }
$work = Join-Path $build 'cleanup-b12110'
New-Item -ItemType Directory -Force "$work\include" | Out-Null

function Get-Pinned([string] $url, [string] $path, [string] $sha256) {
    if ((Test-Path $path) -and (Get-FileHash $path -Algorithm SHA256).Hash -eq $sha256) { return }
    curl.exe --fail --location --silent --show-error --output $path $url
    if ($LASTEXITCODE -ne 0) { throw "Couldn't download $url" }
    if ((Get-FileHash $path -Algorithm SHA256).Hash -ne $sha256) {
        Remove-Item $path
        throw "$url didn't match its checksum"
    }
}

$zip = Join-Path $work 'llama-b12110-bin-win-cpu-x64.zip'
Get-Pinned 'https://github.com/ggml-org/llama.cpp/releases/download/b12110/llama-b12110-bin-win-cpu-x64.zip' $zip '98901e327c252875accaf2d1bf364e10e868843b0b63468baad1aa945cdc5da2'
if (-not (Test-Path "$work\bin\llama.dll")) { Expand-Archive -Force $zip "$work\bin" }

# The same headers, at the same checksums, as the Mac build (scripts/build.sh).
$headers = @{
    'include/llama.h'            = 'f07ffbabd3fbe9ef21d97b4d4ce8328d9c2a123ccbf5266f04a3146d70ce4f91'
    'ggml/include/ggml-alloc.h'   = 'd114067f9099c4a0e2bbc0625c676d4894d9cf0ea27168ee072c7de0e71bb51d'
    'ggml/include/ggml-backend.h' = '34464da4b46314c710cd634626578c6f2a6811431d41eddaf5e8aa77082fea2a'
    'ggml/include/ggml-cpu.h'     = '316279e004cdeb8e6ef78599acb602bf79a8abdf897fed9fd1914808c1518c6e'
    'ggml/include/ggml-opt.h'     = '3586de1bc8a934b5c72339e2b6937b0641e8f149b512231e666f67de0736eea2'
    'ggml/include/ggml.h'         = '1aef7a5f465b1c19de305dd6f9a0c303f88e485133a94b9a0ee1cce6345c9101'
    'ggml/include/gguf.h'         = 'e56714aab702e5ce62ee587a409643c08f7e93e8fbb77f48ef7cc85075f96fa4'
}
foreach ($header in $headers.Keys) {
    Get-Pinned "https://raw.githubusercontent.com/ggml-org/llama.cpp/b12110/$header" (Join-Path "$work\include" (Split-Path $header -Leaf)) $headers[$header]
}

# Import libraries for exactly what CleanupHelper.cpp calls. A function added
# there without being listed here fails to link, by name.
@'
LIBRARY llama
EXPORTS
    llama_backend_init
    llama_batch_get_one
    llama_context_default_params
    llama_decode
    llama_free
    llama_get_memory
    llama_init_from_model
    llama_memory_clear
    llama_model_default_params
    llama_model_free
    llama_model_get_vocab
    llama_model_load_from_file
    llama_n_ctx
    llama_sampler_free
    llama_sampler_init_greedy
    llama_sampler_sample
    llama_synchronize
    llama_token_to_piece
    llama_tokenize
    llama_vocab_is_eog
'@ | Set-Content -Encoding ascii "$work\llama.def"
@'
LIBRARY ggml
EXPORTS
    ggml_backend_load_all
'@ | Set-Content -Encoding ascii "$work\ggml.def"

$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
if (-not (Test-Path $vcvars)) { throw 'The Visual Studio C++ build tools are needed to build the cleanup helper.' }
$commands = @(
    "call `"$vcvars`" >nul",
    'lib /nologo /machine:x64 /def:llama.def /out:llama.lib',
    'lib /nologo /machine:x64 /def:ggml.def /out:ggml.lib',
    "cl /nologo /O2 /std:c++17 /EHsc /W3 /I include `"$source`" llama.lib ggml.lib /Fe:presswrite-cleanup.exe"
) -join ' && '
Push-Location $work
try {
    cmd /c $commands
    if ($LASTEXITCODE -ne 0) { throw 'Building the cleanup helper failed. The error is above.' }
} finally {
    Pop-Location
}

$destination = Join-Path $App 'cleanup'
New-Item -ItemType Directory -Force $destination | Out-Null
Copy-Item -Force "$work\presswrite-cleanup.exe" $destination
foreach ($pattern in 'llama.dll', 'ggml.dll', 'ggml-base.dll', 'ggml-cpu-*.dll', 'libomp.dll', 'LICENSE-LLVM-OpenMP') {
    Copy-Item -Force "$work\bin\$pattern" $destination
}
# The DLLs need the Visual C++ runtime. Ship it beside them, as Microsoft
# allows, so the helper doesn't depend on it being installed.
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT" -Directory | Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw "Couldn't find the Visual C++ runtime in $vs\VC\Redist" }
foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
    Copy-Item -Force (Join-Path $crt.FullName $dll) $destination
}
Write-Host "Built the natural cleanup helper in $destination"
