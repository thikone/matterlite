#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Modelled on `script/portable/install-macos.sh` of the author's Warp fork; new code.
#
# Optional installer for the portable MatterLite build on macOS (MatterLite.md §16).
#
#   ./install-macos.sh                         # /Applications/MatterLite.app
#   ./install-macos.sh --dir ~/Applications    # another folder
#   ./install-macos.sh --quiet
#
# The folder runs as it is; this wraps a copy of the program and its models in an app, which
# macOS needs for the Dock icon, Spotlight and mmauth:// login links. The data folder isn't
# copied: the installed app keeps its settings and cache in
# ~/Library/Application Support/MatterLite. Running it again replaces the app and keeps those.
#
# Uses only what ships with macOS. uninstall-macos.sh reverses it.

set -euo pipefail

# script/build-portable.sh puts the release here.
tag="@TAG@"
# The same name as the login entry's (crates/matterlite/src/autostart.rs).
bundle_id=app.matterlite.MatterLite

fail() {
    echo "install-macos: $*" >&2
    exit 1
}

# Whether the app at $dest runs, also when it was started through a linked path. ps, not pgrep,
# which leaves out its own ancestors.
running() {
    local exe
    while IFS= read -r exe; do
        case "$exe" in
            */MatterLite.app/Contents/MacOS/matterlite)
                if [ "$(cd "${exe%/*}" 2> /dev/null && pwd -P)" = "$dest/Contents/MacOS" ]; then
                    return 0
                fi ;;
        esac
    done < <(ps -axo comm=)
    return 1
}

dest_dir=/Applications
quiet=0
while [ $# -gt 0 ]; do
    case "$1" in
        --dir) dest_dir=${2:?--dir needs a folder}; shift 2 ;;
        --quiet) quiet=1; shift ;;
        -h | --help) sed -n '5,17p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
[ "$(uname -s)" = Darwin ] || fail "this script is for macOS"
[ "$(uname -m)" = arm64 ] || fail "this build is for Macs with Apple silicon"
[[ $tag =~ ^v([0-9]+\.[0-9]+\.[0-9]+) ]] ||
    fail "run the copy in a release archive (script/build-portable.sh makes one)"
version=${BASH_REMATCH[1]}
bin="$here/matterlite"
[ -f "$bin" ] || fail "matterlite isn't next to this script"
codesign --verify --strict "$bin" 2> /dev/null ||
    fail "matterlite is damaged (its signature is invalid): download the archive again"
grep -qaF -- "$tag" "$bin" || fail "matterlite isn't $tag: use the installer from its own archive"

mkdir -p "$dest_dir"
dest_dir="$(cd "$dest_dir" && pwd -P)"
[ -w "$dest_dir" ] || fail "can't write to $dest_dir; try --dir \"\$HOME/Applications\""
dest="$dest_dir/MatterLite.app"

if [ -e "$dest" ]; then
    existing=$(plutil -extract CFBundleIdentifier raw -o - "$dest/Contents/Info.plist" 2> /dev/null || true)
    [ "$existing" = "$bundle_id" ] || fail "$dest is another app (${existing:-unknown})"
    ! running || fail "MatterLite is running: quit it first"
fi

# Built on the destination's volume and renamed into place, so a failure on the way leaves
# the installed app as it was.
stage=$(mktemp -d "$dest_dir/.matterlite-install.XXXXXX")
cleanup() {
    if [ -d "$stage/previous.app" ] && [ ! -e "$dest" ]; then
        mv "$stage/previous.app" "$dest"
    fi
    rm -rf "$stage"
}
trap cleanup EXIT

app="$stage/MatterLite.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
install -m 755 "$bin" "$app/Contents/MacOS/matterlite"
# Not in MacOS/, where codesign takes every file for a program. The app looks for `models` in
# the folders above the executable (crates/ml_chat/src/session.rs, `models_dir`).
if [ -d "$here/models" ]; then
    cp -R "$here/models" "$app/Contents/models"
fi

iconset="$stage/MatterLite.iconset"
mkdir "$iconset"
for size in 16 32 128 256 512; do
    sips -z $size $size "$here/icon.png" --out "$iconset/icon_${size}x$size.png" > /dev/null
    double=$((size * 2))
    sips -z $double $double "$here/icon.png" --out "$iconset/icon_${size}x$size@2x.png" > /dev/null
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/MatterLite.icns"

# LSMinimumSystemVersion: MACOSX_DEPLOYMENT_TARGET in .cargo/config.toml.
cat > "$app/Contents/Info.plist" << EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleDisplayName</key><string>MatterLite</string>
    <key>CFBundleExecutable</key><string>matterlite</string>
    <key>CFBundleIconFile</key><string>MatterLite</string>
    <key>CFBundleIdentifier</key><string>$bundle_id</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundleName</key><string>MatterLite</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$version</string>
    <key>CFBundleVersion</key><string>$version</string>
    <key>CFBundleURLTypes</key>
    <array>
        <dict>
            <key>CFBundleURLName</key><string>MatterLite login</string>
            <key>CFBundleURLSchemes</key><array><string>mmauth</string></array>
        </dict>
    </array>
    <key>LSApplicationCategoryType</key><string>public.app-category.business</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
plutil -lint -s "$app/Contents/Info.plist"

# The build isn't notarized: macOS would refuse a copy marked as downloaded.
xattr -dr com.apple.quarantine "$app" 2> /dev/null || true
# Last: any later change breaks the signature.
codesign --force --sign - "$app" 2> /dev/null || fail "ad-hoc signing failed"
codesign --verify --strict "$app"

[ ! -e "$dest" ] || mv "$dest" "$stage/previous.app"
mv "$app" "$dest"

if [ "$quiet" = 0 ]; then
    echo "Installed MatterLite $tag: $dest"
    echo "Settings and cache: $HOME/Library/Application Support/MatterLite"
    if [ -d "$here/data/state" ]; then
        echo "The accounts and settings in this portable folder weren't copied."
    fi
    echo "To keep it in the Dock: open it, right-click its icon, Options > Keep in Dock."
fi
