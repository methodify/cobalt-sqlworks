#!/usr/bin/env python
"""Make assets/world.bin, the outlines under the map view of a result, from Natural Earth's
1:50m land and country borders (public domain, naturalearthdata.com).

Usage: python scripts/make-world.py <ne_50m_land.geojson> <ne_50m_admin_0_boundary_lines_land.geojson>
Both files are in https://github.com/nvkelso/natural-earth-vector/tree/master/geojson

The file is a list of lines: a kind (u8: 0 land, 1 a hole in it, 2 a border), a number of points
(u32), and the points as longitude and latitude in 180/32767ths of a degree (i16), little endian.
"""
import json, struct, sys

out = bytearray()
counts = [0, 0, 0]


def add(kind, line):
    pts = []
    for p in line:
        q = tuple(max(-32767, min(32767, round(v * 32767 / 180))) for v in p[:2])
        if not pts or pts[-1] != q:
            pts.append(q)
    if len(pts) < (2 if kind == 2 else 4):
        return
    counts[kind] += len(pts)
    out.extend(struct.pack("<BI", kind, len(pts)))
    for q in pts:
        out.extend(struct.pack("<hh", *q))


for f in json.load(open(sys.argv[1], encoding="utf-8"))["features"]:
    g = f["geometry"]
    for poly in g["coordinates"] if g["type"] == "MultiPolygon" else [g["coordinates"]]:
        for i, ring in enumerate(poly):
            add(1 if i else 0, ring)
for f in json.load(open(sys.argv[2], encoding="utf-8"))["features"]:
    g = f["geometry"]
    for line in g["coordinates"] if g["type"] == "MultiLineString" else [g["coordinates"]]:
        add(2, line)
open("assets/world.bin", "wb").write(out)
print(f"{len(out)} bytes; points: land {counts[0]}, holes {counts[1]}, borders {counts[2]}")
