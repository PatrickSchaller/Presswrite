#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
deps=.build/deps
app="${PRESSWRITE_APP_OUTPUT:-dist/Presswrite.app}"
sdk=$(xcrun --sdk macosx --show-sdk-path)
mkdir -p "$deps" "$app/Contents/"{MacOS,Frameworks,Resources}

fetch() {
    local file="$1" digest="$2" url="$3"
    if [[ -f "$file" ]] && echo "$digest  $file" | shasum -a 256 -c --status; then return; fi
    curl -fL --retry 2 "$url" -o "$file.part"
    echo "$digest  $file.part" | shasum -a 256 -c
    mv "$file.part" "$file"
}
fetch "$deps/whisper.zip" a970006f256c8e689bc79e73f7fa7ddb8c1ed2703ad43ee48eb545b5bb6de6af \
    https://github.com/ggml-org/whisper.cpp/releases/download/v1.8.3/whisper-v1.8.3-xcframework.zip
fetch "$deps/base.en.bin" 4baf70dd0d7c4247ba2b81fafd9c01005ac77c2f9ef064e00dcf195d0e2fdd2f \
    'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.en-q5_1.bin?download=true'
fetch "$deps/small.en.bin" bfdff4894dcb76bbf647d56263ea2a96645423f1669176f4844a1bf8e478ad30 \
    'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-q5_1.bin?download=true'
fetch "$deps/cleanup.gguf" 6a243402b9b85258f8e3f0dfcd93fd3b13120950d08e7197f7191c24484ed7bf \
    'https://huggingface.co/OpenWhispr/openwhispr-cleanup-0.8b-GGUF/resolve/45dc9070e12d4f5e5baf176180062b930804f154/openwhispr-cleanup-0.8b-v1-Q8_0.gguf?download=true'
fetch "$deps/llama-x86_64.tar.gz" c8094268b6bf62f4998f0e45656fd9f5e2d4afb6b1cd0044d761db64be1dd47d \
    https://github.com/ggml-org/llama.cpp/releases/download/b12110/llama-b12110-bin-macos-x64.tar.gz
fetch "$deps/llama-arm64.tar.gz" 4f5b8de12e0b9516658ca6a5764c6ffb3d7c659c3dd538556b1413c7b4050662 \
    https://github.com/ggml-org/llama.cpp/releases/download/b12110/llama-b12110-bin-macos-arm64.tar.gz
headers=.build/cleanup-native
mkdir -p "$headers"
llama_source_url=https://raw.githubusercontent.com/ggml-org/llama.cpp/b12110
while read -r digest source; do
    fetch "$headers/${source##*/}" "$digest" "$llama_source_url/$source"
done <<'HEADERS'
f07ffbabd3fbe9ef21d97b4d4ce8328d9c2a123ccbf5266f04a3146d70ce4f91 include/llama.h
d114067f9099c4a0e2bbc0625c676d4894d9cf0ea27168ee072c7de0e71bb51d ggml/include/ggml-alloc.h
34464da4b46314c710cd634626578c6f2a6811431d41eddaf5e8aa77082fea2a ggml/include/ggml-backend.h
316279e004cdeb8e6ef78599acb602bf79a8abdf897fed9fd1914808c1518c6e ggml/include/ggml-cpu.h
3586de1bc8a934b5c72339e2b6937b0641e8f149b512231e666f67de0736eea2 ggml/include/ggml-opt.h
1aef7a5f465b1c19de305dd6f9a0c303f88e485133a94b9a0ee1cce6345c9101 ggml/include/ggml.h
e56714aab702e5ce62ee587a409643c08f7e93e8fbb77f48ef7cc85075f96fa4 ggml/include/gguf.h
HEADERS
unzip -oq "$deps/whisper.zip" '*/macos-arm64_x86_64/whisper.framework/*' -d "$deps"
frameworks="$deps/build-apple/whisper.xcframework/macos-arm64_x86_64"
ditto "$frameworks/whisper.framework" "$app/Contents/Frameworks/whisper.framework"
for arch in x86_64 arm64; do
    llama_source="$deps/llama-$arch/llama-b12110"
    llama_dest="$app/Contents/Resources/llama-$arch"
    mkdir -p "$deps/llama-$arch" "$llama_dest"
    tar -xzf "$deps/llama-$arch.tar.gz" -C "$deps/llama-$arch"
    cp -P "$llama_source"/libggml*.dylib "$llama_source"/libllama.*dylib "$llama_dest/"
    clang++ -O2 -std=c++17 -Wall -Wextra -Werror -isysroot "$sdk" -target "$arch-apple-macos14.0" \
        -I "$headers" -L "$llama_source" -lllama -Wl,-rpath,@loader_path \
        Sources/CleanupHelper.cpp -o "$llama_dest/presswrite-cleanup"
    find "$llama_dest" -type f -exec codesign --force --sign - {} +
    swiftc -O -swift-version 5 -module-cache-path .build/ModuleCache -sdk "$sdk" -target "$arch-apple-macos14.0" \
        -F "$frameworks" -framework whisper -Xlinker -rpath -Xlinker @executable_path/../Frameworks \
        Sources/*.swift -o ".build/Presswrite-$arch"
done
lipo -create .build/Presswrite-x86_64 .build/Presswrite-arm64 -output "$app/Contents/MacOS/Presswrite"
icon_build=.build/brand
swiftc -O -module-cache-path .build/ModuleCache Sources/BrandMark.swift scripts/RenderIcon.swift -o ".build/render-icon"
.build/render-icon "$icon_build"
iconutil -c icns "$icon_build/Presswrite.iconset" -o "$app/Contents/Resources/Presswrite.icns"
cp Info.plist "$app/Contents/Info.plist"
cp "$deps/base.en.bin" "$deps/small.en.bin" "$deps/cleanup.gguf" "$app/Contents/Resources/"
ditto Notices "$app/Contents/Resources/Notices"
codesign --force --sign - "$app/Contents/Frameworks/whisper.framework"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
echo "Built $app"
