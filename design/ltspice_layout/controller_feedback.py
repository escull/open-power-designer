# SPDX-License-Identifier: GPL-3.0-or-later
"""Step 7b: feedback (secondary side) and the behavioural controller (primary side, on PGND), more room."""
import sys
sys.path.insert(0, sys.argv[1])
from asclay import Sheet

s = Sheet()
LATCH = "Digital" + chr(92) * 2 + "srflop"
RIGHT = []                                                   # default labels: right of the part
LEFT = ["WINDOW 0 -8 40 Right 2", "WINDOW 3 -8 72 Right 2"]


def stub(p, name, dx):
    q = (p[0] + dx, p[1])
    s.wire(p, q)
    s.flag(q, name)


# ---- Feedback, secondary side (ground = 0) ----
s.text(-128, -320, ";FEEDBACK (tab 7), secondary side")
fra = s.part("fra", 0, 0, "R0", "@1", "", win=RIGHT, extra=[
    "SYMATTR SpiceLine delay=5.7m fstart=189 fend=6.05k oct=2 fcoarse=378 nmax=2 pp0=300m pp1=75m f0=378 f1=3.03k tavgmin=1m tsettle=1.32m"])
s.wire(fra[0], (0, -128)); stub((0, -128), "OUT1", -64)
rfbt = s.part("res", -16, 16, "R0", "R_FBT", "38.3k", win=LEFT)    # (0,32) (0,112)
rfbb = s.part("res", -16, 160, "R0", "R_FBB", "10k", win=LEFT)     # (0,176) (0,256)
s.wire(fra[1], (0, 16), rfbt[0]); stub((0, 16), "FB", 64)
REF = (0, 144)
s.wire(rfbt[1], REF, rfbb[0])
s.flag(rfbb[1], "0")
K = (480, 144)
rcomp = s.part("res", 464, 128, "R90", "R_COMP", "160k")          # (448,144) (368,144)
ccomp = s.part("cap", 304, 128, "R90", "C_COMP", "12n")            # (304,144) (240,144)
s.wire(K, rcomp[0]); s.wire(rcomp[1], ccomp[0]); s.wire(ccomp[1], (96, 144), REF)
chf = s.part("cap", 368, 288, "R90", "C_HF", "120p")               # (368,304) (304,304)
s.wire(K, (480, 304), chf[0]); s.wire(chf[1], (96, 304), (96, 144))
tl = s.part("bi", 640, 144, "R0", "B_TL431", "I=limit(1*(V(REF)-2.495),0,100m)*tanh(max(V(K),0)/0.2)",
            win=["WINDOW 0 24 40 Left 2", "WINDOW 3 -48 128 Left 2"])
s.wire(K, (560, 144), (640, 144)); s.flag((560, 144), "K")
s.flag(tl[1], "0")
s.flag(REF, "REF")
vled = s.part("voltage", 480, 48, "R0", "V_LED", "0", win=["WINDOW 0 40 24 Left 2", "WINDOW 3 40 56 Left 2"])  # + (480,64) - (480,144)
dled = s.part("diode", 464, -48, "R0", "D_LED", "DLED")            # anode (480,-48) cathode (480,16)
rd = s.part("res", 464, -176, "R0", "R_D", "4.7k")                 # (480,-160) (480,-80)
s.wire(dled[1], vled[0]); s.wire(rd[1], dled[0])
vleds = s.part("voltage", 720, -208, "R0", "V_LEDS", "10", win=RIGHT)  # + (720,-192) - (720,-112)
s.wire(rd[0], (480, -192), (720, -192))
s.flag(vleds[1], "0")

# ---- Controller, primary side (all on PGND) ----
X0 = 1472
s.text(X0 - 160, -320, ";CONTROLLER (behavioural 384x), primary side: every return is PGND")
eqs = [
    ("voltage", "V_CLK", "PULSE(0 1 0 1n 1n 20n {tsw})", "CLK"),
    ("voltage", "V_SAW", "PULSE(0 1 0 {tsw-2n} 1n 0 {tsw})", "SAW"),
    ("bv", "B_CSX", "V=V(CS,PGND)+150m*V(SAW,PGND)", "CSX"),
    ("bv", "B_TH", "V=limit((V(COMP,PGND)-1.4)/3,0,1)", "TH"),
    ("bv", "B_RST", "V=if(V(SAW,PGND)>0.5,1,if((V(SAW,PGND)>0.015)&(V(CSX,PGND)>V(TH,PGND)),1,0))", "RST"),
]
for k, (sym, name, val, out) in enumerate(eqs):
    y = -256 + 144 * k
    p = s.part(sym, X0, y, "R0", name, val, win=RIGHT)
    stub(p[0], out, -64)
    s.wire(p[1], (X0, y + 112)); stub((X0, y + 112), "PGND", -64)
# Latch, gate driver, gate resistor (below the list).
Y1 = 560
la = s.part(LATCH, X0 + 48, Y1, "R0", "A_LATCH", "", win=RIGHT, extra=["SYMATTR SpiceLine Trise=5n"])
stub(la[0], "CLK", -64); stub(la[1], "RST", -64); stub(la[3], "PGND", -64)
stub(la[2], "Q", 64)
xd = X0 + 320
drv = s.part("bv", xd, Y1, "R0", "B_DRV", "V={vgs}*V(Q,PGND)", win=["WINDOW 0 24 104 Left 2", "WINDOW 3 24 136 Left 2"])
rg = s.part("res", xd + 208, Y1 - 16, "R90", "R_G", "15")           # (xd+192,Y1) (xd+112,Y1)
s.wire(drv[0], (xd, Y1), rg[1]); stub(rg[0], "GATE", 64)
s.wire(drv[1], (xd, Y1 + 112)); stub((xd, Y1 + 112), "PGND", -64)
# COMP: 5 V pull-up, the optocoupler (current source + its capacitance).
Y2 = 848
vp = s.part("voltage", X0, Y2, "R0", "V_PULL", "5")      # + (X0,Y2+16) - (X0,Y2+96)
rp = s.part("res", X0 + 144, Y2, "R0", "R_PULL", "4.7k")          # (X0+160,Y2+16) (X0+160,Y2+96)
s.wire(vp[0], (X0, Y2 - 16), (X0 + 160, Y2 - 16), rp[0])
s.wire(vp[1], (X0, Y2 + 128)); stub((X0, Y2 + 128), "PGND", -64)
yc = Y2 + 128
co = s.part("cap", X0 + 304, yc, "R0", "C_OPTO", "3.39n")          # (X0+320,yc) (X0+320,yc+64)
fo = s.part("f", X0 + 528, yc, "R0", "F_OPTO", "V_LED 1")          # (X0+528,yc) (X0+528,yc+80)
s.wire(rp[1], (X0 + 160, yc), (X0 + 320, yc), (X0 + 528, yc), (X0 + 784, yc)); s.flag((X0 + 784, yc), "COMP")
s.wire(co[1], (X0 + 320, yc + 112)); s.wire(fo[1], (X0 + 528, yc + 112))
s.wire((X0 + 320, yc + 112), (X0 + 528, yc + 112)); stub((X0 + 320, yc + 112), "PGND", -64)
s.text(-128, 560, "!.param tsw=10u vgs=12\n.model DLED D(Vfwd=1.2 Ron=5)")
s.write(sys.argv[2])
print("written", sys.argv[2])
