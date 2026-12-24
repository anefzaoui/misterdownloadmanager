"""Throwaway: the watched folder's pictures (never merged)."""
import json, os, shutil, subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
RAW = ROOT / "target" / "shots" / "raw"
BIN = ROOT / "target" / "debug"
W = Path("C:/Torrents")
def reset(files, to):
    shutil.rmtree(W, ignore_errors=True)
    (W / "New").mkdir(parents=True); (W / "Films").mkdir(); (W / "Later").mkdir()
    for name, data in files:
        (W / to / name).write_bytes(data)
def run(group, lang, dark, takes, settings, files=(), extra=()):
    reset(files, "Later" if "@wait" in takes[0] else "New")
    out = RAW / group / f"{lang}-{'dark' if dark else 'light'}"
    out.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, TW_SETTINGS=json.dumps(settings)[1:-1])
    args = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File", str(ROOT / "tools/lab/tw-core.ps1"),
            "-Exe", str(BIN / "misterdownloadmanager.exe"), "-Server", str(BIN / "labserver.exe"), "-OutDir", str(out),
            "-Ui", "-Work", "C:\\Demo", "-At", "40,40", "-UrlHost", "downloads.example", "-Port", os.environ.get("TW_PORT", "80"),
            "-Lang", lang, "-Show", ",".join(takes), *extra] + (["-Dark"] if dark else [])
    print("==", group, lang, dark, flush=True)
    r = subprocess.run(args, cwd=ROOT, env=env)
    print("ended", r.returncode, "folder:", sorted(p.name for p in (W / "New").glob("*")), flush=True)
if __name__ == "__main__":
    if "--port" in sys.argv:
        os.environ["TW_PORT"] = sys.argv[sys.argv.index("--port") + 1]
    new, films = "C:\\Torrents\\New", "C:\\Torrents\\Films"
    tab, box = "general=torrent-settings", "watched=torrent-settings:watched"
    keep = {"torrent_watch_dir": new}
    full = {"torrent_watch_dir": new, "torrent_watch_quiet": True, "torrent_watch_later": True,
            "torrent_watch_save": films, "torrent_watch_after": "bin"}
    for lang in ("en", "de", "ar"):
        for dark in (False, True):
            run("full", lang, dark, [tab, box], full)
    for dark in (False, True):
        run("keep", "en", dark, [tab, box], keep)
        run("gone", "en", dark, [box], {**full, "torrent_watch_dir": "C:\\Torrents\\Away"})
    run("empty", "en", False, [tab], {})
    run("zoom150", "de", False, [tab, box], full, extra=("-Zoom", "1.5"))
    bad = [("Holiday film.torrent", b"not a torrent"), ("Lecture 12.torrent", b"d4:info")]
    for lang, dark in (("en", False), ("en", True), ("de", False), ("ar", False)):
        run("message", lang, dark, ["message=@wait"], {**full}, bad)
    movie = (ROOT / "tools/lab/Open Movie Night.torrent").read_bytes()
    run("asks", "en", False, ["asks=@wait"], keep, [("Open Movie Night.torrent", movie)])
    run("added", "en", False, ["added=@main"], {**full, "torrent_watch_after": "rename"}, [("Open Movie Night.torrent", movie)])
    sys.exit(0)
