#!/usr/bin/env python3
"""The parts of the Android updater's test (tools/android/smoke.sh, tools/shots/android.sh) that
aren't adb: another version of a debug APK, a release feed for it, a server on 127.0.0.1, and the
look for the updater in the Google Play edition.

    update_lab.py make <full debug.apk> <folder> <site>
                                                     older.apk, and two feeds with their files at
                                                     the address <site>/:
                                                     newer/ (the same key) and stranger/ (another)
    update_lab.py serve <folder> <port> [<bytes/s>]  the folder, on 127.0.0.1
    update_lab.py no-updater <full.apk> <play.apk>   exit 1 if the Play edition holds any of it
    update_lab.py no-page-video <full.apk> <play.apk>  the same for the browser's look for a page's videos

`make` signs with two throwaway keys made there and then; no key of the project's is used or
needed. A version is changed in the APK's own manifest (its code, and its name's first digit), so
the "newer" build is the same program. Needs the JDK's keytool and the Android SDK's build tools
(ANDROID_HOME).
"""

import hashlib
import http.server
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import zipfile
from pathlib import Path

CODE, NAME = 0x0101021B, 0x0101021C  # android:versionCode, android:versionName
PASS = "throwaway"


def chunks(data: bytes, start: int, end: int):
    while start < end:
        kind, _header, size = struct.unpack_from("<HHI", data, start)
        if size < 8:
            raise ValueError("a broken chunk")
        yield kind, start
        start += size


def pool_string(data: bytes, pool: int, index: int):
    """Where string `index` of the pool at `pool` is: its first byte, its length, its encoding."""
    flags, strings_at = struct.unpack_from("<II", data, pool + 16)
    at = pool + strings_at + struct.unpack_from("<I", data, pool + 28 + 4 * index)[0]
    if flags & 0x100:  # UTF-8: its length in characters, then in bytes
        at += 2 if data[at] & 0x80 else 1
        long = data[at] & 0x80
        size = ((data[at] & 0x7F) << 8 | data[at + 1]) if long else data[at]
        return at + (2 if long else 1), size, "utf-8"
    size = struct.unpack_from("<H", data, at)[0]
    return at + 2, size * 2, "utf-16-le"


def version(manifest: bytes, change=None):
    """The (code, name) of a binary AndroidManifest.xml; `change` gives new ones, its name as
    long as the old one. Returns them and the manifest."""
    data = bytearray(manifest)
    pool, ids = None, []
    for kind, at in chunks(data, 8, len(data)):
        if kind == 0x0001 and pool is None:
            pool = at
        elif kind == 0x0180:
            size = struct.unpack_from("<I", data, at + 4)[0]
            ids = struct.unpack_from(f"<{(size - 8) // 4}I", data, at + 8)
        elif kind == 0x0102:  # the first element: <manifest>
            start, size, count = struct.unpack_from("<HHH", data, at + 24)
            code_at = name_at = None
            for n in range(count):
                attr = at + 16 + start + n * size
                name = struct.unpack_from("<I", data, attr + 4)[0]
                found = ids[name] if name < len(ids) else 0
                if found == CODE:
                    code_at = attr + 16
                elif found == NAME:
                    name_at = pool_string(data, pool, struct.unpack_from("<I", data, attr + 16)[0])
            if code_at is None or name_at is None:
                raise ValueError("no versionCode or versionName in the manifest")
            at, length, coding = name_at
            old = struct.unpack_from("<I", data, code_at)[0], data[at : at + length].decode(coding)
            if change is None:
                return old, bytes(data)
            code, name = change(*old)
            new = name.encode(coding)
            if len(new) != length:
                raise ValueError(f"{name!r} isn't as long as {old[1]!r}")
            struct.pack_into("<I", data, code_at, code)
            data[at : at + length] = new
            return (code, name), bytes(data)
    raise ValueError("no element in the manifest")


def tool(name: str) -> str:
    home = os.environ.get("ANDROID_HOME") or os.environ.get("ANDROID_SDK_ROOT")
    if not home:
        sys.exit("ANDROID_HOME isn't set: the Android SDK's build tools are needed")
    versions = [d for d in (Path(home) / "build-tools").iterdir() if re.fullmatch(r"[\d.]+", d.name)]
    best = max(versions, key=lambda d: [int(n) for n in d.name.split(".")])
    # On Windows: zipalign.exe, apksigner.bat.
    return next((str(f) for f in (best / name, best / f"{name}.exe", best / f"{name}.bat") if f.is_file()), name)


def run(*command: str) -> None:
    done = subprocess.run(command, capture_output=True, text=True)
    if done.returncode:
        sys.exit(f"{Path(command[0]).name} failed:\n{done.stdout}{done.stderr}")


def key(folder: Path, name: str) -> Path:
    store = folder / f"{name}.jks"
    run("keytool", "-genkeypair", "-keystore", str(store), "-storepass", PASS, "-keypass", PASS,
        "-alias", "test", "-keyalg", "RSA", "-keysize", "2048", "-validity", "30",
        "-dname", f"CN=MDM update test {name}")
    return store


def build(source: Path, out: Path, store: Path, change=None):
    """`source` as `out`, its version changed, signed with `store`."""
    loose = out.with_suffix(".loose")
    with zipfile.ZipFile(source) as old, zipfile.ZipFile(loose, "w") as new:
        for entry in old.infolist():
            data = old.read(entry)
            if entry.filename == "AndroidManifest.xml":
                now, data = version(data, change)
            if re.fullmatch(r"META-INF/.*\.(SF|RSA|DSA|EC|MF)", entry.filename):
                continue
            new.writestr(entry, data, compress_type=entry.compress_type, compresslevel=1)
    run(tool("zipalign"), "-f", "-P", "16", "4", str(loose), str(out))
    loose.unlink()
    run(tool("apksigner"), "sign", "--ks", str(store), "--ks-pass", f"pass:{PASS}", str(out))
    return now


def make(apk: Path, folder: Path, site: str) -> None:
    folder.mkdir(parents=True, exist_ok=True)
    ours, theirs = key(folder, "ours"), key(folder, "theirs")
    code, name = build(apk, folder / "older.apk", ours)
    print(f"older.apk: {name} ({code})")

    def next_one(code: int, name: str):
        return code + 1, f"9{name[1:]}"

    for feed, store in (("newer", ours), ("stranger", theirs)):
        at = folder / feed
        at.mkdir(exist_ok=True)
        code, name = build(apk, at / "new.apk", store, next_one)
        file = f"MisterDownloadManager-{name}-android-universal.apk"
        sums = f"MisterDownloadManager-{name}-android-SHA256SUMS.txt"
        shutil.move(at / "new.apk", at / file)
        digest = hashlib.sha256((at / file).read_bytes()).hexdigest()
        (at / sums).write_text(f"{digest}  {file}\n", newline="\n")
        release = {
            "tag_name": f"v{name}",
            "published_at": "2026-12-30T00:00:00Z",
            "body": "",
            "html_url": "https://github.com/anefzaoui/misterdownloadmanager/releases",
            "assets": [{"name": f, "browser_download_url": f"{site}/{feed}/{f}"} for f in (file, sums)],
        }
        (at / "latest.json").write_text(json.dumps(release))
        (folder / "version").write_text(f"{code} {name}\n")
        print(f"{feed}: {name} ({code})")


def serve(folder: Path, port: int, rate: int) -> None:
    class Files(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a):
            super().__init__(*a, directory=str(folder))

        def copyfile(self, source, outputfile):
            piece = max(rate // 10, 1) if rate else 1 << 20
            while data := source.read(piece):
                outputfile.write(data)
                if rate:
                    time.sleep(0.1)

    http.server.ThreadingHTTPServer(("127.0.0.1", port), Files).serve_forever()


# What the full edition's updater leaves in an APK, by where it is.
MARKS = {
    "the manifest": ["REQUEST_INSTALL_PACKAGES", "UpdateReceiver", "com.misterdownloadmanager.android.EDITION"],
    "the code": ["Lcom/misterdownloadmanager/android/SelfUpdate;", "Lcom/misterdownloadmanager/android/UpdateReceiver;",
                 "android/content/pm/PackageInstaller", "MANAGE_UNKNOWN_APP_SOURCES", "updateInstall"],
    "libmdm.so": ["-android-universal.apk", "updateInstall", "Update from GitHub?"],
}

# What its browser's look for a page's videos leaves (PageVideos.kt, pagevideo.rs, their texts).
PAGE_VIDEO = {
    "the code": ["Lcom/misterdownloadmanager/android/PageVideoNative;", "mdmPageVideos"],
    "libmdm.so": ["android_PageVideoNative_find", "Looking at this page's videos", "Protected by DRM: only its own site"],
}


def marks_in(apk: Path, marks: dict) -> dict:
    parts = {"the manifest": b"", "the code": b"", "libmdm.so": b""}
    with zipfile.ZipFile(apk) as z:
        for n in z.namelist():
            if n == "AndroidManifest.xml":
                parts["the manifest"] += z.read(n)
            elif re.fullmatch(r"classes\d*\.dex", n):
                parts["the code"] += z.read(n)
            elif n.endswith("/libmdm.so"):
                parts["libmdm.so"] += z.read(n)
    return {
        where: [m for m in marks if m.encode() in parts[where] or m.encode("utf-16-le") in parts[where]]
        for where, marks in marks.items()
    }


def none_in_play(what: str, marks: dict, full: Path, play: Path) -> int:
    has, bad = marks_in(full, marks), marks_in(play, marks)
    # The full edition has every one: a mark that changed its name would find nothing anywhere.
    lost = [f"{m} ({where})" for where, all_of in marks.items() for m in all_of if m not in has[where]]
    found = [f"{m} ({where})" for where, some in bad.items() for m in some]
    if lost:
        print(f"the full edition lacks what this looks for: {', '.join(lost)}")
    if found:
        print(f"the Google Play edition holds {what}: {', '.join(found)}")
    if not lost and not found:
        print(f"the Google Play edition is free of {what}: none of {sum(map(len, marks.values()))} marks the full one has")
    return 1 if lost or found else 0


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["make", apk, folder, site]:
            make(Path(apk), Path(folder), site)
        case ["serve", folder, port, *rate]:
            serve(Path(folder), int(port), int(rate[0]) if rate else 0)
        case ["no-updater", full, play]:
            sys.exit(none_in_play("the updater", MARKS, Path(full), Path(play)))
        case ["no-page-video", full, play]:
            sys.exit(none_in_play("the look for a page's videos", PAGE_VIDEO, Path(full), Path(play)))
        case _:
            sys.exit(__doc__)
