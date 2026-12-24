#!/usr/bin/env python3
"""Installs MDM from the package sources, then updates it, in clean containers of the systems people
have, with each system's own tools and the commands the guides give.

    python3 -I tools/release/linux/try.py [<system>...]
    python3 -I tools/release/linux/try.py --serve   # no container: for a person on a test machine

The sources are made by sources.py with a throwaway key, from the latest release's real packages;
the release after it is made up, with the real one's requirements. Served on 127.0.0.1 (lab.py). Needs docker, gpg, dpkg-deb, rpm with
rpmbuild and rpmsign, and createrepo_c. CI runs it (tools/release/tests/test_linux_sources.py).
"""

from __future__ import annotations

import concurrent.futures
import hashlib
import re
import shutil
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "website")]
import lab  # noqa: E402
import linuxsources  # noqa: E402
import sources  # noqa: E402

# A download by the installed program itself, with a data folder of its own: the libraries the
# package asked for are there.
SAMPLE = bytes(range(256)) * 20_000
RUNS = """
export MDM_DATA_DIR=/tmp/mdm-data
mkdir /tmp/saved
misterdownloadmanager-cli get $SITE/sample.bin -o /tmp/saved
echo "$SAMPLE  /tmp/saved/sample.bin" | sha256sum -c
"""

APT = {
    "prepare": "export DEBIAN_FRONTEND=noninteractive; apt-get -qq update; "
               "apt-get -qq install -y wget ca-certificates >/dev/null",
    "install": """
export DEBIAN_FRONTEND=noninteractive
dpkg --add-architecture i386
wget -q -O /etc/apt/sources.list.d/misterdownloadmanager.sources $SITE/misterdownloadmanager.sources
apt-get update 2>&1 | tee /tmp/update.txt
! grep -E '^(W|E|N|Err):' /tmp/update.txt
apt-get install -y misterdownloadmanager >/tmp/install.txt || { tail -20 /tmp/install.txt; exit 1; }
test "$(dpkg-query -W -f '${Version}' misterdownloadmanager)" = $VERSION
apt-cache policy misterdownloadmanager
# APT's own way to GitHub: its redirects from releases/latest/download.
/usr/lib/apt/apt-helper download-file """ + sources.RELEASES + """/latest/download/SHA256SUMS.txt /tmp/sums.txt
grep -q linux-x86_64.deb /tmp/sums.txt
""" + RUNS,
    "update": """
export DEBIAN_FRONTEND=noninteractive
apt-get update >/tmp/update.txt 2>&1
apt-get upgrade -y | grep misterdownloadmanager
test "$(dpkg-query -W -f '${Version}' misterdownloadmanager)" = $VERSION
misterdownloadmanager-mcp
apt-get remove -y misterdownloadmanager >/dev/null
test ! -e /usr/bin/misterdownloadmanager-mcp
""",
}
DNF = {
    "prepare": "true",
    "install": """
curl -fsSL -o /etc/yum.repos.d/misterdownloadmanager.repo $SITE/misterdownloadmanager.repo
dnf install -y misterdownloadmanager >/tmp/install.txt 2>&1 || { tail -40 /tmp/install.txt; exit 1; }
grep -iE 'import|key|fingerprint' /tmp/install.txt || true
test "$(rpm -q --qf '%{VERSION}' misterdownloadmanager)" = $VERSION
dnf list --installed misterdownloadmanager
""" + RUNS,
    "update": """
dnf upgrade -y --refresh misterdownloadmanager >/tmp/update.txt 2>&1 || { tail -40 /tmp/update.txt; exit 1; }
test "$(rpm -q --qf '%{VERSION}' misterdownloadmanager)" = $VERSION
misterdownloadmanager-mcp
dnf remove -y misterdownloadmanager >/dev/null 2>&1
test ! -e /usr/bin/misterdownloadmanager-mcp
""",
}
ZYPPER = {
    "prepare": "true",
    # The releases up to 0.6.1 ask for the libraries by Fedora's names only, so both releases are
    # made up here, with the requirements build-linux.sh gives the next one.
    "install": """
zypper --non-interactive addrepo $SITE/misterdownloadmanager.repo
zypper --non-interactive --gpg-auto-import-keys refresh >/tmp/refresh.txt 2>&1 || tail -20 /tmp/refresh.txt
zypper --non-interactive install misterdownloadmanager >/tmp/install.txt 2>&1 || { tail -40 /tmp/install.txt; exit 1; }
test "$(rpm -q --qf '%{VERSION}' misterdownloadmanager)" = $VERSION
rpm -q --whatprovides libgtk-3-0 Mesa-libGL1 Mesa-libEGL1 libxkbcommon0 libxkbcommon-x11-0
""",
    "update": """
zypper --non-interactive refresh misterdownloadmanager
zypper --non-interactive update misterdownloadmanager | tail -15
test "$(rpm -q --qf '%{VERSION}' misterdownloadmanager)" = $VERSION
misterdownloadmanager-mcp
zypper --non-interactive remove misterdownloadmanager >/dev/null
test ! -e /usr/bin/misterdownloadmanager-mcp
""",
}
PACMAN = {
    "prepare": "pacman -Syu --noconfirm --needed namcap >/tmp/prepare.txt 2>&1 || { tail -20 /tmp/prepare.txt; exit 1; }; "
               "useradd -m builder; echo 'builder ALL=(ALL) NOPASSWD: ALL' > /etc/sudoers.d/builder",
    # The PKGBUILD as it is: it takes the real release's .deb from GitHub.
    "install": """
cp -r /work/arch /home/builder/arch; chown -R builder /home/builder/arch
cd /home/builder/arch/misterdownloadmanager-bin
su builder -c 'makepkg --printsrcinfo' > /tmp/srcinfo
diff -u /tmp/srcinfo .SRCINFO
su builder -c 'makepkg -si --noconfirm' >/tmp/install.txt 2>&1 || { tail -40 /tmp/install.txt; exit 1; }
test "$(pacman -Q misterdownloadmanager-bin)" = "misterdownloadmanager-bin $VERSION-1"
pacman -Qo /usr/bin/misterdownloadmanager /usr/share/applications/misterdownloadmanager.desktop
su builder -c 'namcap PKGBUILD *.pkg.tar.zst'
""" + RUNS,
    # The made-up next release isn't on GitHub: its .deb comes from here.
    "update": """
rm -rf /home/builder/arch; cp -r /work/arch /home/builder/arch; chown -R builder /home/builder/arch
cd /home/builder/arch/misterdownloadmanager-bin
sed -i "s|""" + sources.RELEASES + """|$RELEASES|" PKGBUILD
su builder -c 'makepkg -si --noconfirm' >/tmp/update.txt 2>&1 || { tail -40 /tmp/update.txt; exit 1; }
test "$(pacman -Q misterdownloadmanager-bin)" = "misterdownloadmanager-bin $VERSION-1"
misterdownloadmanager-mcp
pacman -R --noconfirm misterdownloadmanager-bin >/dev/null
test ! -e /usr/bin/misterdownloadmanager-mcp
""",
}
SYSTEMS = {
    "ubuntu:22.04": APT,  # the oldest whose glibc the programs run on
    "ubuntu:26.04": APT,
    "debian:12": APT,
    "debian:13": APT,
    "fedora:latest": DNF,
    "almalinux:10": DNF,  # RHEL 10's rebuild, with the older dnf 4
    "opensuse/leap:16.0": ZYPPER,
    "archlinux:base-devel": PACMAN,
}


def latest_release(dist: Path) -> str:
    """The latest release's Linux packages for x86-64 in `dist`, checked; its version."""
    with urllib.request.urlopen(f"{sources.RELEASES}/latest/download/SHA256SUMS.txt", timeout=60) as r:
        sums = {name: digest for digest, name in (line.split() for line in r.read().decode().splitlines())}
    names = [n for n in sums if n.endswith(("-linux-x86_64.deb", "-linux-x86_64.rpm"))]
    version = names[0].split("-")[1]
    for name in names:
        path = dist / name
        with urllib.request.urlopen(f"{sources.RELEASES}/download/v{version}/{name}", timeout=300) as r, \
                path.open("wb") as f:
            shutil.copyfileobj(r, f)
        if sources.sha256(path) != sums[name]:
            raise SystemExit(f"{name}: not the file SHA256SUMS.txt names")
    return version


def after(version: str) -> str:
    major, minor, patch = version.split(".")
    return f"{major}.{minor}.{int(patch) + 1}"


class System:
    def __init__(self, image: str, work: Path, packages: dict[str, Path], key: str):
        self.image, self.steps = image, SYSTEMS.get(image, {})
        self.folder = work / re.sub(r"\W", "-", image)
        self.packages, self.key = packages, key
        self.said: list[str] = []

    def publish(self, version: str, host: lab.Host) -> None:
        """A release: its files, their sources, and the website built after it."""
        dist = host.folder / "releases" / f"v{version}"
        shutil.copytree(self.packages[version], dist)
        sources.build(dist, version, self.key, releases=host.releases, site=host.site)
        web = host.folder / "site"
        shutil.rmtree(web / "linux", ignore_errors=True)
        archive = dist / f"MisterDownloadManager-{version}-linux-sources.tar.gz"
        linuxsources.unpack(archive.read_bytes(), web)
        (web / "linux" / "sample.bin").write_bytes(SAMPLE)
        arch = self.folder / "work" / "arch"
        shutil.rmtree(arch, ignore_errors=True)
        shutil.unpack_archive(dist / f"MisterDownloadManager-{version}-arch-pkgbuild.tar.gz", arch, filter="data")
        host.latest = version

    def step(self, name: str, version: str, host: lab.Host, container: str) -> bool:
        start = time.monotonic()
        env = {"VERSION": version, "SITE": host.site, "RELEASES": host.releases,
               "SAMPLE": hashlib.sha256(SAMPLE).hexdigest(), "LC_ALL": "C.UTF-8"}
        p = subprocess.run(
            ["docker", "exec", *(x for k, v in env.items() for x in ("-e", f"{k}={v}")), container,
             "bash", "-euo", "pipefail", "-c", self.steps[name]],
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace", timeout=600)
        ok = p.returncode == 0
        self.said.append(f"-- {name} {version}: {'ok' if ok else 'FAILED'} ({time.monotonic() - start:.0f} s)\n"
                         f"{p.stdout.rstrip()}")
        return ok

    def serve(self) -> None:
        """The sources for this machine's own tools, until Enter; the next release at the first."""
        (self.folder / "work").mkdir(parents=True)
        first, second = self.packages
        with lab.Host(self.folder / "www") as host:
            self.publish(first, host)
            print(f"MDM {first} is published on this computer, signed with a key of this run only.\n"
                  f"  APT: sudo wget -O /etc/apt/sources.list.d/misterdownloadmanager.sources "
                  f"{host.site}/misterdownloadmanager.sources\n"
                  f"  dnf: sudo curl -fLo /etc/yum.repos.d/misterdownloadmanager.repo "
                  f"{host.site}/misterdownloadmanager.repo\n"
                  f"  Arch: {self.folder / 'work' / 'arch'}")
            input(f"Enter publishes {second} (made up: its one program prints its version). ")
            self.publish(second, host)
            input(f"{second} is published. Enter stops; remove the source file and the package then. ")

    def run(self) -> bool:
        (self.folder / "work").mkdir(parents=True)
        first, second = self.packages
        container = ""
        try:
            with lab.Host(self.folder / "www") as host:
                self.publish(first, host)
                container = subprocess.run(
                    ["docker", "run", "--detach", "--rm", "--network", "host", "--volume",
                     f"{self.folder / 'work'}:/work:ro", self.image, "sleep", "1200"],
                    check=True, capture_output=True, text=True).stdout.strip()
                if not (self.step("prepare", first, host, container)
                        and self.step("install", first, host, container)):
                    return False
                self.publish(second, host)
                return self.step("update", second, host, container)
        except (subprocess.SubprocessError, sources.Problem, OSError) as e:
            self.said.append(f"FAILED: {e} {getattr(e, 'stderr', '') or ''}")
            return False
        finally:
            if container:
                subprocess.run(["docker", "kill", container], capture_output=True, check=False)


def main(names: list[str]) -> int:
    serve = names == ["--serve"]
    unknown = [n for n in names if n not in SYSTEMS and not serve]
    if unknown:
        raise SystemExit(f"unknown: {', '.join(unknown)}; one of {', '.join(SYSTEMS)}")
    with tempfile.TemporaryDirectory(prefix="mdm-sources-") as d, lab.throwaway_key() as key:
        work = Path(d)
        real = work / "real"
        real.mkdir()
        version = latest_release(real)
        made_up = {after(version): work / "next", after(after(version)): work / "later"}
        for v, folder in made_up.items():
            folder.mkdir()
            for arch in ("x86_64", "arm64"):
                lab.made_up_deb(folder, v, arch)
                lab.made_up_rpm(folder, v, arch)
        packages = {version: real, after(version): made_up[after(version)]}
        if serve:
            System("this computer", work, packages, key).serve()
            return 0
        systems = [System(n, work, made_up if SYSTEMS[n] is ZYPPER else packages, key) for n in names or SYSTEMS]
        with concurrent.futures.ThreadPoolExecutor(4) as pool:
            results = list(pool.map(System.run, systems))
    for system, ok in zip(systems, results):
        print(f"\n==== {system.image}: {'ok' if ok else 'FAILED'}\n" + "\n".join(system.said))
    print("\n" + "\n".join(f"{'ok    ' if ok else 'FAILED'} {s.image}" for s, ok in zip(systems, results)))
    return 0 if all(results) else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
