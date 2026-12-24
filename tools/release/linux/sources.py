#!/usr/bin/env python3
"""The package sources for Linux, made from a release's own .deb and .rpm files.

    python3 tools/release/linux/sources.py build --dist dist [--version X.Y.Z]
    python3 tools/release/linux/sources.py arch  --dist dist --out <folder> [--version X.Y.Z]

`build` adds to `dist` (the release's files, before they are published):

  InRelease, Packages                            the APT source, served by the release itself:
                                                 <repository>/releases/latest/download/InRelease
  MisterDownloadManager-<v>-linux-sources.tar.gz what the website serves under /linux/: the RPM
                                                 source's index, the public key, and the files
                                                 that add either source to a system
  MisterDownloadManager-<v>-arch-pkgbuild.tar.gz the PKGBUILD for this release and its .SRCINFO

and signs the .rpm files in place (dnf and zypper check each package's own signature), so it runs
before anything takes the files' checksums. The packages stay GitHub's to serve: both indexes name
them at <repository>/releases/download/v<version>/.

The signing key comes from the environment, MDM_LINUX_SOURCES_KEY (an armored private key without
a passphrase). Without it `build` says so, changes nothing and succeeds: the sources aren't
published yet (README.md beside this file). The key is only ever in a temporary folder of its own.

Needs gpg, dpkg-deb, rpm with rpmsign, and createrepo_c. `arch` needs none of them.
"""

from __future__ import annotations

import argparse
import email.utils
import gzip
import hashlib
import io
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
from contextlib import contextmanager
from pathlib import Path
from typing import Iterator

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import version as mdm_version  # noqa: E402

KEY_ENV = "MDM_LINUX_SOURCES_KEY"
PACKAGE = "misterdownloadmanager"
RELEASES = "https://github.com/anefzaoui/misterdownloadmanager/releases"
SITE = "https://misterdownloadmanager.com/linux"
# A file's name says the processor its own way (build-linux.sh): Debian's, RPM's and Arch's names.
ARCHES = {"x86_64": ("amd64", "x86_64", "x86_64"), "arm64": ("arm64", "aarch64", "aarch64")}
# The APT source is a flat one: its index is the latest release's own files, and `Filename` counts
# from .../releases/, so a package keeps its address when the next release comes. APT compares this
# name with the one in the user's file: it never changes.
APT_SUITE = "latest/download"


class Problem(Exception):
    """Why the sources can't be made, in words."""


def run(args: list[str], *, stdin: bytes | None = None, env: dict[str, str] | None = None) -> str:
    # Found on PATH by name: on Windows, "bash" alone would start WSL's.
    program = shutil.which(args[0])
    if not program:
        raise Problem(f"{args[0]} isn't installed")
    p = subprocess.run([program, *args[1:]], input=stdin, capture_output=True, env=env)
    if p.returncode:
        raise Problem(f"{args[0]} failed ({p.returncode}): {p.stderr.decode('utf-8', 'replace').strip()}")
    return p.stdout.decode("utf-8")


def sha256(path: Path) -> str:
    with path.open("rb") as f:
        return hashlib.file_digest(f, "sha256").hexdigest()


def release_files(dist: Path, version: str, ext: str) -> dict[str, Path]:
    """The release's files of one kind by processor; one whose build failed isn't there."""
    named = {a: dist / f"MisterDownloadManager-{version}-linux-{a}{ext}" for a in ARCHES}
    return {a: p for a, p in named.items() if p.is_file()}


# ---- the key ------------------------------------------------------------------------------------


class Key:
    def __init__(self, home: Path):
        self.home = home
        # gpg's own folder, and nothing from the user's.
        self.env = {**os.environ, "GNUPGHOME": home.as_posix()}
        self.env.pop(KEY_ENV, None)
        listed = run(["gpg", "--batch", "--list-secret-keys", "--with-colons"], env=self.env)
        rows = [line.split(":") for line in listed.splitlines()]
        primaries = [i for i, r in enumerate(rows) if r[0] == "sec"]
        if len(primaries) != 1:
            raise Problem(f"{KEY_ENV} must hold exactly one private key; it holds {len(primaries)}")
        self.fingerprint = next(r[9] for r in rows[primaries[0]:] if r[0] == "fpr")
        self.public = run(["gpg", "--batch", "--armor", "--export", self.fingerprint], env=self.env)

    def clearsign(self, text: str) -> str:
        return run(["gpg", "--batch", "--yes", "--local-user", self.fingerprint, "--digest-algo", "SHA512",
                    "--clearsign", "--output", "-"], stdin=text.encode("utf-8"), env=self.env)

    def detach(self, path: Path) -> None:
        """`path`.asc, beside it."""
        run(["gpg", "--batch", "--yes", "--local-user", self.fingerprint, "--digest-algo", "SHA512", "--armor",
             "--detach-sign", "--output", f"{path}.asc", str(path)], env=self.env)

    def sign_rpm(self, path: Path) -> None:
        run(["rpmsign", "--define", f"_gpg_name {self.fingerprint}", "--define", f"_gpg_path {self.home}",
             "--addsign", str(path)], env=self.env)
        # rpm reads the signature back with this key alone, in a database of its own.
        db = self.home / "rpmdb"
        db.mkdir(exist_ok=True)
        public = self.home / "public.asc"
        public.write_text(self.public, "utf-8")
        run(["rpm", "--dbpath", str(db), "--import", str(public)], env=self.env)
        said = run(["rpm", "--dbpath", str(db), "--checksig", str(path)], env=self.env)
        if "signatures OK" not in said:
            raise Problem(f"the signature of {path.name} doesn't verify: {said.strip()}")


@contextmanager
def signing_key(armored: str) -> Iterator[Key]:
    # Short on purpose: gpg-agent's socket lies in it, and a socket's path has about 100 letters.
    home = Path(tempfile.mkdtemp(prefix="mdmk"))
    env = {**os.environ, "GNUPGHOME": home.as_posix()}
    env.pop(KEY_ENV, None)
    try:
        home.chmod(0o700)
        try:
            run(["gpg", "--batch", "--quiet", "--import"], stdin=armored.encode("utf-8"), env=env)
        except Problem:
            # gpg's own words aren't passed on: they are about the secret.
            raise Problem(f"gpg can't read the private key in {KEY_ENV}") from None
        yield Key(home)
    finally:
        subprocess.run(["gpgconf", "--kill", "gpg-agent"], env=env, capture_output=True, check=False)
        shutil.rmtree(home, ignore_errors=True)


# ---- APT ----------------------------------------------------------------------------------------


def deb_control(path: Path) -> str:
    return run(["dpkg-deb", "--field", str(path)]).strip("\n")


def field(control: str, name: str) -> str:
    m = re.search(rf"(?m)^{re.escape(name)}: *(.*)$", control)
    return m.group(1).strip() if m else ""


def packages_entry(control: str, path: Path, version: str) -> str:
    """A package's paragraph in Packages: its own control fields, then where it is and its sums."""
    return (f"{control}\nFilename: download/v{version}/{path.name}\n"
            f"Size: {path.stat().st_size}\nSHA256: {sha256(path)}\n")


def release_text(packages: bytes, arches: list[str], date: str) -> str:
    return (
        "Origin: Mister Download Manager\n"
        "Label: Mister Download Manager\n"
        f"Suite: {APT_SUITE}\n"
        f"Codename: {APT_SUITE}\n"
        f"Date: {date}\n"
        f"Architectures: {' '.join(arches)}\n"
        "Description: Mister Download Manager's releases\n"
        "SHA256:\n"
        f" {hashlib.sha256(packages).hexdigest()} {len(packages)} Packages\n"
    )


def apt_source(public_key: str, releases: str) -> str:
    """misterdownloadmanager.sources, for /etc/apt/sources.list.d/: the address and the key in one
    file (APT 2.4 and newer read a key there; MDM's .deb needs a newer system than that anyway)."""
    key = "\n".join(f" {line}" if line.strip() else " ." for line in public_key.strip().splitlines())
    return (f"# Mister Download Manager's releases: https://misterdownloadmanager.com\n"
            f"Types: deb\nURIs: {releases}/\nSuites: {APT_SUITE}/\nSigned-By:\n{key}\n")


def build_apt(dist: Path, version: str, key: Key, now: float | None) -> list[str]:
    debs = release_files(dist, version, ".deb")
    if not debs:
        return []
    entries, arches = [], []
    want = mdm_version.Version(version).forms()["deb"]
    for arch, path in debs.items():
        control = deb_control(path)
        got = (field(control, "Package"), field(control, "Version"), field(control, "Architecture"))
        if got != (PACKAGE, want, ARCHES[arch][0]):
            raise Problem(f"{path.name} says it is {' '.join(got)}, not {PACKAGE} {want} {ARCHES[arch][0]}")
        entries.append(packages_entry(control, path, version))
        arches.append(got[2])
    packages = "\n".join(entries).encode("utf-8")
    (dist / "Packages").write_bytes(packages)
    text = release_text(packages, arches, email.utils.formatdate(now, usegmt=True).replace("GMT", "UTC"))
    (dist / "InRelease").write_bytes(key.clearsign(text).encode("utf-8"))
    return arches


# ---- RPM ----------------------------------------------------------------------------------------


def rpm_repo(site: str, releases: str) -> str:
    """misterdownloadmanager.repo, for /etc/yum.repos.d/ (dnf) and `zypper addrepo`: the index and
    each package are both checked against the key. The second address is zypper's way to the
    packages: it doesn't read the one the index gives each of them, and looks beside the index."""
    return (f"[{PACKAGE}]\nname=Mister Download Manager\nbaseurl={site}/rpm/\n"
            f"        {releases}/{APT_SUITE}/\nenabled=1\n"
            f"gpgcheck=1\nrepo_gpgcheck=1\ngpgkey={site}/{PACKAGE}.asc\n")


def build_rpm(dist: Path, version: str, key: Key, releases: str, out: Path) -> list[str]:
    rpms = release_files(dist, version, ".rpm")
    if not rpms:
        return []
    want = mdm_version.Version(version).forms()["rpm"]
    with tempfile.TemporaryDirectory(prefix="mdmr") as d:
        packages = Path(d)
        for arch, path in rpms.items():
            said = run(["rpm", "-qp", "--nosignature", "--qf", "%{NAME} %{VERSION} %{ARCH}", str(path)])
            if said != f"{PACKAGE} {want} {ARCHES[arch][1]}":
                raise Problem(f"{path.name} says it is {said}, not {PACKAGE} {want} {ARCHES[arch][1]}")
            key.sign_rpm(path)
            shutil.copyfile(path, packages / path.name)
        run(["createrepo_c", "--quiet", "--no-database", "--baseurl", f"{releases}/download/v{version}/",
             str(packages)])
        shutil.copytree(packages / "repodata", out / "rpm" / "repodata")
    key.detach(out / "rpm" / "repodata" / "repomd.xml")
    return list(rpms)


# ---- Arch ---------------------------------------------------------------------------------------


def pkgbuild(version: str, debs: dict[str, str]) -> str:
    """The PKGBUILD for a release: `debs` is the .deb's sha256 by processor."""
    if "x86_64" not in debs:
        raise Problem("a PKGBUILD needs the release's x86_64 .deb")
    if mdm_version.Version(version).pre is not None:
        raise Problem(f"{version} is a pre-release: no package is made from one")
    names = {ARCHES[a][2]: (a, debs[a]) for a in ARCHES if a in debs}
    sources = "\n".join(
        f'source_{arch}=("$_files-{name}.deb")\nsha256sums_{arch}=(\'{sum_}\')'
        for arch, (name, sum_) in names.items())
    text = (HERE / "arch" / "PKGBUILD.in").read_text("utf-8").replace("\r\n", "\n")
    text = text.split("#---\n", 1)[1]  # what is above is about the template
    for mark, value in (("@VERSION@", version), ("@ARCH@", " ".join(f"'{a}'" for a in names)),
                        ("@SOURCES@", sources)):
        if text.count(mark) != 1:
            raise Problem(f"PKGBUILD.in must have {mark} once")
        text = text.replace(mark, value)
    return text


def srcinfo(pkgbuild_path: Path) -> str:
    """.SRCINFO as `makepkg --printsrcinfo` writes it, for the fields this PKGBUILD has; bash reads
    the PKGBUILD, as makepkg does (the container test compares the two)."""
    single = ["pkgdesc", "pkgver", "pkgrel", "url"]
    many = ["arch", "license", "depends", "optdepends", "provides", "conflicts", "options"]
    script = (
        'set -eu; source "$1"; show() { local -n values="$1"; local v; for v in "${values[@]}"; do '
        'printf "\\t%s = %s\\n" "$1" "$v"; done; }; printf "pkgbase = %s\\n" "$pkgname"; '
        f'for f in {" ".join(single + many)}; do show "$f"; done; '
        'for a in "${arch[@]}"; do show "source_$a"; show "sha256sums_$a"; done; '
        'printf "\\npkgname = %s\\n" "$pkgname"')
    return run(["bash", "-c", script, "bash", pkgbuild_path.as_posix()])


def write_arch(dist: Path, version: str, out: Path) -> bool:
    """PKGBUILD and .SRCINFO in `out`; False without an x86_64 .deb."""
    debs = {a: sha256(p) for a, p in release_files(dist, version, ".deb").items()}
    if "x86_64" not in debs:
        return False
    out.mkdir(parents=True, exist_ok=True)
    (out / "PKGBUILD").write_bytes(pkgbuild(version, debs).encode("utf-8"))
    (out / ".SRCINFO").write_bytes(srcinfo(out / "PKGBUILD").encode("utf-8"))
    return True


# ---- all of it ----------------------------------------------------------------------------------


def pack(folder: Path, out: Path) -> None:
    """`folder`'s files as a .tar.gz, owned by nobody in particular."""
    def plain(info: tarfile.TarInfo) -> tarfile.TarInfo:
        info.uid = info.gid = 0
        info.uname = info.gname = "root"
        info.mode = 0o755 if info.isdir() else 0o644
        return info
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w") as tar:
        for entry in sorted(folder.iterdir()):
            tar.add(entry, arcname=entry.name, filter=plain)
    out.write_bytes(gzip.compress(raw.getvalue()))


def build(dist: Path, version: str, armored: str, *, releases: str = RELEASES, site: str = SITE,
          now: float | None = None) -> tuple[str, list[str]]:
    """Everything `build` adds to `dist`; the key's fingerprint, and what the release lacks."""
    if mdm_version.Version(version).pre is not None:
        raise Problem(f"{version} is a pre-release: it is never published")
    with signing_key(armored) as key, tempfile.TemporaryDirectory(prefix="mdms") as d:
        web, arch = Path(d) / "web", Path(d) / "arch"
        web.mkdir()
        rpm_arches = build_rpm(dist, version, key, releases, web)
        deb_arches = build_apt(dist, version, key, now)
        (web / f"{PACKAGE}.asc").write_text(key.public, "utf-8", newline="\n")
        if deb_arches:
            (web / f"{PACKAGE}.sources").write_text(apt_source(key.public, releases), "utf-8", newline="\n")
        if rpm_arches:
            (web / f"{PACKAGE}.repo").write_text(rpm_repo(site, releases), "utf-8", newline="\n")
        if not deb_arches and not rpm_arches:
            raise Problem(f"no Linux .deb or .rpm of {version} in {dist}")
        pack(web, dist / f"MisterDownloadManager-{version}-linux-sources.tar.gz")
        if write_arch(dist, version, arch / f"{PACKAGE}-bin"):
            pack(arch, dist / f"MisterDownloadManager-{version}-arch-pkgbuild.tar.gz")
        lacks = [f"the {what} source has {', '.join(found) or 'no package'} only: the release lacks the "
                 "other files" for what, found in (("APT", deb_arches), ("RPM", rpm_arches))
                 if len(found) < len(ARCHES)]
        return key.fingerprint, lacks


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(description="The Linux package sources, from a release's files.")
    sub = ap.add_subparsers(dest="command", required=True)
    b = sub.add_parser("build", help="sign and index the release's packages, in its folder")
    a = sub.add_parser("arch", help="the PKGBUILD and .SRCINFO for a release")
    for p in (b, a):
        p.add_argument("--dist", type=Path, required=True, help="the release's files")
        p.add_argument("--version", help="the release (default: Cargo.toml's)")
    a.add_argument("--out", type=Path, required=True)
    b.add_argument("--releases-url", default=RELEASES, help="where the release's files are served (tests)")
    b.add_argument("--site-url", default=SITE, help="where the website's /linux/ is served (tests)")
    args = ap.parse_args(argv)
    try:
        version = args.version or mdm_version.current().display
        if args.command == "arch":
            if not write_arch(args.dist, version, args.out):
                raise Problem(f"no x86_64 .deb of {version} in {args.dist}")
            print(f"PKGBUILD and .SRCINFO for {version}: {args.out}")
            return 0
        armored = os.environ.get(KEY_ENV, "")
        if not armored.strip():
            print(f"::notice::Linux package sources skipped: the secret {KEY_ENV} isn't set, so the APT and "
                  "RPM sources aren't published (tools/release/linux/README.md).")
            return 0
        fingerprint, lacks = build(args.dist, version, armored, releases=args.releases_url.rstrip("/"),
                                   site=args.site_url.rstrip("/"))
        for lack in lacks:
            print(f"::warning::{lack}")
        print(f"Linux package sources for {version} made, signed with {fingerprint}")
        return 0
    except (Problem, ValueError) as e:
        print(f"::error::Linux package sources: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
