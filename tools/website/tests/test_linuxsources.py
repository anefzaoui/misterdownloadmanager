"""The website's /linux/ (tools/website/linuxsources.py): taken from the release's archive, which
can write nowhere else; without the archive nothing, and any other failure stops the real build."""

import contextlib
import io
import sys
import tarfile
import tempfile
import unittest
import urllib.error
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import linuxsources  # noqa: E402

RELEASE = "https://github.com/anefzaoui/misterdownloadmanager/releases/download/v9.9.9/MisterDownloadManager-9.9.9"


def archive(*names: str, link: str = "") -> bytes:
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w:gz") as tar:
        for name in names:
            info = tarfile.TarInfo(name)
            info.size = len(name)
            tar.addfile(info, io.BytesIO(name.encode()))
        if link:
            info = tarfile.TarInfo(link)
            info.type, info.linkname = tarfile.SYMTYPE, "/etc/passwd"
            tar.addfile(info)
    return raw.getvalue()


GOOD = ("misterdownloadmanager.asc", "misterdownloadmanager.repo", "misterdownloadmanager.sources",
        "rpm/repodata/0a1b-primary.xml.gz", "rpm/repodata/repomd.xml", "rpm/repodata/repomd.xml.asc")


class LinuxSources(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name) / "site"
        self.out.mkdir()

    def written(self) -> list[str]:
        return sorted(p.relative_to(self.out).as_posix() for p in self.out.rglob("*") if p.is_file())

    def publish(self, answer, actions: str = "1"):
        said = io.StringIO()
        how = {"side_effect": answer} if isinstance(answer, Exception) else {"return_value": io.BytesIO(answer)}
        with patch("urllib.request.urlopen", **how) as opened, \
                patch.dict("os.environ", {"GITHUB_ACTIONS": actions}), \
                contextlib.redirect_stderr(said), contextlib.redirect_stdout(said):
            names = linuxsources.publish(RELEASE, self.out)
        self.assertEqual(opened.call_args.args[0].full_url, f"{RELEASE}-linux-sources.tar.gz")
        return names

    def test_the_releases_files_go_under_linux(self):
        self.assertEqual(self.publish(archive(*GOOD)), sorted(GOOD))
        self.assertEqual(self.written(), sorted(f"linux/{n}" for n in GOOD))

    def test_a_release_without_sources_adds_nothing(self):
        self.assertEqual(self.publish(urllib.error.HTTPError(RELEASE, 404, "Not Found", {}, None)), [])
        self.assertEqual(self.written(), [])

    def test_another_failure_stops_the_real_build_only(self):
        for bad in (urllib.error.HTTPError(RELEASE, 503, "Busy", {}, None), urllib.error.URLError("offline"),
                    b"not an archive"):
            with self.assertRaises(SystemExit):
                self.publish(bad)
            self.assertEqual(self.publish(bad, actions=""), [])
        self.assertEqual(self.written(), [])

    def test_nothing_else_is_written(self):
        for name in ("../index.html", "/index.html", "index.html", "rpm/repodata/../../../x",
                     "rpm/repodata/.hidden", "rpm/other/file"):
            with self.subTest(name), self.assertRaises(ValueError):
                linuxsources.unpack(archive(GOOD[0], name), self.out)
        with self.assertRaises(ValueError):
            linuxsources.unpack(archive(GOOD[0], link="rpm/repodata/repomd.xml"), self.out)
        self.assertEqual(self.written(), [])


if __name__ == "__main__":
    unittest.main()
