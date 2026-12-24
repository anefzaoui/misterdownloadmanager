#!/usr/bin/env python3
"""The VirusTotal report of every file of a GitHub release, linked in the release's notes.

    python3 tools/release/virustotal.py --tag vX.Y.Z [--repo owner/name]
                                        [--minutes N] [--requests N]

.github/workflows/virustotal.yml runs it once a release is published, again when the Android
app's files join it, and by hand for any release. For each file of the release it asks
VirusTotal (API v3) for the report of the file's SHA-256, sends the file when VirusTotal
doesn't have it, waits for the analyses, and writes the notes' `## VirusTotal reports` section:
one line per file, linked to its report. The section ends with a fixed line ("End of the
VirusTotal reports."): a later run replaces only what is between the two, so whatever is written
above or below stays as it is. When that line is gone, the notes are left alone.

- VIRUSTOTAL_API_KEY: without it nothing is asked, sent or written (one line says so). It goes
  to VirusTotal's own addresses only, never through a redirect, and is never printed.
- GH_TOKEN reads the release and writes its notes.
- The free service's limits: 4 requests a minute (PAUSE between two), 500 a day (--requests).
  A file over 32 MB goes to an upload address asked for it, up to 650 MB.
- An analysis that isn't complete is "not ready yet", never a result, whatever its counts say
  so far. What an engine found is shown with the engine's name and its words. A result an
  earlier run wrote stays when this one couldn't ask again.
- Run again, it goes on where the last run stopped: a file VirusTotal has isn't sent again.

Exit code: 0 (also with reports not ready, which a warning says); 1 when something failed: one
file (the others still get their lines), the key refused (what is known by then is written), or
the release or its notes can't be read or written. The release's files are never touched.
Standard library only. Tests: tools/release/tests/test_virustotal.py.
"""

from __future__ import annotations

import argparse
import hashlib
import http.client
import json
import os
import re
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
import uuid
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path

sys.path[:0] = [str(Path(__file__).resolve().parent), str(Path(__file__).resolve().parents[1] / "installer")]
from fetch_release import NoRedirect, _get as github_get  # noqa: E402
from notes import GITHUB_LIMIT, SITE  # noqa: E402

API = "https://www.virustotal.com/api/v3"
REPORT = "https://www.virustotal.com/gui/file/"
HEADING = "## VirusTotal reports"
END = "End of the VirusTotal reports."
# Seconds from one request's end to the next one's start: at most 4 in any 60 seconds.
PAUSE = 15.5
# Of the free service's 500 a day: room left for a second run (Android's files) to ask again.
REQUESTS = 400
MINUTES = 150
DIRECT_LIMIT = 32_000_000
LARGEST = 650_000_000
TRIES = 3
# A refused minute is over after this long.
BUSY_WAIT = 61
UA = "mdm-release-build"
# The tests replace these two.
clock = time.monotonic
pause = time.sleep

JUDGED = ("harmless", "undetected", "suspicious", "malicious")
FLAGGED = ("malicious", "suspicious")
# How much of a finding a line tells: engines named, characters of each one's words. The next
# pair is taken only when the notes would pass GitHub's limit.
DETAIL = ((12, 80), (4, 50), (0, 0))
NETWORK = (urllib.error.URLError, http.client.HTTPException, OSError)
# What reading an answer of another shape than the documented one raises.
ODD = (AttributeError, KeyError, IndexError, TypeError, ValueError, OverflowError)


class Stop(Exception):
    """Ends the run with a message and exit code 1."""


class KeyRefused(Exception):
    """VirusTotal doesn't take the key: no other request can work."""


class OutOfRequests(Exception):
    """No more requests in this run: the day's quota, --requests or --minutes is used up."""


class Refused(Exception):
    """VirusTotal's answer to one request: `status` 0 is no answer at all."""

    def __init__(self, status: int, words: str):
        super().__init__(words)
        self.status = status


def plain(text: object, limit: int = 200) -> str:
    """Words from outside on one line, without control characters."""
    s = "".join(c if c.isprintable() else " " for c in str(text))
    s = " ".join(s.split())
    return s if len(s) <= limit else s[: limit - 1] + "…"


def code(text: object, limit: int) -> str:
    """Words from outside as Markdown code: no link, mention or tag in them works."""
    return f"`{plain(str(text).replace('`', chr(39)), limit) or '?'}`"


def warn(text: str) -> None:
    print(f"::warning::{text}", flush=True)


# ---- VirusTotal ------------------------------------------------------------------------------


class VirusTotal:
    def __init__(self, key: str, base: str, gap: float, requests: int, minutes: float):
        self.key, self.base, self.gap = key, base.rstrip("/"), gap
        self.left, self.end = requests, clock() + minutes * 60
        self.last: float | None = None
        self.opener = urllib.request.build_opener(NoRedirect)

    def own(self, url: str) -> bool:
        """Whether the key may go to this address."""
        if not re.fullmatch(r"[!-~]+", url):
            return False
        to, base = urllib.parse.urlsplit(url), urllib.parse.urlsplit(self.base)
        if (to.scheme, to.netloc) == (base.scheme, base.netloc):
            return True
        host = to.hostname or ""
        return to.scheme == "https" and (host == "virustotal.com" or host.endswith(".virustotal.com"))

    def wait(self, seconds: float) -> None:
        """Waits, unless that would pass the run's end."""
        if clock() + seconds > self.end:
            raise OutOfRequests("the run's time is used up")
        if seconds > 0:
            pause(seconds)

    def once(self, method: str, url: str, data: bytes | None, kind: str | None) -> dict:
        if self.left <= 0:
            raise OutOfRequests("the run's requests are used up")
        self.wait(0 if self.last is None else max(0.0, self.last + self.gap - clock()))
        self.left -= 1
        headers = {"x-apikey": self.key, "User-Agent": UA, "Accept": "application/json"}
        if kind:
            headers["Content-Type"] = kind
        try:
            req = urllib.request.Request(url, data=data, method=method, headers=headers)
            with self.opener.open(req, timeout=600) as r:
                answer = json.loads(r.read())
        except urllib.error.HTTPError as e:
            raise Refused(e.code, self.words(e)) from None
        except (*NETWORK, ValueError) as e:
            # Only the system's own words: the others can quote the address, an upload's among them.
            says = str(e) if isinstance(e, OSError) else type(e).__name__
            raise Refused(0, plain(says.replace(self.key, "***"))) from None
        finally:
            self.last = clock()
        if not isinstance(answer, dict) or "data" not in answer:
            raise Refused(0, "an answer without data")
        return answer

    def words(self, e: urllib.error.HTTPError) -> str:
        """VirusTotal's own words for a refusal."""
        try:
            error = json.loads(e.read())["error"]
            text = f"{error.get('code')}: {error.get('message')}"
        except Exception:  # noqa: BLE001  (an answer that can't be read has no words)
            text = ""
        return plain(f"HTTP {e.code} {text}".replace(self.key, "***"))

    def ask(self, method: str, url: str, data: bytes | None = None, kind: str | None = None,
            tries: int = TRIES) -> dict:
        """One request; a busy minute, a server error and a lost connection are tried again."""
        for n in range(1, tries + 1):
            try:
                return self.once(method, url, data, kind)
            except Refused as e:
                if e.status == 401:
                    raise KeyRefused(f"VirusTotal refused the key ({e})") from None
                again = e.status in (0, 429) or e.status >= 500
                if again and n < tries:
                    print(f"VirusTotal: {e}; trying again", flush=True)
                    self.wait(BUSY_WAIT if e.status == 429 else 0)
                elif e.status == 429:
                    raise OutOfRequests(str(e)) from None
                else:
                    raise
        raise AssertionError("unreachable")

    def file(self, sha256: str) -> dict | None:
        """The attributes VirusTotal has for a file, or None when it doesn't know it."""
        try:
            return self.ask("GET", f"{self.base}/files/{sha256}")["data"].get("attributes") or {}
        except Refused as e:
            if e.status == 404:
                return None
            raise

    def analysis(self, ident: str) -> dict:
        return self.ask("GET", f"{self.base}/analyses/{urllib.parse.quote(ident, safe='')}")["data"].get("attributes") or {}

    def send(self, name: str, data: bytes) -> str | None:
        """Sends a file; its analysis's id (None: VirusTotal is analysing that file already)."""
        edge = uuid.uuid4().hex
        body = b"".join((
            f'--{edge}\r\nContent-Disposition: form-data; name="file"; filename="{name}"\r\n'
            "Content-Type: application/octet-stream\r\n\r\n".encode(),
            data, f"\r\n--{edge}--\r\n".encode()))
        for n in range(1, TRIES + 1):
            url = f"{self.base}/files"
            if len(data) > DIRECT_LIMIT:
                # Each address works once, so every try asks for one. It is never printed.
                url = self.ask("GET", f"{self.base}/files/upload_url")["data"]
                if not isinstance(url, str) or not self.own(url):
                    raise Refused(0, "the upload address isn't VirusTotal's")
            try:
                sent = self.ask("POST", url, body, f"multipart/form-data; boundary={edge}", tries=1)["data"]
                return str(sent["id"])
            except (KeyError, TypeError):
                raise Refused(0, "an upload answered without an analysis") from None
            except Refused as e:
                if e.status == 409:
                    return None
                if n == TRIES or 0 < e.status < 500:
                    raise
                print(f"{name}: {e}; sending it again", flush=True)
        raise AssertionError("unreachable")


# ---- a file and what is known about it -------------------------------------------------------


@dataclass
class File:
    name: str
    size: int
    url: str
    sha256: str
    analysis: str | None = None
    # VirusTotal has it, so its report's address opens.
    known: bool = False
    problem: str = "not sent to VirusTotal yet"
    # The verdict: engines that judged it, those that flagged it with their words, its date.
    judged: int | None = None
    flagged: int = 0
    findings: list[tuple[str, str]] = field(default_factory=list)
    date: str = ""
    # An earlier run's line, kept until this one has a verdict of its own.
    earlier: str = ""
    # What went wrong with it in this run, and how often in a row.
    failed: str = ""
    failures: int = 0

    def verdict(self, stats: dict, results: dict, when: float) -> None:
        count = lambda kinds: sum(int(stats.get(k) or 0) for k in kinds)  # noqa: E731
        judged, flagged = count(JUDGED), count(FLAGGED)
        findings = sorted(
            (str(r.get("engine_name") or engine), str(r.get("result") or r["category"]))
            for engine, r in (results or {}).items() if r.get("category") in FLAGGED)
        date = datetime.fromtimestamp(when, timezone.utc).strftime("%Y-%m-%d")
        # All or nothing: an answer read halfway is no verdict.
        self.judged, self.flagged, self.findings, self.date = judged, flagged, findings, date

    @property
    def state(self) -> str:
        """clean, flagged, none (no engine judged it) or missing (no finished report)."""
        if self.judged is None:
            m = re.search(r": (\d+) of \d+ engines flags? it", self.earlier)
            return "missing" if not m else "flagged" if int(m.group(1)) else "clean"
        return "none" if not self.judged else "flagged" if self.flagged else "clean"

    def line(self, engines: int, words: int) -> str:
        if self.judged is None:
            if self.earlier:
                return self.earlier
            if not self.known:
                return f"- {self.name}: {self.problem}"
            return f"- [{self.name}]({REPORT}{self.sha256}): not ready yet"
        if not self.judged:
            says = "no engine gave a verdict"
        else:
            says = f"{self.flagged} of {self.judged} engines flag{'s' if self.flagged == 1 else ''} it"
        text = f"- [{self.name}]({REPORT}{self.sha256}): {says} ({self.date})"
        if self.findings and engines:
            shown = [f"{plain(re.sub(r'[^A-Za-z0-9 .+-]', ' ', e), 40)} {code(r, words)}" for e, r in self.findings[:engines]]
            more = self.flagged - len(shown)
            text += ": " + ", ".join(shown) + (f" and {more} more" if more > 0 else "")
        return text


def order(name: str) -> tuple:
    """The programs first, the Windows setup before all: what people run is looked at first."""
    extra = re.search(r"-(symbols|functions|chrome-web-store)", name)
    program = name.startswith("MisterDownloadManager-") and not extra \
        and name.endswith((".exe", ".zip", ".dmg", ".AppImage", ".deb", ".rpm", ".tar.gz", ".apk"))
    return (not program, "-setup" not in name, name.lower())


# ---- the notes -------------------------------------------------------------------------------



def find_section(body: str) -> tuple[int, int] | None:
    """Where the section starts and ends in the notes, its last line included; None without one.
    A heading with nothing under it is one; a section whose last line is gone stops the run, as
    where it ends, and someone's own lines begin, can't be told."""
    m = re.search(rf"(?m)^{re.escape(HEADING)}[ \t]*(?:\n|\Z)", body)
    if not m:
        return None
    following = re.search(r"(?m)^## ", body[m.end():])
    inside = body[m.end():][: following.start() if following else None]
    end = re.search(rf"(?m)^{re.escape(END)}[ \t]*(?:\n|\Z)", inside)
    if end:
        return m.start(), m.end() + end.end()
    if inside.strip():
        raise Stop(f'the notes\' "{HEADING[3:]}" section has lost its last line, "{END}": put it back where the '
                   "section ends, or delete the section, and run this again. The notes are left as they were")
    return m.start(), m.end()


def section(files: list[File], detail: tuple[int, int]) -> str:
    total = len(files)
    count = {s: [f for f in files if f.state == s] for s in ("clean", "flagged", "none", "missing")}
    if len(count["clean"]) == total:
        says = f"In its finished reports, no engine flags any of the {total} files." if total > 1 \
            else "In its finished report, no engine flags the file."
    else:
        # Only what there is: "0 flagged" before any report is finished would read as clean.
        parts = []
        for state, one, many in (("flagged", "is flagged by at least one engine", "are flagged by at least one engine"),
                                 ("clean", "has nothing flagged", "have nothing flagged"),
                                 ("none", "got no engine's verdict", "got no engine's verdict"),
                                 ("missing", "has no finished report yet", "have no finished report yet")):
            n = len(count[state])
            if n:
                parts.append(f"{n}{'' if parts else f' of the {total} files' if total > 1 else ' file'} {one if n == 1 else many}")
        says = ", ".join(parts) + "."
    out = [HEADING, "",
           "[VirusTotal](https://www.virustotal.com) checks a file with about 70 antivirus engines. "
           f"{says} Each line links the file's report, which has the current result."
           + (" A finding can be a false alarm or a real problem: "
              f"[check your copy and tell us]({SITE}/safety.html#antivirus)." if count["flagged"] else ""), ""]
    flagged = count["flagged"]
    rest = [f for f in files if f.state != "flagged"]
    if flagged:
        out += [f.line(*detail) for f in flagged] + [""]
    if rest:
        title = f"The {'other ' if flagged else ''}{len(rest)} files" if len(rest) > 1 else "The other file" if flagged else "The file"
        out += [f"<details><summary>{title}</summary>", ""] + [f.line(*detail) for f in rest] + ["", "</details>", ""]
    return "\n".join(out + [END, ""])


def with_section(body: str, files: list[File]) -> str:
    """The notes with the section in the place of the one there, or else before Thanks to."""
    body = body.replace("\r\n", "\n")
    there = find_section(body)
    if there:
        before, after = body[: there[0]], body[there[1]:]
    else:
        m = re.search(r"(?m)^## Thanks to\b", body)
        before, after = (body[: m.start()], body[m.start():]) if m else (body, "")
    before = before.rstrip("\n") + "\n\n" if before.strip() else ""
    after = after.lstrip("\n")
    for detail in DETAIL:
        text = before + section(files, detail) + ("\n" + after if after else "")
        if len(text) <= GITHUB_LIMIT:
            return text
    raise Stop(f"the notes would be {len(text):,} characters with the reports, over GitHub's {GITHUB_LIMIT:,}: "
               "they are left as they were")


def earlier_lines(body: str) -> dict[str, str]:
    """The results a run before this one wrote: SHA-256 to its line."""
    body = body.replace("\r\n", "\n")
    there = find_section(body)
    lines = body[there[0]: there[1]].split("\n") if there else []
    found = (re.match(rf"- \[[^\]]+\]\({re.escape(REPORT)}([0-9a-f]{{64}})\): \d+ of [1-9]\d* engines", x) for x in lines)
    return {f.group(1): line for f, line in zip(found, lines) if f}


# ---- GitHub ----------------------------------------------------------------------------------


class GitHub:
    def __init__(self, base: str, repo: str, token: str):
        self.base, self.repo, self.token = f"{base.rstrip('/')}/repos/{repo}", repo, token

    def tried(self, what: str, call):
        """call(), tried again after a server error or a lost connection."""
        for n in range(1, TRIES + 1):
            try:
                return call()
            except NETWORK as e:
                status = getattr(e, "code", 0)
                if n == TRIES or 0 < status < 500:
                    raise Stop(f"{what}: {plain(e)}") from None
                pause(5 * n)

    def release(self, tag: str) -> dict:
        url = f"{self.base}/releases/tags/{tag}"
        data = self.tried(f"the release {tag}", lambda: github_get(url, self.token, "application/vnd.github+json"))
        try:
            release = json.loads(data)
            release["id"], release["assets"]
        except ODD:
            raise Stop(f"the release {tag}: GitHub's answer can't be read") from None
        return release

    def download(self, name: str, url: str) -> bytes:
        try:
            return self.tried("downloading it", lambda: github_get(url, self.token, "application/octet-stream"))
        except Stop as e:
            # One file's failure, not the run's.
            raise Refused(0, str(e)) from None

    def write(self, ident: int, body: str) -> None:
        req = urllib.request.Request(
            f"{self.base}/releases/{ident}", data=json.dumps({"body": body}).encode(), method="PATCH",
            headers={"Authorization": f"Bearer {self.token}", "Accept": "application/vnd.github+json",
                     "Content-Type": "application/json", "User-Agent": UA, "X-GitHub-Api-Version": "2022-11-28"})

        def call():
            with urllib.request.build_opener(NoRedirect).open(req, timeout=120) as r:
                r.read()

        self.tried("writing the notes", call)


# ---- the run ---------------------------------------------------------------------------------


def files_of(release: dict) -> list[File]:
    """The release's files; one GitHub gives no SHA-256 for has none yet."""
    files = []
    for a in release["assets"]:
        if a.get("state", "uploaded") == "uploaded":
            digest = re.fullmatch(r"sha256:([0-9a-f]{64})", a.get("digest") or "")
            files.append(File(a["name"], a["size"], a["url"], digest.group(1) if digest else ""))
    return sorted(files, key=lambda f: order(f.name))


def look_up(vt: VirusTotal, f: File) -> bool:
    """The file's report, if VirusTotal has a finished one; whether it knows the file."""
    a = vt.file(f.sha256)
    if a is None:
        return False
    f.known = True
    if a.get("last_analysis_date") and a.get("last_analysis_stats"):
        f.verdict(a["last_analysis_stats"], a.get("last_analysis_results"), a["last_analysis_date"])
    return True


def start(vt: VirusTotal, gh: GitHub, f: File, earlier: dict[str, str]) -> None:
    """Looks a file up, and sends it when VirusTotal doesn't have it."""
    if not f.sha256:
        f.sha256 = hashlib.sha256(gh.download(f.name, f.url)).hexdigest()
        f.earlier = earlier.get(f.sha256, "")
    if look_up(vt, f):
        return
    if f.size > LARGEST:
        f.problem = f"too large for VirusTotal ({f.size:,} bytes)"
        return
    data = gh.download(f.name, f.url)
    if hashlib.sha256(data).hexdigest() != f.sha256:
        raise Refused(0, "the download's SHA-256 isn't the one GitHub gives")
    f.analysis = vt.send(f.name, data)
    f.known = True


def finish(vt: VirusTotal, f: File) -> None:
    """Takes a file's verdict if its analysis is complete by now."""
    if not f.analysis:
        look_up(vt, f)
        return
    a = vt.analysis(f.analysis)
    if a.get("status") == "completed" and a.get("stats"):
        f.verdict(a["stats"], a.get("results"), a.get("date") or datetime.now(timezone.utc).timestamp())


def run(vt: VirusTotal, gh: GitHub, tag: str) -> bool:
    """Whether nothing failed (reports that aren't ready yet are no failure)."""
    release = gh.release(tag)
    # Read before any request: a section that can't be replaced ends the run here.
    earlier = earlier_lines(release.get("body") or "")
    files = files_of(release)
    if not files:
        print(f"{tag} has no files: nothing to look up")
        return True
    for f in files:
        f.earlier = earlier.get(f.sha256, "")
    refused = ""

    def write() -> None:
        # Read again: the notes may have been edited while the analyses ran.
        now = gh.release(tag)
        old = now.get("body") or ""
        new = with_section(old, files)
        if new != old.replace("\r\n", "\n"):
            gh.write(now["id"], new)

    def each(todo: list[File], step) -> bool:
        """step(file) for each one, whatever happens to another; False when no request can follow."""
        nonlocal refused
        for f in todo:
            try:
                step(f)
                f.failed, f.failures = "", 0
            except OutOfRequests as e:
                warn(f"No more requests to VirusTotal in this run: {e}")
                return False
            except KeyRefused as e:
                refused = str(e)
                return False
            except (Refused, *ODD) as e:
                f.failed = str(e) if isinstance(e, Refused) else "an answer that can't be read"
                f.failures += 1
                warn(f"{f.name}: {f.failed}")
            print(f.line(3, 60).replace(REPORT, ""), flush=True)
        return True

    more = each(files, lambda f: start(vt, gh, f, earlier))
    if refused and not any(f.known for f in files):
        raise Stop(f"{refused}: the notes are left as they were")
    pending = [f for f in files if f.known and f.judged is None]
    if pending and more:
        try:
            write()
        except Stop as e:
            warn(f"{e}; tried again at the end")
    while pending and more:
        # The analyses take minutes: a look at each at most once a minute.
        begun = clock()
        more = each(pending, lambda f: finish(vt, f))
        pending = [f for f in pending if f.judged is None and f.failures < TRIES]
        if pending and more:
            try:
                vt.wait(max(0.0, begun + 60 - clock()))
            except OutOfRequests as e:
                warn(f"No more requests to VirusTotal in this run: {e}")
                more = False
    write()
    missing = [f.name for f in files if f.state == "missing"]
    if missing:
        warn(f"{len(missing)} of {len(files)} files have no finished VirusTotal report: {', '.join(missing)}. "
             f"Run the VirusTotal workflow again for {tag}.")
    print(f"{release.get('html_url', tag)}: {len(files) - len(missing)} of {len(files)} reports")
    failed = [f"{f.name} ({f.failed})" for f in files if f.failed]
    if refused or failed:
        problem = "; ".join(([refused] if refused else []) + failed)
        print(f"::error::The notes have what is known, but something failed: {problem}", file=sys.stderr, flush=True)
    return not refused and not failed


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--tag", required=True)
    ap.add_argument("--repo", default=os.environ.get("GITHUB_REPOSITORY") or "anefzaoui/misterdownloadmanager")
    ap.add_argument("--minutes", type=float, default=MINUTES, help="how long the run may take")
    ap.add_argument("--requests", type=int, default=REQUESTS, help="how many requests VirusTotal gets")
    ap.add_argument("--pause", type=float, default=PAUSE, help="seconds between two (tests only)")
    a = ap.parse_args(argv)
    # Out of the environment, so nothing started from here inherits it.
    key = (os.environ.pop("VIRUSTOTAL_API_KEY", None) or "").strip()
    try:
        if not re.fullmatch(r"v\d+\.\d+\.\d+", a.tag):
            raise Stop(f"not a release's tag (vX.Y.Z): {plain(a.tag)}")
        if not key:
            warn(f"VIRUSTOTAL_API_KEY isn't set: {a.tag}'s files are not looked up on VirusTotal, nothing is sent, "
                 "and its notes stay as they are.")
            return 0
        # Checked here: Python's own error for a header it refuses shows the whole value.
        if not re.fullmatch(r"[A-Za-z0-9_-]+", key):
            raise Stop("VIRUSTOTAL_API_KEY has characters no key has: set it again")
        base = os.environ.get("VIRUSTOTAL_API_URL") or API
        if base != API and not re.match(r"http://127\.0\.0\.1:\d+/", base):
            raise Stop("VIRUSTOTAL_API_URL is for tests: only an address on 127.0.0.1")
        if base == API and a.pause < PAUSE:
            raise Stop(f"--pause under {PAUSE} would pass VirusTotal's 4 requests a minute")
        token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN") or ""
        if not token:
            raise Stop("GH_TOKEN isn't set: the release's notes can't be written")
        gh = GitHub(os.environ.get("GITHUB_API_URL") or "https://api.github.com", a.repo, token)
        return 0 if run(VirusTotal(key, base, a.pause, a.requests, a.minutes), gh, a.tag) else 1
    except Stop as e:
        print(f"::error::{e}", file=sys.stderr, flush=True)
        return 1


if __name__ == "__main__":
    sys.exit(main())
