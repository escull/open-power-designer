# SPDX-License-Identifier: GPL-3.0-or-later
"""Tiny .asc layout helper (prototype of the Rust generator): place symbols, draw wires, check that every
wire end lands on a pin or another wire, write the file."""

PINS = {
    "res": [(16, 16), (16, 96)], "ind2": [(16, 16), (16, 96)], "cap": [(16, 0), (16, 64)],
    "diode": [(16, 0), (16, 64)], "nmos": [(48, 0), (0, 80), (48, 96)],
    "voltage": [(0, 16), (0, 96)], "bv": [(0, 16), (0, 96)], "current": [(0, 0), (0, 80)],
    "bi": [(0, 0), (0, 80)], "f": [(0, 0), (0, 80)], "fra": [(0, -64), (0, 0)],
    # S, R, Q, common (the unused /Q at (64, 96) is tied to common by LTspice).
    "Digital" + chr(92) * 2 + "srflop": [(-48, 48), (-48, 96), (48, 48), (-48, 128)],
}
# Label windows per (symbol, rotation) that read well (from LTspice's examples and our tests).
WIN = {
    ("res", "R90"): ["WINDOW 0 0 56 VBottom 2", "WINDOW 3 32 56 VTop 2"],
    ("diode", "R270"): ["WINDOW 0 32 32 VTop 2", "WINDOW 3 0 32 VBottom 2"],
    ("diode", "R90"): ["WINDOW 0 0 32 VBottom 2", "WINDOW 3 32 32 VTop 2"],
    ("voltage", "R0"): ["WINDOW 0 -40 40 Right 2", "WINDOW 3 -40 72 Right 2"],
    ("ind2", "R180"): ["WINDOW 0 -24 72 Right 2", "WINDOW 3 -24 40 Right 2"],
    ("ind2", "R0"): ["WINDOW 0 -8 40 Right 2", "WINDOW 3 -8 72 Right 2"],
    ("cap", "R90"): ["WINDOW 0 0 32 VBottom 2", "WINDOW 3 32 32 VTop 2"],
    ("ind2", "R90"): ["WINDOW 0 0 56 VBottom 2", "WINDOW 3 32 56 VTop 2"],
    ("bv", "R0"): ["WINDOW 0 -24 40 Right 2", "WINDOW 3 -24 72 Right 2"],
}


def rot(p, r):
    x, y = p
    return {"R0": (x, y), "R90": (-y, x), "R180": (-x, -y), "R270": (y, -x), "M0": (-x, y)}[r]


class Sheet:
    def __init__(self):
        self.syms, self.wires, self.flags, self.texts, self.lines, self.pins = [], [], [], [], [], []

    def part(self, sym, x, y, r, name, value="", win=None, extra=()):
        pins = [(x + rot(p, r)[0], y + rot(p, r)[1]) for p in PINS[sym]]
        self.pins += pins
        w = win if win is not None else WIN.get((sym, r), [])
        out = [f"SYMBOL {sym} {x} {y} {r}"] + w + [f"SYMATTR InstName {name}"]
        if value:
            out.append(f"SYMATTR Value {value}")
        if sym == "ind2":
            out.append("SYMATTR Type ind")
        out += list(extra)
        self.syms.append("\n".join(out))
        return pins

    def wire(self, *pts):
        for a, b in zip(pts, pts[1:]):
            assert a[0] == b[0] or a[1] == b[1], f"not straight {a} {b}"
            self.wires.append((a, b))

    def flag(self, p, name):
        self.flags.append((p, name))

    def text(self, x, y, t):
        t = t.replace(chr(10), chr(92) + "n")  # LTspice: one TEXT line, line breaks written as backslash-n
        self.texts.append(f"TEXT {x} {y} Left 2 {t}")

    def line(self, x1, y1, x2, y2):
        self.lines.append(f"LINE Normal {x1} {y1} {x2} {y2} 0")

    def check(self):
        ends = [p for w in self.wires for p in w]
        bad = []
        for p in ends:
            on_pin = p in self.pins
            other = sum(1 for e in ends if e == p) > 1
            on_flag = any(f[0] == p for f in self.flags)
            if not (on_pin or other or on_flag):
                bad.append(p)
        assert not bad, f"dangling wire ends {bad}"

    def write(self, path):
        self.check()
        s = ["Version 4", "SHEET 1 2000 1000"]
        s += [f"WIRE {a[0]} {a[1]} {b[0]} {b[1]}" for a, b in self.wires]
        s += [f"FLAG {p[0]} {p[1]} {n}" for p, n in self.flags]
        s += self.syms + self.lines + self.texts
        open(path, "w").write("\n".join(s) + "\n")
