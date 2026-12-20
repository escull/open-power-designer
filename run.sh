#!/usr/bin/env bash
# Build (if needed) and start Open Power Designer on Linux or macOS. "./run.sh --tab 3" opens on a tab.
# (Windows: run.bat.)
cd "$(dirname "$0")" || exit 1
exec cargo run -p opd-app -- "$@"
