// What the add-on in a phone's browser gives MDM's Android app (#2743), made by the add-on's own
// code (extension/phone.js) without a browser: for the emulators' tests (tools/android/smoke.sh,
// tools/shots/android.sh). Prints the address, `mdm-addon://handoff/<sealed>`.
//
//   node tools/extension/phone-link.mjs hello <MDM's code> <the browser's name> <its key, hex>
//   node tools/extension/phone-link.mjs items <its key, hex> <the items, JSON>
//
// The keys are the tests' own, made up for an app that is cleared afterwards.
import { readFileSync } from "node:fs";
import vm from "node:vm";

const code = readFileSync(new URL("../../extension/phone.js", import.meta.url), "utf8");
const phone = vm.runInContext(`${code}\nmdmPhone`, vm.createContext({ TextEncoder, crypto: globalThis.crypto, btoa, atob }));

const [what, ...args] = process.argv.slice(2);
const at = Date.now();
let sealed;
if (what === "hello" && args.length === 3) {
  const [typed, app, key] = args;
  const first = await phone.codeKey(typed);
  if (!first) throw new Error("not a code of MDM's");
  sealed = await phone.seal(first, JSON.stringify({ v: 1, at, app, key: Buffer.from(key, "hex").toString("base64url") }));
} else if (what === "items" && args.length === 2) {
  sealed = await phone.seal(Buffer.from(args[0], "hex"), JSON.stringify({ v: 1, at, items: JSON.parse(args[1]) }));
} else {
  console.error("usage: phone-link.mjs hello <code> <name> <key> | items <key> <json>");
  process.exit(2);
}
console.log(`mdm-addon://handoff/${sealed}`);
