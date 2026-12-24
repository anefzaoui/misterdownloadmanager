"""tools/android/update_lab.py's no-updater and no-page-video: what the Google Play edition mustn't hold.

Made-up APKs: a Play edition with one mark fails, and so does a full edition that lost one (a name
that changed would otherwise find nothing anywhere and pass).
Run: python3 -m unittest discover -s tools/ci/tests -v
"""

from __future__ import annotations

import subprocess
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
LAB = ROOT / "tools" / "android" / "update_lab.py"
DEX = b"Lcom/misterdownloadmanager/android/PageVideoNative; mdmPageVideos"
LIB = (b"Java_com_misterdownloadmanager_android_PageVideoNative_find Looking at this page's videos "
       b"Protected by DRM: only its own site")


class PageVideoMarks(unittest.TestCase):
    def check(self, full: tuple[bytes, bytes], play: tuple[bytes, bytes]) -> subprocess.CompletedProcess:
        with tempfile.TemporaryDirectory() as folder:
            apks = []
            for name, (dex, lib) in (("full", full), ("play", play)):
                apk = Path(folder) / f"{name}.apk"
                with zipfile.ZipFile(apk, "w") as z:
                    z.writestr("AndroidManifest.xml", b"")
                    z.writestr("classes2.dex", dex)
                    z.writestr("lib/arm64-v8a/libmdm.so", lib)
                apks.append(str(apk))
            return subprocess.run([sys.executable, "-I", str(LAB), "no-page-video", *apks],
                                  capture_output=True, text=True, encoding="utf-8")

    def test_a_play_edition_without_it_passes(self):
        done = self.check((DEX, LIB), (b"PageVideos", b""))
        self.assertEqual(done.returncode, 0, done.stdout + done.stderr)

    def test_one_mark_in_the_play_edition_fails(self):
        for play in ((b"mdmPageVideos", b""), (b"", b"PageVideoNative_find android_PageVideoNative_find")):
            done = self.check((DEX, LIB), play)
            self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
            self.assertIn("the Google Play edition holds", done.stdout)

    def test_a_mark_the_full_edition_lost_fails(self):
        done = self.check((DEX, b""), (b"", b""))
        self.assertEqual(done.returncode, 1, done.stdout + done.stderr)
        self.assertIn("the full edition lacks", done.stdout)


if __name__ == "__main__":
    unittest.main()
