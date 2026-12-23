#!/usr/bin/env python3
import os, re, subprocess, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from gate_hashes import sha256, blob_entry, closed_files

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

# truth/ is left out of H2 because its oracle probes run the closed compiler as a truth target, not as a driver dependency.
SCAN_DEP = ['src', 'bridge', 'demos', 'rust', 'build/recipes/dev-env', 'build/recipes/mesa-rust-probe']
BUILDISH = ('.build', '.mk', '.sh', '.py', '.meson', '.rs', '.toml', '.pc', '.pc.in', 'Makefile', 'Makefile.am',
            'Kbuild', 'CMakeLists.txt', 'configure.ac', 'plumbing.patch')
SCAN_ALL = 'build/recipes/dev-env/'

R = []
def rec(i, v, d): R.append((i, v, d)); print(f"{v:6s} {i:24s} {d}")


def closed_hashes(closed):
    """Returns the closed file names by sha256 and by blob id."""
    return {c.sha256: c.file for c in closed}, {c.blob: c.file for c in closed if c.blob != '-'}


committable = None
try:
    committable = subprocess.run(['git', '-C', ROOT, 'ls-files', '-z', '--cached', '--others', '--exclude-standard'],
                                 check=True, capture_output=True).stdout.decode().split('\0')
    closed_sha, closed_blob = closed_hashes(closed_files())
    hits, scanned = [], 0
    for rel in filter(None, committable):
        fp = os.path.join(ROOT, rel)
        if not os.path.isfile(fp): continue
        scanned += 1
        h = sha256(fp)
        if h in closed_sha:
            hits.append((rel, closed_sha[h]))
    indexed = subprocess.run(['git', '-C', ROOT, 'ls-files', '-z', '--stage'], check=True, capture_output=True).stdout.decode().split('\0')
    for entry in filter(None, indexed):
        info, rel = entry.split('\t', 1)
        if info.split()[1] in closed_blob: hits.append((rel + ' (index)', closed_blob[info.split()[1]]))
    history = subprocess.run(['git', '-C', ROOT, 'rev-list', '--objects', '--all', '--reflog'], check=True, capture_output=True, text=True).stdout
    for ln in history.splitlines():
        oid, _, rel = ln.partition(' ')
        if oid in closed_blob: hits.append((rel + ' (history)', closed_blob[oid]))
    rec('H1-closed-binary-leak', 'PASS' if not hits else 'FAIL',
        f"scanned {scanned} committable files against {len(closed_sha)} sha256, the index and history against {len(closed_blob)} blob ids, hits: {len(hits)}"
        + (f" → {hits[:3]}" if hits else ""))
except Exception as e:
    rec('H1-closed-binary-leak', 'FAIL', repr(e))

try:
    closed = closed_files()
    patterns = {c.library: re.compile(r'(?:lib|-l|(?<![\w-]))' + re.escape(c.library) + r'(?![\w])') for c in closed}
    dep, okscan = [], 0
    for rel in filter(None, committable):
        if not rel.startswith(tuple(area + '/' for area in SCAN_DEP)): continue
        f = os.path.basename(rel)
        if not (f.endswith(BUILDISH) or f in BUILDISH or rel.startswith(SCAN_ALL)): continue
        fp = os.path.join(ROOT, rel)
        if not os.path.isfile(fp) or os.path.getsize(fp) > 4 * 1024 * 1024: continue
        txt = open(fp, encoding='utf-8', errors='replace').read()
        okscan += 1
        dep += [(rel, c.library) for c in closed
                if not rel.startswith(tuple(tree + '/' for tree in c.open_trees)) and patterns[c.library].search(txt)]
    rec('H2-closed-dependency', 'PASS' if not dep else 'FAIL',
        f"scanned {okscan} build files under {', '.join(SCAN_DEP)}, closed dependencies declared: {len(dep)}" + (f" → {dep[:3]}" if dep else ""))
except Exception as e:
    rec('H2-closed-dependency', 'FAIL', repr(e))

try:
    prop = os.path.join(ROOT, 'vendor', 'proprietary')
    nprop = sum(len(fs) for _, _, fs in os.walk(prop)) if os.path.isdir(prop) else 0
    closed = closed_files()
    closed_sha, closed_blob = closed_hashes(closed)
    need = [c.file for c in closed if 'H3' in c.needed_by]
    miss = [n for n in need if not os.path.exists(os.path.join(prop, n))]
    unpinned = []
    for r, _, fs in os.walk(prop):
        for f in fs:
            fp = os.path.join(r, f)
            with open(fp, 'rb') as fh:
                if fh.read(4) != b'\x7fELF': continue
            if closed_sha.get(sha256(fp)) != f or closed_blob.get(blob_entry(fp)[1]) != f: unpinned.append(f)
    rec('H3-proprietary-present', 'PASS' if nprop and not miss and not unpinned else 'FAIL',
        f"vendor/proprietary files={nprop} missing={miss} not pinned by both sha256 and blob id={unpinned}")
except Exception as e:
    rec('H3-proprietary-present', 'FAIL', repr(e))

print('\n' + '=' * 68)
fail = [x for x in R if x[1] == 'FAIL']
print("PASS:", len([x for x in R if x[1] == 'PASS']), "| RESULT:", "ALL-GREEN" if not fail else "HAS-FAIL")
sys.exit(1 if fail else 0)
