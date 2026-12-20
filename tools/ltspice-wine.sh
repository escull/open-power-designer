#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Run LTspice.exe under wine, converting Linux file arguments to Windows paths, so the ignored LTspice tests
# can use it as OPD_LTSPICE (they call "<exe> -netlist <file.asc>"). Linux only; on Windows point OPD_LTSPICE
# at LTspice.exe itself, on macOS at the LTspice binary inside LTspice.app.
# LTSPICE_EXE overrides the install location (default: the wine prefix's Program Files\ADI\LTspice).
exe="${LTSPICE_EXE:-$HOME/.wine/drive_c/Program Files/ADI/LTspice/LTspice.exe}"
args=()
for a in "$@"; do
  if [[ "$a" == /* ]]; then args+=("$(winepath -w "$a")"); else args+=("$a"); fi
done
export WINEDEBUG=-all WINEDLLOVERRIDES="mscoree,mshtml="
exec wine "$exe" "${args[@]}"
