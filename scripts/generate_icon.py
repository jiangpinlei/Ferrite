#!/usr/bin/env python3
"""Generate the Ferrite notepad icon (pure stdlib, no third-party packages).

Produces:
- assets/icon.png      256x256 RGBA preview
- assets/icon.ico      Multi-size Windows icon (16..256) for Explorer/taskbar
- assets/icon_64.rgba  Raw 64x64 RGBA buffer embedded by icon.rs

Run from the workspace root: python scripts/generate_icon.py
"""

import math
import os
import struct
import zlib

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
ASSETS = os.path.join(ROOT, "assets")
S = 512  # master supersampled canvas


def lerp(a, b, t):
    return int(round(a + (b - a) * t))


def mix(c1, c2, t):
    return (lerp(c1[0], c2[0], t), lerp(c1[1], c2[1], t), lerp(c1[2], c2[2], t))


def over(dst, src):
    """Alpha-composite src (RGBA) over dst (RGBA)."""
    sa = src[3] / 255.0
    if sa <= 0.0:
        return dst
    da = dst[3] / 255.0
    out_a = sa + da * (1.0 - sa)
    if out_a <= 0:
        return (0, 0, 0, 0)
    out = []
    for i in range(3):
        v = (src[i] * sa + dst[i] * da * (1.0 - sa)) / out_a
        out.append(max(0, min(255, int(round(v)))))
    out.append(max(0, min(255, int(round(out_a * 255)))))
    return tuple(out)


def rounded_rect_cov(x, y, x0, y0, x1, y1, r):
    """Signed coverage approximation for an axis-aligned rounded rect (0..1)."""
    px, py = x + 0.5, y + 0.5
    cx = min(max(px, x0 + r), x1 - r)
    cy = min(max(py, y0 + r), y1 - r)
    dist = math.hypot(px - cx, py - cy) - r
    if px < x0 or px > x1 or py < y0 or py > y1:
        # Straight-edge contribution for outside points on one axis.
        dx = max(x0 - px, 0, px - x1)
        dy = max(y0 - py, 0, py - y1)
        dist = math.hypot(dx, dy)
    return max(0.0, min(1.0, 0.5 - dist))


def ellipse_cov(x, y, cx, cy, rx, ry):
    px, py = x + 0.5, y + 0.5
    nx = (px - cx) / rx
    ny = (py - cy) / ry
    d = math.hypot(nx, ny)
    # Approximate radial distance in pixels.
    scale = math.sqrt((rx * nx) ** 2 + (ry * ny) ** 2) / max(d, 1e-6) if d > 0 else rx
    return max(0.0, min(1.0, (1.0 - d) * scale + 0.5))


def draw_master():
    buf = [(0, 0, 0, 0)] * (S * S)

    # Page geometry (master 512 canvas)
    px0, py0, px1, py1, pr = 78.0, 58.0, 434.0, 456.0, 38.0

    # 1) Soft drop shadow below and to the right
    for y in range(0, S):
        for x in range(0, S):
            c = rounded_rect_cov(x, y, px0 + 7, py0 + 11, px1 + 7, py1 + 11, pr)
            if c > 0:
                buf[y * S + x] = over(buf[y * S + x], (30, 45, 70, int(70 * c)))

    # 2) Paper body (cream top -> cool white bottom) with subtle border
    for y in range(int(py0) - 2, int(py1) + 3):
        t_grad = max(0.0, min(1.0, (y - py0) / (py1 - py0)))
        paper = mix((255, 253, 244), (236, 244, 252), t_grad)
        for x in range(int(px0) - 2, int(px1) + 3):
            cov = rounded_rect_cov(x, y, px0, py0, px1, py1, pr)
            if cov <= 0:
                continue
            # Dog-ear cutout: bottom-right corner triangle beyond diagonal
            diag_x0, diag_y0 = px1, 374.0
            diag_x1, diag_y1 = 352.0, py1
            in_ear = False
            if x + 0.5 > diag_x1 and y + 0.5 > diag_y0:
                # Point is in bottom-right quadrant corner: below/right of diagonal?
                t = ((y + 0.5) - diag_y0) / (diag_y1 - diag_y0)
                line_x = diag_x0 + (diag_x1 - diag_x0) * t
                if (x + 0.5) > line_x:
                    in_ear = True
            if in_ear:
                continue
            border_cov = rounded_rect_cov(x, y, px0, py0, px1, py1, pr) - rounded_rect_cov(
                x, y, px0 + 4, py0 + 4, px1 - 4, py1 - 4, max(4.0, pr - 4)
            )
            col = mix(paper, (50, 84, 126), min(1.0, border_cov * 0.85))
            alpha = int(255 * cov)
            buf[y * S + x] = over(buf[y * S + x], (col[0], col[1], col[2], alpha))

    # Dog-ear folded flap triangle
    ax, ay = px1 - 4, 376.0
    bx, by = 350.0, py1 - 4
    cx, cy = 352.0, 376.0
    for y in range(372, int(py1)):
        for x in range(348, int(px1)):
            # barycentric / cross product sign check for triangle A(434,376) B(350,452) C(352,376)
            px, py = x + 0.5, y + 0.5
            d1 = (bx - ax) * (py - ay) - (by - ay) * (px - ax)
            d2 = (cx - bx) * (py - by) - (cy - by) * (px - bx)
            d3 = (ax - cx) * (py - cy) - (ay - cy) * (px - cx)
            if (d1 >= 0 and d2 >= 0 and d3 >= 0) or (d1 <= 0 and d2 <= 0 and d3 <= 0):
                edge = min(abs(d1), abs(d2), abs(d3)) / 90.0
                col = (198, 214, 236) if edge < 0.06 else mix((222, 233, 247), (198, 214, 236), (py - ay) / 76.0)
                # thin border along the crease A-B
                if abs(d1) / 120.0 < 2.2:
                    col = (120, 146, 178)
                cov = min(1.0, 1.0 - max(0.0, abs(d1) / 120.0 - 2.0) * 0.5)
                # Clip rounded corner of flap
                if rounded_rect_cov(x, y, px0, py0, px1, py1, pr) > 0:
                    buf[y * S + x] = over(buf[y * S + x], (col[0], col[1], col[2], int(255 * min(1.0, max(0.35, cov)))))

    # 3) Blue top binding band (y from py0 to 132), clipped to page rounded top
    band_bottom = 134.0
    for y in range(int(py0), int(band_bottom)):
        t = (y - py0) / (band_bottom - py0)
        band = mix((58, 138, 222), (33, 96, 182), t)
        for x in range(int(px0), int(px1)):
            cov = rounded_rect_cov(x, y, px0, py0, px1, py1, pr)
            if y >= band_bottom - 3:
                cov = min(cov, max(0.0, min(1.0, band_bottom - (y + 0.5))))
            if cov <= 0:
                continue
            # Dog-ear does not reach the band
            buf[y * S + x] = over(buf[y * S + x], (band[0], band[1], band[2], int(255 * cov)))

    # Band bottom highlight line
    for y in range(int(band_bottom) - 2, int(band_bottom) + 3):
        for x in range(int(px0) + 6, int(px1) - 6):
            if abs((y + 0.5) - (band_bottom + 1)) < 1.6:
                buf[y * S + x] = over(buf[y * S + x], (24, 72, 138, 160))

    # 4) Red vertical margin line on the paper
    for y in range(148, 434):
        for x in range(122, 130):
            c = rounded_rect_cov(x, y, 123, 148, 129, 434, 3)
            if c > 0 and rounded_rect_cov(x, y, px0, py0, px1, py1, pr) > 0:
                buf[y * S + x] = over(buf[y * S + x], (230, 78, 78, int(185 * c)))

    # 5) Horizontal handwriting bars on ruled positions
    bars = [
        (166, 148, 372, 14, (56, 122, 204)),
        (216, 148, 392, 14, (72, 138, 216)),
        (266, 148, 336, 14, (72, 138, 216)),
        (316, 148, 380, 14, (72, 138, 216)),
        (366, 148, 256, 14, (96, 156, 222)),
    ]
    for by, bx0, bx1, bh, bcol in bars:
        for y in range(by - 2, by + bh + 2):
            for x in range(bx0 - 2, bx1 + 2):
                c = rounded_rect_cov(x, y, bx0, by, bx1, by + bh, 6)
                if c > 0:
                    buf[y * S + x] = over(buf[y * S + x], (bcol[0], bcol[1], bcol[2], int(235 * c)))

    # 6) Six metallic spiral rings through the top band
    ring_xs = [124, 178, 232, 286, 340, 394]
    for cx in ring_xs:
        cy = 66.0
        rx, ry = 19.0, 38.0
        for y in range(22, 110):
            for x in range(cx - 26, cx + 27):
                # Outer ellipse ring and inner hole
                outer = ellipse_cov(x, y, cx, cy, rx, ry)
                inner = ellipse_cov(x, y, cx, cy, rx - 9.0, ry - 10.0)
                ring = max(0.0, min(1.0, outer - inner))
                if ring <= 0:
                    continue
                # Shade: left side lighter silver, right side darker steel
                t = max(0.0, min(1.0, (x - (cx - rx)) / (2 * rx)))
                metal = mix((238, 244, 252), (132, 148, 172), t)
                # Subtle dark outline on outer edge
                if outer - inner < 0.25 and outer > 0.85:
                    pass
                buf[y * S + x] = over(buf[y * S + x], (metal[0], metal[1], metal[2], int(255 * ring)))
        # Punch dark hole centers in band where ring passes through paper (inner part below hole)
        # Small hole shadow dots just below the ring base on the blue band
        for y in range(88, 98):
            for x in range(cx - 6, cx + 7):
                c = ellipse_cov(x, y, cx, 93.0, 6.0, 4.0)
                if c > 0:
                    buf[y * S + x] = over(buf[y * S + x], (18, 52, 108, int(200 * c)))

    return buf


def downsample(buf, size):
    ratio = S // size
    out = []
    for y in range(size):
        for x in range(size):
            acc = [0, 0, 0, 0]
            for dy in range(ratio):
                for dx in range(ratio):
                    p = buf[(y * ratio + dy) * S + (x * ratio + dx)]
                    # Premultiplied accumulation to avoid dark fringes
                    a = p[3] / 255.0
                    acc[0] += p[0] * a
                    acc[1] += p[1] * a
                    acc[2] += p[2] * a
                    acc[3] += p[3]
            area = ratio * ratio
            alpha = acc[3] / area
            if alpha > 0.01:
                # Straight (non-premultiplied) channel averages
                r = int(round(acc[0] / area * 255.0 / alpha)) if alpha > 0 else 0
                g = int(round(acc[1] / area * 255.0 / alpha)) if alpha > 0 else 0
                b = int(round(acc[2] / area * 255.0 / alpha)) if alpha > 0 else 0
                out.append((min(255, r), min(255, g), min(255, b), int(round(alpha))))
            else:
                out.append((0, 0, 0, 0))
    return out


def png_chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def encode_png(pixels, size):
    raw = bytearray()
    for y in range(size):
        raw.append(0)  # filter type 0
        for x in range(size):
            r, g, b, a = pixels[y * size + x]
            raw.extend((r, g, b, a))
    return (
        b"\x89PNG\r\n\x1a\n"
        + png_chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
        + png_chunk(b"IDAT", zlib.compress(bytes(raw), 9))
        + png_chunk(b"IEND", b"")
    )


def encode_dib_entry(pixels, size):
    """40-byte BITMAPINFOHEADER + bottom-up BGRA + 1bpp AND mask."""
    header = struct.pack("<IIIHHIIIIII", 40, size, size * 2, 1, 32, 0, size * size * 4, 0, 0, 0, 0)
    xor = bytearray()
    for y in reversed(range(size)):
        for x in range(size):
            r, g, b, a = pixels[y * size + x]
            xor.extend((b, g, r, a))
    mask_row_bytes = ((size + 31) // 32) * 4
    mask = bytearray()
    for y in reversed(range(size)):
        row_bits = bytearray(mask_row_bytes)
        for x in range(size):
            if pixels[y * size + x][3] < 128:
                row_bits[x // 8] |= 0x80 >> (x % 8)
        mask.extend(row_bits)
    return header + bytes(xor) + bytes(mask)


def build_ico(entries):
    """entries: list of (size, bytes_blob)."""
    header = struct.pack("<HHH", 0, 1, len(entries))
    offset = 6 + 16 * len(entries)
    dirs = bytearray()
    blobs = bytearray()
    for size, blob in entries:
        w = 0 if size >= 256 else size
        h = 0 if size >= 256 else size
        dirs.extend(struct.pack("<BBBBHHII", w, h, 0, 0, 1, 32, len(blob), offset))
        blobs.extend(blob)
        offset += len(blob)
    return header + bytes(dirs) + bytes(blobs)


def main():
    os.makedirs(ASSETS, exist_ok=True)
    master = draw_master()
    sizes = [16, 24, 32, 48, 64, 128, 256]
    icons = []
    png256 = None
    for size in sizes:
        px = downsample(master, size)
        if size == 256:
            png256 = encode_png(px, 256)
            icons.append((size, png256))
        else:
            icons.append((size, encode_dib_entry(px, size)))
        if size == 64:
            rgba64 = bytearray()
            for r, g, b, a in px:
                rgba64.extend((r, g, b, a))
            with open(os.path.join(ASSETS, "icon_64.rgba"), "wb") as fh:
                fh.write(rgba64)
    ico_path = os.path.join(ASSETS, "icon.ico")
    with open(ico_path, "wb") as fh:
        fh.write(build_ico(icons))
    with open(os.path.join(ASSETS, "icon.png"), "wb") as fh:
        fh.write(png256)
    print("wrote icon.ico ({} bytes), icon.png, icon_64.rgba".format(os.path.getsize(ico_path)))


if __name__ == "__main__":
    main()
