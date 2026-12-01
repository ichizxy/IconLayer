"""Build the original organizer icon; no image dependencies.

Run with Python 3.9+ to update organizer.ico next to this source.
Coordinates are on a 16-unit canvas. Three tiles and an offset warm tile
keep the mark recognizable even at the smallest notification-area size.
"""

from math import hypot
from pathlib import Path
from struct import pack
from zlib import compress, crc32


SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
PLATE = (22, 42, 49)
MINT = (173, 244, 216)
AMBER = (255, 192, 106)
TILES = (
    (3.0, 3.5, 7.0, 7.5, MINT),
    (3.0, 9.0, 7.0, 13.0, MINT),
    (8.5, 9.0, 12.5, 13.0, MINT),
    (9.0, 3.0, 13.0, 7.0, AMBER),
)


def round_rect(x, y, x0, y0, x1, y1, radius):
    if not (x0 <= x <= x1 and y0 <= y <= y1):
        return False
    # Distance to the inner, square-corner rectangle.
    return hypot(max(x0 + radius - x, x - x1 + radius, 0),
                 max(y0 + radius - y, y - y1 + radius, 0)) <= radius


def sample(x, y):
    if not round_rect(x, y, 0.5, 0.5, 15.5, 15.5, 3.35):
        return None
    for x0, y0, x1, y1, ink in TILES:
        if round_rect(x, y, x0, y0, x1, y1, 0.75):
            return ink
    return PLATE


def pixels(size):
    # Matching coverage samples at all output sizes keep the mark centered.
    samples = 4 if size > 64 else 8
    step = 16 / size / samples
    rows = []
    for y in range(size):
        row = []
        for x in range(size):
            hits = [
                color
                for j in range(samples)
                for i in range(samples)
                if (color := sample((x * samples + i + 0.5) * step,
                                    (y * samples + j + 0.5) * step)) is not None
            ]
            if hits:
                rgb = tuple(round(sum(channel) / len(hits)) for channel in zip(*hits))
                row.append((*rgb, round(255 * len(hits) / samples**2)))
            else:
                row.append((0, 0, 0, 0))
        rows.append(row)
    return rows


def dib(rows):
    edge = len(rows)
    stride = ((edge + 31) // 32) * 4
    rgba = bytearray()
    mask = bytearray()
    for row in reversed(rows):
        transparent = bytearray(stride)
        for x, (r, g, b, a) in enumerate(row):
            rgba.extend((b, g, r, a))
            if not a:
                transparent[x // 8] |= 0x80 >> (x % 8)
        mask.extend(transparent)
    return pack("<IiiHHIIIIII", 40, edge, 2 * edge, 1, 32, 0, 0, 0, 0, 0, 0) + rgba + mask


def png(rows):
    def chunk(tag, data):
        return pack(">I", len(data)) + tag + data + pack(">I", crc32(tag + data))

    edge = len(rows)
    raw = b"".join(b"\0" + bytes(c for px in row for c in px) for row in rows)
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", pack(">IIBBBBB", edge, edge, 8, 6, 0, 0, 0))
            + chunk(b"IDAT", compress(raw, 9))
            + chunk(b"IEND", b""))


def build():
    images = [dib(pixels(n)) if n < 256 else png(pixels(n)) for n in SIZES]
    cursor = 6 + 16 * len(images)
    headers = [pack("<HHH", 0, 1, len(images))]
    for edge, image in zip(SIZES, images):
        headers.append(pack("<BBBBHHII", edge % 256, edge % 256, 0, 0, 1, 32,
                            len(image), cursor))
        cursor += len(image)
    return b"".join(headers + images)


if __name__ == "__main__":
    Path(__file__).with_name("organizer.ico").write_bytes(build())
