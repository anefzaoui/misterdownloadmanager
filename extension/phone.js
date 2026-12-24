// Mister Download Manager's add-on in a phone's browser (Firefox for Android, Quetta), #2743:
// background.js uses it in place of the native host, which no phone has. A download goes to MDM's
// Android app in a link that names the app, so Android gives it to no other:
//
//   intent://handoff/<sealed>#Intent;scheme=mdm-addon;action=...VIEW;package=<MDM>;end
//
// What it says is sealed (AES-256-GCM) with a key only this browser and MDM have, made when the
// person gives the add-on the code MDM shows (`connect`). So a web page can't make MDM take
// anything, and neither the browser, another add-on nor another app reads the cookies it carries.
// crates/remote/src/addon.rs is the other half (testdata/addon.json holds both to the same).
//
// A page of the add-on's own (phone.html) lists what is about to go, opens the link, and stays
// until MDM is in front; MDM then asks about each download itself. Nothing says that MDM got it,
// so what was sent stays listed for a while, to send again or to download in the browser; and no
// download is taken from the browser before the person says that MDM showed it is connected.
//
// Loaded before background.js (its `ext` and helpers are used only when called).
"use strict";

const mdmPhone = (() => {
  const APP = "com.misterdownloadmanager.android";
  const ABOUT = "mdm-addon/1";
  const LETTERS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
  // Firefox cuts an address at 25,000 characters (its MAX_URI_LENGTH): the whole link stays below.
  const LINK_MAX = 24000;
  // MDM takes no more from one link (crates/app/src/addon.rs MAX_ITEMS).
  const ITEMS_MAX = 20;
  // Firefox passes over a second link to the same app within two seconds.
  const APART_MS = 2300;
  // How long what was sent stays listed, how much of it, and how long a download given back to
  // the browser isn't taken again.
  const SENT_MS = 3600000;
  const SENT_MAX = 10;
  const KEPT_MS = 120000;
  const PAGE = "phone.html";
  const text = new TextEncoder();

  // ---- the code and the seal ----------------------------------------------------------------

  const digest = async (...parts) => {
    const all = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      all.set(p, at);
      at += p.length;
    }
    return new Uint8Array(await crypto.subtle.digest("SHA-256", all));
  };

  const base64 = (bytes) => {
    let s = "";
    for (const b of bytes) s += String.fromCharCode(b);
    return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  };
  const unbase64 = (s) => Uint8Array.from(atob(s.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

  // The key a typed or pasted code makes, or null when it isn't one (a letter wrong, some
  // missing). Small letters, spaces and dashes don't matter, nor O for 0, I and L for 1.
  async function codeKey(code) {
    const typed = String(code).toUpperCase().replace(/[^0-9A-Z]/g, "").replace(/O/g, "0").replace(/[IL]/g, "1");
    if (typed.length !== 28) return null;
    const bytes = new Uint8Array(18);
    for (let i = 0; i < 28; i++) {
      const v = LETTERS.indexOf(typed[i]);
      if (v < 0) return null;
      for (let b = 0; b < 5; b++) if (v & (16 >> b)) bytes[(i * 5 + b) >> 3] |= 128 >> ((i * 5 + b) & 7);
    }
    const seed = bytes.slice(0, 16);
    const check = await digest(text.encode("mdm-addon check 1\0"), seed);
    // Its last 12 bits (the 28 letters end in the middle of a byte).
    if (check[0] !== bytes[16] || (check[1] & 0xf0) !== (bytes[17] & 0xf0)) return null;
    return digest(text.encode("mdm-addon code 1\0"), seed);
  }

  async function seal(key, said, nonce = crypto.getRandomValues(new Uint8Array(12))) {
    const k = await crypto.subtle.importKey("raw", key, "AES-GCM", false, ["encrypt"]);
    const box = await crypto.subtle.encrypt({ name: "AES-GCM", iv: nonce, additionalData: text.encode(ABOUT) }, k, text.encode(said));
    const all = new Uint8Array(13 + box.byteLength);
    all[0] = 1;
    all.set(nonce, 1);
    all.set(new Uint8Array(box), 13);
    return base64(all);
  }

  const link = (sealed) => `intent://handoff/${sealed}#Intent;scheme=mdm-addon;action=android.intent.action.VIEW;package=${APP};end`;

  // How long the link that says `letter` is (sealed: 29 bytes more, then four letters for three
  // bytes).
  const linkSize = (letter) => link("").length + Math.ceil(((text.encode(JSON.stringify(letter)).length + 29) * 4) / 3);

  // ---- what is kept --------------------------------------------------------------------------

  // The key this browser seals with ({key, at, sure}): `sure` once the person said that MDM shows
  // this browser as connected. The browser says only that its page was left, which the phone's Home
  // button does too, and MDM refuses a code that ran out.
  async function given() {
    const { phone } = await ext.storage.local.get({ phone: null });
    return phone && phone.key ? phone : null;
  }
  async function pair() {
    const phone = await given();
    return phone && phone.sure ? phone : null;
  }

  // What is kept on the disk of the downloads taken from the browser, so they can be sent again or
  // downloaded here after Android ended the browser: addresses and names, never cookies.
  const onDisk = (out) =>
    out
      .filter((o) => o.kind === "file" || o.kind === "video")
      .map(({ id, at, state, kind, item: { url, src, direct, filename, title } }) => ({ id, at, state, kind, item: { url, src, direct, filename, title } }));

  // The list as the disk has it, in a browser started again: the cookies are asked for anew.
  async function fromDisk(now) {
    const { phoneList } = await ext.storage.local.get({ phoneList: [] });
    const out = [];
    for (const o of phoneList) {
      if (now - o.at >= SENT_MS) continue;
      const cookies = await cookieHeader(o.item.src || o.item.url, { incognito: false }).catch(() => "");
      const small = fitted({ kind: o.kind, ...o.item, userAgent: navigator.userAgent, ...(cookies ? { cookies } : {}) });
      if (small) out.push({ ...o, item: small.it, left: 0 });
    }
    return out;
  }

  // What goes to MDM and what went: [{id, at, state: "waiting" | "sent", kind, item, …}], and the
  // addresses given back to the browser. In the session's storage: memory only (cookies are in
  // it), kept while the browser stops and starts this script; `onDisk` is what outlives that.
  let line = Promise.resolve();
  // One change at a time: several downloads can come together.
  function change(f) {
    const next = line.then(async () => {
      const now = Date.now();
      const kept = await ext.storage.session.get({ phoneOut: null, phoneKept: [], phoneSentAt: 0, phoneTab: null, phoneTry: null });
      const box = {
        out: (kept.phoneOut || (await fromDisk(now))).filter((o) => now - o.at < SENT_MS),
        kept: kept.phoneKept.filter((k) => now - k.at < KEPT_MS),
        sentAt: kept.phoneSentAt,
        tab: kept.phoneTab,
        tried: kept.phoneTry,
      };
      const r = await f(box);
      const sent = box.out.filter((o) => o.state === "sent");
      const old = new Set(sent.slice(0, Math.max(0, sent.length - SENT_MAX)));
      const out = box.out.filter((o) => !old.has(o));
      await ext.storage.session.set({ phoneOut: out, phoneKept: box.kept, phoneSentAt: box.sentAt, phoneTab: box.tab, phoneTry: box.tried });
      const { phoneList } = await ext.storage.local.get({ phoneList: [] });
      const list = onDisk(out);
      if (JSON.stringify(list) !== JSON.stringify(phoneList)) await ext.storage.local.set({ phoneList: list });
      return r;
    });
    line = next.catch(() => {});
    return next;
  }

  const newId = () => base64(crypto.getRandomValues(new Uint8Array(9)));

  // ---- a download for MDM -------------------------------------------------------------------

  // The native message `m` as it goes to the phone's MDM: only the fields it reads there.
  function item(kind, m) {
    const some = (o) => Object.fromEntries(Object.entries(o).filter(([, v]) => v !== undefined && v !== null && v !== "" && v !== false && !(Array.isArray(v) && !v.length)));
    const common = { kind, cookies: m.cookies, cookieJar: m.cookieJar, userAgent: navigator.userAgent };
    if (kind === "links") return some({ ...common, links: m.links, pageImages: m.pageImages, referrer: m.referrer });
    if (kind === "video") {
      // A stream with the Referer and Origin its player sent, else from its page.
      const sent = (m.src && m.fetchedWith) || {};
      return some({ ...common, url: m.url, src: m.src, direct: m.direct, title: m.title, mime: m.mime, referrer: m.src ? sent.referer || m.url : m.referrer, origin: sent.origin });
    }
    return some({ ...common, url: m.url, finalUrl: m.finalUrl, referrer: m.referrer, pageUrl: m.pageUrl, filename: m.filename, nameGuessed: m.nameGuessed, title: m.title, size: m.size > 0 ? m.size : 0 || undefined, mime: m.mime });
  }

  const letterOf = (items) => ({ v: 1, at: Date.now(), items });
  const fits = (items) => linkSize(letterOf(items)) <= LINK_MAX;

  // `it` made small enough for a link, or null. Its cookies' domains go first (the header with
  // them stays), then the links at the end (`left` says how many).
  function fitted(it) {
    if (fits([it])) return { it, left: 0 };
    const { cookieJar, ...less } = it;
    if (cookieJar && it.cookies && fits([less])) return { it: less, left: 0 };
    if (it.kind !== "links") return null;
    const { pageImages, ...list } = less;
    const cut = (n) => {
      const links = list.links.slice(0, n);
      const pictures = (pageImages || []).filter((i) => links.includes(i));
      return { ...list, links, ...(pictures.length ? { pageImages: pictures } : {}) };
    };
    // The most that fit.
    let [low, high] = [0, list.links.length];
    while (low < high) {
      const mid = Math.ceil((low + high) / 2);
      if (fits([cut(mid)])) low = mid;
      else high = mid - 1;
    }
    return low ? { it: cut(low), left: list.links.length - low } : null;
  }

  const hostName = (u) => {
    try {
      return new URL(u).hostname;
    } catch {
      return "";
    }
  };

  // What the page shows of it: a name, where it is from, whether cookies go along.
  function shown(o) {
    const it = o.item || {};
    const last = String(it.url || "").split(/[?#]/)[0].split("/").pop() || "";
    let name = it.filename || (o.kind === "video" ? it.title : "") || last || it.title || "";
    try {
      if (name === last) name = decodeURIComponent(last);
    } catch {
      // As the address has it.
    }
    return {
      id: o.id,
      state: o.state,
      kind: o.kind,
      name,
      site: hostName(o.kind === "links" ? it.referrer : it.src || it.url),
      cookies: Boolean(it.cookies || it.cookieJar),
      count: (it.links || []).length,
      left: o.left || 0,
    };
  }

  // The page that sends what waits: one tab, the one there if it is still open.
  let opening = Promise.resolve();
  const openPage = () => (opening = opening.then(frontPage, frontPage));
  async function frontPage() {
    const { phoneTab } = await ext.storage.session.get({ phoneTab: null });
    if (phoneTab !== null) {
      try {
        await ext.tabs.get(phoneTab);
        await ext.tabs.update(phoneTab, { active: true });
        ext.runtime.sendMessage({ type: "phone-more" }).catch(() => {});
        return;
      } catch {
        // Closed: a new one.
      }
    }
    await newPage();
  }
  // A new tab each time it is asked again: Firefox opens no app from a tab where the person said
  // no a moment ago.
  async function newPage() {
    const tab = await ext.tabs.create({ url: ext.runtime.getURL(`${PAGE}?send`), active: true });
    await change((box) => (box.tab = tab && Number.isInteger(tab.id) ? tab.id : null));
  }

  // A download (`kind`, `m`: background.js `download`) for the phone's MDM; {ok} once it is on its
  // way, {ok: false, why} when the browser keeps it.
  async function send(kind, m) {
    if (!(await pair())) return { ok: false, why: "phone-connect" };
    // The page can't be a private tab's, and a private window's cookies stay in it.
    if (m.private) return { ok: false, why: "phone-private" };
    // A form's answer: the browser couldn't take it back, and MDM can't ask for it twice.
    if (m.post) return { ok: false, why: "phone-form" };
    const small = fitted(item(kind, m));
    if (!small) return { ok: false, why: "too-large" };
    await change((box) => {
      // The same one tapped twice.
      const same = JSON.stringify(small.it);
      if (box.out.some((o) => o.state === "waiting" && JSON.stringify(o.item) === same)) return;
      box.out.push({ id: newId(), at: Date.now(), state: "waiting", kind, item: small.it, left: small.left });
    });
    await openPage();
    return { ok: true, left: small.left };
  }

  // Whether a download the browser is about to start can go to MDM at all (background.js
  // `candidate`): not before MDM is connected, not from a private tab, not one given back.
  async function takes(item, urls) {
    if (item.incognito || !(await pair())) return false;
    const { phoneKept } = await ext.storage.session.get({ phoneKept: [] });
    return !phoneKept.some((k) => Date.now() - k.at < KEPT_MS && urls.includes(k.url));
  }

  // The link for what waits, as much as one holds: {link, ids, wait} or {ids: []}.
  async function nextLink() {
    const paired = await pair();
    return change(async (box) => {
      const waiting = box.out.filter((o) => o.state === "waiting");
      if (!waiting.length) return { ids: [] };
      const wait = Math.max(0, box.sentAt + APART_MS - Date.now());
      let sealed;
      let going = [waiting[0]];
      if (waiting[0].kind === "hello") {
        const hello = waiting[0];
        sealed = await seal(unbase64(hello.codeKey), JSON.stringify({ v: 1, at: Date.now(), app: hello.app, key: hello.key }));
      } else if (!paired) {
        return { ids: [], why: "phone-connect" };
      } else {
        for (const o of waiting.slice(1, ITEMS_MAX)) {
          if (o.kind === "hello" || !fits([...going, o].map((x) => x.item))) break;
          going.push(o);
        }
        sealed = await seal(unbase64(paired.key), JSON.stringify(letterOf(going.map((o) => o.item))));
      }
      box.sentAt = Date.now() + wait;
      return { link: link(sealed), ids: going.map((o) => o.id), wait };
    });
  }

  // MDM came in front of the page (`tabId`) after it opened the link for `ids`: they are sent.
  // Another tab in front means the person looked elsewhere: they wait on. After a code the page
  // stays: it asks whether MDM said that it is connected.
  async function left(ids, tabId) {
    const tab = await ext.tabs.get(tabId).catch(() => null);
    if (tab && tab.active === false) return { ok: false };
    let asked = false;
    const more = await change(async (box) => {
      for (const o of box.out) {
        if (!ids.includes(o.id) || o.state === "sent") continue;
        o.state = "sent";
        o.at = Date.now();
        if (o.kind === "hello") {
          await ext.storage.local.set({ phone: { key: o.key, at: o.at, sure: false } });
          asked = true;
        }
      }
      box.out = box.out.filter((o) => !(o.kind === "hello" && o.state === "sent"));
      return box.out.some((o) => o.state === "waiting");
    });
    if (!more && !asked) await ext.tabs.remove(tabId).catch(() => {});
    return { ok: true, more };
  }

  // From the page of tab `tabId` (undefined: the browser's menu); the new page takes its place.
  async function connect(code, app, tabId) {
    const key = await codeKey(code);
    if (!key) return { ok: false, why: "code" };
    await change((box) => {
      // The same code again (MDM wasn't opened the first time, say): the same key, so whichever of
      // the two reaches MDM connects this browser.
      const from = base64(key);
      if (!box.tried || box.tried.codeKey !== from) box.tried = { codeKey: from, key: base64(crypto.getRandomValues(new Uint8Array(32))) };
      box.out = box.out.filter((o) => o.kind !== "hello");
      box.out.unshift({
        id: newId(),
        at: Date.now(),
        state: "waiting",
        kind: "hello",
        app,
        ...box.tried,
      });
    });
    await newPage();
    if (Number.isInteger(tabId)) await ext.tabs.remove(tabId).catch(() => {});
    return { ok: true };
  }

  // The person says MDM shows this browser as connected: downloads go there from now on.
  async function confirm() {
    const phone = await given();
    if (!phone) return { ok: false };
    await ext.storage.local.set({ phone: { ...phone, sure: true } });
    await change((box) => (box.tried = null));
    return { ok: true };
  }

  // Given back to the browser: a file is downloaded by it, a magnet or FTP link goes to whatever
  // opens it there, the rest is only forgotten.
  async function keep(id) {
    const o = await change((box) => {
      const at = box.out.findIndex((x) => x.id === id);
      if (at < 0) return null;
      const [gone] = box.out.splice(at, 1);
      for (const url of [gone.item && gone.item.url, gone.item && gone.item.finalUrl]) if (url) box.kept.push({ url, at: Date.now() });
      return gone;
    });
    if (!o) return { ok: false };
    const url = o.kind === "file" ? o.item.url : "";
    if (!url) return { ok: true };
    if (!/^https?:/i.test(url)) {
      if (await ext.tabs.create({ url }).catch(() => null)) return { ok: true };
      // The browser doesn't open it: still listed.
      await change((box) => void box.out.push(o));
      return { ok: false };
    }
    const from = o.item.referrer;
    try {
      // Chromium lets no add-on name the Referer, and refuses the call: then without it.
      const plain = () => ext.downloads.download({ url });
      await (from ? ext.downloads.download({ url, headers: [{ name: "Referer", value: from }] }).catch(plain) : plain());
    } catch {
      await ext.tabs.create({ url }).catch(() => {});
    }
    return { ok: true };
  }

  // Sent again (MDM was closed before the answer, say), from a new page.
  async function again(id, tabId) {
    const found = await change((box) => {
      const o = id ? box.out.find((x) => x.id === id) : box.out.find((x) => x.state === "waiting");
      if (!o) return false;
      o.state = "waiting";
      o.at = Date.now();
      return true;
    });
    if (!found) return { ok: false };
    await newPage();
    if (Number.isInteger(tabId)) await ext.tabs.remove(tabId).catch(() => {});
    return { ok: true };
  }

  async function state() {
    const { paused } = await ext.storage.local.get({ paused: false });
    const out = await change((box) => box.out);
    const phone = await given();
    return { connected: Boolean(phone && phone.sure), asked: Boolean(phone && !phone.sure), paused: Boolean(paused), out: out.map(shown) };
  }

  // The page's messages (phone-page.js); `sender` is always a page of the add-on's own.
  async function message(m, sender) {
    const tabId = sender && sender.tab && sender.tab.id;
    if (m.type === "phone-state") return state();
    if (m.type === "phone-connect" && typeof m.code === "string") return connect(m.code, await appName(), tabId);
    if (m.type === "phone-confirm") return confirm();
    if (m.type === "phone-disconnect") {
      await ext.storage.local.remove("phone");
      await change((box) => {
        box.out = [];
        box.tried = null;
      });
      return { ok: true };
    }
    if (m.type === "phone-link") return nextLink();
    if (m.type === "phone-left" && Array.isArray(m.ids) && Number.isInteger(tabId)) return left(m.ids, tabId);
    if (m.type === "phone-again") return again(typeof m.id === "string" ? m.id : "", m.here ? tabId : null);
    if (m.type === "phone-keep" && typeof m.id === "string") return keep(m.id);
    if (m.type === "phone-links" && Number.isInteger(m.tab)) return pageLinksOf(m.tab);
    return { ok: false };
  }

  // This browser's name, as MDM lists it.
  async function appName() {
    const own = await APP_NAME;
    if (own) return own;
    const known = BRANDS.find((b) => !/^(Chromium|Not.*Brand)$/i.test(b));
    return known || "Chromium";
  }

  // The links and pictures of tab `id` for Link grabber: a phone has no right-click menu.
  async function pageLinksOf(id) {
    const tab = await ext.tabs.get(id).catch(() => null);
    if (!tab) return { ok: false, why: "gone" };
    return menuClicked({ menuItemId: "mdm-all", pageUrl: tab.url, frameId: 0 }, tab);
  }

  return {
    // The list's old entries dropped as the browser starts (background.js).
    tidy: () => change(() => {}),
    // A phone's browser says Android in its User-Agent, desktop pages asked for or not (that
    // changes a tab's, not the browser's own).
    here: /\bAndroid\b/.test((globalThis.navigator && navigator.userAgent) || ""),
    PAGE,
    send,
    takes,
    message,
    // For the tests.
    codeKey,
    seal,
    link,
    linkSize,
  };
})();
