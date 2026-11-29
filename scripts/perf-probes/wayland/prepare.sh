#!/usr/bin/env bash
# Materialize the inputs only. Never patch a checkout or start a compositor.
set -euo pipefail
umask 077
here=$(cd -- "$(dirname -- "$0")" && pwd -P)
root=$(mktemp -d -- "${TMPDIR:-/tmp}/jcode-wayland-probe.XXXXXXXX")
export GIT_CEILING_DIRECTORIES="$(cd -- "$root" && pwd -P)"
archive() {
    mkdir -- "$root/$3"
    git -C "$1" archive --format=tar "$2" | tar -xC "$root/$3"
    if [[ $# == 4 ]]; then
        (cd "$root/$3" && git apply --no-index --check "$here/$4" && git apply --no-index "$here/$4")
    fi
}
archive "${GPUI_REPO:-$HOME/gpui}" 2257af1a5628de64ff3ce385139aeb23e330bf74 present-engine engine.patch
archive "${DESKTOP_REPO:-$here/../../..}" 3f46cf80611d35473974778f8589f07eb07ac8eb jcode-desktop desktop.patch
archive "${JCODE_REPO:-$HOME/jcode}" d2be4dc6a31d56791dbd7ba7de5805e179fb1748 jcode
cp -- "$here/PRESENTATION-TRACE.md" "$root/present-engine/"
install -m 700 -- "$here/trace-desktop.sh" "$root/trace-desktop"
printf '%s\n' "$root"
