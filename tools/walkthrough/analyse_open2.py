# SPDX-License-Identifier: GPL-3.0-or-later
import sys
from rawread import Raw

r = Raw(sys.argv[1])
t = r.t
T = 10e-6


def window(t0, t1):
    idx = [i for i, x in enumerate(t) if t0 <= x <= t1]
    return idx[0], idx[-1] + 1


def mean(name, i0, i1):
    c = r.col(name)[i0:i1]
    tt = t[i0:i1]
    s = 0.0
    for k in range(1, len(c)):
        s += 0.5 * (c[k] + c[k - 1]) * (tt[k] - tt[k - 1])
    return s / (tt[-1] - tt[0])


def rms(name, i0, i1):
    c = r.col(name)[i0:i1]
    tt = t[i0:i1]
    s = 0.0
    for k in range(1, len(c)):
        s += 0.5 * (c[k] ** 2 + c[k - 1] ** 2) * (tt[k] - tt[k - 1])
    return (s / (tt[-1] - tt[0])) ** 0.5


print('settling: V(out) mean by 250 us block')
for k in range(12):
    i0, i1 = window(k * 250e-6, (k + 1) * 250e-6)
    print(f'  {k * 250:5d}-{(k + 1) * 250:5d} us  V(out) {mean("V(out)", i0, i1):8.4f}  I(L1) {mean("I(L1)", i0, i1):8.4f}')

# last 20 periods
i0, i1 = window(3e-3 - 200e-6, 3e-3)
vout = mean('V(out)', i0, i1)
print(f'\nlast 200 us: V(out) {vout:.4f} V')
for n in [x for x in ('I(L1)', 'I(R_LOAD)', 'I(B_IN)', 'I(L_P)', 'Id(M_MAIN)', 'Id(M_HI)', 'I(D_RST)', 'I(C_OUT1)', 'I(C_OUT2)', 'I(C_IN1)', 'Id(M_R)', 'Id(M_F)') if x in r.names]:
    c = r.col(n)[i0:i1]
    print(f'  {n:12s} mean {mean(n, i0, i1):9.4f}  rms {rms(n, i0, i1):8.4f}  min {min(c):9.4f}  max {max(c):9.4f}')
vd = r.col('V(drain)')[i0:i1]
print(f'  V(drain)     min {min(vd):8.2f} max {max(vd):8.2f}')
# duty from gate
g = r.col('V(g_main)')[i0:i1]
on = sum(1 for x in g if x > 5.0)
print(f'  duty (gate > 5 V, by samples) {on / len(g):.4f}  (sample weighting only)')
# input and output power
vin = float(sys.argv[2]) if len(sys.argv)>2 else 170.0
iin = mean('I(B_IN)', i0, i1)
iout = mean('I(R_LOAD)', i0, i1)
print(f'  Pin {vin * abs(iin):.3f} W  (|I(B_IN)| {abs(iin):.4f} A)')
print(f'  Pout {vout * abs(iout):.3f} W  I(R_LOAD) {iout:.4f}')
print(f'  efficiency {vout * abs(iout) / (vin * abs(iin)):.4f}')
l1 = r.col('I(L1)')[i0:i1]
print(f'  L1 ripple p-p {max(l1) - min(l1):.4f} A')
