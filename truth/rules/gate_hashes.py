import hashlib, os
from collections import namedtuple

CLOSED_FILES = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'closed-files.tsv')
CLOSED_FILES_SHA256 = '59e63522c748b8a9b6c98605a5856011a51699739dbd723594a653ce11e24f57'
ClosedFile = namedtuple('ClosedFile', 'file sha256 blob needed_by open_trees library')


def closed_files():
    """Returns the pinned closed files."""
    with open(CLOSED_FILES, 'rb') as f: data = f.read()
    if hashlib.sha256(data).hexdigest() != CLOSED_FILES_SHA256: raise ValueError('closed-files.tsv differs from its pinned sha256')
    rows = [ln.split('\t') for ln in data.decode().splitlines() if not ln.startswith('#')]
    split = lambda cell: () if cell == '-' else tuple(cell.split(','))
    return [ClosedFile(file, sha, blob, split(needed_by), split(open_trees), file.split('.so')[0].removeprefix('lib'))
            for file, sha, blob, needed_by, open_trees in rows]


def sha256(path):
    """Returns the sha256 hex digest of a file."""
    h = hashlib.sha256()
    with open(path, 'rb') as f:
        for block in iter(lambda: f.read(1 << 20), b''): h.update(block)
    return h.hexdigest()


def blob_entry(path):
    """Returns the git mode and blob id a file would have in a commit."""
    if os.path.islink(path):
        mode, data = '120000', os.readlink(path).encode()
    else:
        mode, data = ('100755' if os.lstat(path).st_mode & 0o100 else '100644'), open(path, 'rb').read()
    return mode, hashlib.sha1(b'blob %d\0' % len(data) + data).hexdigest()
