#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Modelled on warp-terminal `script/portable/build-portable.sh` and `package-release.sh`
# @ 5bb7bcc6a (build with the release tag embedded, verify, stage and archive); the script is
# new.
#
# Builds the portable MatterLite archive for Linux x64 or macOS arm64 (MatterLite.md §16):
#
#   script/build-portable.sh            # v<crate version>-dev.<commit>
#   script/build-portable.sh v0.3.0     # a release
#
# 1. Builds `matterlite` with the `rlto` profile (thin LTO, symbols stripped) and
#    GIT_RELEASE_TAG set (the version is compiled in).
# 2. Verifies the binary: the tag is in it (the archive name can't lie) and it is large enough
#    to hold the embedded assets. On macOS it is signed ad hoc (Apple Silicon runs nothing
#    unsigned).
# 3. Stages the binary, an empty `data` folder (which makes it portable) with a README, the
#    licences, and the `models` folder (the Sense embedding model and ONNX Runtime, from
#    script/fetch-models.sh); on macOS also the optional installer (script/macos); checks
#    that no user data got into `data`.
# 4. Writes dist/matterlite-<tag>-<platform>.tar.gz (the executable bit survives) and prints
#    its SHA-256. OUT_DIR overrides dist.

set -euo pipefail
cd "$(dirname "$0")/.."

# Stops with a message, also as a GitHub Actions annotation (readable without the log).
fail() {
    echo "build-portable: $*" >&2
    if [ -n "${GITHUB_ACTIONS:-}" ]; then
        echo "::error title=build-portable::$*"
    fi
    exit 1
}

case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) platform=linux-x64 ;;
    Darwin-arm64) platform=macos-arm64 ;;
    *) fail "unsupported platform: $(uname -s) $(uname -m)" ;;
esac

tag=${1:-}
if [ -z "$tag" ]; then
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' crates/matterlite/Cargo.toml | head -1)
    tag="v$version-dev.$(git rev-parse --short=7 HEAD)"
fi
if ! [[ $tag =~ ^v[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?$ ]]; then
    fail "tag '$tag' isn't v<semver> (e.g. v0.3.0 or v0.3.0-rc.1)"
fi
out=${OUT_DIR:-dist}
# The emoji images alone are 6.4 MB; a binary without the embedded assets is far smaller.
min_size=$((12 * 1024 * 1024))
echo "== MatterLite $tag for $platform"

GIT_RELEASE_TAG=$tag cargo build --profile rlto --locked -p matterlite ||
    fail "cargo build failed"
bin=target/rlto/matterlite

if ! grep -qaF -- "$tag" "$bin"; then
    fail "the built binary doesn't contain '$tag': it wasn't rebuilt with the tag"
fi
size=$(wc -c < "$bin" | tr -d ' ')
if [ "$size" -lt "$min_size" ]; then
    fail "the binary is only $size bytes: the assets aren't embedded"
fi
echo "   verified: version $tag, $((size / 1024 / 1024)) MB"

name="matterlite-$tag-$platform"
stage="$out/$name"
rm -rf "$stage"
mkdir -p "$stage/data"
cp "$bin" "$stage/"
if [ "$platform" = macos-arm64 ]; then
    codesign --force --sign - "$stage/matterlite" || fail "ad-hoc signing failed"
fi
printf '%s\n' \
    "MatterLite keeps its settings, cache and logs in this folder (portable mode)." \
    "Delete the folder to use the per-user folders of your system instead." \
    > "$stage/data/README.txt"
cp LICENSE LICENSE-MIT LICENSE-APACHE README.md PROVENANCE.md "$stage/"
# The Sense embedding model and ONNX Runtime (MatterLite-Sense.md §13.4), checksums checked.
script/fetch-models.sh || fail "fetching the models failed"
mkdir -p "$stage/models"
find models -maxdepth 1 -type f ! -name '.*' -exec cp {} "$stage/models/" \;
if [ "$platform" = macos-arm64 ]; then
    codesign --force --sign - "$stage/models/libonnxruntime.dylib" ||
        fail "ad-hoc signing of ONNX Runtime failed"
    # The installer checks that it has the binary of its own release.
    sed "s/@TAG@/$tag/" script/macos/install-macos.sh > "$stage/install-macos.sh"
    chmod 755 "$stage/install-macos.sh"
    cp script/macos/uninstall-macos.sh script/macos/icon.png "$stage/"
fi

# No user data from test runs in the archive.
extra=$(find "$stage/data" -mindepth 1 ! -name README.txt)
if [ -n "$extra" ]; then
    fail "unexpected files in the staged data folder: $(echo $extra)"
fi

archive="$out/$name.tar.gz"
tar -C "$out" -czf "$archive" "$name"
if command -v sha256sum > /dev/null; then
    hash=$(sha256sum "$archive" | cut -d' ' -f1)
else
    hash=$(shasum -a 256 "$archive" | cut -d' ' -f1)
fi
echo "== $archive"
echo "   sha256 $hash"
