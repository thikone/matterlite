#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-only
# Removes the MatterLite.app that install-macos.sh made. Settings, cache, saved logins and the
# portable folder stay.
#
#   ./uninstall-macos.sh                         # from /Applications
#   ./uninstall-macos.sh --dir ~/Applications    # from another folder
#
# Turn off "start at login" in MatterLite's settings first, if it is on.

set -euo pipefail

bundle_id=app.matterlite.MatterLite

fail() {
    echo "uninstall-macos: $*" >&2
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
while [ $# -gt 0 ]; do
    case "$1" in
        --dir) dest_dir=${2:?--dir needs a folder}; shift 2 ;;
        -h | --help) sed -n '3,9p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "Unknown argument: $1" >&2; exit 2 ;;
    esac
done

if [ ! -e "$dest_dir/MatterLite.app" ]; then
    echo "Nothing to remove: no MatterLite.app in $dest_dir"
    exit 0
fi
dest="$(cd "$dest_dir" && pwd -P)/MatterLite.app"
existing=$(plutil -extract CFBundleIdentifier raw -o - "$dest/Contents/Info.plist" 2> /dev/null || true)
[ "$existing" = "$bundle_id" ] || fail "$dest is another app (${existing:-unknown})"
! running || fail "MatterLite is running: quit it first"

rm -rf "$dest"
echo "Removed $dest"
echo "Settings and cache stay in $HOME/Library/Application Support/MatterLite"
