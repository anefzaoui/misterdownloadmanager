"""The website's /linux/: the RPM source's index, the packages' public key and the files that add
the APT or RPM source to a system, from the latest release's own
MisterDownloadManager-<version>-linux-sources.tar.gz (made and signed at the release by
tools/release/linux/sources.py; its README.md says how the parts fit).

A release without that file has no sources, and the site no /linux/: so it is until the first
release made with the signing key. Any other answer than "not there" stops a build on GitHub's
runners: published without them, the site would break `dnf upgrade` for everyone who has the source.
"""

from __future__ import annotations

import io
import os
import re
import sys
import tarfile
import urllib.error
import urllib.request
from pathlib import Path

# What the archive may hold, by full name: nothing in it can be written anywhere else.
WANTED = re.compile(r"misterdownloadmanager\.(?:asc|sources|repo)|rpm/repodata/[A-Za-z0-9][A-Za-z0-9._-]*")
LIMIT = 4 << 20  # it is some 20 KB


def unpack(archive: bytes, out: Path) -> list[str]:
    """The archive's files under `out`/linux/; ValueError, with nothing written, when it holds
    anything else."""
    files: dict[str, bytes] = {}
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
        for m in tar:
            if m.isdir():
                continue
            if not m.isfile() or not WANTED.fullmatch(m.name) or m.size > LIMIT:
                raise ValueError(f"unexpected in the Linux sources' archive: {m.name!r}")
            files[m.name] = tar.extractfile(m).read()
    for name, data in files.items():
        path = out / "linux" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    return sorted(files)


def fetch(url: str) -> bytes | None:
    """The file at `url`; None when the release doesn't have it."""
    req = urllib.request.Request(url, headers={"User-Agent": "misterdownloadmanager-site"})
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.read(LIMIT + 1)
    except urllib.error.HTTPError as e:
        if e.code == 404:
            return None
        raise


def publish(release: str, out: Path) -> list[str]:
    """`release` is the release's files' address up to their names' end (build.py's RELEASE)."""
    url = f"{release}-linux-sources.tar.gz"
    try:
        archive = fetch(url)
        if archive is None:
            return []
        if len(archive) > LIMIT:
            raise ValueError(f"larger than {LIMIT} bytes")
        names = unpack(archive, out)
    except (OSError, ValueError, tarfile.TarError) as e:
        if os.environ.get("GITHUB_ACTIONS"):
            sys.exit(f"error: the Linux package sources couldn't be read ({url}: {e}); the site isn't "
                     "built without them, as it would break updates for those who added them")
        print(f"warning: the Linux package sources are left out ({url}: {e})", file=sys.stderr)
        return []
    print(f"/linux/: {len(names)} files of the package sources")
    return names
