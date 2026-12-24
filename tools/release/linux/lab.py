"""What the tests of the package sources share: a throwaway key, made-up packages, and a server on
127.0.0.1 that answers as GitHub's releases and the website do."""

from __future__ import annotations

import contextlib
import http.server
import os
import re
import shutil
import subprocess
import tempfile
import threading
from pathlib import Path
from typing import Iterator

PACKAGE = "misterdownloadmanager"


@contextlib.contextmanager
def throwaway_key() -> Iterator[str]:
    """A private key made for this run (armored, no passphrase), its folder gone at the end."""
    home = Path(tempfile.mkdtemp(prefix="mdmt"))
    home.chmod(0o700)
    env = {**os.environ, "GNUPGHOME": home.as_posix()}

    def gpg(*args: str) -> str:
        return subprocess.run(["gpg", "--batch", "--quiet", "--pinentry-mode", "loopback", "--passphrase", "",
                               *args], env=env, check=True, capture_output=True, text=True).stdout
    try:
        gpg("--quick-generate-key", "Throwaway test key <test@example.invalid>", "rsa3072", "sign", "1d")
        yield gpg("--armor", "--export-secret-keys")
    finally:
        subprocess.run(["gpgconf", "--kill", "gpg-agent"], env=env, capture_output=True, check=False)
        shutil.rmtree(home, ignore_errors=True)


def made_up_deb(dist: Path, version: str, arch: str) -> Path:
    """A .deb named and described as the release's, whose one program says its version."""
    deb_arch = {"x86_64": "amd64", "arm64": "arm64"}[arch]
    with tempfile.TemporaryDirectory() as d:
        root = Path(d) / "deb"
        program(root, version)
        (root / "DEBIAN").mkdir()
        (root / "DEBIAN" / "control").write_text(
            f"Package: {PACKAGE}\nVersion: {version}\nArchitecture: {deb_arch}\n"
            "Maintainer: Mister Download Manager <https://github.com/anefzaoui/misterdownloadmanager>\n"
            "Section: net\nPriority: optional\nDescription: Download manager\n Made up for a test.\n"
            " .\n Its second part.\n", "utf-8")
        out = dist / f"MisterDownloadManager-{version}-linux-{arch}.deb"
        subprocess.run(["dpkg-deb", "--root-owner-group", "--build", str(root), str(out)], check=True,
                       capture_output=True)
    return out


def rpm_requires() -> str:
    """The real .rpm's Requires line (build-linux.sh), so a made-up one needs what it needs."""
    script = Path(__file__).resolve().parents[2] / "installer" / "build-linux.sh"
    line = re.search(r"(?m)^Requires: .*$", script.read_text("utf-8"))[0]
    return line.replace("$glibc", "2.35")


def made_up_rpm(dist: Path, version: str, arch: str) -> Path:
    rpm_arch = {"x86_64": "x86_64", "arm64": "aarch64"}[arch]
    with tempfile.TemporaryDirectory() as d:
        top = Path(d)
        program(top / "tree", version)
        (top / "mdm.spec").write_text(
            f"Name: {PACKAGE}\nVersion: {version}\nRelease: 1\nSummary: Download manager\n"
            f"License: GPL-3.0-or-later\n{rpm_requires()}\nAutoReqProv: no\n\n%description\nMade up for a test.\n\n"
            f"%install\ncp -a {top}/tree/. %{{buildroot}}/\n\n%files\n/usr/bin/{PACKAGE}-mcp\n", "utf-8")
        subprocess.run(["rpmbuild", "--define", f"_topdir {top}/build", "--define", "_build_id_links none",
                        "--target", rpm_arch, "-bb", str(top / "mdm.spec")], check=True, capture_output=True)
        built = next((top / "build" / "RPMS" / rpm_arch).glob("*.rpm"))
        out = dist / f"MisterDownloadManager-{version}-linux-{arch}.rpm"
        shutil.copyfile(built, out)
    return out


def program(root: Path, version: str) -> None:
    path = root / "usr" / "bin" / f"{PACKAGE}-mcp"
    path.parent.mkdir(parents=True)
    path.write_text(f"#!/bin/sh\necho made-up {version}\n", "utf-8")
    path.chmod(0o755)


class Host:
    """GitHub's releases and the website, from a folder: releases/v<version>/<file> and
    site/linux/<file>. `latest` is the version releases/latest names; as on GitHub, a file is two
    redirects away from there, the second to an address with a query."""

    def __init__(self, folder: Path):
        self.folder = folder
        self.latest = ""
        self.asked: list[str] = []
        host = self

        class Handler(http.server.BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def do_GET(self):  # noqa: N802
                # MDM opens several connections and leaves those it doesn't need.
                with contextlib.suppress(ConnectionError):
                    host.answer(self)

            do_HEAD = do_GET

            def log_message(self, *_args):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        self.releases = f"{self.url}/releases"
        self.site = f"{self.url}/site/linux"

    def __enter__(self) -> "Host":
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        return self

    def __exit__(self, *_exc) -> None:
        self.server.shutdown()
        self.server.server_close()

    def answer(self, h: http.server.BaseHTTPRequestHandler) -> None:
        path, _, query = h.path.partition("?")
        self.asked.append(h.path)
        parts = path.strip("/").split("/")
        to, body = None, None
        if parts[:3] == ["releases", "latest", "download"] and len(parts) == 4:
            if (self.folder / "releases" / f"v{self.latest}").is_dir():
                to = f"/releases/download/v{self.latest}/{parts[3]}"
        elif parts[:2] == ["releases", "download"] and len(parts) == 4:
            if (self.folder / "releases" / parts[2] / parts[3]).is_file():
                to = f"/assets/{parts[2]}/{parts[3]}?sp=r&sig=a%2Bb%3D"
        elif parts[0] == "assets" and len(parts) == 3 and query:
            body = self.folder / "releases" / parts[1] / parts[2]
        elif parts[0] == "site" and ".." not in parts:
            body = self.folder / path.strip("/")
        if to:
            h.send_response(302)
            h.send_header("Location", to)
            h.send_header("Content-Length", "0")
            h.end_headers()
        elif body and body.is_file():
            data = body.read_bytes()
            asked = re.fullmatch(r"bytes=(\d+)-(\d*)", h.headers.get("Range", ""))
            if asked and int(asked[1]) < len(data):
                start, end = int(asked[1]), min(int(asked[2] or len(data)), len(data) - 1)
                h.send_response(206)
                h.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
                data = data[start:end + 1]
            else:
                h.send_response(200)
            h.send_header("Accept-Ranges", "bytes")
            h.send_header("Content-Type", "application/octet-stream")
            h.send_header("Content-Length", str(len(data)))
            h.end_headers()
            if h.command != "HEAD":
                h.wfile.write(data)
        else:
            h.send_response(404)
            h.send_header("Content-Length", "0")
            h.end_headers()
