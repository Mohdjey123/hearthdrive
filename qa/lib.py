"""Shared pieces of the HearthDrive quality checks: demo nodes on loopback,
an API client, pairing, results and log scanning.

Demo nodes run the debug service (`cargo build -p nexus-core`) with their own
data folder and port, on a loopback-only network, so they never touch the
HearthDrive installed on this computer or the internet.
"""
from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import time
import traceback
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILT = ROOT / 'target' / 'debug' / ('nexus-service.exe' if os.name == 'nt' else 'nexus-service')
# The nodes run a copy, so cargo can rebuild while checks run (Windows locks
# a running program's file).
EXE = ROOT / 'qa' / 'out' / 'bin' / BUILT.name


def fresh_copy():
    import shutil
    EXE.parent.mkdir(parents=True, exist_ok=True)
    if not EXE.exists() or EXE.stat().st_mtime < BUILT.stat().st_mtime:
        shutil.copy2(BUILT, EXE)
UI_DIR = ROOT / 'apps' / 'desktop' / 'dist'
PASSWORD = 'qa-pass-1234'


class ApiError(Exception):
    def __init__(self, status: int, body):
        self.status = status
        self.body = body
        super().__init__(f'{status} {body}')

    @property
    def message(self) -> str:
        if isinstance(self.body, dict):
            return (self.body.get('error') or {}).get('message', '')
        return str(self.body)


@dataclass
class Response:
    status: int
    headers: dict
    body: bytes

    def json(self):
        return json.loads(self.body) if self.body else None


class Node:
    """One demo HearthDrive service."""

    def __init__(self, name: str, port: int, work: Path, env: dict | None = None):
        self.name = name
        self.port = port
        self.dir = work / f'node-{name}'
        self.dir.mkdir(parents=True, exist_ok=True)
        self.extra_env = env or {}
        self.proc: subprocess.Popen | None = None
        self.token: str | None = None
        self.local_token: str | None = None
        self.device_id: str | None = None
        self.p2p_port = free_udp_port()

    @property
    def base(self) -> str:
        return f'http://127.0.0.1:{self.port}'

    def start(self):
        env = dict(os.environ)
        env.update({
            'NEXUS_DATA_DIR': str(self.dir),
            'NEXUS_PORT': str(self.port),
            'NEXUS_NETWORK': 'local',
            'NEXUS_UPDATE_REPO': 'off',
            'NEXUS_NO_NEARBY': '1',
            'NEXUS_UI_DIR': str(UI_DIR),
            'NEXUS_P2P_PORT': str(self.p2p_port),
        })
        env.update(self.extra_env)
        log = open(self.dir / 'stdout.txt', 'ab')
        self.proc = subprocess.Popen([str(EXE)], env=env, stdout=log, stderr=subprocess.STDOUT)
        for _ in range(240):
            try:
                if self.raw('GET', '/health').status == 200 and (self.dir / 'runtime.json').exists():
                    break
            except Exception:
                pass
            time.sleep(0.25)
        else:
            raise RuntimeError(f'{self.name} did not start')
        self.local_token = json.loads((self.dir / 'runtime.json').read_text())['local_token']
        return self

    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        self.proc = None

    def kill(self):
        """Stops it the hard way, like a crash or a pulled plug."""
        if self.proc and self.proc.poll() is None:
            self.proc.kill()
            self.proc.wait(10)
        self.proc = None

    # -- HTTP ---------------------------------------------------------------

    def raw(self, method: str, path: str, body=None, token: str | None = None, headers: dict | None = None,
            timeout: float = 60) -> Response:
        url = path if path.startswith('http') else f'{self.base}/api/v1{path}' if not path.startswith('/dav') and not path.startswith('/s3') and not path.startswith('/u/') and not path.startswith('/s/') and path.startswith('/') and not path.startswith('/api') else f'{self.base}{path}'
        data = None
        h = dict(headers or {})
        if body is not None:
            if isinstance(body, (bytes, bytearray)):
                data = bytes(body)
            else:
                data = json.dumps(body).encode()
                h.setdefault('Content-Type', 'application/json')
        if token:
            h['Authorization'] = f'Bearer {token}'
        req = urllib.request.Request(url, data=data, method=method, headers=h)
        try:
            with urllib.request.urlopen(req, timeout=timeout) as r:
                return Response(r.status, dict(r.headers), r.read())
        except urllib.error.HTTPError as e:
            return Response(e.code, dict(e.headers), e.read())

    def call(self, method: str, path: str, body=None, token: str | None = 'default', expect=(200, 201, 202, 204), **kw):
        tok = self.token if token == 'default' else token
        r = self.raw(method, path, body, tok, **kw)
        try:
            data = r.json()
        except Exception:
            data = r.body[:300]
        if expect and r.status not in (expect if isinstance(expect, (tuple, list, set)) else (expect,)):
            raise ApiError(r.status, data)
        return data

    def try_call(self, method: str, path: str, body=None, token: str | None = 'default', **kw) -> tuple[int, object]:
        tok = self.token if token == 'default' else token
        r = self.raw(method, path, body, tok, **kw)
        try:
            return r.status, r.json()
        except Exception:
            return r.status, r.body[:300]

    # -- Setup --------------------------------------------------------------

    def setup(self, username: str = 'owner'):
        self.call('POST', '/setup', {'node_name': self.name, 'username': username, 'password': PASSWORD}, token=self.local_token)
        self.token = self.login(username, PASSWORD)
        me = self.call('GET', '/system/info')
        self.device_id = me['node']['device_id']
        return self

    def login(self, username: str, password: str) -> str:
        v = self.call('POST', '/auth/login', {'username': username, 'password': password}, token=None)
        return v.get('token') or v.get('access_token')

    def log_lines(self) -> list[str]:
        out = []
        logs = self.dir / 'logs'
        if logs.exists():
            for f in sorted(logs.iterdir()):
                out += f.read_text(encoding='utf-8', errors='replace').splitlines()
        return out


def pair(host: Node, guest: Node, timeout: float = 60):
    """Pairs `guest` with `host` the way people do: an invite from the host,
    joined on the guest, approved on the host."""
    host.call('PUT', '/network', {'remote_enabled': True})
    guest.call('PUT', '/network', {'remote_enabled': True})
    time.sleep(1)
    inv = host.call('POST', '/devices/pair', {})
    join = guest.call('POST', '/pairing/join', {'link': inv['link']})
    req_id = None
    end = time.time() + timeout
    while time.time() < end and not req_id:
        reqs = host.call('GET', '/devices/pair/requests')
        if reqs:
            req_id = reqs[0]['id']
        else:
            time.sleep(0.5)
    if not req_id:
        raise RuntimeError('no pairing request arrived')
    host.call('POST', f'/devices/pair/requests/{req_id}/approve', {})
    while time.time() < end:
        st = guest.call('GET', f'/pairing/join/{join["id"]}')
        if st.get('status') == 'approved':
            break
        time.sleep(0.5)
    else:
        raise RuntimeError('pairing was not approved')
    wait_online(guest, host.device_id)
    wait_online(host, guest.device_id)


def wait_online(node: Node, peer_id: str, timeout: float = 60):
    end = time.time() + timeout
    while time.time() < end:
        for d in node.call('GET', '/devices'):
            if d['id'] == peer_id and d.get('online'):
                return d
        time.sleep(0.5)
    raise RuntimeError(f'{peer_id} never came online on {node.name}')


def wait_for(fn, timeout: float = 30, every: float = 0.3, what: str = 'condition'):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = fn()
            if last:
                return last
        except ApiError as e:
            last = e
        time.sleep(every)
    raise TimeoutError(f'timed out waiting for {what} (last: {str(last)[:300]})')


# -- Results ------------------------------------------------------------------

@dataclass
class Result:
    area: str
    name: str
    kind: str  # happy | edge | break | env | perf
    ok: bool
    detail: str = ''
    seconds: float = 0.0


@dataclass
class Report:
    results: list[Result] = field(default_factory=list)
    notes: list[str] = field(default_factory=list)
    metrics: dict = field(default_factory=dict)

    def check(self, area: str, name: str, kind: str = 'happy'):
        """Decorator-ish runner: `with report.check(...) as c:` records PASS
        unless the block raises."""
        return _Check(self, area, name, kind)

    def save(self, path: Path):
        path.write_text(json.dumps({
            'results': [r.__dict__ for r in self.results],
            'notes': self.notes,
            'metrics': self.metrics,
        }, indent=2, ensure_ascii=False), encoding='utf-8')

    def summary(self) -> str:
        bad = [r for r in self.results if not r.ok]
        lines = [f'{len(self.results) - len(bad)}/{len(self.results)} checks passed']
        for r in bad:
            lines.append(f'  FAIL [{r.area}] {r.name}: {r.detail[:400]}')
        return '\n'.join(lines)


class _Check:
    def __init__(self, report: Report, area: str, name: str, kind: str):
        self.report, self.area, self.name, self.kind = report, area, name, kind
        self.detail = ''

    def __enter__(self):
        self.t = time.time()
        return self

    def __exit__(self, et, ev, tb):
        ok = et is None
        detail = self.detail
        if not ok:
            detail = f'{et.__name__}: {ev}'
            if et not in (AssertionError, ApiError, TimeoutError):
                detail += '\n' + ''.join(traceback.format_tb(tb)[-2:])
        r = Result(self.area, self.name, self.kind, ok, detail, round(time.time() - self.t, 2))
        self.report.results.append(r)
        mark = 'ok  ' if ok else 'FAIL'
        print(f'{mark} [{self.area}] {self.name}' + ('' if ok else f' -- {detail[:300]}'), flush=True)
        return True  # keep going after a failure


def scan_logs(nodes: list[Node]) -> list[str]:
    """Warnings, errors and panics the services logged."""
    found = []
    pat = re.compile(r'\b(ERROR|WARN|panicked|thread .* panicked)\b')
    for n in nodes:
        lines = n.log_lines()
        try:
            lines += (n.dir / 'stdout.txt').read_text(encoding='utf-8', errors='replace').splitlines()
        except FileNotFoundError:
            pass
        for line in lines:
            if pat.search(line):
                clean = re.sub(r'\x1b\[[0-9;]*m', '', line)
                found.append(f'{n.name}: {clean[:400]}')
    # The same line from the file log and the console log once.
    seen, unique = set(), []
    for f in found:
        key = re.sub(r'^\S+: \S+\s+', '', f)
        if key not in seen:
            seen.add(key)
            unique.append(f)
    return unique


def free_port() -> int:
    import socket
    s = socket.socket()
    s.bind(('127.0.0.1', 0))
    p = s.getsockname()[1]
    s.close()
    return p


def free_udp_port() -> int:
    import socket
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(('127.0.0.1', 0))
    p = s.getsockname()[1]
    s.close()
    return p
