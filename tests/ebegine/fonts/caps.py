#!/usr/bin/env python3
"""Writes DroidSansCaps.ttf: Droid Sans with only the space and the capitals A to Z, for
the tests of a font that falls back to another for what it lacks. Standard library only.

    python3 caps.py ../../../vendor/ebegine/examples/2d/assets/DroidSans.ttf DroidSansCaps.ttf
"""
import struct
import sys

KEEP = [0x20] + list(range(0x41, 0x5B))


def tables(data):
    count = struct.unpack(">H", data[4:6])[0]
    found = {}
    for i in range(count):
        tag, _, offset, length = struct.unpack(">4sIII", data[12 + 16 * i:28 + 16 * i])
        found[tag.decode()] = data[offset:offset + length]
    return found


def glyph_of(cmap, codepoint):
    count = struct.unpack(">H", cmap[2:4])[0]
    for i in range(count):
        platform, encoding, offset = struct.unpack(">HHI", cmap[4 + 8 * i:12 + 8 * i])
        if platform == 3 and encoding == 1 and struct.unpack(">H", cmap[offset:offset + 2])[0] == 4:
            sub = cmap[offset:]
            segs = struct.unpack(">H", sub[6:8])[0] // 2
            ends = struct.unpack(">%dH" % segs, sub[14:14 + 2 * segs])
            base = 16 + 2 * segs
            starts = struct.unpack(">%dH" % segs, sub[base:base + 2 * segs])
            deltas = struct.unpack(">%dh" % segs, sub[base + 2 * segs:base + 4 * segs])
            ranges_at = base + 4 * segs
            ranges = struct.unpack(">%dH" % segs, sub[ranges_at:ranges_at + 2 * segs])
            for s in range(segs):
                if starts[s] <= codepoint <= ends[s]:
                    if ranges[s] == 0:
                        return (codepoint + deltas[s]) & 0xFFFF
                    at = ranges_at + 2 * s + ranges[s] + 2 * (codepoint - starts[s])
                    g = struct.unpack(">H", sub[at:at + 2])[0]
                    return (g + deltas[s]) & 0xFFFF if g else 0
            return 0
    raise SystemExit("no Unicode cmap of format 4")


def main(source, target):
    data = open(source, "rb").read()
    t = tables(data)
    long_loca = struct.unpack(">h", t["head"][50:52])[0] == 1
    count = struct.unpack(">H", t["maxp"][4:6])[0]
    loca = struct.unpack(">%d%s" % (count + 1, "I" if long_loca else "H"), t["loca"])
    if not long_loca:
        loca = [x * 2 for x in loca]
    metrics_count = struct.unpack(">H", t["hhea"][34:36])[0]

    def metric(g):
        i = min(g, metrics_count - 1)
        advance = struct.unpack(">H", t["hmtx"][4 * i:4 * i + 2])[0]
        if g < metrics_count:
            lsb = struct.unpack(">h", t["hmtx"][4 * g + 2:4 * g + 4])[0]
        else:
            at = 4 * metrics_count + 2 * (g - metrics_count)
            lsb = struct.unpack(">h", t["hmtx"][at:at + 2])[0]
        return advance, lsb

    old = [0] + [glyph_of(t["cmap"], c) for c in KEEP]
    glyf = b""
    offsets = []
    hmtx = b""
    for g in old:
        piece = t["glyf"][loca[g]:loca[g + 1]]
        if piece and struct.unpack(">h", piece[:2])[0] < 0:
            raise SystemExit("glyph %d is composite" % g)
        offsets.append(len(glyf))
        glyf += piece + b"\0" * (-len(piece) % 4)
        hmtx += struct.pack(">Hh", *metric(g))
    offsets.append(len(glyf))
    n = len(old)

    # one segment per character kept, then the 0xFFFF one
    segs = len(KEEP) + 1
    power = 1
    while power * 2 <= segs:
        power *= 2
    body = struct.pack(">HHHH", 2 * segs, 2 * power, power.bit_length() - 1, 2 * segs - 2 * power)
    body += struct.pack(">%dH" % segs, *(KEEP + [0xFFFF])) + b"\0\0"
    body += struct.pack(">%dH" % segs, *(KEEP + [0xFFFF]))
    deltas = [(i + 1 - c) & 0xFFFF for i, c in enumerate(KEEP)] + [1]
    body += struct.pack(">%dH" % segs, *deltas) + struct.pack(">%dH" % segs, *([0] * segs))
    sub = struct.pack(">HHH", 4, 6 + len(body), 0) + body
    cmap = struct.pack(">HHHHI", 0, 1, 3, 1, 12) + sub

    head = t["head"][:8] + b"\0\0\0\0" + t["head"][12:50] + struct.pack(">h", 1) + t["head"][52:]
    maxp = t["maxp"][:4] + struct.pack(">H", n) + t["maxp"][6:]
    hhea = t["hhea"][:34] + struct.pack(">H", n)
    out = {
        "cmap": cmap, "glyf": glyf, "head": head, "hhea": hhea, "hmtx": hmtx,
        "loca": struct.pack(">%dI" % (n + 1), *offsets), "maxp": maxp,
        "name": t["name"], "OS/2": t["OS/2"],
        "post": struct.pack(">I", 0x00030000) + t["post"][4:32],
    }
    tags = sorted(out)
    power = 1
    while power * 2 <= len(tags):
        power *= 2
    font = struct.pack(">IHHHH", 0x00010000, len(tags), 16 * power, power.bit_length() - 1, 16 * len(tags) - 16 * power)
    offset = 12 + 16 * len(tags)
    directory = b""
    blobs = b""
    for tag in tags:
        blob = out[tag]
        directory += struct.pack(">4sIII", tag.encode(), 0, offset + len(blobs), len(blob))
        blobs += blob + b"\0" * (-len(blob) % 4)
    open(target, "wb").write(font + directory + blobs)


main(sys.argv[1], sys.argv[2])
