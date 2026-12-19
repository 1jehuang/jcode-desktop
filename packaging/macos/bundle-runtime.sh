#!/usr/bin/env bash
# Run on the staged bundle before signing, never on an installed application.
set -euo pipefail
app=${1:?staged Jcode.app required}
source_dir=$(cd "$(dirname "$0")" && pwd)
cli="$app/Contents/MacOS/jcode"
helper="$app/Contents/Helpers/JcodeRuntime.app"
[[ -f "$cli" && ! -L "$cli" && ! -e "$helper" ]] || {
  echo 'Expected a freshly staged app with a regular CLI executable' >&2
  exit 1
}
mkdir -p "$helper/Contents/MacOS"
python3 - "$app/Contents/Info.plist" "$helper/Contents/Info.plist" <<'PY'
import plistlib
import sys

with open(sys.argv[1], 'rb') as source:
    host = plistlib.load(source)
info = {key: host[key] for key in (
    'CFBundleShortVersionString', 'CFBundleVersion', 'LSMinimumSystemVersion',
    'NSMicrophoneUsageDescription',
)}
info.update(CFBundleIdentifier='dev.solosystems.jcode.runtime',
            CFBundleName='Jcode Runtime', CFBundlePackageType='APPL',
            CFBundleExecutable='jcode', LSUIElement=True)
with open(sys.argv[2], 'xb') as destination:
    plistlib.dump(info, destination)
PY
mv "$cli" "$helper/Contents/MacOS/jcode"
xcrun clang -arch arm64 -arch x86_64 -mmacosx-version-min=13.0 -Os -Wall -Wextra -Werror \
  "$source_dir/runtime_launcher.c" -o "$cli"
