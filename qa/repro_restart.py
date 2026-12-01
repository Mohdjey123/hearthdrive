"""Kill a paired node mid-transfer, start it again, and time how long until
the other node can reach it. Usage: python -P qa/repro_restart.py [--no-transfer]"""
import os, sys, time, json
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from lib import Node, pair, free_port, fresh_copy, ROOT
OUT = ROOT / "qa" / "out"
import lib

def main():
    fresh_copy()
    work = OUT / 'work-restart'
    da, db = work / 'data-a', work / 'data-b'
    for d in (da, db):
        d.mkdir(parents=True, exist_ok=True)
    (da / 'small.txt').write_text('hi\n')
    big = da / 'big.bin'
    if not big.exists():
        big.write_bytes(os.urandom(64 * 1024 * 1024))
    a = Node('Alpha', free_port(), work); b = Node('Bravo', free_port(), work)
    a.start(); b.start()
    try:
        a.setup(); b.setup()
        ra = a.call('POST', '/storage/roots', {'path': str(da), 'name': 'A'})['id']
        rb = b.call('POST', '/storage/roots', {'path': str(db), 'name': 'B'})['id']
        pair(a, b)
        time.sleep(2)
        files = a.call('GET', f'/files?root_id={ra}')
        files = files['items'] if isinstance(files, dict) else files
        fid = {f['filename']: f['id'] for f in files}
        if '--no-transfer' not in sys.argv:
            a.call('POST', '/transfers/copy', {'file_ids': [fid['big.bin']], 'to_device': b.device_id, 'root_id': rb, 'path': 'Big'})
            time.sleep(0.4)
        b.kill(); time.sleep(3); b.start(); b.token = b.login('owner', lib.PASSWORD)
        t0 = time.time()
        while time.time() - t0 < float(os.environ.get("REPRO_SECS", "240")):
            j = a.call('POST', '/transfers/copy', {'file_ids': [fid['small.txt']], 'to_device': b.device_id, 'root_id': rb, 'path': f'S{int(time.time())}'})
            for _ in range(40):
                x = next(x for x in a.call('GET', '/transfers') if x['id'] == j['id'])
                if x['status'] in ('done', 'failed', 'cancelled'):
                    break
                time.sleep(0.5)
            print(f'{time.time()-t0:6.1f}s small copy: {x["status"]} {x.get("errors")}', flush=True)
            if x['status'] == 'done':
                print('REACHABLE after', round(time.time() - t0, 1), 's'); return
        print('NEVER REACHABLE')
    finally:
        a.stop(); b.stop()

main()
