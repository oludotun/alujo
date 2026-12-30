"""Regenerate test data with Python and mpmath 1.3.0. No dependency in the build."""
from pathlib import Path
import struct

import mpmath as mp

mp.mp.dps = 100


def bits(value):
    # Big-endian hex is just a printable bit pattern, independent of host byte order.
    return struct.pack(">f", float(value)).hex()


def exact(value):
    return mp.mpf(struct.unpack(">f", bytes.fromhex(bits(value)))[0])


def vectors():
    grid = [i / 8 for i in range(-32, 33)]
    around_zero = [-2**-126, -2**-149, 2**-149, 2**-126]
    for name in ("sin", "cos", "tan", "tanh", "exp", "exp2", "ln", "log2"):
        fn = {"log2": lambda x: mp.log(x, 2), "exp2": lambda x: mp.power(2, x)}.get(name)
        if fn is None:
            fn = getattr(mp, name)
        inputs = grid + around_zero
        if name in ("ln", "log2"):
            inputs = [x for x in inputs if x > 0] + [1 - 2**-24, 1 + 2**-23, 2**127]
        elif name in ("exp", "exp2"):
            inputs += [-150, -149, -100, -88, 80, 88]
        else:
            inputs += [mp.pi / 2, mp.pi, 2**24, 2**100]
        for x in map(exact, inputs):
            yield name, bits(x), bits(0), bits(fn(x))
    for a in map(exact, grid):
        for b in map(exact, [-3.5, -1, 0.5, 3]):
            yield "atan2", bits(a), bits(b), bits(mp.atan2(a, b))
            if a > 0:
                yield "pow", bits(a), bits(b), bits(mp.power(a, b))


if __name__ == "__main__":
    dest = Path(__file__).resolve().parents[1] / "crates/dsp/tests/reference.txt"
    dest.write_text("".join(" ".join(row) + "\n" for row in vectors()),
                    encoding="ascii", newline="\n")
