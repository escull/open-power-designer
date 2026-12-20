#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
# usage: tab.sh N out.png   (click workflow tab N, screenshot)
S=${S:-/tmp/opd-scratch}; mkdir -p "$S"
X=(0 74 196 306 400 511 634 750 846 940)
W=$(xdotool search --name "^Open Power Designer$"|head -1)

xdotool mousemove --window $W $((${X[$1]}-8)) 99; sleep 0.4
xdotool mousemove --window $W ${X[$1]} 99; sleep 0.4; xdotool click 1; sleep 2
import -window $W $S/$2
