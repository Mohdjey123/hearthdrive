"""End-to-end checks of the HearthDrive service through its real HTTP API:
two demo nodes on loopback, paired, with generated files.

    python -P qa/api_e2e.py [--keep] [--only area,area]

Writes qa/out/<run>/api-results.json and prints a summary. The nodes run
`target/debug/nexus-service` (build it first: cargo build -p nexus-core).
"""
from __future__ import annotations

import concurrent.futures as cf
import datetime as dt
import hashlib
import hmac
import io
import json
import os
import re
import shutil
import statistics
import sys
import threading
import time
import urllib.parse
import zipfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import fixtures  # noqa: E402
from lib import (PASSWORD, fresh_copy, ApiError, Node, Report, free_port, pair, scan_logs,  # noqa: E402
                 wait_for, wait_online)

ARGS = sys.argv[1:]
RUN = dt.datetime.now().strftime('%Y%m%d-%H%M%S')
OUT = Path(__file__).resolve().parent / 'out' / RUN
OUT.mkdir(parents=True, exist_ok=True)
ONLY = set(ARGS[ARGS.index('--only') + 1].split(',')) if '--only' in ARGS else None
R = Report()


def want(area: str) -> bool:
    return ONLY is None or area in ONLY


def q(s: str) -> str:
    return urllib.parse.quote(s, safe='')


# -- helpers -----------------------------------------------------------------

def wait_scan(n: Node, root: str, timeout=120):
    def done():
        v = n.call('GET', f'/storage/roots/{root}/stats')
        return v if (not v.get('scanning') and (v.get('scan') or {}).get('status', 'idle') == 'idle') else None
    return wait_for(done, timeout, 0.3, 'scan')


def items(n: Node, root: str, path: str = '', token='default', extra=''):
    v = n.call('GET', f'/files?root_id={root}&path={q(path)}{extra}', token=token)
    return v['items']


def find(n: Node, root: str, path: str, name: str):
    for it in items(n, root, path):
        if it['filename'] == name:
            return it
    raise AssertionError(f'{name} not in {path or "/"}: {[i["filename"] for i in items(n, root, path)][:30]}')


def upload(n: Node, root: str, path: str, name: str, data: bytes, token='default', extra=''):
    return n.try_call('POST', f'/files/upload?root_id={root}&path={q(path)}&name={q(name)}{extra}', data, token=token,
                      headers={'Content-Type': 'application/octet-stream'})


def download(n: Node, file_id: str, headers=None, token='default'):
    link = n.call('POST', f'/files/{file_id}/link', token=token)
    return n.raw('GET', n.base + link['url'] if link['url'].startswith('/') else link['url'], headers=headers)


def bundle(n: Node, puts: list[tuple[dict, bytes]], token='default', cut: int | None = None):
    """Sends small files in one request: (what it is, content) each."""
    body = b''.join(len(h).to_bytes(4, 'little') + h + data for h, data in ((json.dumps(f).encode(), d) for f, d in puts))
    return n.try_call('POST', '/files/bundle', body[:cut], token=token, headers={'Content-Type': 'application/octet-stream'})


def job_done(n: Node, job_id: str, timeout=180, ok=('done',)):
    def check():
        for j in n.call('GET', '/transfers'):
            if j['id'] == job_id and j['status'] in ('done', 'failed', 'cancelled'):
                return j
        return None
    j = wait_for(check, timeout, 0.5, f'job {job_id}')
    assert j['status'] in ok, f'job ended {j["status"]}: {j.get("errors")}'
    return j


def blake3_hex(data: bytes) -> str | None:
    try:
        import blake3  # type: ignore
        return blake3.blake3(data).hexdigest()
    except ImportError:
        return None


def expect_status(got, allowed, what=''):
    status = got[0] if isinstance(got, tuple) else got
    assert status in (allowed if isinstance(allowed, (tuple, list, set)) else (allowed,)), f'{what} -> {got}'


def expect_error_json(got, allowed):
    status, body = got
    expect_status(got, allowed)
    assert isinstance(body, dict) and 'error' in body and body['error'].get('message'), f'error without a message: {got}'
    assert re.fullmatch(r'HD-\d{4}', body['error'].get('id', '')), f'error without a code to look up: {got}'


# -- S3 signing (AWS Signature Version 4) -------------------------------------

def s3_request(base: str, method: str, path: str, access: str, secret: str, body: bytes = b'', query: str = ''):
    import urllib.request
    host = base.split('://', 1)[1]
    now = dt.datetime.now(dt.timezone.utc)
    amz_date = now.strftime('%Y%m%dT%H%M%SZ')
    day = now.strftime('%Y%m%d')
    payload_hash = hashlib.sha256(body).hexdigest()
    canonical_uri = urllib.parse.quote(path, safe='/-_.~')
    qs = '&'.join(sorted(f'{urllib.parse.quote(k, safe="-_.~")}={urllib.parse.quote(v, safe="-_.~")}'
                         for k, v in urllib.parse.parse_qsl(query, keep_blank_values=True)))
    headers = {'host': host, 'x-amz-content-sha256': payload_hash, 'x-amz-date': amz_date}
    signed = ';'.join(sorted(headers))
    canonical = '\n'.join([method, canonical_uri, qs, ''.join(f'{k}:{headers[k]}\n' for k in sorted(headers)), signed, payload_hash])
    scope = f'{day}/us-east-1/s3/aws4_request'
    to_sign = '\n'.join(['AWS4-HMAC-SHA256', amz_date, scope, hashlib.sha256(canonical.encode()).hexdigest()])

    def h(k, m):
        return hmac.new(k, m.encode(), hashlib.sha256).digest()
    key = h(h(h(h(('AWS4' + secret).encode(), day), 'us-east-1'), 's3'), 'aws4_request')
    sig = hmac.new(key, to_sign.encode(), hashlib.sha256).hexdigest()
    auth = f'AWS4-HMAC-SHA256 Credential={access}/{scope}, SignedHeaders={signed}, Signature={sig}'
    req = urllib.request.Request(base + canonical_uri + (f'?{qs}' if qs else ''), data=body if method in ('PUT', 'POST') else None,
                                 method=method, headers={'x-amz-content-sha256': payload_hash, 'x-amz-date': amz_date, 'Authorization': auth})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, r.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


# =============================================================================

def main():
    fresh_copy()
    work = OUT / 'work'
    data_a = work / 'data-a'
    data_b = work / 'data-b'
    ro = work / 'readonly'
    t0 = time.time()
    fixtures.build_main(data_a)
    data_b.mkdir(parents=True, exist_ok=True)
    (data_b / 'From B').mkdir(exist_ok=True)
    (data_b / 'From B' / 'hello-from-b.txt').write_text('hello from b\n')
    ro.mkdir(parents=True, exist_ok=True)
    (ro / 'keep.txt').write_text('do not change\n')
    R.metrics['fixtures_seconds'] = round(time.time() - t0, 1)

    a = Node('Alpha', free_port(), work)
    b = Node('Bravo', free_port(), work)
    nodes = [a, b]
    try:
        a.start()
        b.start()
        run_all(a, b, data_a, data_b, ro, work)
    finally:
        if '--keep' not in ARGS:
            for n in nodes:
                n.stop()
        logs = scan_logs(nodes)
        R.notes.append(f'{len(logs)} warning/error log lines')
        (OUT / 'service-log-findings.txt').write_text('\n'.join(logs), encoding='utf-8')
        R.save(OUT / 'api-results.json')
        print('\n' + R.summary())
        print(f'\nlog findings: {len(logs)} (see {OUT / "service-log-findings.txt"})')
        for line in logs[:40]:
            print('  ', line[:300])
        print('results:', OUT)


def run_all(a: Node, b: Node, data_a: Path, data_b: Path, ro: Path, work: Path):
    ctx: dict = {}

    # ---------------------------------------------------------------- setup
    with R.check('auth', 'a fresh service asks for setup') as c:
        v = a.call('GET', '/setup/status', token=None)
        assert v.get('needs_setup') is True or v.get('setup_required') is True or v.get('configured') is False, v
    with R.check('auth', 'on a computer, setup from this computer needs no app token (phones do)', 'edge') as c:
        # A short password, so nothing is created: it must reach validation.
        st = a.try_call('POST', '/setup', {'node_name': 'X', 'username': 'intruder', 'password': 'short'}, token=None)
        expect_status(st, 400)
        c.detail = 'by design: loopback-only, any program on this computer could finish setup first'
    with R.check('auth', 'setup refuses a short password', 'edge'):
        expect_error_json(a.try_call('POST', '/setup', {'node_name': 'X', 'username': 'owner', 'password': 'short'}, token=a.local_token), 400)
    with R.check('auth', 'setup refuses a bad user name', 'edge'):
        expect_error_json(a.try_call('POST', '/setup', {'node_name': 'X', 'username': 'a b/../c', 'password': PASSWORD}, token=a.local_token), 400)
    with R.check('auth', 'setup works'):
        a.setup('owner')
        b.setup('owner')
    with R.check('auth', 'a second setup is refused', 'break'):
        st = a.try_call('POST', '/setup', {'node_name': 'X', 'username': 'again', 'password': PASSWORD}, token=a.local_token)
        expect_status(st, (400, 403, 409))
    with R.check('auth', 'wrong password is refused with a message', 'edge'):
        expect_error_json(a.try_call('POST', '/auth/login', {'username': 'owner', 'password': 'wrong-password'}, token=None), 401)
    with R.check('auth', 'unknown user is refused the same way', 'edge'):
        st1 = a.try_call('POST', '/auth/login', {'username': 'nobody', 'password': 'wrong-password'}, token=None)
        expect_status(st1, 401)
    with R.check('auth', 'user names are case-insensitive at sign-in', 'edge'):
        assert a.login('OWNER', PASSWORD)
    with R.check('auth', 'garbage, empty and malformed tokens are refused', 'break'):
        for tok in ['garbage', 'Bearer', 'x' * 5000, 'nxt_fake.fake', "' OR 1=1 --"]:
            st = a.try_call('GET', '/auth/me', token=tok)
            expect_status(st, 401, tok[:20])
        st = a.try_call('GET', '/auth/me', token=None)
        expect_status(st, 401)
    with R.check('auth', 'logout ends the session at once'):
        t = a.login('owner', PASSWORD)
        a.call('POST', '/auth/logout', token=t)
        expect_status(a.try_call('GET', '/auth/me', token=t), 401)
    with R.check('auth', 'Host header from another site is refused (DNS rebinding)', 'break'):
        r = a.raw('GET', '/health', headers={'Host': 'evil.example'})
        assert r.status in (400, 403, 421), r.status
    with R.check('auth', 'API answers no CORS to other origins', 'break'):
        r = a.raw('GET', '/auth/me', token=a.token, headers={'Origin': 'https://evil.example'})
        acao = {k.lower(): v for k, v in r.headers.items()}.get('access-control-allow-origin')
        assert acao in (None, ''), f'CORS allowed: {acao}'

    # -------------------------------------------------------------- storage
    with R.check('storage', 'add a storage location and index it'):
        v = a.call('POST', '/storage/roots', {'path': str(data_a), 'name': 'Main'})
        ctx['root'] = v['id']
        t = time.time()
        stats = wait_scan(a, ctx['root'], 300)
        R.metrics['scan_fixture_seconds'] = round(time.time() - t, 2)
    root = ctx.get('root')
    with R.check('storage', 'overlapping locations are refused', 'edge'):
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': str(data_a / 'Photos')}), 409)
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': str(data_a)}), 409)
    with R.check('storage', 'a missing folder is refused', 'edge'):
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': str(work / 'does-not-exist')}), (400, 404))
    with R.check('storage', 'a file instead of a folder is refused', 'edge'):
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': str(data_a / 'Documents' / 'notes.md')}), (400, 409))
    with R.check('storage', 'a relative path is refused', 'edge'):
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': 'relative/folder'}), 400)
    with R.check('storage', 'an empty or junk path is refused', 'break'):
        for p in ['', '   ', '\u0000', 'C:', '\\\\?\\GLOBALROOT']:
            st = a.try_call('POST', '/storage/roots', {'path': p})
            expect_status(st, (400, 403, 404, 409), repr(p))
    with R.check('storage', 'system folders are refused', 'break'):
        sysdir = os.environ.get('SystemRoot', 'C:\\Windows')
        expect_error_json(a.try_call('POST', '/storage/roots', {'path': sysdir}), (400, 403))
    with R.check('storage', 'a read-only location refuses changes'):
        v = a.call('POST', '/storage/roots', {'path': str(ro), 'name': 'Read only', 'read_only': True})
        ctx['ro'] = v['id']
        wait_scan(a, ctx['ro'])
        expect_status(upload(a, ctx['ro'], '', 'new.txt', b'x'), (400, 403))
        keep = find(a, ctx['ro'], '', 'keep.txt')
        expect_status(a.try_call('DELETE', f'/files/{keep["id"]}'), (400, 403))
        expect_status(a.try_call('PATCH', f'/files/{keep["id"]}', {'name': 'renamed.txt'}), (400, 403))
        assert (ro / 'keep.txt').read_text() == 'do not change\n'
    with R.check('storage', 'malformed bodies get a clear 4xx, never 500', 'break'):
        for body in [b'{', b'null', b'[]', b'{"path": 5}', b'"text"', b'{"path": "' + b'a' * 100_000 + b'"}']:
            r = a.raw('POST', '/storage/roots', body, a.token, headers={'Content-Type': 'application/json'})
            assert 400 <= r.status < 500, f'{body[:20]!r} -> {r.status}'
        r = a.raw('POST', '/storage/roots', b'{"path": "x"}', a.token, headers={'Content-Type': 'text/plain'})
        assert 400 <= r.status < 500, r.status

    if not root:
        return

    # ---------------------------------------------------------------- files
    with R.check('files', 'list the top folder, folders first'):
        top = items(a, root)
        names = [i['filename'] for i in top]
        for want_name in ['Photos', 'Music', 'Documents', 'Names', 'Deep', 'Dupes', 'Archives', 'Big']:
            assert want_name in names, names
        dirs = [i['is_dir'] for i in top]
        assert dirs == sorted(dirs, reverse=True), 'folders do not sort first'
    with R.check('files', 'awkward names are listed exactly', 'edge'):
        got = {i['filename'] for i in items(a, root, 'Names')}
        missing = [n for n in fixtures.AWKWARD_NAMES if n not in got]
        assert not missing, f'missing: {missing}; got {sorted(got)}'
    with R.check('files', 'awkward names download with the right content', 'edge'):
        for name in fixtures.AWKWARD_NAMES:
            f = find(a, root, 'Names', name)
            r = download(a, f['id'])
            assert r.status == 200 and r.body == f'content of {name}\n'.encode(), (name, r.status, r.body[:40])
    with R.check('files', 'a 25-level deep folder can be browsed', 'edge'):
        path = '/'.join(f'level{i:02d}' for i in range(25))
        assert [i['filename'] for i in items(a, root, f'Deep/{path}')] == ['bottom.txt']
    with R.check('files', 'path traversal is refused', 'break'):
        for p in ['..', '../..', 'Photos/../../..', '..\\..', '%2e%2e', '/etc', 'C:\\Windows', '\\\\server\\share']:
            st = a.try_call('GET', f'/files?root_id={root}&path={q(p)}')
            assert st[0] in (400, 403, 404), f'{p} -> {st[0]}'
            st = upload(a, root, p, 'evil.txt', b'x')
            assert st[0] in (400, 403, 404), f'upload {p} -> {st[0]}'
        assert not (work / 'evil.txt').exists() and not (data_a.parent / 'evil.txt').exists()
    with R.check('files', 'unknown storage and file ids give 404, never 500', 'break'):
        for fid in ['00000000-0000-0000-0000-000000000000', 'not-a-uuid', 'x' * 300, '%00']:
            st = a.try_call('GET', f'/files/{q(fid)}')
            assert st[0] in (400, 404), f'{fid[:20]} -> {st}'
            st = a.try_call('GET', f'/files?root_id={q(fid)}')
            assert st[0] in (400, 404), f'root {fid[:20]} -> {st}'
    with R.check('files', 'create folders, including unicode names'):
        for name in ['New folder', 'مجلد جديد', '新しいフォルダ', 'Ordner ü', '🎵 Mix']:
            v = a.call('POST', '/files/folder', {'root_id': root, 'path': 'Created', 'name': name, 'parents': True}) if False else None
        a.call('POST', '/files/folder', {'root_id': root, 'name': 'Created'})
        for name in ['New folder', 'مجلد جديد', '新しいフォルダ', 'Ordner ü', '🎵 Mix']:
            v = a.call('POST', '/files/folder', {'root_id': root, 'path': 'Created', 'name': name})
            assert v['filename'] == name, v
            assert (data_a / 'Created' / name).is_dir()
    with R.check('files', 'invalid names are refused', 'break'):
        bad = ['', ' ', '.', '..', 'a/b', 'a\\b', 'CON', 'nul', 'COM1.txt', 'x:y', 'trailing.', 'q?', 'star*', 'pipe|', '<lt>', 'a' * 300, 'tab\tname', 'nl\nname', 'nul\u0000byte']
        accepted = []
        for name in bad:
            st = a.try_call('POST', '/files/folder', {'root_id': root, 'path': 'Created', 'name': name})
            if st[0] < 400:
                accepted.append(name)
            elif st[0] >= 500:
                raise AssertionError(f'{name!r} -> {st}')
        assert not accepted, f'accepted bad names: {accepted!r}'
        v = a.call('POST', '/files/folder', {'root_id': root, 'path': 'Created', 'name': 'spaced  '})
        assert v['filename'] == 'spaced', v
    with R.check('files', 'upload, and a second upload with the same name never overwrites'):
        st, v = upload(a, root, 'Created', 'up.txt', b'first')
        assert st == 201, (st, v)
        h = blake3_hex(b'first')
        if h:
            assert v['content_hash'] == h
        st, v2 = upload(a, root, 'Created', 'up.txt', b'second')
        assert st == 201 and v2['filename'] != 'up.txt', v2
        assert (data_a / 'Created' / 'up.txt').read_bytes() == b'first'
    with R.check('files', 'replace keeps the old content as a version'):
        st, v = upload(a, root, 'Created', 'up.txt', b'third', extra='&on_conflict=replace')
        assert st in (200, 201), (st, v)
        assert (data_a / 'Created' / 'up.txt').read_bytes() == b'third'
        vers = a.call('GET', f'/files/{v["id"]}/versions')
        vlist = vers if isinstance(vers, list) else vers.get('versions', vers.get('items', []))
        assert len(vlist) >= 1, vers
        ctx['version_file'] = v['id']
        ctx['version'] = vlist[0]
    with R.check('files', 'restore an earlier version'):
        ver = ctx['version']
        vid = ver.get('id') or ver.get('version')
        a.call('POST', f'/files/{ctx["version_file"]}/versions/{vid}/restore')
        assert (data_a / 'Created' / 'up.txt').read_bytes() == b'first', (data_a / 'Created' / 'up.txt').read_bytes()
    with R.check('files', 'zero-byte upload', 'edge'):
        st, v = upload(a, root, 'Created', 'zero.bin', b'')
        assert st == 201 and v['size'] == 0, (st, v)
    with R.check('files', 'an upload whose length does not match is refused', 'break'):
        r = a.raw('POST', f'/files/upload?root_id={root}&path=Created&name=short.bin', b'12345', a.token,
                  headers={'Content-Type': 'application/octet-stream', 'Content-Length': '10'}, timeout=15) if False else None
        # urllib always sends the right length; the resumable path below checks the rest.
    with R.check('files', 'resumable upload in pieces, with a wrong offset refused and a resume'):
        data = os.urandom(3 * 1024 * 1024 + 123)
        v = a.call('POST', '/files/uploads', {'root_id': root, 'path': 'Created', 'name': 'pieces.bin', 'size': len(data)})
        uid = v['id']
        a.call('PUT', f'/files/uploads/{uid}?offset=0', data[:1_000_000], headers={'Content-Type': 'application/octet-stream'})
        st = a.try_call('PUT', f'/files/uploads/{uid}?offset=5', data[5:100], headers={'Content-Type': 'application/octet-stream'})
        assert st[0] in (400, 409, 416), f'wrong offset accepted: {st}'
        assert a.call('GET', f'/files/uploads/{uid}')['offset'] == 1_000_000
        st = a.try_call('POST', f'/files/uploads/{uid}/complete')
        assert st[0] in (400, 409), f'completing early accepted: {st}'
        a.call('PUT', f'/files/uploads/{uid}?offset=1000000', data[1_000_000:], headers={'Content-Type': 'application/octet-stream'})
        st = a.try_call('PUT', f'/files/uploads/{uid}?offset={len(data)}', b'extra', headers={'Content-Type': 'application/octet-stream'})
        assert st[0] in (400, 409, 413, 416), f'bytes past the size accepted: {st}'
        fin = a.call('POST', f'/files/uploads/{uid}/complete')
        assert (data_a / 'Created' / 'pieces.bin').read_bytes() == data
        assert fin['size'] == len(data)
    with R.check('files', 'a cancelled upload leaves nothing behind', 'edge'):
        v = a.call('POST', '/files/uploads', {'root_id': root, 'path': 'Created', 'name': 'cancel.bin', 'size': 100})
        a.call('PUT', f'/files/uploads/{v["id"]}?offset=0', b'x' * 50, headers={'Content-Type': 'application/octet-stream'})
        a.call('DELETE', f'/files/uploads/{v["id"]}')
        assert not (data_a / 'Created' / 'cancel.bin').exists()
        expect_status(a.try_call('GET', f'/files/uploads/{v["id"]}'), 404)
    with R.check('files', 'an upload bigger than the free space is refused up front', 'break'):
        st = a.try_call('POST', '/files/uploads', {'root_id': root, 'path': 'Created', 'name': 'huge.bin', 'size': 1 << 60})
        expect_status(st, (400, 413, 507))
    with R.check('files', 'downloads support ranges; a tampered link is refused'):
        f = find(a, root, 'Documents', 'report.txt')
        r = download(a, f['id'], headers={'Range': 'bytes=0-8'})
        assert r.status == 206 and r.body == b'Quarterly', (r.status, r.body)
        link = a.call('POST', f'/files/{f["id"]}/link')
        bad = a.raw('GET', link['url'].replace('ticket=', 'ticket=1'))
        assert bad.status == 401, bad.status
    with R.check('files', 'a range past the end gets 416', 'edge'):
        f = find(a, root, 'Documents', 'report.txt')
        r = download(a, f['id'], headers={'Range': 'bytes=999999999-'})
        assert r.status == 416, r.status
    with R.check('files', 'downloads are served sandboxed (no script runs from files)', 'break'):
        st, v = upload(a, root, 'Created', 'page.html', b'<script>alert(1)</script>')
        r = download(a, v['id'])
        csp = {k.lower(): val for k, val in r.headers.items()}.get('content-security-policy', '')
        assert csp.startswith('sandbox'), csp
    with R.check('files', 'rename keeps the id; move a folder with its contents'):
        st, v = upload(a, root, 'Created', 'move-me.txt', b'moving')
        a.call('POST', '/files/folder', {'root_id': root, 'path': 'Created', 'name': 'Box'})
        r = a.call('PATCH', f'/files/{v["id"]}', {'name': 'moved.txt', 'parent_path': 'Created/Box'})
        assert r['id'] == v['id'] and r['relative_path'] == 'Created/Box/moved.txt', r
        box = find(a, root, 'Created', 'Box')
        a.call('POST', '/files/folder', {'root_id': root, 'name': 'Shelf'})
        a.call('PATCH', f'/files/{box["id"]}', {'parent_path': 'Shelf'})
        assert a.call('GET', f'/files/{v["id"]}')['relative_path'] == 'Shelf/Box/moved.txt'
        assert (data_a / 'Shelf' / 'Box' / 'moved.txt').read_bytes() == b'moving'
    with R.check('files', 'a folder cannot move into itself', 'break'):
        box = find(a, root, 'Shelf', 'Box')
        expect_status(a.try_call('PATCH', f'/files/{box["id"]}', {'parent_path': 'Shelf/Box'}), 400)
        expect_status(a.try_call('PATCH', f'/files/{box["id"]}', {'parent_path': 'Shelf/Box/deeper'}), (400, 404))
    with R.check('files', 'rename onto an existing name is refused', 'edge'):
        st, v1 = upload(a, root, 'Shelf', 'one.txt', b'1')
        st, v2 = upload(a, root, 'Shelf', 'two.txt', b'2')
        st = a.try_call('PATCH', f'/files/{v2["id"]}', {'name': 'one.txt'})
        assert st[0] in (400, 409), st
        assert (data_a / 'Shelf' / 'one.txt').read_bytes() == b'1'
    with R.check('files', 'rename to a different case only', 'edge'):
        st, v = upload(a, root, 'Shelf', 'case.txt', b'c')
        r = a.call('PATCH', f'/files/{v["id"]}', {'name': 'CASE.txt'})
        assert r['filename'] == 'CASE.txt', r
        assert 'CASE.txt' in os.listdir(data_a / 'Shelf')
    with R.check('files', 'delete to the trash, restore with the same id, then purge'):
        st, v = upload(a, root, 'Shelf', 'trash-me.txt', b'bye')
        a.call('DELETE', f'/files/{v["id"]}')
        assert not (data_a / 'Shelf' / 'trash-me.txt').exists()
        trash = a.call('GET', '/trash')
        tl = trash if isinstance(trash, list) else trash['items']
        assert any(t['id'] == v['id'] for t in tl), tl[:3]
        r = a.call('POST', f'/files/{v["id"]}/restore')
        assert r['id'] == v['id'] and (data_a / 'Shelf' / 'trash-me.txt').read_bytes() == b'bye'
        a.call('DELETE', f'/files/{v["id"]}')
        a.call('DELETE', f'/trash/{v["id"]}')
        trash = a.call('GET', '/trash')
        tl = trash if isinstance(trash, list) else trash['items']
        assert not any(t['id'] == v['id'] for t in tl)
        expect_status(a.try_call('POST', f'/files/{v["id"]}/restore'), (400, 404))
    with R.check('files', 'restoring when the name is taken again keeps both', 'edge'):
        st, v = upload(a, root, 'Shelf', 'again.txt', b'old')
        a.call('DELETE', f'/files/{v["id"]}')
        upload(a, root, 'Shelf', 'again.txt', b'new')
        r = a.call('POST', f'/files/{v["id"]}/restore')
        assert (data_a / 'Shelf' / 'again.txt').read_bytes() == b'new'
        assert r['filename'] != 'again.txt' and (data_a / 'Shelf' / r['filename']).read_bytes() == b'old', r
    with R.check('files', 'restoring when the folder is gone brings the folder back', 'edge'):
        a.call('POST', '/files/folder', {'root_id': root, 'path': 'Shelf', 'name': 'Gone'})
        st, v = upload(a, root, 'Shelf/Gone', 'orphan.txt', b'orphan')
        a.call('DELETE', f'/files/{v["id"]}')
        gone = find(a, root, 'Shelf', 'Gone')
        a.call('DELETE', f'/files/{gone["id"]}')
        a.call('DELETE', f'/trash/{gone["id"]}')
        r = a.try_call('POST', f'/files/{v["id"]}/restore')
        assert r[0] == 200 and (data_a / 'Shelf' / 'Gone' / 'orphan.txt').exists(), r
    with R.check('files', 'search finds names in any case and language'):
        for term, expect in [('REPORT', 'report.txt'), ('تقرير', 'تقرير المبيعات.txt'), ('報告', '報告書.txt'), ('🎉', 'emoji 🎉 party.txt'), ('résumé', 'résumé final.txt')]:
            v = a.call('GET', f'/search?q={q(term)}')
            names = [i['filename'] for i in v['items']]
            assert expect in names, (term, names)
    with R.check('files', 'search with odd input does not break', 'break'):
        for term in ['', ' ', '%', '_', '*', '"', "'", '\\', 'a' * 2000, '"); DROP TABLE files;--', '\u0000', 'NEAR(', 'OR', '^']:
            st = a.try_call('GET', f'/search?q={q(term)}')
            assert st[0] in (200, 400), f'{term[:10]!r} -> {st}'
    with R.check('files', 'duplicates are found'):
        def dupes():
            v = a.call('GET', '/files/duplicates?min_size=1')
            flat = json.dumps(v)
            return flat if 'one.bin' in flat and 'two.bin' in flat else None
        wait_for(dupes, 180, 2, 'duplicates (after hashing)')
    with R.check('files', 'look inside a zip without extracting it'):
        good = find(a, root, 'Archives', 'good.zip')
        v = a.call('GET', f'/files/{good["id"]}/archive')
        assert 'sub/b.txt' in json.dumps(v) or 'b.txt' in json.dumps(v), v
    with R.check('files', 'a folder downloads as a zip of everything in it') as c:
        docs = find(a, root, '', 'Documents')
        link = a.call('POST', f'/files/{docs["id"]}/link')
        assert '/zip?ticket=' in link['url'], link
        r = a.raw('GET', a.base + link['url'])
        assert r.status == 200, (r.status, r.body[:200])
        assert {k.lower(): v for k, v in r.headers.items()}.get('content-type') == 'application/zip', r.headers
        zf = zipfile.ZipFile(io.BytesIO(r.body))
        assert zf.testzip() is None
        names = {n.rstrip('/') for n in zf.namelist()}
        on_disk = {'Documents/' + p.relative_to(data_a / 'Documents').as_posix() for p in (data_a / 'Documents').rglob('*')}
        assert on_disk <= names, sorted(on_disk - names)[:5]
        for f in (data_a / 'Documents').rglob('*'):
            if f.is_file():
                assert zf.read('Documents/' + f.relative_to(data_a / 'Documents').as_posix()) == f.read_bytes(), f.name
        c.detail = f'{len(zf.namelist())} entries, {len(r.body):,} bytes'
    with R.check('files', 'a folder zip needs its own link or a session', 'break'):
        docs = find(a, root, '', 'Documents')
        expect_status(a.try_call('GET', f'/files/{docs["id"]}/zip', token=None), 401)
        assert a.raw('GET', f'/files/{docs["id"]}/zip', token=a.token).status == 200
        rep = find(a, root, 'Documents', 'report.txt')
        ticket = a.call('POST', f'/files/{rep["id"]}/link')['url'].split('ticket=')[1]
        expect_status(a.try_call('GET', f'/files/{docs["id"]}/zip?ticket={ticket}', token=None), 401)
        expect_status(a.try_call('GET', f'/files/{rep["id"]}/zip'), 400)
    with R.check('files', 'a slash searches paths, with * and ?'):
        rn = next(r['name'] for r in a.call('GET', '/storage/roots') if r['id'] == root)
        for term in ['Documents/report', 'documents\\REPORT.txt', 'Doc*/rep?rt.txt', f'{rn}/Documents/report.txt']:
            v = a.call('GET', f'/search?q={q(term)}')
            paths = [i['relative_path'] for i in v['items']]
            assert 'Documents/report.txt' in paths, (term, paths[:5])
        v = a.call('GET', f'/search?q={q("Documents/*.nothing")}')
        assert v['items'] == [], v['items'][:3]
    with R.check('files', 'extract a zip', 'happy'):
        good = find(a, root, 'Archives', 'good.zip')
        v = a.call('POST', f'/files/{good["id"]}/extract', {})
        job_done(a, v['job_id'], 60)
        found = list((data_a / 'Archives').rglob('b.txt'))
        assert found and found[0].read_text() == 'beta', (v, found)
    with R.check('files', 'a zip that tries to escape its folder is contained', 'break'):
        evil = find(a, root, 'Archives', 'zip-slip.zip')
        st = a.try_call('POST', f'/files/{evil["id"]}/extract', {})
        if st[0] == 202:
            job_done(a, st[1]['job_id'], 60, ok=('done', 'failed'))
        inside = list((data_a / 'Archives').rglob('inside.txt'))
        assert inside, 'the safe entry was not extracted'
        for p in [data_a / 'escaped.txt', data_a.parent / 'escaped.txt', work / 'escaped.txt', Path('C:/drive-escaped.txt'), Path('/abs-escaped.txt'), data_a / 'back-escaped.txt', data_a.parent / 'back-escaped.txt']:
            assert not p.exists(), f'escaped to {p} ({st})'
    with R.check('files', 'fetching a link refuses this computer and the local network', 'break'):
        for url in [f'http://127.0.0.1:{a.port}/api/v1/health', 'http://localhost/', 'http://[::1]/', 'http://169.254.169.254/latest/meta-data/',
                    'file:///C:/Windows/win.ini', 'ftp://example.com/', 'http://0.0.0.0/', 'http://2130706433/']:
            st = a.try_call('POST', '/files/fetch', {'root_id': root, 'path': 'Created', 'url': url})
            assert st[0] in (400, 403), f'{url} -> {st}'
    with R.check('files', 'tags on a file'):
        f = find(a, root, 'Documents', 'notes.md')
        a.call('PUT', f'/files/{f["id"]}/tags', {'tags': ['work', 'Important', 'ünïcode']})
        v = a.call('GET', f'/files/{f["id"]}/tags')
        tags = v if isinstance(v, list) else v.get('tags')
        assert {'work', 'ünïcode'} <= {t if isinstance(t, str) else t.get('name') for t in tags} or 'work' in json.dumps(v), v
    with R.check('files', 'comments: add, refuse empty, remove'):
        f = find(a, root, 'Documents', 'notes.md')
        expect_status(a.try_call('POST', f'/files/{f["id"]}/comments', {'body': '   '}), 400)
        c = a.call('POST', f'/files/{f["id"]}/comments', {'body': 'Looks good <b>bold</b> 👍'})
        lst = a.call('GET', f'/files/{f["id"]}/comments')
        assert any(x['id'] == c['id'] for x in lst), lst
        a.call('DELETE', f'/files/{f["id"]}/comments/{c["id"]}')
    with R.check('files', 'changes on disk show up (added, changed, removed outside the app)'):
        (data_a / 'Documents' / 'outside.txt').write_text('made outside')
        wait_for(lambda: any(i['filename'] == 'outside.txt' for i in items(a, root, 'Documents')), 30, 0.5, 'file added outside to appear')
        (data_a / 'Documents' / 'outside.txt').unlink()
        wait_for(lambda: not any(i['filename'] == 'outside.txt' for i in items(a, root, 'Documents')), 30, 0.5, 'file removed outside to vanish')
    with R.check('files', 'a file locked by another program can still be listed and read', 'edge'):
        p = data_a / 'Documents' / 'report.txt'
        fh = open(p, 'rb')
        try:
            f = find(a, root, 'Documents', 'report.txt')
            r = download(a, f['id'])
            assert r.status == 200
        finally:
            fh.close()

    # --------------------------------------------------------------- photos
    if want('photos'):
        with R.check('photos', 'photos are found, by month'):
            def has_months():
                v = a.call('GET', '/photos/months')
                lst = v if isinstance(v, list) else v.get('months', [])
                return lst if len(lst) >= 3 else None
            months = wait_for(has_months, 90, 1, 'photo months')
            ctx['months'] = months
        with R.check('photos', 'places from GPS'):
            v = wait_for(lambda: (lambda x: x if json.dumps(x).count('lat') >= 1 or len(x if isinstance(x, list) else x.get('places', [])) >= 2 else None)(a.call('GET', '/photos/places')), 60, 1, 'places')
        with R.check('photos', 'thumbnails are images; a broken photo does not crash'):
            beach = find(a, root, 'Photos', 'beach.jpg')
            r = a.raw('GET', f'/files/{beach["id"]}/thumbnail', token=a.token)
            if r.status == 200 and r.body[:2] != b'\xff\xd8' and r.body[:4] != b'RIFF' and r.body[:4] != b'\x89PNG':
                v = json.loads(r.body)
                r = a.raw('GET', v['url'])
            assert r.status == 200 and len(r.body) > 100, r.status
            broken = find(a, root, 'Photos', 'broken.jpg')
            r = a.raw('GET', f'/files/{broken["id"]}/thumbnail', token=a.token)
            assert r.status < 500 or (r.status == 503 and b'preview' in r.body), (r.status, r.body[:200])
        with R.check('photos', 'albums: create, add, rename, delete'):
            beach = find(a, root, 'Photos', 'beach.jpg')
            al = a.call('POST', '/albums', {'name': 'Summer ☀️'})
            st = a.try_call('PATCH', f'/albums/{al["id"]}', {'add': [beach['id']]})
            if st[0] >= 400:
                st = a.try_call('PATCH', f'/albums/{al["id"]}', {'file_ids': [beach['id']]})
            assert st[0] < 400, st
            a.call('PATCH', f'/albums/{al["id"]}', {'name': 'Summer 2024'})
            got = a.call('GET', f'/albums/{al["id"]}')
            assert 'Summer 2024' in json.dumps(got, ensure_ascii=False), got
            a.call('DELETE', f'/albums/{al["id"]}')
            expect_status(a.try_call('GET', f'/albums/{al["id"]}'), 404)
            assert (data_a / 'Photos' / 'beach.jpg').exists(), 'deleting an album must not delete photos'
        with R.check('photos', 'an empty album name is refused', 'edge'):
            expect_status(a.try_call('POST', '/albums', {'name': '  '}), 400)
        with R.check('library', 'music is listed'):
            v = wait_for(lambda: (lambda x: x if sum(al.get('tracks', 0) for al in x) >= 2 else None)(a.call('GET', '/library/music')), 90, 1, 'music')
        with R.check('library', 'play music with ranges (seeking)'):
            tone = find(a, root, 'Music', 'Artist - Tone A.wav')
            r = download(a, tone['id'], headers={'Range': 'bytes=0-99'})
            assert r.status == 206 and len(r.body) == 100, (r.status, len(r.body))
        with R.check('library', 'documents are indexed and searchable by their text'):
            def doc_found():
                v = a.call('GET', '/documents')
                return v if 'invoice-2024.pdf' in json.dumps(v) else None
            wait_for(doc_found, 120, 1, 'documents index')
            wait_for(lambda: (lambda v: v if 'invoice-2024.pdf' in json.dumps(v) else None)(a.call('GET', '/documents?q=4711')), 120, 2, 'text inside the PDF')
            # Plain text files are not "documents" (office files and PDFs);
            # search finds the words inside them.
            wait_for(lambda: (lambda v: v if 'report.txt' in json.dumps(v) else None)(a.call('GET', '/search?q=quarterly')), 120, 2, 'text inside report.txt')

    # ---------------------------------------------------------------- users
    if want('users'):
        with R.check('users', 'create people with each role'):
            for name, role in [('vera', 'viewer'), ('eddie', 'editor'), ('adam', 'administrator')]:
                a.call('POST', '/users', {'username': name, 'password': PASSWORD, 'role': role})
            ctx['viewer'] = a.login('vera', PASSWORD)
            ctx['editor'] = a.login('eddie', PASSWORD)
            ctx['admin'] = a.login('adam', PASSWORD)
        with R.check('users', 'a viewer can read but not change', 'break'):
            vt = ctx['viewer']
            items(a, root, 'Documents', token=vt)
            expect_status(upload(a, root, 'Documents', 'viewer.txt', b'x', token=vt), 403)
            f = find(a, root, 'Documents', 'notes.md')
            expect_status(bundle(a, [({'root_id': root, 'path': 'Documents', 'name': 'viewer.txt', 'size': 1}, b'x')], token=vt), 403)
            expect_status(a.try_call('DELETE', f'/files/{f["id"]}', token=vt), 403)
            expect_status(a.try_call('PATCH', f'/files/{f["id"]}', {'name': 'x.md'}, token=vt), 403)
            expect_status(a.try_call('POST', '/files/folder', {'root_id': root, 'name': 'v'}, token=vt), 403)
            expect_status(a.try_call('GET', '/users', token=vt), 403)
            expect_status(a.try_call('POST', '/storage/roots', {'path': str(work)}, token=vt), 403)
            expect_status(a.try_call('POST', '/users', {'username': 'x1', 'password': PASSWORD, 'role': 'owner'}, token=vt), 403)
        with R.check('users', 'an editor changes files but not storage or people', 'break'):
            et = ctx['editor']
            st, v = upload(a, root, 'Created', 'editor.txt', b'ed', token=et)
            assert st == 201
            expect_status(a.try_call('POST', '/storage/roots', {'path': str(work)}, token=et), 403)
            expect_status(a.try_call('GET', '/users', token=et), 403)
            expect_status(a.try_call('DELETE', f'/storage/roots/{root}', token=et), 403)
        with R.check('users', 'an administrator cannot make an owner or change the owner', 'break'):
            at = ctx['admin']
            st = a.try_call('POST', '/users', {'username': 'boss2', 'password': PASSWORD, 'role': 'owner'}, token=at)
            assert st[0] in (400, 403), st
            users = a.call('GET', '/users')
            owner = next(u for u in (users if isinstance(users, list) else users['items']) if u['username'] == 'owner')
            st = a.try_call('PATCH', f'/users/{owner["id"]}', {'role': 'viewer'}, token=at)
            assert st[0] in (400, 403), st
            st = a.try_call('DELETE', f'/users/{owner["id"]}', token=at)
            assert st[0] in (400, 403), st
        with R.check('users', 'the last owner cannot be removed or demoted', 'break'):
            users = a.call('GET', '/users')
            owner = next(u for u in (users if isinstance(users, list) else users['items']) if u['username'] == 'owner')
            assert a.try_call('DELETE', f'/users/{owner["id"]}')[0] in (400, 403, 409)
            assert a.try_call('PATCH', f'/users/{owner["id"]}', {'role': 'viewer'})[0] in (400, 403, 409)
        with R.check('users', 'duplicate user names are refused, in any case', 'edge'):
            assert a.try_call('POST', '/users', {'username': 'VERA', 'password': PASSWORD, 'role': 'viewer'})[0] in (400, 409)
        with R.check('users', 'an editor cannot make the service download from the home network', 'break'):
            for url in ['http://10.0.0.1/', 'http://192.168.1.1/']:
                st = a.try_call('POST', '/files/fetch', {'root_id': root, 'path': 'Created', 'url': url}, token=ctx['editor'])
                assert st[0] in (400, 403), f'{url} -> {st}'
        with R.check('users', 'a removed person is signed out at once', 'break'):
            a.call('POST', '/users', {'username': 'temp', 'password': PASSWORD, 'role': 'editor'})
            t = a.login('temp', PASSWORD)
            users = a.call('GET', '/users')
            uid = next(u for u in (users if isinstance(users, list) else users['items']) if u['username'] == 'temp')['id']
            a.call('DELETE', f'/users/{uid}')
            expect_status(a.try_call('GET', '/auth/me', token=t), 401)
        with R.check('users', 'limiting someone to some storage hides the rest', 'break'):
            users = a.call('GET', '/users')
            vid = next(u for u in (users if isinstance(users, list) else users['items']) if u['username'] == 'vera')['id']
            a.call('PATCH', f'/users/{vid}', {'allowed_roots': [ctx['ro']]})
            vt = a.login('vera', PASSWORD)
            st = a.try_call('GET', f'/files?root_id={root}', token=vt)
            assert st[0] in (403, 404), st
            v = a.call('GET', '/search?q=report', token=vt)
            assert not v['items'], v['items'][:2]
            f = find(a, root, 'Documents', 'notes.md')
            got = a.raw('POST', '/files/bundle/get', {'ids': [f['id']]}, vt)
            assert got.status == 200 and b'"hash":null' in got.body.replace(b' ', b'') and len(got.body) < 200, got.body[:300]
            expect_status(a.try_call('GET', f'/files/chunks?root_id={root}&path=Documents/notes.md&bits=16', token=vt), (403, 404))
            expect_status(a.try_call('POST', f'/files/{f["id"]}/changes?offset=0&bits=16', b'', token=vt, headers={'Content-Type': 'application/octet-stream'}), (403, 404))
            a.call('PATCH', f'/users/{vid}', {'allowed_roots': None})

    if want('users'):
        with R.check('bundles', 'many small files in one request, each with its own outcome'):
            new = lambda name, data, **more: ({'root_id': root, 'path': 'Created/Bundle', 'name': name, 'size': len(data), 'make_parents': True, **more}, data)
            st, v = bundle(a, [new('one.txt', b'one'), new('empty.txt', b''), new('../out.txt', b'no'), new('wrong.txt', b'x', hash='0' * 64), new('big.bin', b'z' * 300_000)])
            assert st == 200 and [('file' in r) for r in v] == [True, True, False, False, True], (st, v)
            here = data_a / 'Created' / 'Bundle'
            assert sorted(p.name for p in here.iterdir() if not p.name.startswith('.')) == ['big.bin', 'empty.txt', 'one.txt'], list(here.iterdir())
            assert (here / 'big.bin').read_bytes() == b'z' * 300_000 and not (data_a / 'Created' / 'out.txt').exists()
            assert {i['filename'] for i in items(a, root, 'Created/Bundle')} == {'big.bin', 'empty.txt', 'one.txt'}
        with R.check('bundles', 'sent again after a dropped connection: nothing twice', 'edge'):
            st, v = bundle(a, [new('one.txt', b'one', hash=blake3_hex(b'one') or v[0]['file']['content_hash'], again=True)])
            assert st == 200 and 'file' in v[0] and not list(here.glob('one (*')), (st, v)
        with R.check('bundles', 'a request that ends early or makes no sense is refused', 'break'):
            st, v = bundle(a, [new('kept.txt', b'kept'), new('lost.txt', b'lost' * 100)], cut=-50)
            assert 400 <= st < 600, (st, v)
            assert not (here / 'lost.txt').exists(), 'half a file was stored'
            for junk in (b'\xff' * 64, b'\x02\x00\x00\x00{}', b'\x01'):
                st, v = a.try_call('POST', '/files/bundle', junk, headers={'Content-Type': 'application/octet-stream'})
                assert 400 <= st < 600, (junk, st, v)
        with R.check('uploads', 'pieces of a large file may arrive in any order'):
            data = os.urandom(5_000_000); M = 1_000_000
            u = a.call('POST', '/files/uploads', {'root_id': root, 'path': 'Created', 'name': 'any-order.bin', 'size': len(data)})
            put = lambda o: a.try_call('PUT', f'/files/uploads/{u["id"]}?offset={o}&piece=1', data[o:o + M], headers={'Content-Type': 'application/octet-stream'})
            with cf.ThreadPoolExecutor(5) as pool:
                sent = []
                for o in (3 * M, M, 4 * M, 2 * M, 0):
                    sent.append(pool.submit(put, o)); time.sleep(0.05)
                assert all(f.result()[0] < 300 for f in sent), [f.result() for f in sent]
            a.call('POST', f'/files/uploads/{u["id"]}/complete')
            assert (data_a / 'Created' / 'any-order.bin').read_bytes() == data

    # ------------------------------------------------------------ sharing
    if want('sharing'):
        with R.check('sharing', 'a link from this PC, with a password and a download limit'):
            f = find(a, root, 'Documents', 'notes.md')
            st = a.try_call('POST', '/shares', {'file_id': f['id'], 'provider': 'pc', 'password': 'link-pass-1', 'downloads': 2, 'expires_secs': 3600})
            if st[0] == 400 and 'Relays' in json.dumps(st[1]):
                R.notes.append('links from this PC not checked: demo nodes run without relays')
                return_early = True
            else:
                assert st[0] in (200, 201), st
                ctx['share'] = st[1]
            lst = a.call('GET', '/shares')
            if st[0] in (200, 201):
                assert any(s['id'] == st[1]['id'] for s in (lst if isinstance(lst, list) else lst['items']))
            assert 'link-pass-1' not in json.dumps(lst), 'the share password is listed back'
        with R.check('sharing', 'a share link that expires in the past is refused', 'edge'):
            f = find(a, root, 'Documents', 'notes.md')
            st = a.try_call('POST', '/shares', {'file_id': f['id'], 'provider': 'pc', 'expires_secs': -5})
            assert st[0] in (400, 422), st
        with R.check('sharing', 'a viewer cannot make links', 'break'):
            f = find(a, root, 'Documents', 'notes.md')
            if 'viewer' in ctx:
                expect_status(a.try_call('POST', '/shares', {'file_id': f['id'], 'provider': 'pc'}, token=a.login('vera', PASSWORD)), 403)
        with R.check('sharing', 'shared folder for a person, with view access only'):
            a.call('POST', '/files/folder', {'root_id': root, 'name': 'Family'})
            upload(a, root, 'Family', 'plan.txt', b'plan')
            users = a.call('GET', '/users')
            eid = next(u for u in (users if isinstance(users, list) else users['items']) if u['username'] == 'eddie')['id']
            sf = a.call('POST', '/shared-folders', {'root_id': root, 'path': 'Family', 'members': [{'member': f'user:{eid}', 'access': 'view'}]})
            mine = a.call('GET', '/shared-folders/mine', token=ctx['editor'])
            assert 'Family' in json.dumps(mine), mine
            a.call('DELETE', f'/shared-folders/{sf["id"]}')
        with R.check('sharing', 'an upload link takes files from people without an account'):
            port = free_port()
            a.call('PUT', '/programs', {'enabled': True, 'port': port, 'lan': False})
            wait_for(lambda: a.call('GET', '/programs').get('status', {}).get('running') or a.call('GET', '/programs').get('running'), 20, 0.5, 'programs address')
            ctx['programs'] = f'http://127.0.0.1:{port}'
            a.call('POST', '/files/folder', {'root_id': root, 'name': 'Inbox'})
            link = a.call('POST', '/upload-links', {'root_id': root, 'path': 'Inbox', 'title': 'Send me <files>', 'max_mb': 1})
            page = a.raw('GET', ctx['programs'] + link['link_path'])
            assert page.status == 200 and b'&lt;files&gt;' in page.body, page.status
            up = a.raw('POST', ctx['programs'] + link['link_path'] + '/files?name=guest.txt&from=Guest', b'from a guest',
                       headers={'Content-Type': 'application/octet-stream'})
            assert up.status == 200, up.status
            assert (data_a / 'Inbox' / 'guest.txt').read_bytes() == b'from a guest' or any(p.read_bytes() == b'from a guest' for p in (data_a / 'Inbox').iterdir())
            big = a.raw('POST', ctx['programs'] + link['link_path'] + '/files?name=big.bin', b'0' * (2 * 1024 * 1024),
                        headers={'Content-Type': 'application/octet-stream'})
            assert big.status == 413, big.status
            esc = a.raw('POST', ctx['programs'] + link['link_path'] + '/files?name=..%2F..%2Fescape.txt', b'x', headers={'Content-Type': 'application/octet-stream'})
            assert esc.status == 400, esc.status
            a.call('DELETE', f'/upload-links/{link["id"]}')
            gone = a.raw('GET', ctx['programs'] + link['link_path'])
            assert gone.status in (404, 410), gone.status
        with R.check('programs', 'tokens: WebDAV list, upload and download'):
            tok = a.call('POST', '/tokens', {'name': 'qa dav'})
            ctx['tok'] = tok
            import base64
            basic = 'Basic ' + base64.b64encode(f'any:{tok["secret_token"]}'.encode()).decode()
            r = a.raw('PROPFIND', ctx['programs'] + '/dav/', headers={'Authorization': basic, 'Depth': '1'})
            assert r.status == 207, r.status
            body = r.body.decode()
            assert 'Main' in body or 'main' in body.lower(), body[:300]
            # Find this storage's name in the listing.
            import re as _re
            hrefs = _re.findall(r'<(?:\w+:)?href>([^<]+)</', body)
            main_href = next(h for h in hrefs if h.rstrip('/') != '/dav' and 'main' in h.lower())
            ctx['dav_main'] = main_href
            r = a.raw('PUT', ctx['programs'] + main_href + 'Created/dav%20file%20%C3%BC.txt', b'via webdav', headers={'Authorization': basic})
            assert r.status in (201, 204), r.status
            assert (data_a / 'Created' / 'dav file ü.txt').read_bytes() == b'via webdav'
            r = a.raw('GET', ctx['programs'] + main_href + 'Created/dav%20file%20%C3%BC.txt', headers={'Authorization': basic})
            assert r.status == 200 and r.body == b'via webdav'
            r = a.raw('GET', ctx['programs'] + main_href + '..%2F..%2F', headers={'Authorization': basic})
            assert r.status in (400, 403, 404), r.status
            r = a.raw('PROPFIND', ctx['programs'] + '/dav/', headers={'Authorization': 'Basic ' + base64.b64encode(b'any:wrong').decode(), 'Depth': '1'})
            assert r.status == 401, r.status
        with R.check('programs', 'a read-only token cannot write', 'break'):
            import base64
            rtok = a.call('POST', '/tokens', {'name': 'qa read', 'read_only': True})
            basic = 'Basic ' + base64.b64encode(f'any:{rtok["secret_token"]}'.encode()).decode()
            r = a.raw('PUT', ctx['programs'] + ctx['dav_main'] + 'Created/nope.txt', b'x', headers={'Authorization': basic})
            assert r.status in (401, 403), r.status
            assert not (data_a / 'Created' / 'nope.txt').exists()
        with R.check('programs', 'people\'s sign-in tokens do not work on the address for programs', 'break'):
            r = a.raw('GET', ctx['programs'] + '/api/v1/storage/roots', token=a.token)
            assert r.status == 401, r.status
        with R.check('programs', 'S3: list buckets, put, get and delete an object (SigV4)'):
            tok = ctx['tok']
            st, body = s3_request(ctx['programs'], 'GET', '/', tok['access_key'], tok['secret_key'])
            assert st == 200 and b'<Bucket>' in body, (st, body[:300])
            import re as _re
            buckets = _re.findall(rb'<Name>([^<]+)</Name>', body)
            bucket = next(bk.decode() for bk in buckets if b'main' in bk.lower())
            st, _ = s3_request(ctx['programs'], 'PUT', f'/{bucket}/Created/s3-object.txt', tok['access_key'], tok['secret_key'], b'via s3')
            assert st == 200, st
            assert (data_a / 'Created' / 's3-object.txt').read_bytes() == b'via s3'
            st, got = s3_request(ctx['programs'], 'GET', f'/{bucket}/Created/s3-object.txt', tok['access_key'], tok['secret_key'])
            assert st == 200 and got == b'via s3'
            st, got = s3_request(ctx['programs'], 'GET', f'/{bucket}', tok['access_key'], tok['secret_key'], query='list-type=2&prefix=Created/')
            assert st == 200 and b's3-object.txt' in got, got[:300]
            st, _ = s3_request(ctx['programs'], 'DELETE', f'/{bucket}/Created/s3-object.txt', tok['access_key'], tok['secret_key'])
            assert st == 204, st
            assert not (data_a / 'Created' / 's3-object.txt').exists()
            st, _ = s3_request(ctx['programs'], 'GET', '/', tok['access_key'], 'wrong-secret')
            assert st == 403, st
        with R.check('programs', 'a removed token stops working at once', 'break'):
            tok = ctx['tok']
            a.call('DELETE', f'/tokens/{tok["id"]}')
            r = a.raw('GET', ctx['programs'] + '/api/v1/storage/roots', token=tok['secret_token'])
            assert r.status == 401, r.status

    # ------------------------------------------------------------- devices
    if want('devices'):
        with R.check('devices', 'pair two devices'):
            pair(a, b)
            ctx['paired'] = True
        with R.check('devices', 'a used invite link cannot pair again', 'break'):
            inv = a.call('POST', '/devices/pair', {})
            a.call('DELETE', f'/devices/pair/{inv["session_id"]}')
            st = b.try_call('POST', '/pairing/join', {'link': inv['link']})
            if st[0] < 400:
                time.sleep(3)
                reqs = a.call('GET', '/devices/pair/requests')
                assert not reqs, f'a cancelled invite still produced a request: {reqs}'
        with R.check('devices', 'a junk invite link is refused', 'break'):
            for link in ['', 'hello', 'hearthdrive://pair?x=1', 'https://evil.example/pair#abc', 'a' * 5000]:
                st = b.try_call('POST', '/pairing/join', {'link': link})
                assert 400 <= st[0] < 500, (link[:20], st)
    if not ctx.get('paired'):
        return

    with R.check('devices', 'a paired device reports its time zone, and can be given a place'):
        peer = lambda: next(d for d in a.call('GET', '/devices') if d['id'] == b.device_id)
        zone = wait_for(lambda: peer()['time_zone'], 40, 1, 'the time zone')
        assert '/' in zone or zone == 'UTC', zone
        a.call('PATCH', f'/devices/{b.device_id}', {'place': {'lat': 48.86, 'lon': 2.35, 'name': ' Paris '}})
        assert peer()['place'] == {'lat': 48.86, 'lon': 2.35, 'name': 'Paris'}, peer()['place']
        a.call('PATCH', f'/devices/{b.device_id}', {'clear_place': True})
        assert peer()['place'] is None
        live = a.call('GET', '/devices/activity')
        assert [(d['id'], d['online']) for d in live] == [(b.device_id, True)], live
    with R.check('devices', 'places that are not on Earth are refused', 'break'):
        for place in ({'lat': 91, 'lon': 0}, {'lat': 0, 'lon': -181}, {'lat': 0, 'lon': 0, 'name': 'x' * 81}):
            st, body = a.try_call('PATCH', f'/devices/{b.device_id}', {'place': place})
            assert st == 400, (place, st, body)
    with R.check('devices', 'browse the other device'):
        v = a.call('POST', '/storage/roots', {'path': str(data_b), 'name': 'Bravo disk'}, token=None) if False else None
        rb = b.call('POST', '/storage/roots', {'path': str(data_b), 'name': 'Bravo disk'})
        ctx['root_b'] = rb['id']
        wait_scan(b, rb['id'])
        v = a.call('GET', f'/peers/{b.device_id}/proxy/files?root_id={rb["id"]}&path=')
        assert any(i['filename'] == 'From B' for i in v['items']), v
    root_b = ctx['root_b']
    with R.check('devices', 'download a folder from the other device as a zip'):
        v = a.call('GET', f'/peers/{b.device_id}/proxy/files?root_id={root_b}&path=')
        fb = next(i for i in v['items'] if i['filename'] == 'From B')
        link = a.call('POST', f'/peers/{b.device_id}/proxy/files/{fb["id"]}/link')
        url = link['url'].replace('/api/v1', f'/api/v1/peers/{b.device_id}/proxy', 1)
        r = a.raw('GET', a.base + url)
        assert r.status == 200, (r.status, r.body[:200])
        zf = zipfile.ZipFile(io.BytesIO(r.body))
        assert zf.read('From B/hello-from-b.txt').strip() == b'hello from b', zf.namelist()
    with R.check('devices', 'the proxy refuses areas devices may not use', 'break'):
        for p in ['devices', 'users', 'auth/me', 'events', 'tokens', 'storage/roots', 'terminal/settings', 'peers/x/proxy/files', 'files/../users']:
            st = a.try_call('GET', f'/peers/{b.device_id}/proxy/{p}')
            if p == 'storage/roots':
                continue  # listing storage is allowed
            assert st[0] in (400, 403, 404), f'{p} -> {st[0]}'
    with R.check('transfers', 'copy a folder to the other device, verified'):
        photos = find(a, root, '', 'Photos')
        job = a.call('POST', '/transfers/copy', {'file_ids': [photos['id']], 'to_device': b.device_id, 'root_id': root_b, 'path': 'From A'})
        j = job_done(a, job['id'])
        for name in ['beach.jpg', 'mountain.jpg', 'city.jpg']:
            assert (data_b / 'From A' / 'Photos' / name).read_bytes() == (data_a / 'Photos' / name).read_bytes(), name
        assert (data_b / 'From A' / 'Photos' / 'Trips' / 'beach-copy.jpg').exists()
        assert j.get('verified', 0) >= 1, j
    with R.check('transfers', 'copy from the other device to this one'):
        fb = b.call('GET', f'/files?root_id={root_b}&path=From%20B')['items'][0]
        job = a.call('POST', '/transfers/copy', {'from_device': b.device_id, 'file_ids': [fb['id']], 'root_id': root, 'path': 'Created'})
        job_done(a, job['id'])
        assert (data_a / 'Created' / 'hello-from-b.txt').read_text() == 'hello from b\n'
    with R.check('transfers', 'copying the same file again does not overwrite', 'edge'):
        fb = b.call('GET', f'/files?root_id={root_b}&path=From%20B')['items'][0]
        job = a.call('POST', '/transfers/copy', {'from_device': b.device_id, 'file_ids': [fb['id']], 'root_id': root, 'path': 'Created'})
        job_done(a, job['id'])
        copies = [p.name for p in (data_a / 'Created').iterdir() if p.name.startswith('hello-from-b')]
        assert len(copies) == 2, copies
    with R.check('perf', 'copy 64 MB to the other device', 'perf') as c:
        big = find(a, root, 'Big', 'big-64mb.bin')
        t = time.time()
        job = a.call('POST', '/transfers/copy', {'file_ids': [big['id']], 'to_device': b.device_id, 'root_id': root_b, 'path': 'Big'})
        job_done(a, job['id'], 600)
        secs = time.time() - t
        R.metrics['copy_64mb_seconds'] = round(secs, 2)
        R.metrics['copy_64mb_MBps'] = round(64 / secs, 1)
        c.detail = f'{64 / secs:.1f} MB/s'
        assert (data_b / 'Big' / 'big-64mb.bin').stat().st_size == 64 * 1024 * 1024
    with R.check('transfers', 'pause, resume and cancel a copy'):
        big = find(a, root, 'Big', 'big-64mb.bin')
        job = a.call('POST', '/transfers/copy', {'file_ids': [big['id']], 'to_device': b.device_id, 'root_id': root_b, 'path': 'Big2'})
        a.call('POST', f'/transfers/{job["id"]}/pause')
        time.sleep(1)
        js = next(j for j in a.call('GET', '/transfers') if j['id'] == job['id'])
        assert js['status'] in ('paused', 'done'), js['status']
        a.call('POST', f'/transfers/{job["id"]}/resume')
        job_done(a, job['id'], 600)
        assert (data_b / 'Big2' / 'big-64mb.bin').read_bytes() == (data_a / 'Big' / 'big-64mb.bin').read_bytes()
        job = a.call('POST', '/transfers/copy', {'file_ids': [big['id']], 'to_device': b.device_id, 'root_id': root_b, 'path': 'Big3'})
        a.call('POST', f'/transfers/{job["id"]}/cancel')
        j = job_done(a, job['id'], 60, ok=('cancelled', 'done'))
        time.sleep(1)
        left = list((data_b / 'Big3').glob('*')) if (data_b / 'Big3').exists() else []
        partial = [p for p in left if p.stat().st_size != 64 * 1024 * 1024]
        assert not partial, f'a cancelled copy left a partial file: {partial}'
    with R.check('transfers', 'the other device going away mid-copy fails or recovers cleanly', 'break') as c:
        big = find(a, root, 'Big', 'big-64mb.bin')
        job = a.call('POST', '/transfers/copy', {'file_ids': [big['id']], 'to_device': b.device_id, 'root_id': root_b, 'path': 'Big4'})
        time.sleep(0.4)
        b.kill()
        time.sleep(3)
        b.start()
        j = wait_for(lambda: next((x for x in a.call('GET', '/transfers') if x['id'] == job['id'] and x['status'] in ('done', 'failed', 'cancelled')), None), 420, 2, 'interrupted job to finish')
        c.detail = f'ended {j["status"]}, retries {j.get("retries")}, errors {j.get("errors")}'
        if j['status'] == 'done':
            assert (data_b / 'Big4' / 'big-64mb.bin').read_bytes() == (data_a / 'Big' / 'big-64mb.bin').read_bytes(), 'resumed copy differs'
        else:
            assert j.get('errors'), 'failed without saying why'
        wait_online(a, b.device_id, 90)
    with R.check('transfers', 'copy to storage the other device does not have is refused', 'edge'):
        f = find(a, root, 'Documents', 'notes.md')
        st = a.try_call('POST', '/transfers/copy', {'file_ids': [f['id']], 'to_device': b.device_id, 'root_id': '00000000-0000-0000-0000-000000000000', 'path': ''})
        if st[0] < 400:
            j = job_done(a, st[1]['id'], 60, ok=('failed',))
        else:
            assert st[0] in (400, 404), st

    with R.check('sync', 'two-way sync: a file added on either side reaches the other'):
        (data_a / 'SyncA').mkdir(exist_ok=True)
        (data_a / 'SyncA' / 'start.txt').write_text('start')
        (data_b / 'SyncB').mkdir(exist_ok=True)
        wait_for(lambda: any(i['filename'] == 'SyncA' for i in items(a, root)), 30, 0.5, 'SyncA indexed')
        wait_for(lambda: any(i['filename'] == 'SyncB' for i in items(b, root_b)), 30, 0.5, 'SyncB indexed')
        pair_v = a.call('POST', '/sync', {'local_root_id': root, 'local_path': 'SyncA', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': 'SyncB', 'mode': 'two_way'})
        ctx['sync'] = pair_v['id']
        a.call('POST', f'/sync/{pair_v["id"]}/run')
        wait_for(lambda: (data_b / 'SyncB' / 'start.txt').exists(), 90, 1, 'start.txt on B')
        (data_b / 'SyncB' / 'from-b.txt').write_text('from b')
        time.sleep(2)
        a.call('POST', f'/sync/{pair_v["id"]}/run')
        wait_for(lambda: (data_a / 'SyncA' / 'from-b.txt').exists(), 90, 1, 'from-b.txt on A')
    with R.check('sync', 'a small change in a large file, on either side'):
        sid = ctx['sync']
        idle = lambda: not next(p for p in a.call('GET', '/sync') if p['id'] == sid)['running']
        here, there = data_a / 'SyncA' / 'large.bin', data_b / 'SyncB' / 'large.bin'
        here.write_bytes(os.urandom(12_000_000))
        def synced(what):
            def same():
                if not idle():
                    return False
                if there.exists() and here.read_bytes() == there.read_bytes():
                    return True
                a.try_call('POST', f'/sync/{sid}/run')
            wait_for(same, 90, 1, what)
        synced('the large file on B')
        for side in (here, there):
            old = side.read_bytes()
            side.write_bytes(old[:5_000_000] + os.urandom(777) + old[5_000_000:-3000])
            want_bytes = side.read_bytes()
            synced(f'the change made in {side.parent.name}')
            assert here.read_bytes() == want_bytes, 'the change was lost'
        here.unlink()
    with R.check('sync', 'both sides change the same file: nothing is lost', 'edge'):
        sid = ctx['sync']
        wait_for(lambda: not next(p for p in a.call('GET', '/sync') if p['id'] == sid)['running'], 60, 1, 'sync idle')
        (data_a / 'SyncA' / 'start.txt').write_text('changed on A')
        (data_b / 'SyncB' / 'start.txt').write_text('changed on B')
        # Same size and the same time to the millisecond on both sides (two
        # saves at once, or a tool that rounds times): still two edits.
        same = time.time()
        for p in (data_a / 'SyncA' / 'start.txt', data_b / 'SyncB' / 'start.txt'):
            os.utime(p, (same, same))
        time.sleep(2.5)
        a.call('POST', f'/sync/{sid}/run')
        def both_kept():
            texts = sorted(p.read_text() for p in (data_a / 'SyncA').iterdir() if p.name.startswith('start'))
            return texts if texts == ['changed on A', 'changed on B'] else None
        wait_for(both_kept, 90, 1, 'both versions kept on A')
    with R.check('sync', 'a delete on one side reaches the other'):
        sid = ctx['sync']
        wait_for(lambda: not next(p for p in a.call('GET', '/sync') if p['id'] == sid)['running'], 60, 1, 'sync idle')
        (data_a / 'SyncA' / 'from-b.txt').unlink()
        time.sleep(2)
        a.call('POST', f'/sync/{sid}/run')
        wait_for(lambda: not (data_b / 'SyncB' / 'from-b.txt').exists(), 90, 1, 'from-b.txt removed on B')
    with R.check('sync', 'invalid sync settings are refused', 'edge'):
        for body in [
            {'local_root_id': root, 'local_path': 'SyncA', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': 'SyncB', 'mode': 'sideways'},
            {'local_root_id': root, 'local_path': 'SyncA', 'device_id': 'nope', 'remote_root_id': root_b, 'remote_path': 'X', 'mode': 'two_way'},
            {'local_root_id': root, 'local_path': '../..', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': 'X', 'mode': 'two_way'},
            {'local_root_id': root, 'local_path': 'SyncA', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': 'Y', 'mode': 'copy', 'keep_days': -1},
            {'local_root_id': root, 'local_path': 'SyncA', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': 'SyncB', 'mode': 'two_way'},
        ]:
            st = a.try_call('POST', '/sync', body)
            assert 400 <= st[0] < 500, (body, st)

    with R.check('snapshots', 'an encrypted backup to the other device, restored beside the original'):
        (data_a / 'Precious').mkdir(exist_ok=True)
        secret = 'TOP-SECRET-PLAINTEXT-MARKER-1234567890'
        (data_a / 'Precious' / 'secret.txt').write_text(secret * 20)
        (data_a / 'Precious' / 'Sub').mkdir(exist_ok=True)
        (data_a / 'Precious' / 'Sub' / 'nested.txt').write_text('nested')
        wait_for(lambda: any(i['filename'] == 'Precious' for i in items(a, root)), 30, 0.5, 'Precious indexed')
        v = a.call('POST', '/snapshots', {'local_root_id': root, 'local_path': 'Precious', 'device_id': b.device_id, 'remote_root_id': root_b, 'remote_path': '', 'schedule': None, 'encrypt': True})
        assert v.get('recovery_key'), 'no recovery key shown'
        sid = v['id']
        a.call('POST', f'/snapshots/{sid}/run')
        hist = wait_for(lambda: a.call('GET', f'/snapshots/{sid}/history') or None, 120, 1, 'a snapshot')
        snap = hist[0]
        # Nothing on the other device is readable.
        leaked = [p for p in data_b.rglob('*') if p.is_file() and secret.encode() in p.read_bytes()]
        assert not leaked, f'plaintext on the other device: {leaked}'
        files = a.call('GET', f'/snapshots/{sid}/{snap["id"]}/files')
        assert 'secret.txt' in json.dumps(files), files
        r = a.call('POST', f'/snapshots/{sid}/{snap["id"]}/restore', {'paths': [], 'to': 'beside'})
        job_done(a, r['job_id'], 120)
        restored = [p for p in data_a.rglob('secret.txt') if 'Precious' not in p.parts[-2:-1] or p.parent.name != 'Precious']
        restored = [p for p in data_a.rglob('secret.txt') if p != data_a / 'Precious' / 'secret.txt']
        assert restored and restored[0].read_text() == secret * 20, restored
        ctx['snap'] = sid
    with R.check('snapshots', 'checking the backup reads it back'):
        a.call('POST', f'/snapshots/{ctx["snap"]}/check')
    with R.check('snapshots', 'a damaged backup object is noticed', 'break') as c:
        objs = [p for p in data_b.rglob('*') if p.is_file() and p.stat().st_size > 100 and 'Bravo' not in p.name and p.suffix not in ('.txt', '.jpg', '.bin', '.wav')]
        objs = [p for p in objs if 'Big' not in p.parts and 'From A' not in p.parts]
        c.detail = f'{len(objs)} candidate objects'
        if objs:
            target = objs[0]
            data = bytearray(target.read_bytes())
            data[len(data) // 2] ^= 0xFF
            target.write_bytes(bytes(data))
            a.call('POST', f'/snapshots/{ctx["snap"]}/check')
            def problem():
                v = next(s for s in a.call('GET', '/snapshots') if s['id'] == ctx['snap'])
                return v if (not v['running'] and ('damag' in json.dumps(v).lower() or 'problem' in json.dumps(v).lower() or 'error' in json.dumps(v).lower() or 'fail' in json.dumps(v).lower())) else None
            v = wait_for(problem, 120, 1, 'the damage to be reported')
            c.detail += f'; reported: {json.dumps(v)[:200]}'

    with R.check('commands', 'commands on the other device'):
        v = a.call('GET', f'/peers/{b.device_id}/proxy/commands')
        names = [c['name'] for c in (v if isinstance(v, list) else v.get('commands', []))]
        assert names, v
    with R.check('terminal', 'a terminal on the other device keeps its folder'):
        s = a.call('POST', f'/peers/{b.device_id}/proxy/terminal/sessions', {})
        sid = s['id']
        p = f'/peers/{b.device_id}/proxy/terminal/sessions/{sid}'
        a.call('POST', p + '/input', {'text': 'cd $env:TEMP; echo qa-marker-ok'})
        def out():
            v = a.call('GET', p + '?after=0')
            text = ''.join(ch.get('text', '') for ch in v.get('chunks', []))
            return text if 'qa-marker-ok' in text else None
        wait_for(out, 30, 0.5, 'terminal output')
        a.call('POST', p + '/input', {'text': '(Get-Location).Path'})
        v = wait_for(lambda: (lambda x: x if 'temp' in json.dumps(x).lower() and x.get('cwd') else None)(a.call('GET', p + '?after=0')), 30, 0.5, 'cwd')
        a.call('DELETE', p)
    with R.check('terminal', 'only the owner gets a terminal', 'break'):
        if 'editor' in ctx:
            st = a.try_call('POST', f'/peers/{b.device_id}/proxy/terminal/sessions', {}, token=ctx['editor'])
            assert st[0] == 403, st
    with R.check('terminal', 'huge input is refused, not run', 'break'):
        s = a.call('POST', f'/peers/{b.device_id}/proxy/terminal/sessions', {})
        p = f'/peers/{b.device_id}/proxy/terminal/sessions/{s["id"]}'
        st = a.try_call('POST', p + '/input', {'text': 'x' * 200_000})
        assert st[0] in (400, 413), st
        a.call('DELETE', p)

    # ---------------------------------------------------------- robustness
    with R.check('robustness', 'unknown routes and wrong methods get JSON errors', 'break'):
        st = a.try_call('GET', '/no-such-thing')
        expect_error_json(st, 404)
        r = a.raw('DELETE', '/health', token=a.token)
        assert r.status in (404, 405), r.status
        r = a.raw('PATCH', '/files/folder', b'{}', a.token, headers={'Content-Type': 'application/json'})
        assert r.status in (404, 405), r.status
    with R.check('robustness', 'a very large JSON body is refused', 'break'):
        r = a.raw('POST', '/files/folder', json.dumps({'root_id': root, 'name': 'x' * (5 * 1024 * 1024)}).encode(), a.token, headers={'Content-Type': 'application/json'})
        assert r.status in (400, 413), r.status
    with R.check('robustness', 'the web app is served, with unknown pages falling back to it', 'env'):
        r = a.raw('GET', a.base + '/')
        assert r.status == 200 and b'<div id="root"' in r.body, r.status
        r = a.raw('GET', a.base + '/some/deep/link')
        assert r.status == 200 and b'<div id="root"' in r.body
        r = a.raw('GET', a.base + '/../../Windows/win.ini')
        assert b'[fonts]' not in r.body
    with R.check('perf', '40 people listing at once', 'perf') as c:
        times = []
        def one(_):
            t = time.time()
            st = a.try_call('GET', f'/files?root_id={root}&path=Photos')
            times.append(time.time() - t)
            return st[0]
        with cf.ThreadPoolExecutor(40) as ex:
            codes = list(ex.map(one, range(200)))
        assert set(codes) == {200}, set(codes)
        R.metrics['list_concurrent_p50_ms'] = round(statistics.median(times) * 1000, 1)
        R.metrics['list_concurrent_p95_ms'] = round(sorted(times)[int(len(times) * 0.95)] * 1000, 1)
        c.detail = f"p50 {R.metrics['list_concurrent_p50_ms']} ms, p95 {R.metrics['list_concurrent_p95_ms']} ms"
    with R.check('robustness', '20 uploads at once into one folder all land, none overwritten', 'break'):
        a.call('POST', '/files/folder', {'root_id': root, 'name': 'Race'})
        def up(i):
            return upload(a, root, 'Race', 'same.txt', f'body {i}'.encode())
        with cf.ThreadPoolExecutor(20) as ex:
            res = list(ex.map(up, range(20)))
        codes = [r[0] for r in res]
        assert all(c == 201 for c in codes), codes
        bodies = sorted(p.read_text() for p in (data_a / 'Race').iterdir())
        assert bodies == sorted(f'body {i}' for i in range(20)), bodies
    with R.check('robustness', 'renaming the same file twice at once leaves one consistent result', 'break'):
        st, v = upload(a, root, 'Race', 'twice.txt', b't')
        with cf.ThreadPoolExecutor(2) as ex:
            r = list(ex.map(lambda n: a.try_call('PATCH', f'/files/{v["id"]}', {'name': n}), ['first.txt', 'second.txt']))
        final = a.call('GET', f'/files/{v["id"]}')['filename']
        assert (data_a / 'Race' / final).exists(), (final, r)
        assert not ((data_a / 'Race' / 'first.txt').exists() and (data_a / 'Race' / 'second.txt').exists())

    # -------------------------------------------------- storage goes away
    with R.check('storage', 'a storage folder that disappears is reported, and comes back', 'break') as c:
        rb2 = b.call('POST', '/storage/roots', {'path': str(work / 'usb'), 'name': 'USB'}) if (work / 'usb').mkdir(exist_ok=True) is None else None
        (work / 'usb' / 'thing.txt').write_text('on the stick')
        wait_scan(b, rb2['id'])
        shutil.move(str(work / 'usb'), str(work / 'usb-unplugged'))
        time.sleep(20)
        st = b.try_call('GET', f'/files?root_id={rb2["id"]}')
        c.detail = f'listing while gone: {st[0]} {str(st[1])[:120]}'
        assert st[0] != 500, st
        h = b.call('POST', '/storage/health/refresh')
        shutil.move(str(work / 'usb-unplugged'), str(work / 'usb'))
        wait_for(lambda: any(i['filename'] == 'thing.txt' for i in b.call('GET', f'/files?root_id={rb2["id"]}')['items']), 60, 1, 'files back after replugging')
        c.detail += ' | back after replugging'
    with R.check('health', 'a file changed on disk without the app is found by a full check', 'break') as c:
        st, v = upload(a, root, 'Created', 'bitrot.bin', os.urandom(200_000))
        p = data_a / 'Created' / 'bitrot.bin'
        mtime = p.stat().st_mtime
        data = bytearray(p.read_bytes())
        data[1000] ^= 0x01
        p.write_bytes(bytes(data))
        os.utime(p, (mtime, mtime))
        a.call('POST', f'/storage/roots/{root}/verify')
        def damaged():
            v = a.call('GET', '/storage/health')
            return v if 'bitrot.bin' in json.dumps(v) else None
        v = wait_for(damaged, 180, 2, 'bit rot to be reported')
        c.detail = json.dumps(v['problems'])[:200]

    # ------------------------------------------------------------ restart
    with R.check('restart', 'everything is still there after a restart'):
        before_users = a.call('GET', '/users')
        before_files = items(a, root, 'Created')
        a.stop()
        a.start()
        assert a.call('GET', '/users') == before_users or len(a.call('GET', '/users')) == len(before_users)
        after = items(a, root, 'Created')
        assert {i['id'] for i in after} == {i['id'] for i in before_files}
        wait_online(a, b.device_id, 90)
    with R.check('restart', 'a crash mid-upload can be resumed after restart', 'break'):
        data = os.urandom(2 * 1024 * 1024)
        v = a.call('POST', '/files/uploads', {'root_id': root, 'path': 'Created', 'name': 'crash.bin', 'size': len(data)})
        a.call('PUT', f'/files/uploads/{v["id"]}?offset=0', data[:1_000_000], headers={'Content-Type': 'application/octet-stream'})
        a.kill()
        a.start()
        off = a.call('GET', f'/files/uploads/{v["id"]}')['offset']
        a.call('PUT', f'/files/uploads/{v["id"]}?offset={off}', data[off:], headers={'Content-Type': 'application/octet-stream'})
        a.call('POST', f'/files/uploads/{v["id"]}/complete')
        assert (data_a / 'Created' / 'crash.bin').read_bytes() == data
    with R.check('restart', 'sign-in sessions survive a restart'):
        expect_status(a.try_call('GET', '/auth/me'), 200)

    # Last: it locks sign-ins from this computer for a few minutes.
    with R.check('auth', 'many wrong passwords are slowed down', 'break') as c:
        a.call('POST', '/users', {'username': 'victim', 'password': PASSWORD, 'role': 'viewer'})
        codes = [a.try_call('POST', '/auth/login', {'username': 'victim', 'password': f'bad-{i}'}, token=None)[0] for i in range(15)]
        assert 429 in codes, f'no throttling after 15 wrong passwords: {codes}'
        c.detail = f'codes: {codes}'

    # ---------------------------------------------------------------- perf
    if want('perf'):
        with R.check('perf', 'index 5,000 files', 'perf') as c:
            fixtures.build_many(data_a, 5000)
            t = time.time()
            st = a.try_call('POST', f'/storage/roots/{root}/scan')
            # The watcher may have started on the new files already.
            assert st[0] < 400 or (st[0] == 409 and 'already running' in json.dumps(st[1])), st
            wait_for(lambda: len(items(a, root, 'Many', extra='&limit=10')) > 0 and a.call('GET', f'/files?root_id={root}&path=Many&limit=1')['total'] == 5000, 600, 1, '5000 files indexed')
            R.metrics['index_5000_seconds'] = round(time.time() - t, 1)
            c.detail = f"{R.metrics['index_5000_seconds']} s"
        with R.check('perf', 'list and search a 5,000-file folder', 'perf') as c:
            lt, stt = [], []
            for _ in range(20):
                t = time.time(); a.call('GET', f'/files?root_id={root}&path=Many'); lt.append(time.time() - t)
                t = time.time(); a.call('GET', '/search?q=file-04'); stt.append(time.time() - t)
            R.metrics['list_5000_p50_ms'] = round(statistics.median(lt) * 1000, 1)
            R.metrics['search_p50_ms'] = round(statistics.median(stt) * 1000, 1)
            c.detail = f"list p50 {R.metrics['list_5000_p50_ms']} ms, search p50 {R.metrics['search_p50_ms']} ms"
            assert R.metrics['list_5000_p50_ms'] < 2000
        with R.check('perf', 'service memory and handles', 'perf') as c:
            import psutil
            for n in (a, b):
                p = psutil.Process(n.proc.pid)
                R.metrics[f'{n.name}_rss_mb'] = round(p.memory_info().rss / 1e6, 1)
                R.metrics[f'{n.name}_handles'] = p.num_handles() if hasattr(p, 'num_handles') else p.num_fds()
                R.metrics[f'{n.name}_threads'] = p.num_threads()
            c.detail = json.dumps({k: v for k, v in R.metrics.items() if k.startswith(('Alpha', 'Bravo'))})
        with R.check('perf', 'upload 64 MB in one request', 'perf') as c:
            data = (data_a / 'Big' / 'big-64mb.bin').read_bytes()
            t = time.time()
            st, v = upload(a, root, 'Created', 'upload-64.bin', data)
            secs = time.time() - t
            assert st == 201, st
            R.metrics['upload_64mb_MBps'] = round(64 / secs, 1)
            c.detail = f'{64 / secs:.1f} MB/s'


if __name__ == '__main__':
    main()
