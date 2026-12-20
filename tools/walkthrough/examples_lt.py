#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Run the LTspice files of the example requirements and compare each output with its target.

The files and `targets.txt` come from the ignored test `write_example_ltspice` (opd-app): `<name>.asc` open loop,
`<name>.cl.asc` closed loop with the 50 % -> 100 % -> 50 % load step. Usage:

    python3 -I examples_lt.py <folder> [name part ...] [--skip part] [--tstop 8m] [--jobs 4]

The LLC's closed-loop files at 400 V are scheduled for 100 ms or more per step window (`tset`) and take hours; edit `tset=15m` in the `.net` for those.
A name part `.cl` selects the closed-loop files, `.lo` / `.hi` the corner; without one every file runs.

Each file is netlisted, only the output voltages are saved, and the mean over the last fifth of the run is compared
with the target; `drift` is its change from the fifth before (a run that has not settled shows here; the flyback's
examples need `--tstop 30m`, the others settle in 10 ms). PFC files are
read as V(OUT) - V(PGND) and averaged over the last two line periods.
"""
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from rawread import Raw  # noqa: E402

LT = os.path.expanduser('~/.wine/drive_c/Program Files/ADI/LTspice/LTspice.exe')
TIMEOUT = 3000


def lt(folder, *args):
    subprocess.run(['wine', LT, *args], cwd=folder, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=TIMEOUT)


def run(folder, name, tstop):
    lt(folder, '-netlist', name + '.asc')
    net = os.path.join(folder, name + '.net')
    with open(net, encoding='latin-1') as f:
        lines = f.read().replace('\r', '').split('\n')
    outs = [n for n in ('out', 'out1', 'out2') if any(n in l.lower().split() for l in lines if not l.startswith(('*', ';', '.')))]
    if tstop:
        # The run length is the `tstop` parameter; the PFC's is a number of line cycles and stays.
        lines = [re.sub(r'\btstop=[0-9.]+[mu]?(?=\s|$)', f'tstop={tstop}', l) if l.lower().startswith('.param') else l for l in lines]
    save = [f'V({n})' for n in outs]
    if 'Pfc' in name:
        # The bus is V(OUT) against the primary return, which swings with the line against earth. A 40 ns largest step is
        # enough for the mean (the file's 10 ns is for emissions) and several times quicker.
        save.append('V(pgnd)')
        lines = [l.replace('dtmax=10n', 'dtmax=40n') if l.lower().startswith('.param') else l for l in lines]
    at = next(i for i, l in enumerate(lines) if l.lower().startswith('.backanno'))
    lines.insert(at, '.save ' + ' '.join(save))
    with open(net, 'w', encoding='latin-1') as f:
        f.write('\n'.join(lines))
    lt(folder, '-b', name + '.net')


def mean(t, v, a, b):
    area = span = 0.0
    for i in range(1, len(t)):
        if t[i - 1] >= a and t[i] <= b:
            dt = t[i] - t[i - 1]
            area += 0.5 * (v[i] + v[i - 1]) * dt
            span += dt
    return area / span if span else float('nan')


def analyse(folder, name):
    r = Raw(os.path.join(folder, name + '.raw'))
    t = r.col(r.names[0])
    end = t[-1]
    out = {n: r.col(n) for n in r.names[1:]}
    if 'Pfc' in name:
        pgnd = out.pop(next(n for n in out if n.lower() == 'v(pgnd)'))
        out = {n: [a - b for a, b in zip(v, pgnd)] for n, v in out.items()}
        # Two whole line periods of the 50 Hz examples: the bus ripples at twice the line frequency.
        w = 2.0 / 50.0
    else:
        w = 0.2 * end
    return end, {n: (mean(t, v, end - w, end), mean(t, v, end - 2 * w, end - w)) for n, v in out.items()}


def tset_of(folder, name):
    """The closed-loop file's step time (the `tset` parameter, seconds)."""
    with open(os.path.join(folder, name + '.net'), encoding='latin-1') as f:
        m = re.search(r'\btset=([0-9.]+)([mu]?)', f.read())
    return float(m.group(1)) * {'m': 1e-3, 'u': 1e-6, '': 1.0}[m.group(2)]


def analyse_closed(folder, name, target):
    """Load step 50 % -> 100 % at tset and back at 2 tset, in switching-ripple-free means (20 us sliding window)."""
    r = Raw(os.path.join(folder, name + '.raw'))
    tset = tset_of(folder, name)
    t = [x + 0.8 * tset for x in r.col(r.names[0])]
    v = r.col(next(n for n in r.names[1:] if n.lower() in ('v(out)', 'v(out1)')))
    cum = [0.0]
    for i in range(1, len(t)):
        cum.append(cum[-1] + 0.5 * (v[i] + v[i - 1]) * (t[i] - t[i - 1]))
    from bisect import bisect_left

    def at(x):
        i = min(max(bisect_left(t, x), 1), len(t) - 1)
        return cum[i - 1] + (cum[i] - cum[i - 1]) * (x - t[i - 1]) / (t[i] - t[i - 1])

    w = 20e-6

    def sm(x):
        return (at(x) - at(x - w)) / w

    def mean_over(a, b):
        return (at(b) - at(a)) / (b - a)

    def series(a, b):
        n = max(int((b - a) / 5e-6), 2)
        return [(a + (b - a) * k / n, sm(a + (b - a) * k / n)) for k in range(1, n + 1)]

    pct = lambda x: (abs(x) / target - 1.0) * 100.0
    pre = mean_over(0.7 * tset, tset)
    step = series(tset, 2 * tset)
    rel = series(2 * tset, 3 * tset - 2e-6)
    hi = mean_over(1.8 * tset, 2 * tset)
    fin = mean_over(2.8 * tset, 3 * tset - 2e-6)
    # Outputs may be negative: everything in magnitudes, against the pre-step level (dip) and the settled level (overshoot).
    dip = min(abs(x) for _, x in step) - abs(pre)
    over = max(abs(x) for _, x in rel) - abs(fin)

    def settle(seq, ref, t_edge):
        last = [a for a, x in seq if abs(abs(x) - abs(ref)) > 0.01 * abs(ref)]
        return (max(last) - t_edge) * 1e3 if last else 0.0

    def ripple(seq):
        tail = [abs(x) for _, x in seq[int(0.7 * len(seq)):]]
        return (max(tail) - min(tail)) / abs(target) * 100.0

    return (f'pre {pct(pre):+6.2f} %  dip {dip / target * 100.0:+6.2f} %  at 100 % {pct(hi):+6.2f} %  '
            f'overshoot {over / target * 100.0:+6.2f} %  final {pct(fin):+6.2f} %  '
            f'settle {settle(step, hi, tset):5.2f} / {settle(rel, fin, 2 * tset):5.2f} ms of {tset * 1e3:.2f}  '
            f'ripple {ripple(step):.2f} / {ripple(rel):.2f} %')


def main():
    args = sys.argv[1:]
    tstop, jobs = None, 4
    if '--tstop' in args:
        i = args.index('--tstop')
        tstop = args[i + 1]
        del args[i:i + 2]
    if '--jobs' in args:
        i = args.index('--jobs')
        jobs = int(args[i + 1])
        del args[i:i + 2]
    skip = []
    while '--skip' in args:
        i = args.index('--skip')
        skip.append(args[i + 1])
        del args[i:i + 2]
    folder = os.path.abspath(args[0])
    targets = {}
    with open(os.path.join(folder, 'targets.txt')) as f:
        for line in f:
            name, vout, vin = line.split()
            targets[name] = (float(vout), float(vin))
    names = [n for n in targets if (not args[1:] or any(p in n for p in args[1:])) and not any(p in n for p in skip)]

    def one(name):
        try:
            run(folder, name, tstop)
            if name.endswith('.cl'):
                return f'{name:34} target {targets[name][0]:5.1f} V  ' + analyse_closed(folder, name, targets[name][0])
            end, out = analyse(folder, name)
        except Exception as e:  # a failed run must not stop the rest
            return f'{name:34} FAILED {type(e).__name__}: {e}'
        vout = targets[name][0]
        parts = []
        for n, (m, before) in out.items():
            # The second flyback output has its own target (5 V), printed as read.
            if n.lower() == 'v(out2)':
                parts.append(f'out2 {m:8.3f} V')
                continue
            err = (abs(m) / vout - 1.0) * 100.0
            parts.append(f'{m:9.3f} V  {err:+7.2f} %  drift {(m - before) / vout * 100.0:+6.2f} %')
        return f'{name:34} target {vout:5.1f} V  ' + '  '.join(parts) + f'  ({end * 1e3:.1f} ms)'

    with ThreadPoolExecutor(jobs) as pool:
        for line in pool.map(one, names):
            print(line, flush=True)


if __name__ == '__main__':
    main()
