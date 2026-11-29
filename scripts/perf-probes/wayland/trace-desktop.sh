#!/usr/bin/env bash
# Installed next to the archived source by prepare.sh. perf-suite starts this
# wrapper in a private per-repeat directory with a sanitized environment.
set -eu
root=$(cd -- "$(dirname -- "$0")" && pwd -P)
exec env -u WAYLAND_DEBUG GPUI_NAV_PRESENTATION_TRACE_DIR="$PWD" \
    "$root/jcode-desktop/target/release/jcode-desktop" "$@"
