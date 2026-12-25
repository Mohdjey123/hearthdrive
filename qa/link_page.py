"""The page that links from this PC open (apps/link-page), for review links,
in Chromium, Firefox and WebKit.

    python qa/link_page.py [browser ...]

The computer at the other end is played by a small script in place of the
WebAssembly part, with files made here by ffmpeg: this checks the page, its
player, its service worker and its comments. What the computer answers is
tested in crates/nexus-api/tests/shares.rs. Screenshots: qa/out/link/.
"""
import http.server
import json
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

from playwright.sync_api import sync_playwright

HERE = Path(__file__).resolve().parent
WEB = HERE.parent / 'apps' / 'link-page' / 'web'
OUT = HERE / 'out' / 'link'
SECS = 9

FAKE = r'''
const q = new URLSearchParams(location.hash.slice(1))
const files = JSON.parse(await (await fetch('/data/files.json')).text())
const store = (globalThis.__store = { comments: [], log: [], down: false, broken: 0 })
store.comments.push({ id: 'own', author: 'sam', guest: false, body: 'Watch the <b>colours</b> here\nsecond line', at_ms: 6000, created_at: Date.now() - 60000, key: '' })
export default async () => {}
export class Link {
  static async open() { store.log.push('open'); return new Link() }
  async close() {}
  answer(r) {
    store.log.push(`${r.op}${r.op === 'piece' ? ` ${r.v}/${r.n}` : ''}`)
    const f = files[q.get('file')]
    if (store.down) return [{ ok: false, error: 'not_found', message: 'This link no longer works.' }]
    if (q.get('password') && r.password !== q.get('password')) {
      return [{ ok: false, error: r.password ? 'wrong_password' : 'password', message: 'That password is not right.' }]
    }
    if (r.op === 'info') return [{ ok: true, ...f.info }]
    if (r.op === 'comments') {
      return [{ ok: true }, new TextEncoder().encode(JSON.stringify(store.comments.map(({ key, ...c }) => ({ ...c, mine: key === r.guest }))))]
    }
    if (r.op === 'comment') {
      if (!/^[0-9a-f]{32}$/.test(r.guest)) return [{ ok: false, message: 'no key' }]
      store.comments.push({ id: `c${store.comments.length}`, author: r.name, guest: true, body: r.body, at_ms: r.at_ms, created_at: Date.now(), key: r.guest })
      return [{ ok: true }]
    }
    if (r.op === 'uncomment') { store.comments = store.comments.filter((c) => !(c.id === r.comment && c.key === r.guest)); return [{ ok: true }] }
    if (r.op === 'piece') return [{ ok: true }, `/data/${f.pieces}/${r.v}-${r.n}.ts`]
    if (r.op === 'preview') return [{ ok: true }, `/data/${f.preview}`]
    if (r.op === 'get') {
      if (!f.info.review.can_download && !(r.view && f.info.review.whole)) return [{ ok: false, error: 'view_only', message: 'only for viewing' }]
      return [{ ok: true, size: f.info.size }, `/data/${f.path}`, r.offset ?? 0, r.length]
    }
    throw new Error(`unknown ${r.op}`)
  }
  async info(password) { return JSON.stringify(this.answer({ op: 'info', password })[0]) }
  async ask(body) { return JSON.stringify(this.answer(JSON.parse(body))[0]) }
  async fetch(body, sink, begun) {
    if (store.broken) { store.broken--; throw 'The connection to the computer was lost (test)' }
    const [head, data, from = 0, length] = this.answer(JSON.parse(body))
    if (!head.ok) return JSON.stringify(head)
    let bytes = typeof data === 'string' ? new Uint8Array(await (await fetch(data)).arrayBuffer()) : data
    bytes = bytes.slice(from, length == null ? undefined : from + length)
    begun()
    for (let i = 0; i < bytes.length; i += 65536) await sink(bytes.slice(i, i + 65536))
    return JSON.stringify({ ...head, length: bytes.length })
  }
  async download(password, offset, sink) {
    const [head, data] = this.answer({ op: 'get', password })
    if (!head.ok) return JSON.stringify(head)
    await sink(new Uint8Array(await (await fetch(data)).arrayBuffer()))
    return JSON.stringify(head)
  }
}
'''


def ffmpeg(*args):
    subprocess.run(['ffmpeg', '-v', 'error', '-y', *map(str, args)], check=True)


def make_files(data: Path):
    """A video in two qualities, a song, a picture, a text and a PDF."""
    picture = f'testsrc2=size=1280x720:rate=24:duration={SECS}'
    sound = f'sine=frequency=330:duration={SECS}'
    (data / 'cut').mkdir()
    for height, rate in ((720, '1500k'), (360, '400k')):
        ffmpeg('-f', 'lavfi', '-i', picture, '-f', 'lavfi', '-i', sound, '-vf', f'scale=-2:{height}', '-c:v', 'libx264',
               '-pix_fmt', 'yuv420p', '-b:v', rate, '-g', 96, '-sc_threshold', 0, '-c:a', 'aac', '-f', 'segment',
               '-segment_time', 4, '-segment_format', 'mpegts', data / 'cut' / f'{height}-%d.ts')
    ffmpeg('-f', 'lavfi', '-i', 'sine=frequency=440:duration=90', '-c:a', 'pcm_s16le', data / 'song.wav')
    ffmpeg('-f', 'lavfi', '-i', 'testsrc2=size=1600x1000', '-frames:v', 1, data / 'poster.jpg')
    (data / 'notes.txt').write_text('Scene one.\n<script>document.title = "bad"</script>\n', encoding='utf-8')
    body = b'BT /F1 40 Tf 80 700 Td (A quiet street) Tj ET'
    pdf = b'%%PDF-1.4\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n' \
          b'3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 612 792]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj\n' \
          b'4 0 obj<</Length %d>>stream\n%s\nendstream endobj\n' \
          b'5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n%%%%EOF\n' % (len(body), body)
    (data / 'script.pdf').write_bytes(pdf)

    def entry(path, mime, kind, **review):
        extra = {k: review.pop(k) for k in ('pieces_dir', 'shown') if k in review}
        full = {'kind': kind, 'can_download': False, 'preview': False, 'whole': True, 'plain': True, 'duration_ms': None,
                'pieces': None, 'piece_secs': 4, 'qualities': [], 'by': 'sam', **review}
        size = (data / path).stat().st_size if (data / path).exists() else 4_200_000
        return {'path': path, 'pieces': extra.get('pieces_dir'), 'preview': extra.get('shown'),
                'info': {'name': path, 'size': size, 'mime': mime, 'is_dir': False, 'expires_at': None, 'review': full}}

    qualities = [{'name': 720, 'kbps': 1628, 'width': 1280, 'height': 720}, {'name': 360, 'kbps': 528, 'width': 640, 'height': 360}]
    files = {
        'video': entry('cut.mp4', 'video/mp4', 'video', whole=False, duration_ms=SECS * 1000, pieces=3, qualities=qualities, pieces_dir='cut'),
        'song': entry('song.wav', 'audio/wav', 'audio'),
        'photo': entry('poster.jpg', 'image/jpeg', 'image', preview=True, can_download=True, shown='poster.jpg'),
        'text': entry('notes.txt', 'text/plain', 'text'),
        'pdf': entry('script.pdf', 'application/pdf', 'pdf'),
        'other': entry('model.blend', 'application/octet-stream', 'other', whole=False),
    }
    (data / 'files.json').write_text(json.dumps(files), encoding='utf-8')


def serve(data: Path):
    class Handler(http.server.SimpleHTTPRequestHandler):
        extensions_map = {**http.server.SimpleHTTPRequestHandler.extensions_map, '.mjs': 'text/javascript', '.js': 'text/javascript'}

        def translate_path(self, path):
            path = path.split('?')[0].split('#')[0]
            if path.startswith('/data/'):
                return str(data / path[6:])
            return str(WEB / (path.lstrip('/') or 'index.html'))

        def do_GET(self):
            if self.path == '/pkg/hearthdrive_link.js':
                body = FAKE.encode()
                self.send_response(200)
                self.send_header('Content-Type', 'text/javascript')
                self.send_header('Content-Length', str(len(body)))
                self.end_headers()
                self.wfile.write(body)
            else:
                super().do_GET()

        def log_message(self, *_):
            pass

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f'http://localhost:{server.server_port}'


failed = []


def check(browser, name, ok, detail=''):
    print(f"{'ok  ' if ok else 'FAIL'} {browser}: {name}" + (f' ({detail})' if detail and not ok else ''), flush=True)
    if not ok:
        failed.append(f'{browser}: {name}')


def until(page, expression, seconds=15):
    """Waits for it. (wait_for_function needs eval, which the page's policy forbids.)"""
    end = time.monotonic() + seconds
    while not page.evaluate(expression):
        if time.monotonic() > end:
            raise TimeoutError(f'not in {seconds} s: {expression}')
        page.wait_for_timeout(50)


def video_page(p, name):
    """A video plays from pieces, with comments at a moment."""
    p.fill('#pw', 'wrong')
    p.click('#pw-go')
    p.get_by_text('That password is not right').wait_for()
    p.fill('#pw', 'sesame')
    p.click('#pw-go')
    p.locator('#c-list li').first.wait_for()
    if not p.evaluate("'MediaSource' in window || 'ManagedMediaSource' in window"):
        p.get_by_text('This browser cannot play it').wait_for()
        check(name, 'a browser that cannot play it says so', True)
        p.close()
        return
    p.locator('#stage video').wait_for()
    check(name, 'a comment from here is shown as text', 'Watch the <b>colours</b> here' in p.inner_text('#c-list'))
    p.get_by_role('button', name='0:06').wait_for()
    p.evaluate("document.querySelector('video').muted = true")
    p.evaluate("document.querySelector('video').play()")
    until(p, "document.querySelector('video').currentTime > 0.5")
    check(name, 'the video plays and has its whole length', abs(p.evaluate("document.querySelector('video').duration") - SECS) < 0.4,
          str(p.evaluate("document.querySelector('video').duration")))
    p.get_by_role('button', name='0:06').click()
    until(p, "(v => v.currentTime >= 5.9 && !v.seeking && v.readyState >= 2)(document.querySelector('video'))")
    check(name, 'a moment in a comment jumps there', p.evaluate("document.querySelector('video').currentTime") < 8.5)
    p.click('#c-body')
    check(name, 'writing pauses the video', p.evaluate("document.querySelector('video').paused"))
    p.keyboard.type('Cut this shorter')
    p.click('#c-send')
    check(name, 'a name is asked for', 'Enter your name first' in p.inner_text('#c-error'))
    p.fill('#c-name', 'Ana <i>L</i>')
    p.click('#c-send')
    p.get_by_text('Cut this shorter').wait_for()
    sent = p.evaluate('__store.comments.at(-1)')
    check(name, 'the comment has its moment', 5500 < (sent['at_ms'] or 0) < 9100, str(sent))
    check(name, 'names are text', 'Ana <i>L</i>' in p.inner_text('#c-list'))
    p.select_option('#quality', label='720p')
    p.evaluate("document.querySelector('video').currentTime = 0.1")
    until(p, "__store.log.some((l) => l.startsWith('piece 720/'))")
    until(p, "document.querySelector('video').videoHeight === 720 || (document.querySelector('video').play(), false)")
    check(name, 'the quality can be chosen', True)
    p.evaluate('__store.broken = 1')
    p.fill('#c-body', 'And after a lost connection')
    p.uncheck('#c-at')
    p.click('#c-send')
    p.locator('#c-list').get_by_text('And after a lost connection').wait_for()
    check(name, 'it connects again by itself', p.evaluate("__store.log.filter((l) => l === 'open').length") == 2)
    check(name, 'a comment without a moment', p.evaluate('__store.comments.at(-1).at_ms') is None)
    p.screenshot(path=OUT / f'{name}-video.png')
    row = p.locator('#c-list li', has_text='And after a lost')
    row.get_by_role('button', name='Delete').click()
    row.get_by_role('button', name='Delete it?').click()
    row.wait_for(state='detached')
    check(name, "one's own comment can be deleted, others' not", p.locator('#c-list').get_by_role('button', name='Delete').count() == 1)
    check(name, 'no download is offered', not p.is_visible('#v-download'))
    p.set_viewport_size({'width': 390, 'height': 800})
    wide = p.evaluate('document.documentElement.scrollWidth')
    check(name, 'it fits a phone', wide <= 390, str(wide))
    p.screenshot(path=OUT / f'{name}-phone.png', full_page=True)
    p.close()


def review(browser, name, base):
    context = browser.new_context(viewport={'width': 1200, 'height': 900})
    problems = []

    def open_page(fragment):
        page = context.new_page()
        page.set_default_timeout(15_000)
        page.on('pageerror', lambda e: problems.append(str(e)))
        page.on('console', lambda m: problems.append(m.text) if 'Content Security Policy' in m.text and 'frame-ancestors' not in m.text else None)
        page.goto(f'{base}/#{fragment}&k=0123456789')
        return page

    video_page(open_page('file=video&password=sesame'), name)

    # A song: the player asks the service worker for parts. The WebKit made
    # for Windows plays neither those nor files in memory (Safari does both),
    # so there it is only checked that the page says so.
    p = open_page('file=song')
    if name == 'webkit' and sys.platform == 'win32':
        p.get_by_text('Your browser cannot play this file.').wait_for()
        check(name, 'a browser that cannot play a song says so', True)
    else:
        p.locator('#stage audio').wait_for()
        until(p, "document.querySelector('audio').duration > 80")
        check(name, 'a song has its length', abs(p.evaluate("document.querySelector('audio').duration") - 90) < 1)
        p.evaluate("(a => { a.muted = true; a.currentTime = 70; return a.play() })(document.querySelector('audio'))")
        until(p, "document.querySelector('audio').currentTime > 70.3")
        check(name, 'a song plays from anywhere', True)
        parts = p.evaluate("__store.log.filter((l) => l === 'get').length")
        check(name, 'by its parts', parts > 1, str(parts))
    p.close()

    p = open_page('file=photo')
    until(p, "document.querySelector('#stage img')?.naturalWidth > 100")
    p.get_by_role('button', name='Show the original').click()
    until(p, "__store.log.includes('get')")
    until(p, "document.querySelectorAll('#v-tools button').length === 1")
    check(name, 'a photo, and its original', p.is_visible('#v-download') and p.evaluate("document.querySelector('#stage img').naturalWidth") == 1600)
    p.screenshot(path=OUT / f'{name}-photo.png')
    p.evaluate('window.showSaveFilePicker = undefined')
    with p.expect_download() as got:
        p.click('#v-download')
    check(name, 'the original downloads', got.value.suggested_filename == 'poster.jpg')
    p.click('#again')
    check(name, 'and the review stays', p.is_visible('#stage img') and not p.is_visible('#card'))
    p.close()

    p = open_page('file=text')
    p.locator('#stage pre').wait_for()
    check(name, 'text stays text', '<script>' in p.inner_text('#stage pre') and p.title().startswith('notes.txt'))
    p.fill('#c-name', 'Ana')
    p.fill('#c-body', 'Fine')
    p.click('#c-send')
    p.locator('#c-list').get_by_text('Fine').wait_for()
    check(name, 'no moment without a player', p.evaluate('__store.comments.at(-1).at_ms') is None and not p.is_visible('#at-row'))
    p.evaluate('__store.down = true')
    p.fill('#c-body', 'Too late')
    p.click('#c-send')
    p.get_by_text('This link no longer works.').wait_for()
    check(name, 'a link that was taken down says so', p.input_value('#c-body') == 'Too late')
    p.close()

    p = open_page('file=pdf')
    p.locator('#stage iframe, #stage a').first.wait_for()
    p.wait_for_timeout(1500)
    p.screenshot(path=OUT / f'{name}-pdf.png')
    check(name, 'a PDF is shown or can be opened', True)
    p.close()

    p = open_page('file=other')
    p.get_by_text('This kind of file cannot be shown here.').wait_for()
    check(name, 'other files say so', True)
    p.close()
    check(name, 'no errors in the page', not problems, '; '.join(problems[:3]))
    context.close()


def main():
    wanted = sys.argv[1:] or ['chromium', 'firefox', 'webkit']
    OUT.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
        data = Path(tmp)
        make_files(data)
        base = serve(data)
        with sync_playwright() as pw:
            for name in wanted:
                browser = getattr(pw, name).launch()
                try:
                    review(browser, name, base)
                except Exception as e:  # noqa: BLE001 - the other browsers still run
                    check(name, 'finished', False, str(e).splitlines()[0] if len(sys.argv) < 2 else str(e))
                browser.close()
    print(f"\n{'all passed' if not failed else f'{len(failed)} failed: ' + '; '.join(failed)}")
    sys.exit(1 if failed else 0)


main()
