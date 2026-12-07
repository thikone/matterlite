#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Fetches the Sense embedding model and ONNX Runtime into models/ (MatterLite-Sense.md §13.4),
# on Linux and macOS. script/fetch-models.ps1 is the same for Windows.
#
#   script/fetch-models.sh             # into models/
#   script/fetch-models.sh /some/dir   # into /some/dir
#
# - model_qint8.onnx and tokenizer.json: paraphrase-multilingual-MiniLM-L12-v2 (Apache-2.0) at
#   a pinned revision of its Hugging Face repository, the int8 ONNX export.
# - libonnxruntime.so / .dylib: Microsoft's CPU build of ONNX Runtime (MIT), from its NuGet
#   package at a pinned version, with its licence and third-party notices. There is no build
#   for Intel Macs: MatterLite runs there without a model.
#
# Every download is checked against its SHA-256; files already there and correct are kept.
# Nothing about the user or the machine is sent. Needs curl and unzip.

set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out=${1:-$root/models}

model_rev=e8f8c211226b894fcb81acc59f3b34ba3efd5f42
model_base=https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2/resolve/$model_rev
ort_version=1.31.1
ort_package=https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/$ort_version/microsoft.ml.onnxruntime.$ort_version.nupkg
ort_package_sha=6871ccbc97f3d5bdb4095a1dcec33aa78d56f6ed8de5980ef5fa1d9f2e7c679a

fail() {
    echo "fetch-models: $*" >&2
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        echo "::error title=fetch-models::$*"
    fi
    exit 1
}

sha() {
    if command -v sha256sum > /dev/null; then
        sha256sum "$1" | cut -d' ' -f1
    else
        shasum -a 256 "$1" | cut -d' ' -f1
    fi
}

# Downloads $1 to $2 unless it is there with SHA-256 $3; fails on a wrong checksum.
fetch() {
    local url=$1 path=$2 want=$3
    if [ -f "$path" ] && [ "$(sha "$path")" = "$want" ]; then
        echo "ok    $(basename "$path")"
        return
    fi
    echo "fetch $(basename "$path")"
    curl -fsSL -A matterlite-fetch-models -o "$path.part" "$url" || fail "downloading $url failed"
    local got
    got=$(sha "$path.part")
    if [ "$got" != "$want" ]; then
        rm -f "$path.part"
        fail "$url has SHA-256 $got, expected $want"
    fi
    mv -f "$path.part" "$path"
}

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) rid=linux-x64 lib=libonnxruntime.so ;;
    Linux-aarch64) rid=linux-arm64 lib=libonnxruntime.so ;;
    Darwin-arm64) rid=osx-arm64 lib=libonnxruntime.dylib ;;
    *) rid="" lib="" ;;
esac
mkdir -p "$out"

fetch "$model_base/onnx/model_qint8_avx512.onnx" "$out/model_qint8.onnx" \
    783fea82d71a58179b830a4dbd2d58447e640609e98eedf9ffa12622d375a672
fetch "$model_base/tokenizer.json" "$out/tokenizer.json" \
    2c3387be76557bd40970cec13153b3bbf80407865484b209e655e5e4729076b8

# ONNX Runtime: the package holds every platform; only this one's library is kept.
if [ -z "$rid" ]; then
    echo "no ONNX Runtime build for $(uname -s) $(uname -m): MatterLite will analyse without a model"
elif [ -f "$out/.onnxruntime-$ort_version-$rid" ] && [ -f "$out/$lib" ]; then
    echo "ok    $lib ($ort_version, $rid)"
else
    package="$out/onnxruntime.nupkg"
    fetch "$ort_package" "$package" "$ort_package_sha"
    unzip -p "$package" "runtimes/$rid/native/$lib" > "$out/$lib" ||
        fail "runtimes/$rid/native/$lib isn't in the ONNX Runtime package"
    unzip -p "$package" LICENSE > "$out/onnxruntime-LICENSE.txt"
    unzip -p "$package" ThirdPartyNotices.txt > "$out/onnxruntime-ThirdPartyNotices.txt"
    rm -f "$package" "$out"/.onnxruntime-*
    touch "$out/.onnxruntime-$ort_version-$rid"
    echo "ok    $lib ($ort_version, $rid)"
fi

cat > "$out/README.txt" <<EOF
Sense embedding model and runtime for MatterLite (MatterLite-Sense.md §13.4).

model_qint8.onnx, tokenizer.json
  sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2, revision $model_rev,
  int8 ONNX export. Licence: Apache-2.0 (https://www.apache.org/licenses/LICENSE-2.0).
  https://huggingface.co/sentence-transformers/paraphrase-multilingual-MiniLM-L12-v2

onnxruntime (.dll, .so or .dylib)
  ONNX Runtime $ort_version, Microsoft's CPU build (NuGet Microsoft.ML.OnnxRuntime).
  Licence: MIT (onnxruntime-LICENSE.txt); third-party notices in
  onnxruntime-ThirdPartyNotices.txt.

Without this folder MatterLite analyses chats without a model.
EOF
echo "models in $out"
