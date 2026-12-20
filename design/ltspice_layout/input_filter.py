# SPDX-License-Identifier: GPL-3.0-or-later
"""Step 6b: input side with more room, bridge diode labels on the right, LISN resistor labels on the left."""
import sys
sys.path.insert(0, sys.argv[1])
from asclay import Sheet

s = Sheet()
L, N, BUS, PG = 16, 304, -112, 448
LEFT = ["WINDOW 0 -8 40 Right 2", "WINDOW 3 -8 72 Right 2"]       # R0 res / cap labels on the left
UP = ["WINDOW 0 -8 48 Right 2", "WINDOW 3 -8 16 Right 2"]          # R180 diode (pointing up), labels right
src = s.part("bv", 0, 0, "R0", "B_LINE", "V=if(ac, sqrt(2)*vac*cos(2*pi*fline*time), vin+vbr)")
s.wire(src[1], (0, N), (0, 336)); s.flag((0, 336), "0")
# LISN.
xl = 192
lisl = s.part("ind2", xl, 0, "R90", "L_LISN_L", "50u")            # pins (xl-16, L), (xl-96, L)
lisn = s.part("ind2", xl, 288, "R90", "L_LISN_N", "50u")
s.wire(src[0], lisl[1]); s.wire((0, N), lisn[1])
xm = 288
cl = s.part("cap", xm - 16, 16, "R0", "C_LISN_L", "100n")
rl = s.part("res", xm - 16, 80, "R0", "R_LISN_L", "50", win=LEFT)
cn = s.part("cap", xm - 16, 304, "R0", "C_LISN_N", "100n")
rn = s.part("res", xm - 16, 368, "R0", "R_LISN_N", "50", win=LEFT)
s.wire(cl[1], rl[0], (xm + 96, 96)); s.flag((xm + 96, 96), "MEAS_L")
s.wire(cn[1], rn[0], (xm + 96, 384)); s.flag((xm + 96, 384), "MEAS_N")
s.flag(rl[1], "0"); s.flag(rn[1], "0")
s.wire(lisl[0], (xm, L)); s.wire(lisn[0], (xm, N))
# X capacitor.
xx = 496
cx = s.part("cap", xx - 16, 128, "R0", "C_X", "220n")
s.wire((xm, L), (xx, L)); s.wire((xx, L), cx[0])
s.wire((xm, N), (xx, N)); s.wire(cx[1], (xx, N))
# CM choke with damping branch.
xc = 720                                                            # choke pins (xc-16), (xc-96)
cm1 = s.part("ind2", xc, 0, "R90", "L_CM1", "4.7m")
cm2 = s.part("ind2", xc, 288, "R90", "L_CM2", "4.7m")
rcmd = s.part("res", xc, -96, "R90", "R_CMD", "2.07k")             # pins (xc-16,-80), (xc-96,-80)
lcmd = s.part("ind2", xc + 128, -96, "R90", "L_CMD", "9.4m")       # pins (xc+112,-80), (xc+32,-80)
s.wire((xx, L), cm1[1]); s.wire((xx, N), cm2[1])
s.wire(cm1[1], (xc - 96, -80)); s.wire(rcmd[0], lcmd[1]); s.wire(lcmd[0], (xc + 112, L))
s.wire(cm1[0], (xc + 112, L))
# DM inductors and Y capacitors.
xd = 1008
dm1 = s.part("ind2", xd, 0, "R90", "L_DM1", "5u")
dm2 = s.part("ind2", xd, 288, "R90", "L_DM2", "5u")
s.wire((xc + 112, L), dm1[1]); s.wire(cm2[0], dm2[1])
xy = 1088
cy1 = s.part("cap", xy - 16, 16, "R0", "C_Y1", "2.2n")
cy2 = s.part("cap", xy - 16, 304, "R0", "C_Y2", "2.2n")
s.wire(dm1[0], (xy, L)); s.wire(dm2[0], (xy, N))
s.wire(cy1[1], (xy, 112)); s.flag((xy, 112), "0")
s.wire(cy2[1], (xy, 400)); s.flag((xy, 400), "0")
# Bridge.
xa, xb = 1248, 1408
b1 = s.part("diode", xa + 16, 16, "R180", "D_B1", "DBR", win=UP)
b3 = s.part("diode", xa + 16, 80, "R180", "D_B3", "DBR", win=UP)
b2 = s.part("diode", xb + 16, 304, "R180", "D_B2", "DBR", win=UP)
b4 = s.part("diode", xb + 16, 368, "R180", "D_B4", "DBR", win=UP)
s.wire((xy, L), (xa, L)); s.wire((xy, N), (xb, N))
s.wire(b1[1], (xa, BUS)); s.wire(b3[0], (xa, PG))
s.wire(b2[1], (xb, BUS)); s.wire(b4[0], (xb, PG))
xbulk, xdamp, xconv, xend = 1600, 1760, 1920, 2016
s.wire((xa, BUS), (xb, BUS), (xbulk, BUS), (xdamp, BUS), (xconv, BUS), (xend, BUS))
s.wire((xa, PG), (xb, PG), (1520, PG), (xbulk, PG), (xdamp, PG), (xconv, PG), (xend, PG))
s.flag((xend, BUS), "BUS"); s.flag((xend, PG), "PGND")
rb = s.part("res", 1504, 448, "R0", "R_BLEED", "10Meg")
s.wire((1520, PG), rb[0]); s.flag(rb[1], "0")
cb = s.part("cap", xbulk - 16, 128, "R0", "C_BULK", "220u")
s.wire((xbulk, BUS), cb[0]); s.wire(cb[1], (xbulk, PG))
rd = s.part("res", xdamp - 16, -112, "R0", "R_DAMP", "1")
cd = s.part("cap", xdamp - 16, 32, "R0", "C_DAMP", "10u")
s.wire((xdamp, BUS), rd[0]); s.wire(rd[1], cd[0]); s.wire(cd[1], (xdamp, PG))
rload = s.part("res", xconv - 16, 128, "R0", "R_CONV", "180")
s.wire((xconv, BUS), rload[0]); s.wire(rload[1], (xconv, PG))
s.text(0, 560, "!.param ac=1 vin=100 vac=85 fline=50 vbr=2\n.model DBR D(Vfwd={vbr/2} Ron=50m)\nK2 L_CM1 L_CM2 1\n.tran 60m")
s.write(sys.argv[2])
print("written", sys.argv[2])
