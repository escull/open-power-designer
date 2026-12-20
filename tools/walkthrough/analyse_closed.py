# SPDX-License-Identifier: GPL-3.0-or-later
import sys
from rawread import Raw

r = Raw(sys.argv[1])
r.t = [x + 2.4e-3 for x in r.t]
t = r.t
print(r.n, 'points', t[0], '->', t[-1])
print([n for n in r.names if n.lower().startswith(('v(out', 'v(comp', 'v(fb', 'i(i_step', 'i(r_load', 'v(q', 'v(rst'))])
vout = r.col('V(out)')


def idx(t0):
    lo, hi = 0, len(t) - 1
    while lo < hi:
        m = (lo + hi) // 2
        if t[m] < t0:
            lo = m + 1
        else:
            hi = m
    return lo


def block_mean(c, t0, t1):
    i0, i1 = idx(t0), idx(t1)
    s = 0.0
    for k in range(i0 + 1, i1):
        s += 0.5 * (c[k] + c[k - 1]) * (t[k] - t[k - 1])
    return s / (t[i1 - 1] - t[i0])


print('V(out), mean over 100 us blocks (10 periods):')
t0 = 2.4e-3
while t0 < 8.99e-3:
    print(f'  {t0 * 1e3:5.2f}-{(t0 + 100e-6) * 1e3:5.2f} ms  {block_mean(vout, t0, t0 + 100e-6):8.4f} V')
    t0 += 100e-6 if t0 < 3.6e-3 or t0 > 5.9e-3 and t0 < 6.9e-3 else 300e-6


def extreme(t0, t1):
    i0, i1 = idx(t0), idx(t1)
    seg = vout[i0:i1]
    return min(seg), max(seg)


# one-period averages to find the dip (remove switching ripple)
def period_means(t0, t1):
    out = []
    a = t0
    while a < t1:
        out.append((a, block_mean(vout, a, a + 10e-6)))
        a += 10e-6
    return out


pre = block_mean(vout, 2.7e-3, 3.0e-3)
print(f'\nbefore the step (2.7-3.0 ms): {pre:.4f} V')
pm = period_means(3.0e-3, 3.6e-3)
lo = min(pm, key=lambda x: x[1])
print(f'step 2 A -> 4 A at 3 ms: lowest period mean {lo[1]:.4f} V at {1e3 * lo[0]:.3f} ms  ({100 * (lo[1] - pre) / pre:+.2f} %)')
mid = block_mean(vout, 5.5e-3, 6.0e-3)
print(f'settled at 4 A (5.5-6.0 ms): {mid:.4f} V')
pm2 = period_means(6.0e-3, 6.6e-3)
hi = max(pm2, key=lambda x: x[1])
print(f'release 4 A -> 2 A at 6 ms: highest period mean {hi[1]:.4f} V at {1e3 * hi[0]:.3f} ms ({100 * (hi[1] - pre) / pre:+.2f} %)')
fin = block_mean(vout, 8.5e-3, 9.0e-3)
print(f'final (8.5-9.0 ms): {fin:.4f} V')
# time back within 0.5 % of the final value after each step
for name, t_start in (('step', 3.0e-3), ('release', 6.0e-3)):
    ref = fin if name == 'release' else mid
    last_out = None
    for a, m in period_means(t_start, t_start + 2.5e-3):
        if abs(m - ref) > 0.005 * ref:
            last_out = a
    print(f'{name}: last period outside 0.5 % of {ref:.3f} V ends at {1e3 * ((last_out or t_start) + 10e-6 - t_start):.2f} ms after the edge')
