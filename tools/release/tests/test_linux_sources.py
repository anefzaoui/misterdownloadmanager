"""The Linux package sources (tools/release/linux/sources.py, its README.md): without the key
nothing happens; with one, a real apt-get installs from what `build` made, sees the next release,
and refuses an index that was changed or signed by someone else.

Every key here is made by the test and thrown away. Tests of a system's own tools run where those
are (CI's Ubuntu). The last class installs and updates MDM in clean containers of the distributions
(tools/release/linux/try.py): on GitHub's runners, when a change touches the sources.

    python -I -m unittest discover -s tools/release/tests -p "test_linux*" -v
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
LINUX = ROOT / "tools" / "release" / "linux"
sys.path[:0] = [str(LINUX), str(HERE.parent)]
import lab  # noqa: E402
import sources  # noqa: E402

BASH = shutil.which("bash")


def have(*tools: str) -> bool:
    return sys.platform == "linux" and all(shutil.which(t) for t in tools)


class Folder(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.tmp = Path(tmp.name)
        self.dist = self.tmp / "dist"
        self.dist.mkdir()

    def snapshot(self) -> dict[str, bytes]:
        return {p.name: p.read_bytes() for p in self.dist.iterdir()}

    def main(self, *args: str, key: str | None = None) -> tuple[int, str]:
        said = io.StringIO()
        env = {k: v for k, v in os.environ.items() if k != sources.KEY_ENV}
        if key is not None:
            env[sources.KEY_ENV] = key
        with patch.dict(os.environ, env, clear=True), contextlib.redirect_stdout(said), \
                contextlib.redirect_stderr(said):
            code = sources.main(list(args))
        return code, said.getvalue()


class WithoutTheKey(Folder):
    def test_skipped_with_a_line_and_nothing_changed(self):
        for name in ("linux-x86_64.deb", "linux-x86_64.rpm", "setup.exe"):
            (self.dist / f"MisterDownloadManager-9.9.9-{name}").write_bytes(name.encode())
        before = self.snapshot()
        for key in (None, "", " \n"):
            code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.9", key=key)
            self.assertEqual(code, 0)
            self.assertIn("skipped: the secret MDM_LINUX_SOURCES_KEY isn't set", said)
            self.assertEqual(len(said.splitlines()), 1)
        self.assertEqual(self.snapshot(), before)

    @unittest.skipUnless(shutil.which("gpg"), "gpg isn't here")
    def test_a_broken_key_stops_and_is_not_shown(self):
        code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.9", key="not-a-key-5512")
        self.assertEqual(code, 1)
        self.assertIn("MDM_LINUX_SOURCES_KEY", said)
        self.assertNotIn("5512", said)

    def test_a_pre_release_is_refused(self):
        code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.9-pre.1", key="x")
        self.assertEqual(code, 1)
        self.assertIn("pre-release", said)


class Texts(Folder):
    def test_the_apt_file_holds_the_key(self):
        text = sources.apt_source("-----BEGIN X-----\n\nabc\n-----END X-----\n", sources.RELEASES)
        self.assertIn("URIs: https://github.com/anefzaoui/misterdownloadmanager/releases/\n"
                      "Suites: latest/download/\nSigned-By:\n -----BEGIN X-----\n .\n abc\n -----END X-----\n", text)

    def test_dnf_checks_the_index_and_the_packages(self):
        text = sources.rpm_repo(sources.SITE)
        for line in ("gpgcheck=1", "repo_gpgcheck=1", "baseurl=https://misterdownloadmanager.com/linux/rpm/",
                     "gpgkey=https://misterdownloadmanager.com/linux/misterdownloadmanager.asc"):
            self.assertIn(line, text.splitlines())

    @unittest.skipUnless(BASH, "bash isn't on PATH")
    def test_the_pkgbuild_names_the_releases_files(self):
        for arch in ("x86_64", "arm64"):
            (self.dist / f"MisterDownloadManager-9.9.9-linux-{arch}.deb").write_bytes(arch.encode())
        out = self.tmp / "out"
        code, said = self.main("arch", "--dist", str(self.dist), "--out", str(out), "--version", "9.9.9")
        self.assertEqual(code, 0, said)
        info = (out / ".SRCINFO").read_text("utf-8")
        for name, arch in (("x86_64", "x86_64"), ("arm64", "aarch64")):
            self.assertIn(f"\tsource_{arch} = {sources.RELEASES}/download/v9.9.9/"
                          f"MisterDownloadManager-9.9.9-linux-{name}.deb\n", info)
            self.assertIn(f"\tsha256sums_{arch} = {hashlib.sha256(name.encode()).hexdigest()}\n", info)
        self.assertIn("\tpkgver = 9.9.9\n", info)
        self.assertNotIn("@", re.sub(r"\$\{?\w+", "", (out / "PKGBUILD").read_text("utf-8")))

    @unittest.skipUnless(BASH, "bash isn't on PATH")
    def test_a_release_without_arm64_makes_a_pkgbuild_for_x86_64(self):
        (self.dist / "MisterDownloadManager-9.9.9-linux-x86_64.deb").write_bytes(b"x")
        self.assertTrue(sources.write_arch(self.dist, "9.9.9", self.tmp / "out"))
        info = (self.tmp / "out" / ".SRCINFO").read_text("utf-8")
        self.assertNotIn("aarch64", info)
        self.assertFalse(sources.write_arch(self.dist, "8.8.8", self.tmp / "none"))

    def test_no_version_in_the_template(self):
        text = (LINUX / "arch" / "PKGBUILD.in").read_text("utf-8")
        self.assertIn("pkgver=@VERSION@\n", text)


@unittest.skipUnless(have("apt-get", "dpkg-deb", "gpg"), "apt-get, dpkg-deb and gpg are needed (CI's Ubuntu has them)")
class RealApt(Folder):
    """apt-get with folders of its own (no root), over HTTP with GitHub's two redirects."""

    @classmethod
    def setUpClass(cls):
        keys = contextlib.ExitStack()
        cls.addClassCleanup(keys.close)
        cls.key = keys.enter_context(lab.throwaway_key())
        cls.other = keys.enter_context(lab.throwaway_key())

    def setUp(self):
        super().setUp()
        self.host = lab.Host(self.tmp / "www")
        self.host.__enter__()
        self.addCleanup(self.host.__exit__)
        self.apt_root = self.tmp / "apt"
        for d in ("etc/sources.list.d", "etc/preferences.d", "etc/apt.conf.d", "etc/trusted.gpg.d",
                  "state/lists/partial", "cache/archives/partial", "log"):
            (self.apt_root / d).mkdir(parents=True)
        (self.apt_root / "status").write_text("", "utf-8")
        (self.apt_root / "apt.conf").write_text(
            f'Dir::Etc "{self.apt_root}/etc/";\nDir::State "{self.apt_root}/state/";\n'
            f'Dir::State::status "{self.apt_root}/status";\nDir::Cache "{self.apt_root}/cache/";\n'
            f'Dir::Log "{self.apt_root}/log/";\nAPT::Architecture "amd64";\n'
            # Steam's 32-bit packages: the source must not make apt complain about i386.
            'APT::Architectures { "amd64"; "i386"; };\nAcquire::Languages "en";\n', "utf-8")

    def release(self, version: str, key: str) -> Path:
        """A release's folder on the made-up GitHub, its sources made; it is the latest now."""
        dist = self.tmp / "www" / "releases" / f"v{version}"
        dist.mkdir(parents=True)
        for arch in ("x86_64", "arm64"):
            lab.made_up_deb(dist, version, arch)
        with contextlib.redirect_stdout(io.StringIO()):
            sources.build(dist, version, key, releases=self.host.releases, site=self.host.site)
        self.host.latest = version
        return dist

    def add_source(self, dist: Path) -> None:
        with tarfile.open(next(dist.glob("*-linux-sources.tar.gz"))) as tar:
            text = tar.extractfile("misterdownloadmanager.sources").read()
        (self.apt_root / "etc/sources.list.d/misterdownloadmanager.sources").write_bytes(text)

    def apt(self, *args: str) -> tuple[int, str]:
        p = subprocess.run(["apt-get", *args], env={**os.environ, "LC_ALL": "C", "APT_CONFIG": str(self.apt_root / "apt.conf")},
                           cwd=self.tmp, capture_output=True, text=True)
        return p.returncode, p.stdout + p.stderr

    def update(self) -> str:
        code, said = self.apt("update")
        self.assertEqual(code, 0, said)
        # Not a warning either: a person would meet it at every `apt update`.
        self.assertEqual([x for x in said.splitlines() if re.match(r"(W|E|N|Err)[:!]", x)], [], said)
        return said

    def test_install_then_the_next_release(self):
        first = self.release("9.9.9", self.key)
        self.add_source(first)
        self.update()
        code, said = self.apt("install", "--simulate", "misterdownloadmanager")
        self.assertEqual(code, 0, said)
        self.assertIn("Inst misterdownloadmanager (9.9.9 Mister Download Manager:", said)
        # The next release, with a two-digit number: known before the next `update` too, as the
        # package's address is the version's own.
        second = self.release("9.10.0", self.key)
        code, said = self.apt("download", "misterdownloadmanager")
        self.assertEqual(code, 0, said)
        got = next(self.tmp.glob("misterdownloadmanager_9.9.9_amd64.deb"))
        self.assertEqual(got.read_bytes(), (first / "MisterDownloadManager-9.9.9-linux-x86_64.deb").read_bytes())
        self.update()
        code, said = self.apt("install", "--simulate", "misterdownloadmanager")
        self.assertIn("Inst misterdownloadmanager (9.10.0 ", said)
        self.assertTrue((second / "InRelease").is_file())

    def test_a_changed_index_or_package_is_refused(self):
        dist = self.release("9.9.9", self.key)
        self.add_source(dist)
        packages = dist / "Packages"
        good = packages.read_bytes()
        packages.write_bytes(good.replace(b"Section: net", b"Section: txt"))
        code, said = self.apt("update")
        self.assertNotEqual(code, 0, said)
        packages.write_bytes(good)
        self.update()
        deb = dist / "MisterDownloadManager-9.9.9-linux-x86_64.deb"
        data = bytearray(deb.read_bytes())
        data[-1] ^= 1
        deb.write_bytes(data)
        code, said = self.apt("download", "misterdownloadmanager")
        self.assertNotEqual(code, 0, said)
        self.assertRegex(said, "Hash Sum mismatch")

    def test_someone_elses_key_is_refused(self):
        first = self.release("9.9.9", self.key)
        self.add_source(first)
        self.update()
        self.release("9.9.10", self.other)
        _, said = self.apt("update")
        self.assertRegex(said, r"(?m)^[WE]: .*(NO_PUBKEY|[Mm]issing key|not signed|signature)")
        _, said = self.apt("install", "--simulate", "misterdownloadmanager")
        self.assertNotIn("9.9.10", said)

    def test_a_file_that_is_another_version_stops_it(self):
        lab.made_up_deb(self.dist, "9.9.9", "x86_64").rename(
            self.dist / "MisterDownloadManager-9.9.8-linux-x86_64.deb")
        code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.8", key=self.key)
        self.assertEqual(code, 1)
        self.assertIn("says it is misterdownloadmanager 9.9.9 amd64", said)

    def test_a_release_without_arm64_says_so(self):
        lab.made_up_deb(self.dist, "9.9.9", "x86_64")
        code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.9", key=self.key)
        self.assertEqual(code, 0, said)
        self.assertIn("::warning::the APT source has amd64 only", said)
        self.assertIn("::warning::the RPM source has no package only", said)
        self.assertNotIn("PRIVATE", said)

    def test_no_linux_packages_is_an_error(self):
        code, said = self.main("build", "--dist", str(self.dist), "--version", "9.9.9", key=self.key)
        self.assertEqual(code, 1)
        self.assertIn("no Linux .deb or .rpm of 9.9.9", said)


def touched() -> bool:
    """Whether the pull request changes the sources (its merge commit against its base); a push to
    main doesn't run the containers."""
    if os.environ.get("GITHUB_EVENT_NAME") != "pull_request":
        return False
    p = subprocess.run(["git", "diff", "--name-only", "HEAD^1", "--", "tools/release/linux",
                        "tools/release/tests/test_linux_sources.py", "tools/website/linuxsources.py",
                        "tools/installer/build-linux.sh"], cwd=ROOT, capture_output=True, text=True)
    return p.returncode == 0 and bool(p.stdout.strip())


@unittest.skipUnless(have("docker") and os.environ.get("GITHUB_ACTIONS") and touched(),
                     "on GitHub's runners, for a pull request that changes the sources")
class RealSystems(unittest.TestCase):
    def test_install_and_update_in_clean_systems(self):
        subprocess.run(["bash", str(ROOT / "tools/ci/apt-install.sh"), "createrepo-c", "rpm"], check=True)
        p = subprocess.run([sys.executable, "-I", str(LINUX / "try.py")], text=True, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT)
        print(p.stdout)
        self.assertEqual(p.returncode, 0, "a system couldn't install or update from the sources: see above")


if __name__ == "__main__":
    unittest.main()
