"""Test files for the quality checks: photos with dates and places, documents,
music, awkward names, duplicates, deep folders and big files. Everything is
generated, so no personal files are ever used."""
from __future__ import annotations

import io
import math
import os
import random
import struct
import wave
import zipfile
from pathlib import Path

AWKWARD_NAMES = [
    'résumé final.txt',
    'تقرير المبيعات.txt',  # Arabic
    '報告書.txt',  # Japanese
    'emoji 🎉 party.txt',
    'spaces   inside.txt',
    "quote's & ampersand.txt",
    'percent %20 encoded.txt',
    'hash#tag.txt',
    'plus+sign.txt',
    '[brackets] (parens) {braces}.txt',
    'UPPER.TXT',
    'no-extension',
    '.hidden-dotfile',
    'a' * 180 + '.txt',
]


def jpeg(path: Path, when: str, gps: tuple[float, float] | None, color=(200, 80, 40), size=(640, 480)):
    """A JPEG with EXIF date (and GPS when given), made with Pillow."""
    from PIL import Image

    img = Image.new('RGB', size, color)
    # A gradient so thumbnails and similarity have something to look at.
    px = img.load()
    for x in range(0, size[0], 4):
        for y in range(0, size[1], 4):
            px[x, y] = ((color[0] + x) % 256, (color[1] + y) % 256, color[2])
    exif = Image.Exif()
    exif[0x0110] = 'QA Camera'  # Model
    exif[0x8769] = {0x9003: when}  # ExifIFD: DateTimeOriginal
    if gps:
        def dms(v):
            v = abs(v)
            d = int(v)
            m = int((v - d) * 60)
            s = round(((v - d) * 60 - m) * 60, 2)
            return (float(d), float(m), float(s))
        lat, lon = gps
        exif[0x8825] = {
            1: 'N' if lat >= 0 else 'S', 2: dms(lat),
            3: 'E' if lon >= 0 else 'W', 4: dms(lon),
        }
    path.parent.mkdir(parents=True, exist_ok=True)
    img.save(path, 'JPEG', exif=exif, quality=85)


def wav(path: Path, seconds: float = 2.0, freq: float = 440.0):
    path.parent.mkdir(parents=True, exist_ok=True)
    rate = 16000
    with wave.open(str(path), 'wb') as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(rate)
        frames = b''.join(struct.pack('<h', int(12000 * math.sin(2 * math.pi * freq * i / rate))) for i in range(int(rate * seconds)))
        w.writeframes(frames)


def pdf(path: Path, text: str):
    """A minimal one-page PDF with real text."""
    content = f'BT /F1 18 Tf 72 720 Td ({text}) Tj ET'.encode()
    objs = [
        b'<< /Type /Catalog /Pages 2 0 R >>',
        b'<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
        b'<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>',
        b'<< /Length ' + str(len(content)).encode() + b' >>\nstream\n' + content + b'\nendstream',
        b'<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    ]
    out = io.BytesIO()
    out.write(b'%PDF-1.4\n')
    offsets = []
    for i, o in enumerate(objs, 1):
        offsets.append(out.tell())
        out.write(f'{i} 0 obj\n'.encode() + o + b'\nendobj\n')
    xref = out.tell()
    out.write(f'xref\n0 {len(objs) + 1}\n0000000000 65535 f \n'.encode())
    for off in offsets:
        out.write(f'{off:010d} 00000 n \n'.encode())
    out.write(f'trailer << /Size {len(objs) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n'.encode())
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(out.getvalue())


def zip_slip(path: Path):
    """An archive whose entries try to escape the folder they are extracted to."""
    path.parent.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(path, 'w') as z:
        z.writestr('fine/inside.txt', 'inside')
        z.writestr('../../escaped.txt', 'escaped')
        z.writestr('/abs-escaped.txt', 'abs')
        z.writestr('C:/drive-escaped.txt', 'drive')
        z.writestr('..\\back-escaped.txt', 'back')


def random_file(path: Path, size: int, seed: int = 1):
    path.parent.mkdir(parents=True, exist_ok=True)
    rnd = random.Random(seed)
    with open(path, 'wb') as f:
        left = size
        while left:
            n = min(left, 1 << 20)
            f.write(rnd.randbytes(n))
            left -= n


def build_main(base: Path):
    """The main storage of node A."""
    base.mkdir(parents=True, exist_ok=True)
    jpeg(base / 'Photos' / 'beach.jpg', '2024:07:14 10:30:00', (36.7213, -4.4214), (30, 120, 220))
    jpeg(base / 'Photos' / 'mountain.jpg', '2023:12:24 08:00:00', (46.5197, 6.6323), (90, 160, 60))
    jpeg(base / 'Photos' / 'city.jpg', '2025:03:02 19:45:00', (51.5072, -0.1276), (180, 60, 160))
    jpeg(base / 'Photos' / 'no-gps.jpg', '2022:01:01 12:00:00', None, (240, 200, 40))
    jpeg(base / 'Photos' / 'Trips' / 'beach-copy.jpg', '2024:07:14 10:30:00', (36.7213, -4.4214), (30, 120, 220))
    (base / 'Photos' / 'broken.jpg').write_bytes(b'\xff\xd8\xff\xe0 not really a jpeg')
    wav(base / 'Music' / 'Artist - Tone A.wav', 2, 440)
    wav(base / 'Music' / 'Artist - Tone C.wav', 2, 523)
    pdf(base / 'Documents' / 'invoice-2024.pdf', 'Invoice 4711 total 99 EUR')
    (base / 'Documents' / 'notes.md').write_text('# Notes\n\nThe quick brown fox jumps over the lazy dog.\n', encoding='utf-8')
    (base / 'Documents' / 'report.txt').write_text('Quarterly report: revenue grew by twelve percent.\n' * 20, encoding='utf-8')
    (base / 'Documents' / 'empty.txt').write_bytes(b'')
    for name in AWKWARD_NAMES:
        (base / 'Names' / name).parent.mkdir(parents=True, exist_ok=True)
        (base / 'Names' / name).write_bytes(f'content of {name}\n'.encode())
    deep = base / 'Deep'
    for i in range(25):
        deep = deep / f'level{i:02d}'
    deep.mkdir(parents=True, exist_ok=True)
    (deep / 'bottom.txt').write_text('at the bottom\n')
    # Exact duplicates in different folders.
    (base / 'Dupes').mkdir(exist_ok=True)
    random_file(base / 'Dupes' / 'one.bin', 300_000, seed=7)
    random_file(base / 'Dupes' / 'two.bin', 300_000, seed=7)
    zip_slip(base / 'Archives' / 'zip-slip.zip')
    with zipfile.ZipFile(base / 'Archives' / 'good.zip', 'w') as z:
        z.writestr('a.txt', 'alpha')
        z.writestr('sub/b.txt', 'beta')
    random_file(base / 'Big' / 'big-64mb.bin', 64 * 1024 * 1024, seed=3)


def build_many(base: Path, count: int = 5000):
    """A folder with many small files, for scanning and listing speed."""
    folder = base / 'Many'
    folder.mkdir(parents=True, exist_ok=True)
    for i in range(count):
        (folder / f'file-{i:05d}.txt').write_text(f'file number {i}\n')
