# SPDX-License-Identifier: GPL-3.0-or-later
"""Minimal reader for an LTspice transient .raw file (binary, not compressed). Pure Python."""
import struct
import sys
from array import array


class Raw:
    def __init__(self, path):
        with open(path, 'rb') as f:
            data = f.read()
        enc, i, key = 'ascii', -1, b''
        for e in ('utf-16-le', 'ascii'):
            key = 'Binary:\n'.encode(e)
            i = data.find(key)
            if i > 0:
                enc = e
                break
        head = data[:i].decode(enc, errors='ignore')
        body = data[i + len(key):]
        lines = head.splitlines()
        self.nvar = int([l for l in lines if l.startswith('No. Variables')][0].split(':')[1])
        j = [k for k, l in enumerate(lines) if l.startswith('Variables')][0]
        self.names = [lines[j + 1 + k].split()[1] for k in range(self.nvar)]
        rec = 8 + 4 * (self.nvar - 1)
        self.n = len(body) // rec
        body = body[:self.n * rec]
        self.stride = rec // 4
        self.f32 = array('f')
        self.f32.frombytes(body)
        t = []
        off = 0
        for _ in range(self.n):
            t.append(abs(struct.unpack_from('<d', body, off)[0]))
            off += rec
        self.t = t

    def col(self, name):
        k = self.names.index(name)
        if k == 0:
            return self.t
        return list(self.f32[2 + (k - 1)::self.stride])

    def find(self, sub):
        return [n for n in self.names if sub.lower() in n.lower()]


if __name__ == '__main__':
    r = Raw(sys.argv[1])
    print(r.nvar, 'vars,', r.n, 'points; t end', r.t[-1])
    print(r.names)
