#!/usr/bin/env python3
"""Regenerates every app icon from assets/icon.svg:

- assets/PostHu-SGX.icns  the macOS app (needs macOS's iconutil)
- assets/posthu-sgx.ico   the Windows .exe, built into it by
                          crates/frontend/build.rs
- assets/posthu-sgx.png   256 x 256, for Linux desktop menus
- assets/window-icon.rgba 128 x 128 raw RGBA pixels, the window icon on
                          Windows and Linux (no image decoder needed)

Needs rsvg-convert (from librsvg) and the Python standard library. The
results are committed, so building the app needs none of these tools.
"""

import pathlib
import shutil
import struct
import subprocess
import sys
import tempfile
import zlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
ASSETS = ROOT / "assets"
SVG = ASSETS / "icon.svg"


def render(size: int, dest: pathlib.Path) -> bytes:
    subprocess.run(
        ["rsvg-convert", "-w", str(size), "-h", str(size), str(SVG), "-o", str(dest)],
        check=True,
    )
    return dest.read_bytes()


def png_to_rgba(png: bytes) -> tuple[int, int, bytes]:
    """Decodes the 8-bit RGBA, non-interlaced PNGs rsvg-convert writes."""
    assert png[:8] == b"\x89PNG\r\n\x1a\n", "not a PNG"
    pos, idat = 8, b""
    width = height = 0
    while pos < len(png):
        (length,) = struct.unpack(">I", png[pos : pos + 4])
        kind = png[pos + 4 : pos + 8]
        data = png[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, depth, colour, _, _, interlace = struct.unpack(">IIBBBBB", data)
            assert (depth, colour, interlace) == (8, 6, 0), "expected 8-bit RGBA"
        elif kind == b"IDAT":
            idat += data
        pos += 12 + length
    raw = zlib.decompress(idat)
    stride = width * 4
    out = bytearray()
    prev = bytearray(stride)
    for y in range(height):
        start = y * (stride + 1)
        filt = raw[start]
        line = bytearray(raw[start + 1 : start + 1 + stride])
        for i in range(stride):
            a = line[i - 4] if i >= 4 else 0
            b = prev[i]
            c = prev[i - 4] if i >= 4 else 0
            if filt == 1:
                line[i] = (line[i] + a) & 0xFF
            elif filt == 2:
                line[i] = (line[i] + b) & 0xFF
            elif filt == 3:
                line[i] = (line[i] + (a + b) // 2) & 0xFF
            elif filt == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                pred = a if pa <= pb and pa <= pc else b if pb <= pc else c
                line[i] = (line[i] + pred) & 0xFF
        out += line
        prev = line
    return width, height, bytes(out)


def ico(images: list[tuple[int, bytes]]) -> bytes:
    """An .ico of PNG images (supported since Windows Vista)."""
    header = struct.pack("<HHH", 0, 1, len(images))
    offset = len(header) + 16 * len(images)
    entries, data = b"", b""
    for size, png in images:
        dim = 0 if size >= 256 else size  # 0 means 256
        entries += struct.pack("<BBBBHHII", dim, dim, 0, 0, 1, 32, len(png), offset)
        offset += len(png)
        data += png
    return header + entries + data


def main() -> None:
    if not shutil.which("rsvg-convert"):
        sys.exit("needs rsvg-convert (librsvg)")
    with tempfile.TemporaryDirectory() as tmp:
        tmp = pathlib.Path(tmp)
        pngs = {}
        for size in (16, 24, 32, 48, 64, 128, 256, 512, 1024):
            pngs[size] = render(size, tmp / f"{size}.png")

        iconset = tmp / "icon.iconset"
        iconset.mkdir()
        for size in (16, 32, 128, 256, 512):
            (iconset / f"icon_{size}x{size}.png").write_bytes(pngs[size])
            (iconset / f"icon_{size}x{size}@2x.png").write_bytes(pngs[size * 2])
        if shutil.which("iconutil"):
            subprocess.run(
                ["iconutil", "-c", "icns", "-o", str(ASSETS / "PostHu-SGX.icns"), str(iconset)],
                check=True,
            )
        else:
            print("no iconutil (macOS only): PostHu-SGX.icns left as it is")

    (ASSETS / "posthu-sgx.ico").write_bytes(
        ico([(s, pngs[s]) for s in (16, 24, 32, 48, 64, 128, 256)])
    )
    (ASSETS / "posthu-sgx.png").write_bytes(pngs[256])
    width, height, rgba = png_to_rgba(pngs[128])
    assert (width, height) == (128, 128)
    (ASSETS / "window-icon.rgba").write_bytes(rgba)
    for name in ("PostHu-SGX.icns", "posthu-sgx.ico", "posthu-sgx.png", "window-icon.rgba"):
        print(f"assets/{name}: {(ASSETS / name).stat().st_size} bytes")


if __name__ == "__main__":
    main()
