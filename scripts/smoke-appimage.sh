#!/usr/bin/env bash
# Run inside xvfb-run + dbus-run-session; all test data stays in a temporary directory.
set -eu
image=$(realpath "$1")
temp=$(mktemp -d)
trap 'if [[ -n ${pid:-} ]]; then kill "$pid" 2>/dev/null || :; wait "$pid" 2>/dev/null || :; fi; rm -rf "$temp"' EXIT
export XDG_DATA_HOME="$temp/data" APPIMAGE_EXTRACT_AND_RUN=1 GDK_BACKEND=x11
printf '#!/bin/sh\nprintf "launched\\n"\n' > "$temp/demo"
chmod +x "$temp/demo"
tar -czf "$temp/demo.tar.gz" -C "$temp" demo
"$image" "$temp/demo.tar.gz" &
pid=$!
for ((i=0; i<100; i++)); do
  if grep -Fxq launched "$XDG_DATA_HOME/drop-runner/logs/demo.log" 2>/dev/null &&
    test -s "$XDG_DATA_HOME/applications/drop-runner-demo.desktop"; then exit 0; fi
  kill -0 "$pid" || exit 1
  sleep 0.2
done
echo 'AppImage failed to launch the test archive.' >&2
exit 1
