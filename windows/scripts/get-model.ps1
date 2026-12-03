<#
.SYNOPSIS
Downloads a Whisper speech model and checks its SHA-256.

.DESCRIPTION
Presswrite looks for models in a "models" folder next to presswrite.exe.
By default this saves to target\release\models, which is where
"cargo build --release" puts the exe.

.EXAMPLE
.\scripts\get-model.ps1
Downloads ggml-large-v3-turbo-q8_0.bin (874 MB), the default and most accurate.

.EXAMPLE
.\scripts\get-model.ps1 small.en-q8_0
Downloads a smaller model (264 MB) that suits a PC without a GPU.

.EXAMPLE
.\scripts\get-model.ps1 -Destination D:\Presswrite\models
#>
param(
    [ValidateSet('large-v3-turbo-q8_0', 'large-v3-turbo', 'medium.en-q8_0', 'small.en-q8_0', 'base.en-q5_1')]
    [string] $Model = 'large-v3-turbo-q8_0',
    [string] $Destination
)

$ErrorActionPreference = 'Stop'

# The SHA-256 Hugging Face lists for each file in ggerganov/whisper.cpp.
$sha256 = @{
    'large-v3-turbo-q8_0' = '317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1'
    'large-v3-turbo'      = '1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69'
    'medium.en-q8_0'      = '43fa2cd084de5a04399a896a9a7a786064e221365c01700cea4666005218f11c'
    'small.en-q8_0'       = '67a179f608ea6114bd3fdb9060e762b588a3fb3bd00c4387971be4d177958067'
    'base.en-q5_1'        = '4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f'
}

if (-not $Destination) {
    $Destination = Join-Path (Split-Path $PSScriptRoot -Parent) 'target\release\models'
}
New-Item -ItemType Directory -Force $Destination | Out-Null
$file = "ggml-$Model.bin"
$target = Join-Path (Resolve-Path $Destination) $file

function Test-Model([string] $path) {
    (Get-FileHash $path -Algorithm SHA256).Hash -eq $sha256[$Model]
}

if ((Test-Path $target) -and (Test-Model $target)) {
    Write-Host "$file is already in $Destination"
    exit 0
}

$partial = "$target.partial"
$url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/$file"
Write-Host "Downloading $file into $Destination"
# curl.exe comes with Windows 10 and 11. It shows progress and resumes an
# interrupted download when you run this again.
curl.exe --fail --location --continue-at - --output $partial $url
if ($LASTEXITCODE -ne 0) {
    throw "The download stopped (curl exit code $LASTEXITCODE). Run this again to resume."
}
if (-not (Test-Model $partial)) {
    Remove-Item $partial
    throw "$file didn't match its checksum and was deleted. Run this again."
}
Move-Item -Force $partial $target
Write-Host "Saved $target"
