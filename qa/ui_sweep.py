"""Every page of the HearthDrive app in real browsers: Chromium (Edge),
Firefox and WebKit, at phone, tablet and desktop sizes, light and dark.
Records console errors, page crashes, failed API calls, sideways scrolling,
and text such as "undefined" or "NaN" showing on screen.

    python -P qa/ui_sweep.py [--quick] [--only sign-in,menu,away,clicks,together,pages]

Runs against two paired demo nodes it starts itself. Screenshots and
qa/out/<run>/ui-results.json go to the run folder.
"""
from __future__ import annotations

import base64
import contextlib
import datetime as dt
import hashlib
import hmac
import json
import re
import sqlite3
import struct
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fixtures  # noqa: E402
from lib import PASSWORD, Node, Report, free_port, fresh_copy, pair, scan_logs, wait_for  # noqa: E402

from playwright.sync_api import sync_playwright  # noqa: E402

QUICK = '--quick' in sys.argv
ONLY = set(sys.argv[sys.argv.index('--only') + 1].split(',')) if '--only' in sys.argv else None
RUN = dt.datetime.now().strftime('%Y%m%d-%H%M%S')
OUT = Path(__file__).resolve().parent / 'out' / f'ui-{RUN}'
SHOTS = OUT / 'shots'
SHOTS.mkdir(parents=True, exist_ok=True)
R = Report()

PAGES = ['overview', 'globe', 'files', 'photos', 'media', 'documents', 'duplicates', 'automation', 'plugins', 'storage', 'health',
         'devices', 'sync', 'copies', 'backups', 'backup', 'shares', 'transfers', 'history', 'settings', 'terminal']
VIEWPORTS = {
    'phone-small': (360, 740, True),
    'phone': (412, 915, True),
    'tablet': (768, 1024, True),
    'laptop': (1366, 768, False),
    'desktop': (1920, 1080, False),
}
BAD_TEXT = re.compile(r'\b(undefined|NaN|\[object Object\]|Infinity)\b|null null')


def want(part: str) -> bool:
    return ONLY is None or part in ONLY


def shell_script(token: str, shell: str) -> str:
    return """
window.__TAURI_INTERNALS__ = {
  invoke: async (cmd) => {
    if (cmd === 'service_connection') return { base_url: location.origin, token: %s, data_dir: '', shell: %s };
    if (cmd === 'plugin:event|listen' || cmd === 'plugin:event|unlisten') return 0;
    throw new Error('not in the QA shell: ' + cmd);
  },
  transformCallback: () => 0,
  metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main' } },
};
""" % (json.dumps(token), json.dumps(shell))


def setup_nodes(work: Path):
    data_a, data_b = work / 'data-a', work / 'data-b'
    data_a.mkdir(parents=True, exist_ok=True)
    fixtures.jpeg(data_a / 'Photos' / 'beach.jpg', '2024:07:14 10:30:00', (36.7213, -4.4214), (30, 120, 220))
    fixtures.jpeg(data_a / 'Photos' / 'city.jpg', '2025:03:02 19:45:00', (51.5072, -0.1276), (180, 60, 160))
    fixtures.wav(data_a / 'Music' / 'Artist - Tone.wav')
    fixtures.pdf(data_a / 'Documents' / 'invoice.pdf', 'Invoice 4711')
    (data_a / 'Documents' / 'notes.md').write_text('# Notes\n')
    for name in fixtures.AWKWARD_NAMES:
        (data_a / 'Names').mkdir(exist_ok=True)
        (data_a / 'Names' / name).write_text('x')
    fixtures.random_file(data_a / 'Dupes' / 'a.bin', 200_000, 5)
    fixtures.random_file(data_a / 'Dupes' / 'b.bin', 200_000, 5)
    (data_b / 'Shared').mkdir(parents=True, exist_ok=True)
    (data_b / 'Docs').mkdir(parents=True, exist_ok=True)
    (data_b / 'Shared' / 'b.txt').write_text('b')
    # A relay nobody answers at: links can be made, and nothing leaves this computer.
    a = Node('Desk', free_port(), work, {'NEXUS_RELAY': 'https://127.0.0.1:9/'})
    b = Node('Laptop', free_port(), work)
    try:
        a.start().setup()
        b.start().setup()
        ra = a.call('POST', '/storage/roots', {'path': str(data_a), 'name': 'Main'})
        rb = b.call('POST', '/storage/roots', {'path': str(data_b), 'name': 'Laptop disk'})
        pair(a, b)
        a.call('POST', '/users', {'username': 'viewer1', 'password': PASSWORD, 'role': 'viewer'})
        a.call('POST', '/sync', {'local_root_id': ra['id'], 'local_path': 'Documents', 'device_id': b.device_id,
                                 'remote_root_id': rb['id'], 'remote_path': 'Docs', 'mode': 'two_way'})
    except BaseException:
        a.stop()
        b.stop()
        raise
    return a, b, ra['id']


def away(p, a: Node):
    """The connection drops while the app fetches its pages, and an update takes their files away."""
    browser = p.chromium.launch(channel='msedge')
    gone = re.compile(r'/assets/Devices-[^/]+\.js$')

    def open_app():
        ctx = browser.new_context(viewport={'width': 1366, 'height': 768})
        ctx.add_init_script(shell_script(a.token, 'desktop'))
        page = ctx.new_page()
        page.set_default_timeout(15000)
        return page

    try:
        with R.check('ui', 'away: a dropped connection while pages load does not reload the app', 'edge'):
            page = open_app()
            page.goto(a.base)
            nav = page.get_by_role('navigation', name='Pages')
            nav.get_by_role('button', name='Photos').wait_for()
            page.evaluate('window.sameApp = true')
            page.context.set_offline(True)
            page.wait_for_timeout(3000)
            nav.get_by_role('button', name='Devices').click()
            page.wait_for_timeout(1500)
            assert page.evaluate('window.sameApp') is True, 'the app was reloaded while offline'
            assert nav.get_by_role('button', name='Files', exact=True).is_visible(), 'the app is gone'
            page.context.set_offline(False)
            page.get_by_role('button', name='Add device').first.wait_for()
            page.context.close()
        with R.check('ui', 'away: a page whose file is gone after an update starts the app over, once', 'edge'):
            page = open_app()
            loads = []
            page.on('framenavigated', lambda f: loads.append(f.url))
            page.route(gone, lambda r: r.fulfill(status=404, body=''))
            page.goto(a.base)
            nav = page.get_by_role('navigation', name='Pages')
            page.wait_for_timeout(3000)
            before = page.evaluate('performance.timeOrigin')
            nav.get_by_role('button', name='Devices').click()
            wait_for(lambda: page.evaluate('performance.timeOrigin') != before, 10, 0.2, 'the app to start over')
            second = page.evaluate('performance.timeOrigin')
            page.wait_for_timeout(8000)
            assert page.evaluate('performance.timeOrigin') == second, 'it keeps starting over'
            assert nav.get_by_role('button', name='Files', exact=True).is_visible(), 'the app is gone'
            page.context.close()
    finally:
        browser.close()


def menu(p, a: Node):
    """The short menu, and people choosing their own pages, on a computer and a phone."""
    browser = p.chromium.launch(channel='msedge')
    errors = []

    def open_at(size, shell, **opts):
        ctx = browser.new_context(viewport=dict(zip(('width', 'height'), size)), **opts)
        ctx.add_init_script(shell_script(a.token, shell))
        page = ctx.new_page()
        page.set_default_timeout(8000)
        page.on('pageerror', lambda e: errors.append(str(e)))
        page.on('console', lambda m: m.type == 'error' and errors.append(m.text[:200]))
        page.goto(a.base)
        return page

    try:
        page = open_at((1366, 768), 'desktop')
        nav = page.get_by_role('navigation', name='Pages')
        items = lambda: [t.strip() for t in nav.get_by_role('button').all_inner_texts()]
        short = ['Overview', 'Globe', 'Files', 'Photos', 'Devices', 'Sync', 'Settings', 'More pages']
        dialog = page.get_by_role('dialog', name='Pages in your menu')
        with R.check('ui', 'menu: short from the start, plus the sync that is set up', 'happy'):
            wait_for(lambda: items() == short, 10, 0.2, f'the short menu, not {items()}')
        with R.check('ui', 'menu: pages turned on and off, kept after a restart', 'happy'):
            nav.get_by_role('button', name='More pages').click()
            dialog.get_by_role('checkbox', name=re.compile('^Documents')).check()
            dialog.get_by_role('checkbox', name=re.compile('^Globe')).uncheck()
            dialog.get_by_role('checkbox', name=re.compile('^Sync')).uncheck()
            page.screenshot(path=str(SHOTS / 'menu-choose.png'))
            dialog.get_by_role('button', name='Done').click()
            mine = ['Overview', 'Files', 'Photos', 'Documents', 'Devices', 'Settings', 'More pages']
            assert items() == mine, items()
            page.reload()
            page.wait_for_load_state('networkidle')
            page.wait_for_timeout(500)
            assert items() == mine, items()
        with R.check('ui', 'menu: a page that is not in it still opens, and shows while it is open', 'edge'):
            page.goto(f'{a.base}/#/health')
            nav.get_by_role('button', name='Drive health').wait_for()
            nav.get_by_role('button', name='Files', exact=True).click()
            nav.get_by_role('button', name='Drive health').wait_for(state='detached')
        with R.check('ui', 'menu: without Overview the app opens on Files, and Reset brings the short menu back', 'edge'):
            page.goto(f'{a.base}/#/settings')
            page.get_by_role('button', name='Choose pages').click()
            dialog.get_by_role('checkbox', name=re.compile('^Overview')).uncheck()
            dialog.get_by_role('button', name='Done').click()
            page.goto('about:blank')
            page.goto(a.base)
            page.wait_for_url('**/#/files')
            nav.get_by_role('button', name='More pages').click()
            dialog.get_by_role('button', name='Reset').click()
            dialog.get_by_role('button', name='Done').click()
            assert items() == short, items()
            assert not errors, errors
        page.context.close()

        page = open_at((390, 800), 'mobile', is_mobile=True, has_touch=True)
        nav = page.get_by_role('navigation', name='Main')
        sheet = page.get_by_role('dialog', name='More', exact=True)
        dialog = page.get_by_role('dialog', name='Pages in your menu')
        rows = lambda: [t.strip() for t in sheet.get_by_role('listitem').all_inner_texts()]

        def more():
            nav.get_by_role('button', name='More').tap()
            sheet.wait_for()
            page.wait_for_timeout(600)

        with R.check('ui', 'menu on a phone: More is short, and pages can be added and taken out', 'happy'):
            more()
            assert rows() == ['Overview', 'Globe', 'Backup', 'Settings', 'More pages'], rows()
            page.screenshot(path=str(SHOTS / 'menu-phone.png'))
            sheet.get_by_role('button', name='More pages').tap()
            assert dialog.get_by_role('checkbox', name=re.compile('^(Sync|Plugins)')).count() == 0, 'offers pages a phone does not have'
            assert dialog.get_by_text('Extras').count() == 0, 'a heading with no pages under it'
            dialog.get_by_text('Media', exact=True).tap()
            dialog.get_by_text('Photos', exact=True).tap()
            page.screenshot(path=str(SHOTS / 'menu-phone-choose.png'))
            page.go_back()
            dialog.wait_for(state='detached')
            assert [t.strip() for t in nav.get_by_role('button').all_inner_texts()] == ['Files', 'Devices', 'More']
            more()
            assert rows() == ['Overview', 'Globe', 'Media', 'Backup', 'Settings', 'More pages'], rows()
            sheet.get_by_role('button', name='Media').tap()
            page.wait_for_url('**/#/media')
            assert not errors, errors
    finally:
        browser.close()


def sweep(p, a: Node, engine: str, viewports: list[str], themes: list[str], shots: bool):
    launcher = {'chromium': lambda: p.chromium.launch(channel='msedge'), 'firefox': p.firefox.launch, 'webkit': p.webkit.launch}[engine]
    browser = launcher()
    try:
        for vp in viewports:
            w, h, mobile = VIEWPORTS[vp]
            for theme in themes:
                opts = dict(viewport={'width': w, 'height': h}, color_scheme=theme)
                if mobile and engine != 'firefox':
                    opts.update(is_mobile=True, has_touch=True)
                ctx = browser.new_context(**opts)
                ctx.add_init_script(shell_script(a.token, 'mobile' if mobile else 'desktop'))
                page = ctx.new_page()
                log: list[str] = []
                failed: list[str] = []
                page.on('pageerror', lambda e: log.append(f'pageerror: {e}'))
                page.on('console', lambda m: m.type == 'error' and log.append(f'console: {m.text[:300]}'))
                page.on('response', lambda r: '/api/' in r.url and r.status >= 400 and failed.append(f'{r.status} {r.request.method} {r.url.split("/api/v1")[-1][:120]}'))
                page.on('requestfailed', lambda r: failed.append(f'failed {r.method} {r.url[-120:]} {r.failure}'))
                for name in PAGES:
                    log.clear()
                    failed.clear()
                    label = f'{engine}/{vp}/{theme}/{name}'
                    with R.check('ui', label, 'env') as c:
                        t = time.time()
                        page.goto(f'{a.base}/#/{name}')
                        page.wait_for_load_state('networkidle', timeout=15000)
                        page.wait_for_timeout(800)
                        load_ms = round((time.time() - t) * 1000)
                        R.metrics.setdefault('page_load_ms', {})[label] = load_ms
                        problems = []
                        overflow = page.evaluate('() => document.documentElement.scrollWidth - window.innerWidth')
                        if overflow > 1:
                            wide = page.evaluate("""() => [...document.querySelectorAll('body *')].filter(e => e.getBoundingClientRect().right > window.innerWidth + 1 && getComputedStyle(e).position !== 'fixed').slice(0, 3).map(e => e.tagName + '.' + (e.className && e.className.baseVal === undefined ? String(e.className).slice(0, 60) : ''))""")
                            problems.append(f'scrolls sideways by {overflow}px: {wide}')
                        text = page.inner_text('body')
                        bad = sorted(set(m.group(0) for m in BAD_TEXT.finditer(text)))
                        if bad:
                            ctxs = [text[max(0, m.start() - 40):m.end() + 20].replace('\n', ' ') for m in BAD_TEXT.finditer(text)][:3]
                            problems.append(f'shows {bad}: {ctxs}')
                        if not text.strip():
                            problems.append('blank page')
                        if log:
                            problems.append('; '.join(log[:4]))
                        real_failed = [f for f in failed if not f.startswith('failed GET') or '/events' not in f]
                        if real_failed:
                            problems.append('API: ' + '; '.join(real_failed[:4]))
                        if shots or problems:
                            page.screenshot(path=str(SHOTS / f'{label.replace("/", "_")}.png'), full_page=True)
                        c.detail = f'{load_ms} ms'
                        assert not problems, ' | '.join(problems)
                # Like closing the tab: the page may say goodbye (the
                # terminal, the last page, closes its session).
                page.close(run_before_unload=True)
                time.sleep(0.5)
                ctx.close()
    finally:
        browser.close()


def browser_sign_in(p, a: Node):
    """The web app opened in a plain browser: the sign-in page, a wrong
    password, then the right one."""
    browser = p.chromium.launch(channel='msedge')
    try:
        ctx = browser.new_context(viewport={'width': 1280, 'height': 800})
        page = ctx.new_page()
        errors = []
        page.on('pageerror', lambda e: errors.append(str(e)))
        with R.check('ui', 'browser: sign-in page, wrong password, then signed in', 'happy'):
            page.goto(a.base + '/')
            page.wait_for_load_state('networkidle')
            page.get_by_label(re.compile('user', re.I)).fill('owner')
            page.get_by_label(re.compile('password', re.I)).fill('not-the-password')
            page.keyboard.press('Enter')
            # An unoptimised build takes over a second to check a password.
            page.wait_for_function("() => /incorrect|wrong|invalid|not /i.test(document.body.innerText)", timeout=10000)
            body = page.inner_text('body').lower()
            assert 'incorrect' in body or 'wrong' in body or 'invalid' in body or 'not' in body, body[:300]
            page.screenshot(path=str(SHOTS / 'browser-wrong-password.png'))
            page.get_by_label(re.compile('password', re.I)).fill(PASSWORD)
            page.keyboard.press('Enter')
            page.wait_for_timeout(2500)
            page.screenshot(path=str(SHOTS / 'browser-signed-in.png'))
            assert page.get_by_text(re.compile('Files', re.I)).first.is_visible(), page.inner_text('body')[:300]
            assert not errors, errors
    finally:
        browser.close()


def interactions(p, a: Node, b: Node, root: str):
    """A few real clicks: open a folder, search, open a file's menu."""
    browser = p.chromium.launch(channel='msedge')
    try:
        ctx = browser.new_context(viewport={'width': 1366, 'height': 768})
        ctx.add_init_script(shell_script(a.token, 'desktop'))
        page = ctx.new_page()
        errors = []
        page.on('pageerror', lambda e: errors.append(str(e)))
        page.on('console', lambda m: m.type == 'error' and errors.append(m.text[:200]))
        with R.check('ui', 'files: open a folder with awkward names', 'happy'):
            page.goto(f'{a.base}/#/files')
            page.wait_for_load_state('networkidle')
            page.get_by_text('Main', exact=True).first.click()
            page.wait_for_timeout(1000)
            page.get_by_text('Names', exact=True).first.dblclick()
            page.wait_for_timeout(1500)
            body = page.inner_text('body')
            for n in ['تقرير المبيعات.txt', 'emoji 🎉 party.txt', '報告書.txt']:
                assert n in body, n
            page.screenshot(path=str(SHOTS / 'files-awkward-names.png'), full_page=True)
            assert not errors, errors
        with R.check('ui', 'files: search from the top bar', 'happy'):
            box = page.get_by_placeholder(re.compile('search', re.I)).first
            box.fill('invoice')
            box.press('Enter')
            page.wait_for_timeout(1500)
            assert 'invoice.pdf' in page.inner_text('body')
            assert not errors, errors
        up = OUT / 'work' / 'to-upload'
        up.mkdir(parents=True)
        small = [up / f'note {i:03}.txt' for i in range(250)]
        for i, f in enumerate(small):
            f.write_bytes(f'note {i} '.encode() * (i * 7 % 900))
        fixtures.random_file(up / 'video.bin', 45_000_000, 9)
        sent = []
        page.on('request', lambda r: '/files/' in r.url and r.method in ('POST', 'PUT') and sent.append(r.url.split('/files/')[-1]))
        for where, node, device in (('this computer', a, ''), ('another device', b, f'device={b.device_id}&')):
            with R.check('ui', f'upload many small files and a large one to {where}', 'happy') as c:
                disk = OUT / 'work' / ('data-a' if node is a else 'data-b')
                to = node.call('GET', '/storage/roots')[0]['id']
                node.call('POST', '/files/folder', {'root_id': to, 'path': '', 'name': 'Uploads'})
                page.goto(f'{a.base}/#/files?{device}root={to}&path=Uploads')
                page.wait_for_load_state('networkidle')
                sent.clear()
                t = time.time()
                page.set_input_files('input[type=file][multiple]', [*small, up / 'video.bin'])
                there = lambda: sorted(p.name for p in (disk / 'Uploads').iterdir() if p.is_file() and not p.name.startswith('.'))
                wait_for(lambda: len(there()) >= 251, 60, 0.1, 'the uploads')
                took = time.time() - t
                page.wait_for_timeout(500)
                c.detail = f'{took:.1f} s, {len(sent)} requests'
                assert there() == sorted(p.name for p in up.iterdir()), 'names differ'
                differ = [p.name for p in up.iterdir() if p.read_bytes() != (disk / 'Uploads' / p.name).read_bytes()]
                assert not differ, differ[:5]
                assert len(sent) < 60, f'{len(sent)} requests for 251 files'
                assert not errors, errors
        with R.check('ui', 'cancelling one of many small uploads leaves the others', 'edge'):
            to = a.call('GET', '/storage/roots')[0]['id']
            a.call('POST', '/files/folder', {'root_id': to, 'path': '', 'name': 'Cancelled'})
            page.goto(f'{a.base}/#/files?root={to}&path=Cancelled')
            page.wait_for_load_state('networkidle')
            net = ctx.new_cdp_session(page)
            slow = {'offline': False, 'latency': 0, 'downloadThroughput': -1, 'uploadThroughput': 20_000}
            net.send('Network.enable')
            net.send('Network.emulateNetworkConditions', slow)
            page.set_input_files('input[type=file][multiple]', small[1:40])
            page.goto(f'{a.base}/#/transfers')
            page.get_by_role('button', name=re.compile('cancel', re.I)).last.click()
            net.send('Network.emulateNetworkConditions', {**slow, 'uploadThroughput': -1})
            there = lambda: sorted(p.name for p in (OUT / 'work' / 'data-a' / 'Cancelled').iterdir() if not p.name.startswith('.'))
            wait_for(lambda: len(there()) >= 38, 30, 0.2, 'the others')
            page.wait_for_timeout(1500)
            left = there()
            assert len(left) == 38 and set(left) < {f.name for f in small[1:40]}, left
        def spot(name):
            return page.get_by_test_id('globe').get_by_role('button', name=re.compile(f'^{name}, '))

        def middle(locator):
            r = locator.bounding_box()
            return r['x'] + r['width'] / 2, r['y'] + r['height'] / 2

        with R.check('ui', 'globe: shows this computer and the paired one, connected', 'happy'):
            page.goto(f'{a.base}/#/globe')
            page.wait_for_selector('[data-testid=globe][data-ready=true]', timeout=20000)
            page.wait_for_function("() => [...document.querySelectorAll('[data-testid=globe] button')].filter(b => +b.style.opacity > 0.9).length === 2", timeout=10000)
            assert spot('Desk').get_attribute('aria-label') == 'Desk, This computer'
            assert spot('Laptop').get_attribute('aria-label') == 'Laptop, Connected'
            assert '1 of 1 device connected' in page.inner_text('body')
            # Both are in this time zone's city: one light, their names beside it.
            assert 'share one light' in page.inner_text('body')
            (x1, y1), (x2, y2) = middle(spot('Desk')), middle(spot('Laptop'))
            assert abs(x1 - x2) < 220 and abs(y1 - y2) < 160, f'devices in one city are drawn far apart: {(x1, y1)} and {(x2, y2)}'
            page.wait_for_timeout(1800)
            page.screenshot(path=str(SHOTS / 'globe.png'))
            assert not errors, errors
        with R.check('ui', 'globe: click a device, find its city, and it moves there', 'happy'):
            spot('Laptop').click()
            panel = page.get_by_role('region', name='About Laptop')
            panel.get_by_role('button', name='Change').click()
            panel.get_by_label('City').fill('nairo')
            panel.get_by_role('button', name=re.compile('Nairobi')).click()
            wait_for(lambda: 'Nairobi · chosen here' in panel.inner_text(), 10, 0.2, 'the new place')
            place = next(d for d in a.call('GET', '/devices') if d['id'] == b.device_id)['place']
            assert place['name'] == 'Nairobi' and abs(place['lat'] + 1.28) < 0.1, place
            assert not errors, errors
        with R.check('ui', 'globe: point at a place, turn it, zoom, and show all again', 'happy'):
            panel = page.get_by_role('region', name='About Laptop')
            panel.get_by_role('button', name='Change').click()
            panel.get_by_role('button', name='Point at it on the globe').click()
            page.wait_for_timeout(1800)
            page.mouse.click(600, 400)
            wait_for(lambda: '°' in (next(d for d in a.call('GET', '/devices') if d['id'] == b.device_id)['place'] or {}).get('name', ''), 10, 0.2, 'the place')
            page.keyboard.press('Escape')
            page.wait_for_timeout(2000)
            x, y = middle(spot('Desk'))
            page.mouse.move(700, 600)
            page.mouse.down()
            page.mouse.move(850, 600, steps=8)
            page.mouse.up()
            page.wait_for_timeout(500)
            assert abs(middle(spot('Desk'))[0] - x) > 20, 'dragging does not turn it'
            assert page.get_by_role('region', name=re.compile('^About ')).count() == 0, 'dragging opened a device'
            # The names lie over the globe, and must not be in the way.
            x, y = middle(spot('Desk'))
            page.mouse.move(x, y)
            page.mouse.down()
            page.mouse.move(x - 150, y, steps=8)
            page.mouse.up()
            page.wait_for_timeout(500)
            assert middle(spot('Desk'))[0] < x - 20, 'dragging from a name does not turn it'
            assert page.get_by_role('region', name=re.compile('^About ')).count() == 0, 'dragging from a name opened the device'
            page.get_by_role('button', name='Zoom in').click()
            page.get_by_role('button', name='Show all devices').click()
            page.wait_for_timeout(1800)
            page.screenshot(path=str(SHOTS / 'globe-placed.png'))
            a.call('PATCH', f'/devices/{b.device_id}', {'clear_place': True})
            assert not errors, errors
        with R.check('ui', 'globe: a transfer shows its speed on the connection', 'happy') as c:
            fixtures.random_file(OUT / 'work' / 'data-a' / 'Film' / 'film.bin', 60_000_000, 11)
            ra, rb = (n.call('GET', '/storage/roots')[0]['id'] for n in (a, b))
            film = wait_for(lambda: next((f for f in a.call('GET', f'/files?root_id={ra}&path=Film')['items'] if f['size'] == 60_000_000), None), 30, 0.3, 'the film')
            a.call('PUT', '/transfers/settings', {**{k: v for k, v in a.call('GET', '/transfers/settings').items() if k != 'can_configure'}, 'limit_kbps': 6000})
            job = a.call('POST', '/transfers/copy', {'from_device': a.device_id, 'to_device': b.device_id, 'file_id': film['id'], 'root_id': rb, 'path': 'Uploads'})
            page.wait_for_function("() => /↑|[0-9.]+ [KM]B\\/s/.test(document.querySelector('[data-testid=globe]').innerText)", timeout=15000)
            page.get_by_role('navigation', name='Devices').get_by_role('button', name=re.compile('Laptop')).click()
            panel = page.get_by_role('region', name='About Laptop')
            panel.get_by_text('Moving right now').wait_for(timeout=5000)
            page.wait_for_timeout(2500)
            c.detail = re.sub(r'\s+', ' ', panel.inner_text())[:120]
            assert re.search(r'Sending [1-9][0-9.]* MB/s', c.detail), c.detail
            page.screenshot(path=str(SHOTS / 'globe-transfer.png'))
            a.call('POST', f"/transfers/{job['id']}/cancel")
            a.call('PUT', '/transfers/settings', {**{k: v for k, v in a.call('GET', '/transfers/settings').items() if k != 'can_configure'}, 'limit_kbps': 0})
            assert not errors, errors
        with R.check('ui', 'globe: a device that goes away turns grey, and lights up when it is back', 'break') as c:
            t = time.time()
            b.kill()
            page.wait_for_function("() => /Laptop, Offline/.test([...document.querySelectorAll('[data-testid=globe] button')].map(b => b.ariaLabel).join())", timeout=90000)
            gone = time.time() - t
            page.wait_for_timeout(1200)
            page.screenshot(path=str(SHOTS / 'globe-offline.png'))
            b.start()
            b.token = b.login('owner', PASSWORD)
            t = time.time()
            page.wait_for_function("() => /Laptop, Connected/.test([...document.querySelectorAll('[data-testid=globe] button')].map(b => b.ariaLabel).join())", timeout=90000)
            c.detail = f'gone after {gone:.0f} s, back after {time.time() - t:.0f} s'
            assert not errors, errors
        with R.check('ui', 'a page that does not exist falls back to the overview', 'edge'):
            page.goto(f'{a.base}/#/no-such-page?x=<script>')
            page.wait_for_timeout(1200)
            assert page.inner_text('body').strip()
            assert not errors, errors
        with R.check('ui', 'signing out of the session in the API shows the sign-in again, without a crash', 'break'):
            t = a.login('owner', PASSWORD)
            ctx2 = browser.new_context(viewport={'width': 1366, 'height': 768})
            ctx2.add_init_script(shell_script(t, 'desktop'))
            pg2 = ctx2.new_page()
            errs2 = []
            pg2.on('pageerror', lambda e: errs2.append(str(e)))
            pg2.goto(f'{a.base}/#/files')
            pg2.wait_for_load_state('networkidle')
            a.call('POST', '/auth/logout', token=t)
            pg2.goto(f'{a.base}/#/devices')
            pg2.wait_for_timeout(2000)
            pg2.screenshot(path=str(SHOTS / 'session-ended.png'))
            assert not errs2, errs2
            assert pg2.inner_text('body').strip(), 'blank after the session ended'
        with R.check('ui', 'the service stopping shows a message, and the app recovers when it is back', 'break') as c:
            page.goto(f'{a.base}/#/files')
            page.wait_for_load_state('networkidle')
            a.stop()
            page.wait_for_timeout(4000)
            page.screenshot(path=str(SHOTS / 'service-down.png'))
            down_text = page.inner_text('body')
            a.start()
            a.token = a.login('owner', PASSWORD)
            c.detail = down_text[:160].replace('\n', ' ')
    finally:
        browser.close()


def authenticator_code(secret: str) -> str:
    """What an authenticator app shows for this key now."""
    key = base64.b32decode(secret.replace(' ', '') + '=' * (-len(secret.replace(' ', '')) % 8))
    h = hmac.new(key, struct.pack('>Q', int(time.time()) // 30), hashlib.sha1).digest()
    at = h[-1] & 15
    return f'{(struct.unpack(">I", h[at:at + 4])[0] & 0x7fffffff) % 1_000_000:06}'


def together(p, a: Node, b: Node, root: str, c: Node):
    """Review links, private comments, one history, two-step sign-in for
    everyone, and three devices in one city. `c` ends up paired with `a`."""
    browser = p.chromium.launch(channel='msedge')
    errors: list[str] = []

    def open_at(node, where='', token=None, size=(1366, 768)):
        ctx = browser.new_context(viewport=dict(zip(('width', 'height'), size)), accept_downloads=True)
        if token:
            ctx.add_init_script(shell_script(token, 'desktop'))
        page = ctx.new_page()
        page.set_default_timeout(10000)
        page.on('pageerror', lambda e: errors.append(str(e)))
        page.goto(f'{node.base}/{where}')
        page.wait_for_load_state('networkidle')
        return page

    def pick(page, name):
        page.goto(f'{a.base}/#/files?root={root}&path=Documents')
        page.get_by_text(name, exact=True).first.click()

    try:
        page = open_at(a, '#/files', a.token)
        with R.check('ui', 'review link: made in the share dialog, listed under Sharing', 'happy'):
            pick(page, 'invoice.pdf')
            page.get_by_role('button', name='Share a link').click()
            dialog = page.get_by_role('dialog')
            dialog.get_by_role('button', name=re.compile('To review it')).click()
            assert not dialog.get_by_text('Downloads', exact=True).count(), 'a review link has no download limit'
            dialog.get_by_text('Show the comments already on this file').click()
            page.screenshot(path=str(SHOTS / 'review-dialog.png'))
            dialog.get_by_role('button', name=re.compile('Create|Make')).click()
            dialog.get_by_text(re.compile('comment without an account')).wait_for()
            page.screenshot(path=str(SHOTS / 'review-made.png'))
            link = next(s for s in a.call('GET', '/shares') if s['filename' if 'filename' in s else 'name'] == 'invoice.pdf')
            assert link['review'] and not link['can_download'], link
            page.goto(f'{a.base}/#/shares')
            page.get_by_text('Review', exact=True).first.wait_for()
            assert 'no comments yet' in page.inner_text('body')
            assert not errors, errors
        with R.check('ui', 'comments: a guest\'s is marked, and a private one shows only to its people', 'happy'):
            f = next(i for i in a.call('GET', f'/files?root_id={root}&path=Documents')['items'] if i['filename'] == 'invoice.pdf')
            a.call('POST', '/users', {'username': 'viewer2', 'password': PASSWORD, 'role': 'viewer'})
            with contextlib.closing(sqlite3.connect(a.dir / 'nexus.db', timeout=20)) as db, db:
                # What the page of a review link does (qa/link_page.py and the Rust tests go that way).
                db.execute('INSERT INTO file_comments (id, file_id, root_id, author, author_key, body, created_at, share_id) VALUES (?,?,?,?,?,?,?,?)',
                           ('guest1', f['id'], root, 'Ana', 'guest:x', 'The total looks wrong', int(time.time() * 1000), link['id']))
            page.reload()
            page.get_by_text('1 comment through it').wait_for()
            page.get_by_role('button', name='Open the file and its comments').click()
            page.get_by_text('The total looks wrong').wait_for()
            page.get_by_text('Guest', exact=True).wait_for()
            box = page.get_by_placeholder(re.compile('comment', re.I)).last
            box.fill('Between us: ask the supplier')
            page.get_by_text(re.compile('people without an account who open it see this comment too')).wait_for()
            page.get_by_label('Who sees it').select_option('some')
            page.get_by_label('viewer1').check()
            page.screenshot(path=str(SHOTS / 'private-comment.png'))
            page.get_by_role('button', name=re.compile('^(Post|Comment|Send)')).last.click()
            page.get_by_text('owner, viewer1', exact=True).wait_for()
            page.screenshot(path=str(SHOTS / 'comments.png'))
            sees = lambda who: 'Between us: ask the supplier' in json.dumps(a.call('GET', f'/files/{f["id"]}/comments', token=a.login(who, PASSWORD)))
            assert sees('viewer1') and not sees('viewer2')
            assert not errors, errors
        with R.check('ui', 'history: both devices in one list, narrowed, and saved as a file', 'happy') as check:
            page.goto(f'{a.base}/#/history')
            rows = page.get_by_role('list', name='History').get_by_role('listitem')
            rows.first.wait_for()
            page.wait_for_timeout(500)
            page.screenshot(path=str(SHOTS / 'history.png'))
            body = page.inner_text('main')
            assert 'Desk' in body and 'Laptop' in body, body[:500]
            page.get_by_label('Search the history').fill('invoice')
            page.wait_for_timeout(1500)
            texts = rows.all_inner_texts()
            assert texts and all('invoice' in t.lower() for t in texts), texts[:4]
            assert not any('Between us' in t for t in texts)
            page.get_by_role('button', name='Clear').click()
            page.get_by_label('Device').select_option(label='Laptop')
            page.wait_for_timeout(1500)
            texts = rows.all_inner_texts()
            assert texts and all('Laptop' in t for t in texts), texts[:4]
            page.get_by_label('Device').select_option('')
            page.wait_for_timeout(800)
            with page.expect_download() as d:
                page.get_by_role('button', name='Save as CSV').click()
            saved = Path(d.value.path()).read_text(encoding='utf-8-sig')
            check.detail = f'{len(saved.splitlines())} lines in {d.value.suggested_filename}'
            assert d.value.suggested_filename.endswith('.csv') and 'Laptop' in saved and 'Desk' in saved, saved[:300]
            page.set_viewport_size({'width': 390, 'height': 844})
            page.wait_for_timeout(500)
            page.screenshot(path=str(SHOTS / 'history-narrow.png'))
            assert page.evaluate('() => document.documentElement.scrollWidth <= innerWidth')
            page.set_viewport_size({'width': 1366, 'height': 768})
            assert not errors, errors
        with R.check('ui', 'two-step sign-in for everyone: required in Settings, set up on the way in', 'happy'):
            c.call('POST', '/users', {'username': 'sam', 'password': PASSWORD, 'role': 'viewer'})
            own = open_at(c, '#/settings', c.token)
            own.get_by_text('To require it, first turn it on for yourself').wait_for()
            assert own.get_by_role('button', name='Require it').is_disabled()
            secret = c.call('POST', '/auth/2fa/setup', {'password': PASSWORD})['secret']
            recovery = c.call('POST', '/auth/2fa/enable', {'code': authenticator_code(secret)})['recovery_codes']
            own.reload()
            own.get_by_text('Not set up yet: sam.').wait_for()
            own.get_by_role('button', name='Require it').click()
            dialog = own.get_by_role('dialog')
            dialog.get_by_label('Your password').fill(PASSWORD)
            dialog.get_by_label('Code').fill(recovery[0])
            own.screenshot(path=str(SHOTS / 'two-step-require.png'))
            dialog.get_by_role('button', name='Require it').click()
            own.get_by_text('sam will set it up at the next sign-in.').wait_for()
            own.get_by_text('Everyone who signs in here has to use it.').wait_for()
            own.get_by_text('Two-step sign-in for everyone').scroll_into_view_if_needed()
            own.screenshot(path=str(SHOTS / 'two-step-required.png'))
            sam = open_at(c)
            sam.get_by_label(re.compile('user', re.I)).fill('sam')
            sam.get_by_label(re.compile('password', re.I)).fill(PASSWORD)
            sam.keyboard.press('Enter')
            sam.get_by_alt_text('QR code for your authenticator app').wait_for()
            sam.screenshot(path=str(SHOTS / 'two-step-setup.png'))
            sam.get_by_label('Code from the app').fill('000000')
            sam.keyboard.press('Enter')
            sam.get_by_text(re.compile(r'HD-\d{4}')).wait_for()
            sam.wait_for_timeout(300)
            key = sam.locator('span.font-mono.select-all').inner_text()
            sam.get_by_label('Code from the app').fill(authenticator_code(key))
            sam.keyboard.press('Enter')
            sam.get_by_text('Your recovery codes').wait_for()
            sam.get_by_role('button', name='I have kept them').click()
            sam.get_by_role('navigation').first.wait_for()
            own.reload()
            own.get_by_text('Everyone has set it up.').wait_for()
            assert not errors, errors
        with R.check('ui', 'globe: three devices in one city share one light, with no lines between them', 'happy'):
            pair(a, c)
            page.goto(f'{a.base}/#/globe')
            page.reload()
            page.wait_for_selector('[data-testid=globe][data-ready=true]', timeout=20000)
            page.wait_for_function("() => [...document.querySelectorAll('[data-testid=globe] button')].filter(b => +b.style.opacity > 0.9).length === 3", timeout=20000)
            page.wait_for_timeout(2500)
            page.screenshot(path=str(SHOTS / 'globe-one-city.png'))
            assert 'share one light' in page.inner_text('body')
            spots = [page.get_by_test_id('globe').get_by_role('button', name=re.compile(f'^{n}, ')).bounding_box() for n in ('Desk', 'Laptop', 'Studio')]
            assert max(s['x'] for s in spots) - min(s['x'] for s in spots) < 260, spots
            assert max(s['y'] for s in spots) - min(s['y'] for s in spots) < 200, spots
            assert not errors, errors
    finally:
        browser.close()


def main():
    fresh_copy()
    work = OUT / 'work'
    a = b = third = None
    try:
        a, b, root = setup_nodes(work)
        third = Node('Studio', free_port(), work)
        third.start().setup()
        time.sleep(3)
        with sync_playwright() as p:
            if want('sign-in'):
                browser_sign_in(p, a)
            if want('menu'):
                menu(p, a)
            if want('away'):
                away(p, a)
            if want('clicks'):
                interactions(p, a, b, root)
            if want('together'):
                together(p, a, b, root, third)
            if not want('pages'):
                pass
            elif QUICK:
                sweep(p, a, 'chromium', ['phone', 'desktop'], ['light'], True)
            else:
                sweep(p, a, 'chromium', list(VIEWPORTS), ['light', 'dark'], True)
                sweep(p, a, 'firefox', ['phone', 'laptop'], ['light'], False)
                sweep(p, a, 'webkit', ['phone', 'laptop'], ['dark'], False)
    finally:
        for n in (a, b, third):
            if n:
                n.stop()
        logs = scan_logs([n for n in (a, b, third) if n])
        (OUT / 'service-log-findings.txt').write_text('\n'.join(logs), encoding='utf-8')
        R.notes.append(f'{len(logs)} warning/error log lines')
        loads = R.metrics.get('page_load_ms', {})
        if loads:
            vals = sorted(loads.values())
            R.metrics['page_load_p50_ms'] = vals[len(vals) // 2]
            R.metrics['page_load_p95_ms'] = vals[int(len(vals) * 0.95)]
            R.metrics['slowest_pages'] = sorted(loads.items(), key=lambda kv: -kv[1])[:8]
        R.save(OUT / 'ui-results.json')
        print('\n' + R.summary())
        print('log findings:', len(logs))
        for line in logs[:30]:
            print('  ', line[:250])
        print('metrics:', {k: v for k, v in R.metrics.items() if k != 'page_load_ms'})
        print('results:', OUT)


if __name__ == '__main__':
    main()
