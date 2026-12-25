"""HearthDrive on an Android emulator: install the APK, start it, check the
service inside it answers, look for crashes in logcat, rotate, send it to the
background and back, and take screenshots.

    python -P qa/android.py path/to/app.apk

Needs a running emulator, and never touches a phone that is connected too: it
starts by uninstalling the app, with everything the app holds. Writes qa/out/android-<run>/.
"""
from __future__ import annotations

import datetime as dt
import json
import os
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lib import Report  # noqa: E402

PKG = 'app.nexuscloud.desktop'
ADB = str(Path(os.environ.get('LOCALAPPDATA', '')) / 'Android' / 'Sdk' / 'platform-tools' / 'adb.exe')
RUN = dt.datetime.now().strftime('%Y%m%d-%H%M%S')
OUT = Path(__file__).resolve().parent / 'out' / f'android-{RUN}'
OUT.mkdir(parents=True, exist_ok=True)
R = Report()


def pick_emulator():
    """Every adb call goes to the emulator, whatever else is connected."""
    lines = subprocess.run([ADB, 'devices'], capture_output=True, text=True, timeout=60).stdout.splitlines()
    found = [n for n, _, state in (l.partition('\t') for l in lines) if n.startswith('emulator-') and state.strip() == 'device']
    if not found:
        sys.exit('No emulator is running. This check wipes the app, so it does not run on a phone.')
    os.environ['ANDROID_SERIAL'] = found[0]


def adb(*args, check=True, binary=False, timeout=120):
    r = subprocess.run([ADB, *args], capture_output=True, timeout=timeout)
    if check and r.returncode != 0:
        raise RuntimeError(f'adb {" ".join(args)}: {r.stderr.decode(errors="replace")[:300]}')
    return r.stdout if binary else r.stdout.decode(errors='replace')


def shot(name: str):
    png = adb('exec-out', 'screencap', '-p', binary=True)
    (OUT / f'{name}.png').write_bytes(png)


def pid() -> str:
    return adb('shell', 'pidof', PKG, check=False).strip()


def service_port() -> int | None:
    """The port the app's service listens on (from /proc/net/tcp of its uid)."""
    # Android 17 prints appId=, older versions userId=.
    uid = re.search(r'(?:userId|appId)=(\d+)', adb('shell', 'dumpsys', 'package', PKG))
    if not uid:
        return None
    for table in ('/proc/net/tcp', '/proc/net/tcp6'):
        for line in adb('shell', 'cat', table, check=False).splitlines()[1:]:
            parts = line.split()
            if len(parts) > 7 and parts[3] == '0A' and parts[7] == uid.group(1):
                return int(parts[1].split(':')[1], 16)
    return None


def main():
    pick_emulator()
    apk = sys.argv[1]
    R.metrics['android_version'] = adb('shell', 'getprop', 'ro.build.version.release').strip()
    R.metrics['abi'] = adb('shell', 'getprop', 'ro.product.cpu.abi').strip()
    R.metrics['screen'] = adb('shell', 'wm', 'size').strip()
    R.metrics['apk_mb'] = round(Path(apk).stat().st_size / 1e6, 1)
    adb('logcat', '-b', 'all', '-c', check=False)

    with R.check('android', 'install the APK'):
        adb('uninstall', PKG, check=False)
        out = adb('install', '-r', '-g', apk, timeout=300)
        assert 'Success' in out, out
    with R.check('android', 'the app starts and stays up'):
        t = time.time()
        adb('shell', 'monkey', '-p', PKG, '-c', 'android.intent.category.LAUNCHER', '1')
        for _ in range(60):
            if pid():
                break
            time.sleep(0.5)
        assert pid(), 'no process'
        time.sleep(12)
        R.metrics['cold_start_to_shot_s'] = round(time.time() - t, 1)
        shot('01-first-run')
        assert pid(), 'the app died after starting'
    with R.check('android', 'the service inside the app answers') as c:
        port = None
        for _ in range(30):
            port = service_port()
            if port:
                break
            time.sleep(1)
        assert port, 'no listening port for the app'
        adb('forward', 'tcp:47555', f'tcp:{port}')
        import urllib.request
        with urllib.request.urlopen('http://127.0.0.1:47555/api/v1/setup/status', timeout=10) as r:
            body = json.loads(r.read())
        c.detail = f'port {port}: {body}'
        R.metrics['service_port'] = port
    with R.check('android', 'setup without the app\'s token is refused on a phone', 'break'):
        import urllib.request, urllib.error
        req = urllib.request.Request('http://127.0.0.1:47555/api/v1/setup', method='POST',
                                     data=json.dumps({'node_name': 'x', 'username': 'intruder', 'password': 'long-enough-1'}).encode(),
                                     headers={'Content-Type': 'application/json'})
        try:
            urllib.request.urlopen(req, timeout=10)
            raise AssertionError('setup accepted without the token')
        except urllib.error.HTTPError as e:
            assert e.code in (401, 403), e.code
    with R.check('android', 'rotate to landscape and back'):
        adb('shell', 'settings', 'put', 'system', 'accelerometer_rotation', '0')
        adb('shell', 'settings', 'put', 'system', 'user_rotation', '1')
        time.sleep(3)
        shot('02-landscape')
        adb('shell', 'settings', 'put', 'system', 'user_rotation', '0')
        time.sleep(2)
        assert pid(), 'died on rotation'
    with R.check('android', 'background, then back to the app'):
        adb('shell', 'input', 'keyevent', 'KEYCODE_HOME')
        time.sleep(5)
        port = service_port()
        R.metrics['service_alive_in_background'] = bool(port)
        adb('shell', 'monkey', '-p', PKG, '-c', 'android.intent.category.LAUNCHER', '1')
        time.sleep(4)
        shot('03-back')
        assert pid(), 'died in the background'
    with R.check('android', 'large font and display size', 'env'):
        adb('shell', 'settings', 'put', 'system', 'font_scale', '1.6')
        adb('shell', 'wm', 'density', '560')
        time.sleep(4)
        shot('04-large-text')
        adb('shell', 'settings', 'put', 'system', 'font_scale', '1.0')
        adb('shell', 'wm', 'density', 'reset')
        time.sleep(2)
        assert pid()
    with R.check('android', 'dark mode', 'env'):
        adb('shell', 'cmd', 'uimode', 'night', 'yes')
        time.sleep(3)
        shot('05-dark')
        adb('shell', 'cmd', 'uimode', 'night', 'no')
        assert pid()
    with R.check('android', 'none of these recreates the window, which would break Back', 'break'):
        log = adb('logcat', '-b', 'events', '-d', timeout=60)
        gone = [l for l in log.splitlines() if 'wm_on_destroy_called' in l and f'{PKG}.MainActivity' in l]
        assert not gone, gone[:3]
    with R.check('android', 'memory use', 'perf') as c:
        mem = adb('shell', 'dumpsys', 'meminfo', PKG)
        m = re.search(r'TOTAL PSS:\s+(\d+)', mem) or re.search(r'TOTAL\s+(\d+)', mem)
        if m:
            R.metrics['pss_mb'] = round(int(m.group(1)) / 1024, 1)
        c.detail = f"PSS {R.metrics.get('pss_mb')} MB"
    with R.check('android', 'no crashes or panics in logcat') as c:
        log = adb('logcat', '-d', '-v', 'brief', timeout=60)
        (OUT / 'logcat.txt').write_text(log, encoding='utf-8')
        mine = [l for l in log.splitlines() if PKG in l or 'nexus' in l.lower() or 'hearth' in l.lower() or 'RustStdoutStderr' in l or 'chromium' in l.lower()]
        (OUT / 'logcat-app.txt').write_text('\n'.join(mine), encoding='utf-8')
        fatal = [l for l in log.splitlines() if ('FATAL EXCEPTION' in l or 'panicked' in l or 'ANR in ' + PKG in l or ('SIGSEGV' in l and PKG in l))]
        errors = [l for l in mine if re.search(r'^[EF]/', l)]
        c.detail = f'{len(errors)} error lines from the app'
        R.notes += errors[:40]
        assert not fatal, fatal[:5]

    R.save(OUT / 'android-results.json')
    print('\n' + R.summary())
    print('metrics:', R.metrics)
    print('results:', OUT)


if __name__ == '__main__':
    main()
