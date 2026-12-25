"""Takes the pictures on the website and in the README, from demo computers
with made-up files. Run it after the app looks different.

    python -P qa/site_shots.py [folder for the made-up files, C:\\Family]

Needs `cargo build -p nexus-core` and `npm run build` in apps/desktop. Writes
site/img/. The computers run on loopback; where the app shows an address, the
picture gets an example home address instead.
"""
from __future__ import annotations

import io
import os
import random
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter
from playwright.sync_api import sync_playwright

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lib import PASSWORD, ROOT, Node, fresh_copy, free_port, pair, wait_for, wait_online  # noqa: E402

IMG = ROOT / 'site' / 'img'
SKIES = [  # top, horizon, hills far to near, sun
    ((38, 34, 78), (244, 150, 96), [(150, 92, 92), (92, 58, 78), (34, 32, 56)], (255, 226, 178)),
    ((92, 150, 206), (206, 226, 240), [(136, 170, 200), (84, 122, 158), (44, 78, 112)], None),
    ((84, 98, 142), (240, 196, 122), [(176, 138, 96), (112, 92, 76), (40, 48, 74)], (255, 240, 200)),
    ((158, 166, 172), (214, 218, 218), [(168, 174, 176), (124, 132, 136), (76, 84, 90)], None),
    ((44, 92, 96), (214, 226, 190), [(120, 160, 134), (66, 112, 88), (22, 58, 46)], (252, 250, 220)),
]


def landscape(path: Path, taken: str, seed: int):
    """Hills under a sky, sometimes a lake; dated like a camera does."""
    r = random.Random(seed)
    w, h = 1600, 1200
    top, low, hills, sun = SKIES[seed % len(SKIES)]
    t = (np.linspace(0, 1, h) ** 1.3)[:, None, None]
    a = np.asarray(top)[None, None] * (1 - t) + np.asarray(low)[None, None] * t
    im = Image.fromarray(np.repeat(a, w, 1).astype('uint8'))
    x, horizon = r.uniform(0.2, 0.8) * w, r.uniform(0.5, 0.62) * h
    if sun:
        glow = Image.new('L', (w, h))
        y = horizon - r.uniform(60, 220)
        ImageDraw.Draw(glow).ellipse((x - 220, y - 220, x + 220, y + 220), fill=90)
        glow = glow.filter(ImageFilter.GaussianBlur(110))
        ImageDraw.Draw(glow).ellipse((x - 46, y - 46, x + 46, y + 46), fill=250)
        im.paste(Image.new('RGB', (w, h), sun), mask=glow.filter(ImageFilter.GaussianBlur(3)))
    xs = np.arange(w)
    for i, c in enumerate(hills):
        base = horizon + i * h * r.uniform(0.09, 0.14)
        line = base - sum(np.sin(xs / w * f * 6.28 + r.uniform(0, 6)) * h * g
                          for f, g in ((r.uniform(0.6, 1.4), 0.045), (r.uniform(2, 4), 0.016), (r.uniform(7, 12), 0.004)))
        ImageDraw.Draw(im).polygon([(0, h), *zip(xs.tolist(), line.tolist()), (w, h)], fill=c)
    if r.random() < 0.45:
        shore = int(h * 0.8)
        lake = im.crop((0, shore - (h - shore), w, shore)).transpose(Image.Transpose.FLIP_TOP_BOTTOM).filter(ImageFilter.GaussianBlur(5))
        im.paste(Image.blend(lake, Image.new('RGB', lake.size, top), 0.3), (0, shore))
    grain = np.random.default_rng(seed).normal(0, 3.2, (h, w, 1))
    im = Image.fromarray(np.clip(np.asarray(im) + grain, 0, 255).astype('uint8'))
    exif = im.getexif()
    exif[0x0132] = taken
    exif.get_ifd(0x8769)[0x9003] = taken
    path.parent.mkdir(parents=True, exist_ok=True)
    im.save(path, quality=84, exif=exif)


def sparse(path: Path, size: int):
    """A film's size without its bytes."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.touch()
    if os.name == 'nt':
        subprocess.run(['fsutil', 'sparse', 'setflag', str(path)], capture_output=True)
    with open(path, 'r+b') as f:
        f.truncate(size)


def make_files(family: Path, laptop: Path):
    n = 0
    for name, day, first, count in (
        ('2025/Summer at the lake', '2025:07:12', 4012, 11), ('2026/Hiking', '2026:09:19', 5120, 6),
        ('2026/Garden', '2026:08:08', 5044, 5), ('2026/Coast', '2026:05:23', 4870, 8),
    ):
        for i in range(count):
            n += 1
            landscape(family / 'Photos' / name / f'IMG_{first + i * 3}.jpg', f'{day} {9 + i % 10:02}:24:00', n * 7 + i)
    for i in range(11):
        landscape(laptop / 'Backups' / 'Family photos' / '2026' / 'Backyard' / f'IMG_{7004 + i * 3}.jpg', f'2026:06:14 {10 + i % 8}:05:00', 300 + i * 3)
    for name, text in (('Recipes/Lentil soup.md', '# Lentil soup\n\nOnions, carrots, red lentils, cumin.\n'),
                       ('Recipes/Birthday cake.md', '# Birthday cake\n\nThree eggs, sugar, flour, butter.\n'),
                       ('Recipes/Sourdough schedule.txt', 'Feed at 8. Fold at 12, 13 and 14. Bake at 18.\n')):
        (family / name).parent.mkdir(parents=True, exist_ok=True)
        (family / name).write_text(text)
    sparse(family / 'Videos' / 'Lake trip 2025.mp4', 2_360_000_000)
    sparse(family / 'Videos' / 'Birthday 2026.mp4', 1_080_000_000)
    sparse(family / 'Videos' / 'School concert.mp4', 806_000_000)
    (laptop / 'Work').mkdir(parents=True, exist_ok=True)
    (laptop / 'Work' / 'Quote.txt').write_text('Kitchen, 14 m2\n')


# Loopback addresses as they would read at home.
HOME = """() => { const names = {}; let next = 24;
  const walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT); let n;
  while ((n = walk.nextNode())) n.data = n.data.replace(/ · \\[::1\\]:\\d+/g, '')
    .replace(/(127\\.0\\.0\\.1|\\[::1\\]):(\\d+)/g, (_, a, p) => `192.168.1.${names[p] ??= (next += 7) - 7}:${p}`) }"""


class Browser:
    def __init__(self, p, node: Node, w: int, h: int, mobile=False):
        self.b = p.chromium.launch(channel='msedge', args=['--use-angle=d3d11', '--enable-gpu', '--ignore-gpu-blocklist'] if os.name == 'nt' else [])
        c = self.b.new_context(viewport={'width': w, 'height': h}, device_scale_factor=2, is_mobile=mobile, has_touch=mobile, color_scheme='dark', locale='en-GB')
        self.page, self.node = c.new_page(), node
        self.page.goto(node.base)
        self.page.get_by_label('Username').fill('sam')
        self.page.locator('input[type=password]').fill(PASSWORD)
        self.page.keyboard.press('Enter')
        self.page.wait_for_timeout(2500)

    def shot(self, name: str, route: str, wait=2500, size=None, top=None):
        """`top`: only this much of the page."""
        if size:
            self.page.set_viewport_size(dict(zip(('width', 'height'), size)))
        self.page.goto(f'{self.node.base}/#/{route}')
        self.page.wait_for_timeout(wait)
        self.page.evaluate(HOME)
        # How full this computer's own drive is does not belong in a picture.
        self.page.evaluate("() => [...document.querySelectorAll('main *')].filter(e => /^The drive holding .* is nearly full/.test(e.innerText) && !/YOUR CLOUD/i.test(e.innerText)).slice(0, 1).forEach(e => e.remove())")
        im = Image.open(io.BytesIO(self.page.screenshot())).convert('RGB')
        if top:
            im = im.crop((0, 0, im.width, top * 2))
        f = IMG / name
        im.resize((1200, 630), Image.Resampling.LANCZOS).save(f, quality=88) if f.suffix == '.jpg' else im.save(f, quality=86, method=6)
        print(f'  {name} {im.size}', flush=True)


def main():
    family = Path(sys.argv[1] if len(sys.argv) > 1 else 'C:/Family')
    if family.exists():
        sys.exit(f'{family} exists already; name another folder.')
    fresh_copy()
    work = Path(tempfile.mkdtemp(prefix='hearthdrive-shots-', dir=os.environ.get('PUBLIC')))
    nodes = []
    try:
        make_files(family, work / 'laptop')

        def node(name: str, zone: str, *roots: Path):
            n = Node(name, free_port(), work, {'NEXUS_TIME_ZONE': zone}).start().setup('sam')
            nodes.append(n)
            n.root_ids = [n.call('POST', '/storage/roots', {'path': str(r), 'name': r.name})['id'] for r in roots]
            return n

        pc = node('Living room PC', 'Europe/London', family)
        laptop = node('Laptop', 'Europe/Rome', work / 'laptop' / 'Work', work / 'laptop' / 'Backups')
        pair(pc, laptop)
        wait_online(pc, laptop.device_id)
        wait_for(lambda: sum(m['count'] for m in pc.call('GET', '/photos/months')['months']) >= 30, 150, 1, 'the photos')
        time.sleep(5)
        with sync_playwright() as p:
            b = Browser(p, pc, 1272, 820)
            b.shot('overview.webp', 'overview', 4000)
            b.shot('photos.webp', 'photos', 6000)
            b.shot('devices.webp', 'devices', top=500)
            m = Browser(p, pc, 390, 844, mobile=True)
            m.shot('phone.webp', f'files?device={laptop.device_id}&root={laptop.root_ids[1]}&path=Family photos/2026/Backyard', 6000)
            m.b.close()
            others = [node('Studio', 'America/New_York'), node('Summer house', 'Atlantic/Reykjavik'), node('Travel phone', 'Africa/Nairobi')]
            for n in others:
                pair(pc, n)
            wait_for(lambda: all(d['time_zone'] for d in pc.call('GET', '/devices')), 60, 1, 'the time zones')
            pc.call('PUT', '/transfers/settings', {'parallel': 4, 'limit_kbps': 24_000, 'hours_start': None, 'hours_end': None, 'pause_on_battery': False, 'keep_awake': False})
            films = pc.call('GET', f'/files?root_id={pc.root_ids[0]}&path=Videos')['items']
            film = max(films, key=lambda f: f['size'])
            pc.call('POST', '/transfers/copy', {'from_device': pc.device_id, 'to_device': laptop.device_id, 'file_id': film['id'], 'root_id': laptop.root_ids[1], 'path': ''})
            b.shot('globe.webp', 'globe', 8000, (1272, 820))
            b.shot('social.jpg', 'globe', 3000, (1400, 735))
            b.b.close()
    finally:
        for n in nodes:
            n.stop()
        shutil.rmtree(family, ignore_errors=True)
        shutil.rmtree(work, ignore_errors=True)


if __name__ == '__main__':
    main()
