# SPDX-License-Identifier: GPL-3.0-or-later
"""Step 5: flyback power stage with RCD clamp and two outputs, textbook layout."""
import sys
sys.path.insert(0, sys.argv[1])
from asclay import Sheet

s = Sheet()
TOP, GND = 16, 304
# Input: source and input capacitor between the top rail and the ground line.
v1 = s.part("voltage", -192, 0, "R0", "V1", "100")
cin = s.part("cap", -64, 16, "R0", "C_IN", "10u")
# Clamp: R and C from the top rail down to the clamp line, diode from the drain (pointing left).
rcl = s.part("res", 80, 16, "R0", "R_CL", "10k")
ccl = s.part("cap", 208, 32, "R0", "C_CL", "10n")
dcl = s.part("diode", 368, 96, "R90", "D_CL", "MURS120")
# Primary, FET, sense resistor, gate drive.
lp = s.part("ind2", 432, 0, "R0", "L_P", "1m")
m1 = s.part("nmos", 400, 128, "R0", "M1", "IRF530")
rs = s.part("res", 432, 208, "R0", "R_S", "0.1")
vg = s.part("voltage", 304, 192, "R0", "V_G", "PULSE(0 10 0 10n 10n 4u 10u)",
            win=["WINDOW 0 -24 40 Right 2", "WINDOW 3 -136 144 Left 2"])
s.wire(v1[0], (-48, TOP), (96, TOP), (224, TOP), lp[0])
s.wire(rcl[0], (96, TOP))
s.wire(ccl[0], (224, TOP))
s.wire(rcl[1], (224, 112), dcl[1])
s.wire(ccl[1], (224, 112))
s.wire(lp[1], (448, 112), m1[0])
s.wire(dcl[0], (448, 112))
s.wire(vg[0], m1[1])
s.wire(v1[1], (-192, GND), (-48, GND), (304, GND), rs[1])
s.wire(cin[1], (-48, GND))
s.wire(vg[1], (304, GND))
s.flag((-192, GND), "0")
# Transformer core and secondaries (R180: dot at the top, facing the primary).
s.line(588, -16, 588, 272)
s.line(596, -16, 596, 272)
outs = []
for k, (y0, ls, rl) in enumerate([(0, "10u", "10"), (160, "2.5u", "5")]):
    n = k + 1
    sec = s.part("ind2", 656, y0 + 112, "R180", f"L_S{n}", ls)       # pins: A bottom, B top
    d = s.part("diode", 768, y0 + 32, "R270", f"D{n}", "MBR745")      # anode left, cathode right
    co = s.part("cap", 912, y0 + 16, "R0", f"C_O{n}", "100u")
    rl_ = s.part("res", 1024, y0, "R0", f"R_L{n}", rl)
    top, ret = y0 + 16, y0 + 128
    s.wire(sec[1], d[0])
    s.wire(d[1], (928, top), (1040, top), (1104, top))
    s.wire(sec[0], (640, ret), (928, ret), (1040, ret))
    s.wire(co[1], (928, ret))
    s.wire(rl_[1], (1040, ret))
    s.flag((1104, top), f"OUT{n}")
    s.flag((640, ret), "0")
    outs.append(n)
s.text(432, -96, "!K1 L_P L_S1 L_S2 1")
s.text(-192, 384, "!.tran 5m")
s.write(sys.argv[2])
print("written", sys.argv[2])
