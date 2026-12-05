"""Two buildings side by side with different storey heights, in mm, for the split-by-floor
tests: A is the test house (3 storeys of 3 m), B the same house 26 m to the east with
storeys of 3.75 m, and a 0.2 m plaza slab under both. Floor cuts of one building must not
cut the other mid-storey.

    python3 tests/make_two_buildings.py   (writes tests/models/test_two_buildings_mm.stl)
"""
import struct
from pathlib import Path

here = Path(__file__).parent
src = (here / "models/test_house_3storey_mm.stl").read_bytes()
n = struct.unpack_from("<I", src, 80)[0]
tris = [struct.unpack_from("<12f", src, 84 + 50 * i)[3:] for i in range(n)]


def moved(t, dx, kz):
    return tuple(v * kz if k % 3 == 2 else v + dx if k % 3 == 0 else v for k, v in enumerate(t))


def box(x0, y0, z0, x1, y1, z1):
    """12 triangles of an axis-aligned box, outward facing."""
    v = [(x, y, z) for z in (z0, z1) for y in (y0, y1) for x in (x0, x1)]
    q = [(0, 2, 3, 1), (4, 5, 7, 6), (0, 1, 5, 4), (2, 6, 7, 3), (0, 4, 6, 2), (1, 3, 7, 5)]
    out = []
    for a, b, c, d in q:
        out += [v[a] + v[b] + v[c], v[a] + v[c] + v[d]]
    return out


out = list(tris)                                  # A: the house as it is
out += [moved(t, 26000.0, 1.25) for t in tris]    # B: east of it, storeys 25% taller
out += box(-2000, -2000, -300, 48000, 14000, -100)  # plaza under both
body = b"".join(struct.pack("<12fH", 0, 0, 0, *t, 0) for t in out)
hdr = b"two buildings, mm (tests/make_two_buildings.py)".ljust(80, b" ")
(here / "models/test_two_buildings_mm.stl").write_bytes(hdr + struct.pack("<I", len(out)) + body)
print(len(out), "triangles")
