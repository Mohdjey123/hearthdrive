"""One review link and one download link the whole way: the real service, the
real page with its WebAssembly part, a real browser, and iroh's public relay.

    python -P qa/review_real.py

Unlike the other checks this uses the internet: the demo node and the page
find each other through iroh's public relay, as people's links do. Only files
made here are sent. Needs ffmpeg and a page built with
scripts/build-link-page.sh. Screenshots: qa/out/link/.
"""
import functools
import hashlib
import http.server
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fixtures  # noqa: E402
from lib import Node, Report, fresh_copy, free_port, wait_for  # noqa: E402

from playwright.sync_api import sync_playwright  # noqa: E402

HERE = Path(__file__).resolve().parent
WEB = HERE.parent / 'apps' / 'link-page' / 'web'
OUT = HERE / 'out' / 'link'


class Quiet(http.server.SimpleHTTPRequestHandler):
    extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.mjs': 'text/javascript', '.js': 'text/javascript', '.wasm': 'application/wasm'}

    def log_message(self, *a):
        pass


def main():
    assert list((WEB / 'pkg').glob('*.wasm')), 'build the page first: scripts/build-link-page.sh'
    OUT.mkdir(parents=True, exist_ok=True)
    fresh_copy()
    r = Report()
    page_server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), functools.partial(Quiet, directory=str(WEB)))
    threading.Thread(target=page_server.serve_forever, daemon=True).start()
    here = f'http://127.0.0.1:{page_server.server_port}/'
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        tmp = Path(tmp)
        files = tmp / 'files'
        files.mkdir()
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-f', 'lavfi', '-i', 'testsrc2=size=1920x1080:rate=30:duration=24', '-f', 'lavfi', '-i', 'sine=frequency=440:duration=24',
                        '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-b:v', '8M', '-c:a', 'aac', str(files / 'cut.mp4')], check=True)
        fixtures.pdf(files / 'plan.pdf', 'The plan')
        fixtures.random_file(files / 'sample.bin', 400_000, 3)
        node = Node('Studio', free_port(), tmp, {'NEXUS_NETWORK': 'default', 'NEXUS_RELAY': 'default'})
        try:
            node.start().setup()
            node.call('PUT', '/network', {'remote_enabled': True})
            root = node.call('POST', '/storage/roots', {'path': str(files), 'name': 'Demo'})['id']
            entries = wait_for(lambda: (lambda v: v if len(v) == 3 else None)({i['filename']: i['id'] for i in node.call('GET', f'/files?root_id={root}&path=')['items']}), 30)

            def link(name, **extra):
                made = node.call('POST', '/shares', {'file_id': entries[name], 'provider': 'pc', 'expires_secs': 3600, **extra})
                return made['id'], here + '#' + made['url'].split('#', 1)[1]

            with sync_playwright() as p:
                browser = p.chromium.launch(channel='msedge', args=['--autoplay-policy=no-user-gesture-required'])
                page = browser.new_context(viewport={'width': 1280, 'height': 800}, accept_downloads=True).new_page()
                # A picker for the file's place would wait for a person.
                page.add_init_script('Window.prototype.showSaveFilePicker = undefined; window.showSaveFilePicker = undefined')
                errors: list[str] = []
                page.on('pageerror', lambda e: errors.append(str(e)))
                video_id, url = link('cut.mp4', review={'download': False, 'earlier_comments': False})

                def until(js, timeout, what):
                    end = time.time() + timeout
                    while time.time() < end:
                        if page.evaluate(js):
                            return
                        time.sleep(0.25)
                    page.screenshot(path=str(OUT / 'real-stuck.png'))
                    raise AssertionError(f'{what}: {page.inner_text("body")[:300]}')

                with r.check('link', 'a review link plays a video through the relay') as c:
                    t = time.time()
                    page.goto(url)
                    page.locator('video').wait_for(timeout=45000)
                    until("() => document.querySelector('video').readyState >= 3", 60, 'the video did not start')
                    c.detail = f'ready after {time.time() - t:.1f} s'
                    page.evaluate("() => { const v = document.querySelector('video'); v.muted = true; return v.play() }")
                    t = time.time()
                    until("() => document.querySelector('video').currentTime > 8", 60, 'it does not keep playing')
                    c.detail += f', 8 s of it took {time.time() - t:.1f} s, height {page.evaluate("() => document.querySelector(`video`).videoHeight")}'
                    print('    ', c.detail)
                    assert not errors, errors
                with r.check('link', 'comments go both ways, and private ones stay here'):
                    page.evaluate("() => document.querySelector('video').pause()")
                    page.get_by_label('Your name').fill('Ana')
                    page.locator('textarea').fill('Shorter here, please')
                    page.locator('textarea').press('Control+Enter')
                    got = wait_for(lambda: node.call('GET', f'/files/{entries["cut.mp4"]}/comments'), 20, what='the guest comment')
                    assert got[0]['guest'] and got[0]['author'] == 'Ana' and got[0]['at_ms'] >= 7000, got
                    node.call('POST', f'/files/{entries["cut.mp4"]}/comments', {'body': 'Will do'})
                    node.call('POST', f'/files/{entries["cut.mp4"]}/comments', {'body': 'We cannot afford that', 'visible_to': []})
                    page.get_by_text('Will do').wait_for(timeout=45000)
                    assert 'afford' not in page.inner_text('body')
                    page.screenshot(path=str(OUT / 'real-video.png'))
                with r.check('link', 'taken down, the link stops working'):
                    node.call('DELETE', f'/shares/{video_id}')
                    page.goto('about:blank')
                    page.goto(url)
                    page.get_by_text('This link does not work').first.wait_for(timeout=45000)
                with r.check('link', 'a review link shows a PDF'):
                    _, url = link('plan.pdf', review={'download': True, 'earlier_comments': False})
                    page.goto('about:blank')
                    page.goto(url)
                    page.locator('iframe, embed, object').first.wait_for(timeout=45000)
                    page.wait_for_timeout(1500)
                    page.screenshot(path=str(OUT / 'real-pdf.png'))
                with r.check('link', 'an ordinary link still downloads the file whole'):
                    _, url = link('sample.bin')
                    page.goto('about:blank')
                    page.goto(url)
                    with page.expect_download(timeout=60000) as d:
                        page.get_by_role('button', name='Download').first.click(timeout=45000)
                    same = lambda f: hashlib.sha256(Path(f).read_bytes()).hexdigest()
                    assert same(d.value.path()) == same(files / 'sample.bin')
                browser.close()
        finally:
            node.stop()
            page_server.shutdown()
    print(r.summary())
    sys.exit(any(not x.ok for x in r.results))


if __name__ == '__main__':
    main()
