<#
.SYNOPSIS
Downloads a speech model and the voice detection model, and checks their SHA-256.

.DESCRIPTION
Presswrite looks for models in a "models" folder next to presswrite.exe.
By default this saves to app\models, next to the app that build.ps1 makes.
Every run also gets silero_vad_v4.onnx (2 MB), which finds where speech
starts and ends, and the natural cleanup model (812 MB), which applies
spoken corrections.

.EXAMPLE
.\scripts\get-model.ps1
Downloads Parakeet (661 MB), the default: English only, accurate, and fast on the CPU.

.EXAMPLE
.\scripts\get-model.ps1 large-v3-turbo-q8_0
Downloads Whisper's most accurate model (874 MB). It wants a separate graphics card.

.EXAMPLE
.\scripts\get-model.ps1 -Destination D:\Presswrite\models
#>
param(
    [ValidateSet('parakeet-tdt-0.6b-v2-int8', 'large-v3-turbo-q8_0', 'large-v3-turbo', 'medium.en-q8_0', 'small.en-q8_0', 'base.en-q5_1')]
    [string] $Model = 'parakeet-tdt-0.6b-v2-int8',
    [string] $Destination
)

$ErrorActionPreference = 'Stop'

# Whisper models: the SHA-256 Hugging Face lists for each file in ggerganov/whisper.cpp.
$whisper = @{
    'large-v3-turbo-q8_0' = '317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1'
    'large-v3-turbo'      = '1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69'
    'medium.en-q8_0'      = '43fa2cd084de5a04399a896a9a7a786064e221365c01700cea4666005218f11c'
    'small.en-q8_0'       = '67a179f608ea6114bd3fdb9060e762b588a3fb3bd00c4387971be4d177958067'
    'base.en-q5_1'        = '4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f'
}

# NVIDIA's Parakeet TDT 0.6B v2 (CC-BY-4.0), as converted to ONNX by istupakov,
# pinned to one revision. Presswrite loads the folder.
$parakeet = 'https://huggingface.co/istupakov/parakeet-tdt-0.6b-v2-onnx/resolve/0bbb45a3365852604aef28b538a8f066f4ccaa85'
# @(...) keeps a list of one file a list, which PowerShell would otherwise unwrap.
$files = @(if ($whisper.ContainsKey($Model)) {
    @(@{ Path = "ggml-$Model.bin"; Url = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-$Model.bin"; Sha256 = $whisper[$Model] })
} else {
    @(
        @{ Path = "$Model\encoder-model.int8.onnx"; Url = "$parakeet/encoder-model.int8.onnx"; Sha256 = '3e0581fda6ab843888b51e56d7ee78b6d5bc3237ec113af1f732d1d5286aa155' }
        @{ Path = "$Model\decoder_joint-model.int8.onnx"; Url = "$parakeet/decoder_joint-model.int8.onnx"; Sha256 = 'a449f49acd68979d418651dd2dcb737cc0f1bf0225e009e29ee326354edbf7d3' }
        @{ Path = "$Model\nemo128.onnx"; Url = "$parakeet/nemo128.onnx"; Sha256 = 'a9fde1486ebfcc08f328d75ad4610c67835fea58c73ba57e3209a6f6cf019e9f' }
        @{ Path = "$Model\vocab.txt"; Url = "$parakeet/vocab.txt"; Sha256 = 'ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d' }
    )
})
# Silero VAD v4 (MIT), which finds where speech starts and ends.
$files += @{ Path = 'silero_vad_v4.onnx'; Url = 'https://raw.githubusercontent.com/snakers4/silero-vad/v4.0/files/silero_vad.onnx'; Sha256 = 'a35ebf52fd3ce5f1469b2a36158dba761bc47b973ea3382b3186ca15b1f5af28' }
# OpenWhispr Cleanup 0.8B (Apache-2.0), which applies spoken corrections
# ("natural_cleanup" in the settings). The same file the Mac app bundles, from
# this repository's models-v1 release: its Hugging Face repository stopped
# serving downloads on 2026-12-07.
$files += @{ Path = 'openwhispr-cleanup-0.8b-v1-Q8_0.gguf'; Url = 'https://github.com/PatrickSchaller/Presswrite/releases/download/models-v1/openwhispr-cleanup-0.8b-v1-Q8_0.gguf'; Sha256 = '6a243402b9b85258f8e3f0dfcd93fd3b13120950d08e7197f7191c24484ed7bf' }

if (-not $Destination) {
    $Destination = Join-Path (Split-Path $PSScriptRoot -Parent) 'app\models'
}
New-Item -ItemType Directory -Force $Destination | Out-Null
$Destination = (Resolve-Path $Destination).Path

function Test-File([string] $path, [string] $sha256) {
    (Test-Path $path) -and (Get-FileHash $path -Algorithm SHA256).Hash -eq $sha256
}

foreach ($file in $files) {
    $target = Join-Path $Destination $file.Path
    if (Test-File $target $file.Sha256) {
        Write-Host "$($file.Path) is already in $Destination"
        continue
    }
    New-Item -ItemType Directory -Force (Split-Path $target -Parent) | Out-Null
    $partial = "$target.partial"
    Write-Host "Downloading $($file.Path) into $Destination"
    # curl.exe comes with Windows 10 and 11. It shows progress and resumes an
    # interrupted download when you run this again.
    curl.exe --fail --location --continue-at - --output $partial $file.Url
    if ($LASTEXITCODE -ne 0) {
        throw "The download stopped (curl exit code $LASTEXITCODE). Run this again to resume."
    }
    if (-not (Test-File $partial $file.Sha256)) {
        Remove-Item $partial
        throw "$($file.Path) didn't match its checksum and was deleted. Run this again."
    }
    Move-Item -Force $partial $target
    Write-Host "Saved $target"
}
