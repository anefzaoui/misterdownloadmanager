"""tools/release/virustotal.py: the VirusTotal reports a release page links.

One small server on 127.0.0.1 plays both sides: GitHub's release (its files and notes) and
VirusTotal's API v3 as its public reference describes it. Nothing here reaches either of them.

    python -I -m unittest discover -s tools/release/tests -v
"""

from __future__ import annotations

import contextlib
import hashlib
import io
import json
import os
import re
import subprocess
import sys
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
import notes as notes_tool  # noqa: E402
import virustotal  # noqa: E402

KEY = "0123456789abcdef" * 4
TOKEN = "github-token-for-tests"
TAG = "v9.8.7"
REPO = "owner/name"
SETUP = "MisterDownloadManager-9.8.7-setup.exe"
ZIP = "MisterDownloadManager-9.8.7-portable.zip"
SUMS = "SHA256SUMS.txt"
CLEAN = {"malicious": 0, "suspicious": 0, "undetected": 60, "harmless": 0, "timeout": 2,
         "confirmed-timeout": 0, "failure": 1, "type-unsupported": 9}
BODY = "**The browser add-on:** stores\n\n### Fixed\n\n- A bug\n\n## Thanks to\n\n@someone\n"


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def page(data: bytes) -> str:
    return f"https://www.virustotal.com/gui/file/{sha(data)}"


def found(**engines) -> tuple[dict, dict]:
    """Stats and results with these engines flagging the file."""
    results = {n: {"category": "malicious", "engine_name": n, "result": r} for n, r in engines.items()}
    results["Quiet"] = {"category": "undetected", "engine_name": "Quiet", "result": None}
    return {**CLEAN, "malicious": len(engines)}, results


class World:
    """GitHub and VirusTotal, as far as the tool sees them."""

    def __init__(self, files: dict[str, bytes], body: str | None = BODY):
        self.files, self.body = files, body
        self.known: dict[str, dict] = {}  # sha256 -> the file object's attributes
        self.verdicts: dict[str, tuple[dict, dict]] = {}  # what an analysis ends with
        self.polls_needed = 1  # how many looks an analysis takes to complete
        self.looks: dict[str, int] = {}
        self.uploads: list[tuple[str, str, str]] = []  # (address, file name, sha256)
        self.vt: list[str] = []  # every request VirusTotal saw
        self.patches: list[str] = []
        self.answers: dict[str, list] = {}  # "METHOD /path-prefix" -> answers to give first
        self.digests = True
        self.upload_address = None
        self.leaks: list[str] = []
        self.on_poll = None
        world = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *a):
                pass

            def reply(self, code, obj, headers=None):
                data = obj if isinstance(obj, bytes) else json.dumps(obj).encode()
                self.send_response(code)
                for k, v in (headers or {}).items():
                    self.send_header(k, v)
                self.send_header("Content-Length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

            def handle_all(self):
                body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
                world.answer(self, self.command, self.path, body)

            do_GET = do_POST = do_PATCH = handle_all

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, args=(0.02,), daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()

    def release(self):
        return {"id": 7, "tag_name": TAG, "html_url": "https://example/release", "body": self.body,
                "assets": [{"name": n, "size": len(d), "url": f"{self.url}/gh/asset/{n}", "state": "uploaded",
                            **({"digest": f"sha256:{sha(d)}"} if self.digests else {})}
                           for n, d in self.files.items()]}

    def answer(self, h, method, path, body):
        if path.startswith("/gh/"):
            if h.headers.get("x-apikey"):
                self.leaks.append(f"the VirusTotal key went to GitHub: {path}")
            if path == f"/gh/repos/{REPO}/releases/tags/{TAG}":
                return h.reply(200, self.release())
            if path.startswith("/gh/asset/"):
                return h.reply(302, b"", {"Location": f"{self.url}/storage/{path.rsplit('/', 1)[1]}"})
            if method == "PATCH" and path == f"/gh/repos/{REPO}/releases/7":
                sent = json.loads(body)
                if set(sent) != {"body"}:
                    self.leaks.append(f"more than the notes was changed: {sorted(sent)}")
                self.body = sent["body"]
                self.patches.append(self.body)
                return h.reply(200, self.release())
            return h.reply(404, {"message": "Not Found"})
        if path.startswith("/storage/"):
            if h.headers.get("Authorization"):
                self.leaks.append("GitHub's token went on to the storage server")
            return h.reply(200, self.files[path.rsplit("/", 1)[1]])

        self.vt.append(f"{method} {path}")
        if h.headers.get("x-apikey") != KEY:
            return h.reply(401, {"error": {"code": "WrongCredentialsError", "message": "Wrong API key"}})
        if h.headers.get("Authorization"):
            self.leaks.append("GitHub's token went to VirusTotal")
        for start, queue in self.answers.items():
            if f"{method} {path}".startswith(start) and queue:
                code, obj, *headers = queue.pop(0)
                return h.reply(code, obj, *headers)
        if method == "GET" and path == "/vt/files/upload_url":
            return h.reply(200, {"data": self.upload_address or f"{self.url}/vt/_big/{len(self.vt)}"})
        if method == "POST" and (path == "/vt/files" or path.startswith("/vt/_big/")):
            head, _, rest = body.partition(b"\r\n\r\n")
            name = re.search(rb'name="file"; filename="([^"]+)"', head).group(1).decode()
            data = rest[: rest.rindex(b"\r\n--")]
            self.uploads.append((path, name, sha(data)))
            return h.reply(200, {"data": {"type": "analysis", "id": f"an-{sha(data)}"}})
        if path.startswith("/vt/files/"):
            digest = path.rsplit("/", 1)[1]
            if digest in self.known:
                return h.reply(200, {"data": {"id": digest, "attributes": self.known[digest]}})
            return h.reply(404, {"error": {"code": "NotFoundError", "message": f'File "{digest}" not found'}})
        if path.startswith("/vt/analyses/an-"):
            digest = path.rsplit("an-", 1)[1]
            self.looks[digest] = self.looks.get(digest, 0) + 1
            if self.on_poll:
                self.on_poll()
            if self.looks[digest] < self.polls_needed:
                # In progress: partial counts, which look clean and aren't a verdict.
                return h.reply(200, {"data": {"attributes": {"status": "in-progress", "date": 1_800_000_000,
                                                             "stats": {**CLEAN, "undetected": 3}, "results": {}}}})
            stats, results = self.verdicts.get(digest, (CLEAN, {}))
            return h.reply(200, {"data": {"attributes": {"status": "completed", "date": 1_800_000_000,
                                                         "stats": stats, "results": results}}})
        return h.reply(404, {"error": {"code": "NotFoundError", "message": "no such address"}})


class Clock:
    """Time that passes only when the tool waits."""

    def __init__(self):
        self.now, self.waits = 0.0, []

    def time(self):
        return self.now

    def sleep(self, seconds):
        self.waits.append(seconds)
        self.now += seconds


class Case(unittest.TestCase):
    def world(self, files=None, **kw) -> World:
        w = World(files if files is not None else {SETUP: b"setup", ZIP: b"zip", SUMS: b"sums"}, **kw)
        self.addCleanup(w.close)
        return w

    def run_tool(self, w: World, *args, key: str | None = KEY, env=None):
        """The tool in this process, its waits recorded: (exit code, everything it printed)."""
        self.clock = Clock()
        environ = {"GH_TOKEN": TOKEN, "GITHUB_API_URL": f"{w.url}/gh", "VIRUSTOTAL_API_URL": f"{w.url}/vt", **(env or {})}
        if key is not None:
            environ["VIRUSTOTAL_API_KEY"] = key
        out = io.StringIO()
        with mock.patch.object(virustotal, "os", environ=environ), \
             mock.patch.object(virustotal, "clock", self.clock.time), \
             mock.patch.object(virustotal, "pause", self.clock.sleep), \
             contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            code = virustotal.main(["--tag", TAG, "--repo", REPO, *args])
        text = out.getvalue()
        self.assertEqual(w.leaks, [])
        self.assertNotIn(KEY, text)
        self.assertNotIn(TOKEN, text)
        for body in w.patches:
            self.assertNotIn(KEY, body)
        return code, text


class Reports(Case):
    def test_every_file_is_linked_with_its_result(self):
        w = self.world()
        code, out = self.run_tool(w)
        self.assertEqual(code, 0, out)
        for name, data in w.files.items():
            self.assertIn(f"- [{name}]({page(data)}): 0 of 60 engines flag it (2027-01-15)", w.body)
        self.assertEqual(sorted(u[1] for u in w.uploads), sorted(w.files))
        self.assertEqual({u[2] for u in w.uploads}, {sha(d) for d in w.files.values()})
        self.assertIn("no engine flags any of the 3 files", w.body)

    def test_the_notes_around_it_stay(self):
        w = self.world()
        self.run_tool(w)
        self.assertTrue(w.body.startswith("**The browser add-on:** stores\n\n### Fixed\n\n- A bug\n\n## VirusTotal reports\n"))
        self.assertTrue(w.body.endswith("\n\n## Thanks to\n\n@someone\n"))

    def test_twice_changes_nothing_and_uploads_nothing(self):
        w = self.world()
        self.run_tool(w)
        first = w.body
        w.known = {sha(d): {"last_analysis_date": 1_800_000_000, "last_analysis_stats": CLEAN,
                            "last_analysis_results": {}} for d in w.files.values()}
        w.uploads.clear()
        self.run_tool(w)
        self.assertEqual(w.body, first)
        self.assertEqual(w.uploads, [])

    def test_empty_notes_and_windows_line_ends(self):
        for body in (None, "", BODY.replace("\n", "\r\n")):
            with self.subTest(body):
                w = self.world(body=body)
                self.assertEqual(self.run_tool(w)[0], 0)
                self.assertEqual(w.body.count("## VirusTotal reports"), 1)
                self.assertEqual("## Thanks to" in w.body, bool(body))

    def test_notes_edited_meanwhile_are_kept(self):
        w = self.world()
        w.on_poll = lambda: setattr(w, "body", w.body.replace("- A bug", "- A bug, corrected by hand"))
        self.run_tool(w)
        self.assertIn("corrected by hand", w.body)

    def test_lines_written_below_the_section_are_kept(self):
        w = self.world(body="### Fixed\n\n- A bug\n")
        self.run_tool(w)
        self.assertTrue(w.body.endswith("\nEnd of the VirusTotal reports.\n"))
        w.body += "\nA line by hand.\n\n- and a list\n"
        w.files[SETUP] = b"setup, replaced"
        self.run_tool(w)
        self.assertTrue(w.body.endswith("\nEnd of the VirusTotal reports.\n\nA line by hand.\n\n- and a list\n"))
        self.assertIn(page(b"setup, replaced"), w.body)
        self.assertNotIn(page(b"setup"), w.body)
        self.assertEqual(w.body.count("## VirusTotal reports"), 1)

    def test_a_heading_alone_is_not_doubled(self):
        for body in ("Notes\n\n## VirusTotal reports", "Notes\n\n## VirusTotal reports\n", "## VirusTotal reports",
                     "Notes\n\n## VirusTotal reports\n\n## Thanks to\n\n@someone\n"):
            with self.subTest(body):
                w = self.world(body=body)
                self.assertEqual(self.run_tool(w)[0], 0)
                self.assertEqual(w.body.count("## VirusTotal reports"), 1)
                self.assertEqual("Notes\n\n" in w.body, "Notes" in body)

    def test_a_section_without_its_last_line_is_left_alone(self):
        # Where it ends can't be told, so nothing is cut, and no request is spent.
        w = self.world(body="## VirusTotal reports\n\n- something\n\nA line by hand.\n")
        code, out = self.run_tool(w)
        self.assertEqual((code, w.vt, w.patches), (1, [], []))
        self.assertIn("End of the VirusTotal reports.", out)

    def test_a_known_file_is_not_sent_again(self):
        w = self.world({SETUP: b"setup"})
        w.known[sha(b"setup")] = {"last_analysis_date": 1_800_000_000, "last_analysis_stats": CLEAN,
                                  "last_analysis_results": {}}
        self.run_tool(w)
        self.assertEqual(w.uploads, [])
        self.assertIn("0 of 60 engines", w.body)

    def test_without_githubs_digest_the_file_itself_is_hashed(self):
        w = self.world()
        w.digests = False
        self.run_tool(w)
        self.assertIn(page(b"setup"), w.body)

    def test_a_file_that_isnt_what_github_says_is_never_sent(self):
        w = self.world({SETUP: b"setup"})
        real = w.release
        w.release = lambda: {**real(), "assets": [{**real()["assets"][0], "digest": "sha256:" + "0" * 64}]}
        code, out = self.run_tool(w)
        self.assertEqual(w.uploads, [])
        self.assertIn("SHA-256", out)
        self.assertNotRegex(w.body, r"\d+ of \d+ engines|no engine flags|0 of the")


class Findings(Case):
    def test_a_finding_is_shown_as_it_is(self):
        w = self.world()
        w.verdicts[sha(b"setup")] = found(Kaspersky="UDS:Trojan.Win32.Generic", Small="Malware.AI.12")
        self.run_tool(w)
        line = next(x for x in w.body.splitlines() if SETUP in x)
        self.assertIn("2 of 62 engines flag it", line)
        self.assertIn("Kaspersky `UDS:Trojan.Win32.Generic`", line)
        self.assertIn("Small `Malware.AI.12`", line)
        self.assertNotIn("Quiet", line)
        self.assertIn("1 of the 3 files is flagged", w.body)
        # Above the fold, where it is seen without opening anything.
        self.assertLess(w.body.index(SETUP), w.body.index("<details>"))

    def test_a_finding_is_not_explained_away(self):
        w = self.world()
        w.verdicts[sha(b"setup")] = ({**CLEAN, "malicious": 45, "undetected": 25}, {})
        self.run_tool(w)
        self.assertIn("45 of 70 engines flag it", w.body)
        self.assertIn("A finding can be a false alarm or a real problem: [check your copy and tell us](", w.body)
        self.assertNotIn("usually", w.body)
        w = self.world()
        self.run_tool(w)
        self.assertNotIn("false alarm", w.body)

    def test_suspicious_counts_as_a_finding(self):
        w = self.world({SETUP: b"setup"})
        w.verdicts[sha(b"setup")] = ({**CLEAN, "suspicious": 1},
                                     {"E": {"category": "suspicious", "engine_name": "E", "result": None}})
        self.run_tool(w)
        self.assertIn("1 of 61 engines flags it", w.body)

    def test_an_engines_words_cannot_write_the_page(self):
        w = self.world({SETUP: b"setup"})
        w.verdicts[sha(b"setup")] = found(**{"Bad`\n## Thanks to\n@all": "x`\n\n[a](https://evil.example) @someone </details>" + "y" * 500})
        self.run_tool(w)
        self.assertEqual(w.body.count("\n## "), 2)
        line = next(x for x in w.body.splitlines() if SETUP in x)
        outside = re.sub(r"`[^`]*`", "", line)
        for bad in ("@", "evil", "</details>"):
            self.assertNotIn(bad, outside)
        self.assertLess(len(line), 500)

    def test_no_verdict_is_not_clean(self):
        w = self.world({SETUP: b"setup"})
        w.verdicts[sha(b"setup")] = ({k: 0 for k in CLEAN} | {"timeout": 70}, {})
        self.run_tool(w)
        self.assertIn("no engine gave a verdict", w.body)
        self.assertNotIn("no engine flags", w.body)
        self.assertNotIn("0 of 0", w.body)


class NotReady(Case):
    def test_an_unfinished_analysis_is_never_called_clean(self):
        w = self.world({SETUP: b"setup"})
        w.polls_needed = 10**9
        code, out = self.run_tool(w, "--minutes", "10")
        self.assertEqual(code, 0)
        self.assertIn(f"- [{SETUP}]({page(b'setup')}): not ready yet", w.body)
        self.assertNotRegex(w.body, r"\d+ of \d+ engines|no engine flags")
        self.assertIn("::warning::", out)
        self.assertLessEqual(self.clock.now, 11 * 60)

    def test_a_known_file_without_a_finished_analysis_waits(self):
        w = self.world({SETUP: b"setup"})
        w.known[sha(b"setup")] = {"last_analysis_stats": {**CLEAN, "undetected": 0, "failure": 0, "timeout": 0,
                                                          "type-unsupported": 0}, "last_analysis_results": {}}
        self.run_tool(w, "--minutes", "5")
        self.assertEqual(w.uploads, [])
        self.assertIn("not ready yet", w.body)

    def test_the_page_says_not_ready_while_the_analyses_run(self):
        w = self.world()
        w.polls_needed = 2
        self.run_tool(w)
        self.assertEqual(len(w.patches), 2)
        self.assertEqual(w.patches[0].count(": not ready yet"), 3)
        self.assertNotIn("not ready yet", w.patches[1])

    def test_a_run_cut_short_goes_on_where_it_stopped(self):
        w = self.world()
        w.polls_needed = 10**9
        self.run_tool(w, "--minutes", "5")
        w.polls_needed = 1
        self.run_tool(w)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 3)
        self.assertEqual(w.body.count("## VirusTotal reports"), 1)

    def test_a_later_run_without_quota_keeps_what_is_known(self):
        w = self.world()
        self.run_tool(w)
        w.answers["GET /vt/files/"] = [(429, {"error": {"code": "QuotaExceededError", "message": "Quota exceeded"}})] * 50
        w.files["MisterDownloadManager-9.8.7-android-universal.apk"] = b"apk"
        code, out = self.run_tool(w)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 3)
        self.assertIn("- MisterDownloadManager-9.8.7-android-universal.apk: not sent to VirusTotal yet", w.body)
        self.assertIn("::warning::", out)


class OneFileFails(Case):
    """What goes wrong with one file costs that file's line only; the run says so with exit code 1."""

    def check(self, w, broken=SETUP):
        code, out = self.run_tool(w, "--minutes", "30")
        self.assertEqual(code, 1, out)
        self.assertNotIn("Traceback", out)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 2, w.body)
        line = next(x for x in w.body.splitlines() if broken in x)
        self.assertNotRegex(line, r"engines|verdict")
        return line, out

    def test_an_odd_answer(self):
        good = {"last_analysis_date": 1_800_000_000, "last_analysis_stats": CLEAN, "last_analysis_results": {}}
        for odd in ({"data": []}, {"data": "x"}, {"data": {"attributes": ["x"]}},
                    {"data": {"attributes": {**good, "last_analysis_stats": {"undetected": "many"}}}},
                    {"data": {"attributes": {**good, "last_analysis_stats": [1]}}},
                    {"data": {"attributes": {**good, "last_analysis_results": {"E": "x"}}}},
                    {"data": {"attributes": {**good, "last_analysis_date": 10**30}}},
                    {"data": {"attributes": {**good, "last_analysis_date": "soon"}}}):
            with self.subTest(odd):
                w = self.world()
                w.answers[f"GET /vt/files/{sha(b'setup')}"] = [(200, odd)] * 9
                self.check(w)

    def test_an_odd_analysis_is_given_up(self):
        w = self.world()
        w.answers[f"GET /vt/analyses/an-{sha(b'setup')}"] = [(200, {"data": {"attributes": 3}})] * 999
        line, _ = self.check(w)
        self.assertIn("not ready yet", line)
        self.assertLess(len(w.vt), 15)

    def test_an_analysis_readable_again_is_no_failure(self):
        w = self.world()
        w.answers[f"GET /vt/analyses/an-{sha(b'setup')}"] = [(200, {"data": {"attributes": 3}})]
        self.assertEqual(self.run_tool(w)[0], 0)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 3)

    def test_a_forbidden_file(self):
        w = self.world()
        w.answers[f"GET /vt/files/{sha(b'setup')}"] = [(403, {"error": {"code": "ForbiddenError", "message": "no"}})]
        self.check(w)

    def test_a_download_that_fails(self):
        for digests in (True, False):
            with self.subTest(digests):
                w = self.world()
                w.digests = digests
                real = w.answer
                w.answer = lambda h, m, p, b, real=real: h.reply(404, {"message": "gone"}) \
                    if p == f"/gh/asset/{SETUP}" else real(h, m, p, b)
                self.check(w)

    def test_an_odd_upload_address(self):
        for address in (5, None, ["x"], "https://[bad", "https://www.virustotal.com/secret-address\n"):
            with self.subTest(address):
                w = self.world({SETUP: b"s" * 2000, ZIP: b"zip", SUMS: b"sums"})
                w.answers["GET /vt/files/upload_url"] = [(200, {"data": address})] * 9
                with mock.patch.object(virustotal, "DIRECT_LIMIT", 1000):
                    _, out = self.check(w)
                self.assertNotIn("secret-address", out)

    def test_a_key_refused_midway_keeps_what_is_known(self):
        w = self.world()
        no = (401, {"error": {"code": "WrongCredentialsError", "message": "Wrong API key"}})
        w.known[sha(b"setup")] = {"last_analysis_date": 1_800_000_000, "last_analysis_stats": CLEAN,
                                  "last_analysis_results": {}}
        w.answers["POST /vt/files"] = [no] * 9
        code, out = self.run_tool(w)
        self.assertEqual(code, 1)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 1)
        self.assertEqual(w.body.count("not sent to VirusTotal yet"), 2)
        self.assertEqual(len(w.vt), 3)

    def test_notes_that_cannot_be_written_early_are_written_at_the_end(self):
        w = self.world()
        real, refused = w.answer, [1]
        w.answer = lambda h, m, p, b: h.reply(422, {"message": "later"}) if m == "PATCH" and refused and refused.pop() \
            else real(h, m, p, b)
        self.assertEqual(self.run_tool(w)[0], 0)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 3)


class Limits(Case):
    def test_never_more_than_four_requests_a_minute(self):
        w = self.world({f"MisterDownloadManager-9.8.7-{i}.zip": bytes([i]) for i in range(12)})
        stamps = []
        real = w.answer

        def answer(h, method, path, body):
            if path.startswith("/vt/"):
                stamps.append(self.clock.now)
            real(h, method, path, body)

        w.answer = answer
        self.run_tool(w)
        self.assertGreaterEqual(len(stamps), 36)
        for i, t in enumerate(stamps):
            self.assertLessEqual(sum(t <= s < t + 60 for s in stamps[i:]), 4)

    def test_the_days_requests_stay_under_the_budget(self):
        w = self.world()
        w.polls_needed = 10**9
        self.run_tool(w, "--requests", "20", "--minutes", "100000")
        self.assertLessEqual(len(w.vt), 20)

    def test_large_files_go_to_an_address_of_their_own(self):
        w = self.world({SETUP: b"small", ZIP: b"z" * 2000})
        with mock.patch.object(virustotal, "DIRECT_LIMIT", 1000):
            self.run_tool(w)
        where = {name: path for path, name, _ in w.uploads}
        self.assertEqual(where[SETUP], "/vt/files")
        self.assertTrue(where[ZIP].startswith("/vt/_big/"))

    def test_too_large_a_file_is_said(self):
        w = self.world({SETUP: b"small", ZIP: b"z" * 2000})
        with mock.patch.object(virustotal, "LARGEST", 1000):
            self.run_tool(w)
        self.assertEqual([u[1] for u in w.uploads], [SETUP])
        self.assertIn(f"- {ZIP}: too large for VirusTotal", w.body)

    def test_a_busy_minute_is_waited_out(self):
        w = self.world({SETUP: b"setup"})
        w.answers["GET /vt/files/"] = [(429, {"error": {"code": "QuotaExceededError", "message": "Quota exceeded"}})]
        self.run_tool(w)
        self.assertIn("0 of 60 engines", w.body)
        self.assertGreaterEqual(max(self.clock.waits), 60)

    def test_a_server_error_is_tried_again_and_a_dead_server_ends(self):
        w = self.world({SETUP: b"setup"})
        err = (503, {"error": {"code": "TransientError", "message": "later"}})
        w.answers["POST /vt/files"] = [err]
        self.run_tool(w)
        self.assertIn("0 of 60 engines", w.body)
        w = self.world({SETUP: b"setup"})
        w.answers["POST /vt/files"] = [err] * 100
        code, out = self.run_tool(w)
        self.assertIn(f"- {SETUP}: not sent to VirusTotal yet", w.body)
        self.assertLess(len(w.vt), 10)

    def test_the_longest_notes_still_get_every_link(self):
        files = {f"MisterDownloadManager-9.8.7-functions-windows-win7-{i:03}.json": bytes([i]) for i in range(65)}
        w = self.world(files, body="x" * notes_tool.LIMIT)
        for d in files.values():
            w.verdicts[sha(d)] = found(**{f"Engine number {i}": "Trojan.Generic." + "N" * 60 for i in range(12)})
        self.assertEqual(self.run_tool(w)[0], 0)
        self.assertLessEqual(len(w.body), notes_tool.GITHUB_LIMIT)
        for d in files.values():
            self.assertIn(page(d), w.body)
        self.assertEqual(w.body.count("12 of 72 engines flag it"), 65)

    def test_notes_with_no_room_are_left_alone(self):
        w = self.world(body="x" * (notes_tool.GITHUB_LIMIT - 100))
        code, out = self.run_tool(w)
        self.assertEqual(code, 1)
        self.assertEqual(w.patches, [])
        self.assertIn("125,000", out)


class Key(Case):
    def test_without_the_key_nothing_happens(self):
        for key in (None, "", "  \n"):
            with self.subTest(key):
                w = self.world()
                code, out = self.run_tool(w, key=key)
                self.assertEqual(code, 0)
                self.assertIn("VIRUSTOTAL_API_KEY isn't set", out)
                self.assertEqual((w.vt, w.patches), ([], []))

    def test_a_refused_key_changes_nothing(self):
        w = self.world()
        wrong = "f" * 64
        code, out = self.run_tool(w, key=wrong)
        self.assertEqual(code, 1)
        self.assertEqual(w.patches, [])
        self.assertEqual(len(w.vt), 1)
        self.assertNotIn(wrong, out)

    def test_a_broken_key_is_not_shown(self):
        # http.client puts a header it refuses, whole, in its error.
        for bad in ("abc\ndef-secret", "abc def-secret", "clé-secret", "secret\x00"):
            with self.subTest(bad):
                w = self.world()
                code, out = self.run_tool(w, key=bad)
                self.assertEqual(code, 1)
                self.assertNotIn("secret", out)
                self.assertNotIn("Traceback", out)
                self.assertEqual(w.vt, [])

    def test_a_key_the_server_repeats_is_not_shown(self):
        w = self.world({SETUP: b"setup"})
        w.answers["POST /vt/files"] = [(400, {"error": {"code": "BadRequestError", "message": f"bad {KEY}"}})]
        self.run_tool(w)  # run_tool checks that neither the output nor the notes hold it

    def test_the_key_goes_to_virustotal_only(self):
        other = self.world()
        for address in (f"{other.url}/vt/_big/1", "https://virustotal.com.evil.example/x",
                        "http://www.virustotal.com/x", "https://evil.example/www.virustotal.com"):
            with self.subTest(address):
                w = self.world({ZIP: b"z" * 2000})
                w.upload_address = address
                with mock.patch.object(virustotal, "DIRECT_LIMIT", 1000):
                    code, out = self.run_tool(w)
                self.assertEqual(w.uploads, [])
                self.assertIn("not sent to VirusTotal yet", w.body)
        self.assertEqual(other.vt, [])

    def test_the_key_follows_no_redirect(self):
        other = self.world()
        w = self.world({SETUP: b"setup"})
        w.answers["GET /vt/files/"] = [(302, b"", {"Location": f"{other.url}/vt/files/x"})] * 9
        self.run_tool(w)
        self.assertEqual(other.vt, [])

    def test_only_virustotal_or_this_computer(self):
        w = self.world()
        code, out = self.run_tool(w, env={"VIRUSTOTAL_API_URL": "https://evil.example/api"})
        self.assertEqual(code, 1)
        self.assertEqual(w.vt, [])


class Command(Case):
    def test_as_the_workflow_runs_it(self):
        w = self.world()
        env = {k: v for k, v in os.environ.items() if k.upper() in ("PATH", "SYSTEMROOT", "TEMP", "TMP")}
        env.update(GH_TOKEN=TOKEN, GITHUB_API_URL=f"{w.url}/gh", GITHUB_REPOSITORY=REPO,
                   VIRUSTOTAL_API_URL=f"{w.url}/vt", VIRUSTOTAL_API_KEY=KEY)
        cmd = [sys.executable, "-I", str(HERE.parent / "virustotal.py"), "--tag", TAG, "--pause", "0"]
        p = subprocess.run(cmd, env=env, capture_output=True, text=True, timeout=120)
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertEqual(w.body.count("0 of 60 engines flag it"), 3)
        self.assertNotIn(KEY, p.stdout + p.stderr)

    def test_only_a_releases_tag(self):
        w = self.world()
        for tag in ("v9.8.7-pre.1", "main", "../../x"):
            out = io.StringIO()
            with contextlib.redirect_stderr(out), contextlib.redirect_stdout(out):
                self.assertEqual(virustotal.main(["--tag", tag, "--repo", REPO]), 1)
        self.assertEqual(w.vt, [])

    def test_a_tag_without_a_release(self):
        w = self.world()
        code, out = self.run_tool(w, "--tag", "v1.1.1")
        self.assertEqual(code, 1)
        self.assertIn("v1.1.1", out)


if __name__ == "__main__":
    unittest.main()
