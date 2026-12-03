#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/../.."

cache=.build/voice-bench
deps=.build/deps
frameworks="$PWD/$deps/build-apple/whisper.xcframework/macos-arm64_x86_64"
if [[ ! -d "$frameworks/whisper.framework" || ! -f "$deps/base.en.bin" ]]; then
    echo 'Run ./scripts/build.sh once to fetch the existing Whisper dependencies.' >&2
    exit 1
fi

mkdir -p "$cache/parakeet"
if [[ ! -x "$cache/venv/bin/python" ]]; then python3 -m venv "$cache/venv"; fi
python="$cache/venv/bin/python"
if ! "$python" -c 'from importlib.metadata import version; assert version("sherpa-onnx") == "1.13.8"' >/dev/null 2>&1; then
    "$python" -m pip install --disable-pip-version-check 'sherpa-onnx==1.13.8'
fi

revision=84b478d541cdbf0c296a7ab5f1e20a6f8f998114
repo="https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/resolve/$revision"
fetch() {
    local file="$1" digest="$2" url="$3"
    if [[ -f "$file" ]] && printf '%s  %s\n' "$digest" "$file" | shasum -a 256 -c --status; then return; fi
    curl -fL --retry 2 "$url" -o "$file.part"
    printf '%s  %s\n' "$digest" "$file.part" | shasum -a 256 -c
    mv "$file.part" "$file"
}
fetch "$deps/small.en.bin" bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30 \
    'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin?download=true'
while read -r digest name; do
    fetch "$cache/parakeet/$name" "$digest" "$repo/$name?download=true"
done <<'MODELS'
92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b encoder.int8.onnx
4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41 decoder.int8.onnx
77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428 joiner.int8.onnx
ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d tokens.txt
MODELS

swiftc -O -swift-version 5 -module-cache-path .build/ModuleCache -F "$frameworks" -framework whisper \
    -Xlinker -rpath -Xlinker "$frameworks" Sources/Transcription.swift Sources/PauseSegmenter.swift \
    Sources/WorkVocabulary.swift scripts/voice-bench/WhisperBench.swift -o "$cache/whisper-bench"
exec "$python" scripts/voice-bench/serve.py "$@"
