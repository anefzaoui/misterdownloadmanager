import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { assetApks, assetNames, layoutProblems, makeAssets, sumsName, sumsText, tagVersion } from "./attach-release.mjs";
import { releasePackages, sha256 } from "./release-files.mjs";
import { ABIS } from "./toolchain.mjs";

// The Android files a release attaches from now on: the universal APK (0.6.1's name for it, the
// one the website links) and its sums file. 0.6.0 and 0.6.1 also had an APK per ABI; no longer.
const V062 = ["MisterDownloadManager-0.6.2-android-SHA256SUMS.txt", "MisterDownloadManager-0.6.2-android-universal.apk"];

function tempDir() {
  return fs.mkdtempSync(path.join(os.tmpdir(), "mdm-attach-test-"));
}

/** A signed release folder as sign-release.mjs writes it, with made-up contents. */
function signedRelease(version) {
  const dir = tempDir();
  const names = [
    `MisterDownloadManager-${version}-android-play.aab`,
    `MisterDownloadManager-${version}-android-universal.apk`,
    "release-name.txt",
    "release-notes.txt",
    "SHA256SUMS.txt",
  ];
  for (const n of names) fs.writeFileSync(path.join(dir, n), `contents of ${n}`);
  return dir;
}

test("one APK, the universal one, named as 0.6.1's release named it", () => {
  assert.deepEqual(assetNames("0.6.2"), V062);
  assert.deepEqual(assetApks("0.6.2"), [V062[1]]);
  assert.equal(sumsName("0.6.2"), V062[0]);
});

test("a release build makes the AAB and one APK: universal for every ABI, else named for its one ABI", () => {
  const all = Object.keys(ABIS);
  assert.ok(all.length > 1);
  assert.deepEqual(releasePackages({ versionName: "0.6.2", abis: all, unsigned: false }), [
    { name: "MisterDownloadManager-0.6.2-android-play.aab", kind: "aab", part: "play" },
    { name: "MisterDownloadManager-0.6.2-android-universal.apk", kind: "apk", part: "universal" },
  ]);
  assert.deepEqual(
    releasePackages({ versionName: "0.6.2", abis: ["x86_64"], unsigned: true }).map((p) => p.name),
    ["MisterDownloadManager-0.6.2-android-play-unsigned.aab", "MisterDownloadManager-0.6.2-android-x86_64-unsigned.apk"],
  );
});

test("the sums file: sorted `<sha256>  <name>` lines, LF", () => {
  assert.equal(sumsText({ "b.apk": "2".repeat(64), "a.apk": "1".repeat(64) }), `${"1".repeat(64)}  a.apk\n${"2".repeat(64)}  b.apk\n`);
});

test("only a release's tag names a version", () => {
  assert.equal(tagVersion("v0.6.1"), "0.6.1");
  for (const t of ["0.6.1", "v0.6.1-pre.1", "v0.6", "refs/tags/v0.6.1", "", null, undefined]) assert.equal(tagVersion(t), null, String(t));
});

test("a signed release makes the release's files, and only those", () => {
  const signed = signedRelease("0.7.0");
  const out = path.join(tempDir(), "assets");
  try {
    assert.equal(makeAssets(signed, out), "0.7.0");
    assert.deepEqual(fs.readdirSync(out).sort(), assetNames("0.7.0"));
    assert.deepEqual(layoutProblems(out, "0.7.0"), []);
    const sums = fs.readFileSync(path.join(out, sumsName("0.7.0")), "utf8");
    assert.equal(sums, `${sha256(path.join(out, "MisterDownloadManager-0.7.0-android-universal.apk"))}  MisterDownloadManager-0.7.0-android-universal.apk\n`);
    // Another version's names, a changed APK, a missing file, a file too many (an APK per ABI,
    // as 0.6.1 had, or the AAB): each refused.
    assert.notDeepEqual(layoutProblems(out, "0.7.1"), []);
    const apk = path.join(out, "MisterDownloadManager-0.7.0-android-universal.apk");
    fs.appendFileSync(apk, "!");
    assert.match(layoutProblems(out, "0.7.0").join(), /doesn't list the APK's SHA-256/);
    fs.rmSync(apk);
    assert.match(layoutProblems(out, "0.7.0").join(), /the release's files are/);
    fs.writeFileSync(apk, "x");
    const perAbi = path.join(out, "MisterDownloadManager-0.7.0-android-arm64-v8a.apk");
    fs.writeFileSync(perAbi, "x");
    assert.match(layoutProblems(out, "0.7.0").join(), /the release's files are/);
    fs.rmSync(perAbi);
    fs.writeFileSync(path.join(out, "MisterDownloadManager-0.7.0-android-play.aab"), "x");
    assert.match(layoutProblems(out, "0.7.0").join(), /the release's files are/);
    // Never into a folder that holds something.
    assert.throws(() => makeAssets(signed, out), /isn't empty/);
  } finally {
    fs.rmSync(signed, { recursive: true, force: true });
    fs.rmSync(path.dirname(out), { recursive: true, force: true });
  }
});
