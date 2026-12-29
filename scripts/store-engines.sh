#!/usr/bin/env bash
# Put the engines inside the Microsoft Store package. A Store app may only run programs that came
# with it, so unlike the installer version it cannot download them. One build for every PC: Vulkan
# for the graphics card, or the processor.
#   scripts/store-engines.sh <app folder> <folder with the Visual C++ runtime DLLs>
set -euo pipefail
app=$1 vcrt=$2
pins="$(dirname "$0")/../crates/voxora-core/src/engines/download.rs"
gh=https://github.com/ggml-org
# Same releases as the installer version. A new llama.cpp there needs the new checksum here. Before
# changing it, measure speech on a real card: whisper.cpp uses llama.cpp's Vulkan file, and if the two no
# longer fit together it goes on without the card and says so only in its log.
whisper=$(grep -o "$gh/whisper.cpp/releases/download/[^\"]*/whisper-bin-x64.zip" "$pins")
whisper_sha=$(grep -A1 "$whisper" "$pins" | grep -oE '[0-9a-f]{64}')
tag=$(grep -oE 'llama.cpp/releases/download/b[0-9]+' "$pins" | head -1 | grep -oE 'b[0-9]+$')
llama=$gh/llama.cpp/releases/download/$tag/llama-$tag-bin-win-vulkan-x64.zip
llama_sha=b31a6a166e3b8fc651912d8ed1872a83ba088daa855f5ff8682a1684d6072e21

tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
get() { # name url sha256
  curl -sfL --retry 5 -o "$tmp/$1.zip" "$2"
  echo "$3 *$tmp/$1.zip" | sha256sum -c - >/dev/null || { echo "checksum mismatch: $2" >&2; exit 1; }
  mkdir "$tmp/$1"; (cd "$tmp/$1" && /c/Windows/System32/tar.exe -xf "../$1.zip")
}
get whisper "$whisper" "$whisper_sha"
get llama "$llama" "$llama_sha"

mkdir -p "$app/engines/whisper" "$app/engines/llama"
cp "$tmp"/whisper/Release/{whisper-server.exe,whisper.dll,parakeet.dll,ggml.dll,ggml-base.dll,ggml-cpu*.dll} "$app/engines/whisper/"
cp "$tmp"/llama/{llama-server.exe,llama-server-impl.dll,llama-common.dll,llama.dll,mtmd.dll,libomp.dll,ggml.dll,ggml-base.dll,ggml-cpu*.dll,ggml-vulkan.dll} "$app/engines/llama/"
cp "$tmp/llama/ggml-vulkan.dll" "$app/engines/whisper/"
for e in whisper llama; do cp "$vcrt"/*.dll "$app/engines/$e/"; done
{ for p in "whisper.cpp ${whisper#*download/}" "llama.cpp $tag"; do
    set -- $p; echo "=== $1 (https://github.com/ggml-org/$1)"; echo
    curl -sfL --retry 5 "https://raw.githubusercontent.com/ggml-org/$1/${2%%/*}/LICENSE"; echo
  done
  echo "=== LLVM OpenMP runtime (libomp.dll)"; echo; cat "$tmp/llama/LICENSE-LLVM-OpenMP"
} > "$app/engines/LICENSES.txt"
du -sh "$app/engines"
