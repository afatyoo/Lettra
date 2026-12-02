"""Gambar ikon Lettra (konsep 01, garis sejajar) ke PNG tanpa pustaka luar.

Jalankan dari akar repo: python3 design/buat-ikon.py
Hasil: design/icon-1024.png (sumber untuk `pnpm tauri icon`) dan src-tauri/icons/tray.png.
Bentuknya hanya persegi panjang, jadi tiap baris sub-sampel dihitung sebagai rentang x yang tepat.
"""
import math
import struct
import zlib

# Tiga huruf L dalam satuan viewBox 100, garis 7 dengan ujung persegi.
SW = 7.0
PATHS = [(20, 14, 80, 86), (34, 14, 66, 86), (48, 14, 52, 86)]  # x, y atas, y siku, x ujung
CX, CY = 53.0, 47.0  # titik tengah kotak pembatas glif


def rects():
    h = SW / 2
    out = []
    for x, y0, y1, x1 in PATHS:
        out.append((x - h, y0 - h, x + h, y1 + h))   # batang tegak
        out.append((x - h, y1 - h, x1 + h, y1 + h))  # kaki mendatar
    return out


def spans_glyph(v, rs):
    return [(a, c) for a, b, c, d in rs if b <= v < d]


def coverage(size, spans_at, ss=8):
    """Kembalikan daftar baris berisi cakupan 0..1 tiap piksel."""
    rows = []
    for py in range(size):
        cov = [0.0] * size
        for k in range(ss):
            y = py + (k + 0.5) / ss
            for a, b in merge(spans_at(y)):
                a, b = max(a, 0.0), min(b, float(size))
                if b <= a:
                    continue
                ia, ib = int(a), int(b)
                if ia == ib:
                    cov[ia] += (b - a) / ss
                    continue
                cov[ia] += (ia + 1 - a) / ss
                for i in range(ia + 1, min(ib, size)):
                    cov[i] += 1.0 / ss
                if ib < size:
                    cov[ib] += (b - ib) / ss
        rows.append([min(c, 1.0) for c in cov])
    return rows


def merge(spans):
    spans = sorted(spans)
    out = []
    for a, b in spans:
        if out and a <= out[-1][1]:
            out[-1] = (out[-1][0], max(out[-1][1], b))
        else:
            out.append((a, b))
    return out


def glyph_spans(size, scale, cx, cy):
    rs = [((x0 - CX) * scale + cx, (y0 - CY) * scale + cy, (x1 - CX) * scale + cx, (y1 - CY) * scale + cy)
          for x0, y0, x1, y1 in rects()]
    return lambda y: spans_glyph(y, rs)


def rounded_spans(x0, y0, w, h, r):
    def at(y):
        if y < y0 or y >= y0 + h:
            return []
        dy = 0.0
        if y < y0 + r:
            dy = y0 + r - y
        elif y > y0 + h - r:
            dy = y - (y0 + h - r)
        inset = r - math.sqrt(max(r * r - dy * dy, 0.0)) if dy else 0.0
        return [(x0 + inset, x0 + w - inset)]
    return at


def write_png(path, size, pixel):
    raw = bytearray()
    for y in range(size):
        raw.append(0)
        for x in range(size):
            raw.extend(pixel(x, y))
    def chunk(tag, data):
        c = tag + data
        return struct.pack(">I", len(data)) + c + struct.pack(">I", zlib.crc32(c) & 0xFFFFFFFF)
    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


INK = (0xF4, 0xF1, 0xEA)
BG = (0x0B, 0x0B, 0x0B)


def app_icon(path, size=1024):
    # Kisi ikon macOS: kotak 824 di tengah, sudut 185. Glif sekitar 63 persen lebar kotak.
    k = size / 1024
    bg = coverage(size, rounded_spans(100 * k, 100 * k, 824 * k, 824 * k, 185 * k))
    gl = coverage(size, glyph_spans(size, 7.1 * k, size / 2, size / 2))
    def px(x, y):
        a, g = bg[y][x], gl[y][x]
        col = [round(BG[i] + (INK[i] - BG[i]) * g) for i in range(3)]
        return bytes(col + [round(a * 255)])
    write_png(path, size, px)


def tray_icon(path, size=44):
    # Gambar templat macOS: hitam di atas transparan, sistem yang mewarnai.
    gl = coverage(size, glyph_spans(size, size * 0.86 / 73, size / 2, size / 2))
    write_png(path, size, lambda x, y: bytes([0, 0, 0, round(gl[y][x] * 255)]))


if __name__ == "__main__":
    app_icon("design/icon-1024.png")
    tray_icon("src-tauri/icons/tray.png")
    print("selesai")
