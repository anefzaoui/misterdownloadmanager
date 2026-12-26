// The add-on's page in a phone's browser (phone.html, #2743; phone.js does the work). Opened by
// phone.js as a tab (`?send`), it lists what is going to MDM and opens the link that hands it
// over; from the add-on's entry in the browser's menu, it also has the page's videos and links,
// what was sent, and the connection to the app.
"use strict";

const ext = globalThis.browser ?? globalThis.chrome;
const t = (key, ...subs) => ext.i18n.getMessage(key, subs.map(String)) || key;
const $ = (id) => document.getElementById(id);
const ask = (m) => ext.runtime.sendMessage(m).catch(() => ({ ok: false }));
const sending = new URLSearchParams(location.search).has("send");
// Firefox opens no app from a tab where the person just said no: a new tab asks again.
const firefox = Boolean(ext.runtime.getBrowserInfo);
// Several downloads started together go in one link.
const TOGETHER_MS = 400;
// The browser may ask for this long about opening MDM, which takes nothing older (addon.rs FRESH).
const ASKING_MS = 600000;

document.documentElement.lang = ext.i18n.getUILanguage();
document.documentElement.dir = t("@@bidi_dir") === "rtl" ? "rtl" : "ltr";
for (const el of document.querySelectorAll("[data-i18n]")) el.textContent = t(el.dataset.i18n);
for (const el of document.querySelectorAll("[data-i18n-placeholder]")) el.placeholder = t(el.dataset.i18nPlaceholder);
for (const el of document.querySelectorAll("[data-i18n-label]")) el.setAttribute("aria-label", t(el.dataset.i18nLabel));
$("help").href = "https://misterdownloadmanager.com/help/browser-help.html#phone";

function say(text) {
  $("said").textContent = text;
  $("said").hidden = !text;
}

const whyNot = (why) => t(why === "too-large" ? "phone_too_large" : why === "no-links" ? "phone_no_links" : "phone_failed");

// ---- the lists -------------------------------------------------------------------------------

function button(text, act, cls = "btn") {
  const b = document.createElement("button");
  b.type = "button";
  b.className = cls;
  b.textContent = text;
  b.addEventListener("click", async () => {
    b.disabled = true;
    await act();
    b.disabled = false;
  });
  return b;
}

// One thing: its name (whatever a site called it: text only), what is known of it, its buttons.
function row(name, about, buttons) {
  const li = document.createElement("li");
  const what = document.createElement("div");
  what.className = "what";
  const file = document.createElement("span");
  file.className = "file";
  file.dir = "auto";
  file.textContent = name;
  const more = document.createElement("span");
  more.className = "about";
  more.textContent = about.filter(Boolean).join(" · ");
  what.append(file, more);
  const btns = document.createElement("div");
  btns.className = "btns";
  btns.append(...buttons);
  li.append(what, btns);
  return li;
}

function nameOf(o) {
  if (o.kind === "hello") return t("phone_hello");
  if (o.kind === "links") return t("phone_links", o.count);
  return o.name || o.site;
}
const aboutOf = (o) => [o.site, o.left ? t("phone_left_out", o.left) : "", o.cookies ? t("phone_cookies") : ""];

function showList(out) {
  const waiting = out.filter((o) => o.state === "waiting");
  const sent = out.filter((o) => o.state === "sent").reverse();
  $("going").hidden = !waiting.length;
  $("going-list").replaceChildren(
    ...waiting.map((o) => row(nameOf(o), aboutOf(o), [button(t(o.kind === "file" ? "phone_keep" : "phone_drop"), () => keep(o.id))])),
  );
  $("sent").hidden = !sent.length;
  $("sent-list").replaceChildren(
    ...sent.map((o) =>
      row(nameOf(o), aboutOf(o), [
        button(t("phone_again"), async () => {
          await ask({ type: "phone-again", id: o.id, here: sending });
          done();
        }),
        ...(o.kind === "file" ? [button(t("phone_here"), () => keep(o.id))] : []),
      ]),
    ),
  );
  $("none").hidden = !sending || waiting.length > 0;
  return waiting;
}

async function keep(id) {
  const r = await ask({ type: "phone-keep", id });
  say(r.ok ? "" : t("phone_failed"));
  await show();
}

async function show() {
  const s = await ask({ type: "phone-state" });
  const waiting = showList(Array.isArray(s.out) ? s.out : []);
  const box = $("status");
  box.classList.remove("ok", "warn", "bad");
  box.classList.add(!s.connected ? "bad" : s.paused ? "warn" : "ok");
  $("status-text").textContent = t(!s.connected ? "phone_not_connected" : s.paused ? "popup_conn_paused" : "phone_connected");
  const hello = waiting.some((o) => o.kind === "hello");
  $("asked").hidden = !s.asked || hello;
  $("connect").hidden = s.connected || hello;
  // The question first; under it, the way to try another code.
  $("connect-title").textContent = t(s.asked ? "phone_new_code" : "phone_connect");
  if (s.asked) $("none").hidden = true;
  $("settings").hidden = sending || !s.connected;
  $("take").checked = !s.paused;
  if (!sending) await showPage(Boolean(s.connected));
  return waiting;
}

// The popup's work is done once another tab took over: it closes over it.
function done() {
  if (!sending) window.close();
}

// ---- to MDM ----------------------------------------------------------------------------------

// What the link just opened holds, while the browser may still be asking about it.
let going = null;
// A link was opened from this tab already: Firefox opens no other once the person said no here.
let opened = false;

async function openApp() {
  going = null;
  const r = await ask({ type: "phone-link" });
  if (!r.link) return;
  if (r.wait > 0) await new Promise((go) => setTimeout(go, r.wait));
  opened = true;
  going = { ids: r.ids, at: Date.now() };
  location.href = r.link;
}

$("open").addEventListener("click", async () => {
  if (firefox || !sending) {
    await ask({ type: "phone-again", here: sending });
    done();
  } else {
    await openApp();
  }
});

// The app came in front: what the link held is there. A tap on the page first means the browser's
// question was answered with no.
document.addEventListener("pointerdown", () => (going = null), true);
document.addEventListener("visibilitychange", async () => {
  if (document.visibilityState === "visible") {
    // Back from the app, with more than one link held: the next one. Back from elsewhere, the
    // person decides.
    if (more) await start();
    else await show();
    return;
  }
  const held = going;
  going = null;
  if (!held || Date.now() - held.at > ASKING_MS) return;
  const r = await ask({ type: "phone-left", ids: held.ids });
  more = Boolean(r.more);
});

let more = false;
let soon = null;
async function start() {
  more = false;
  const waiting = await show();
  clearTimeout(soon);
  if (waiting.length && document.visibilityState === "visible" && !going) soon = setTimeout(openApp, TOGETHER_MS);
}

// ---- this page ---------------------------------------------------------------------------------

async function showPage(connected) {
  $("page").hidden = true;
  if (!connected) return;
  const [tab] = await ext.tabs.query({ active: true, currentWindow: true }).catch(() => []);
  if (!tab || !/^https?:/i.test(tab.url || "") || tab.incognito) return;
  const r = await ask({ type: "media", tab: tab.id });
  $("media").replaceChildren(
    ...((r && r.media) || []).filter((m) => !m.drm).map((m) =>
      row(m.name || decoded(m.url), [m.kind === "hls" || m.kind === "dash" ? m.kind.toUpperCase() : "", (m.heights || []).map((h) => `${h}p`).join(" · ")], [
        button(t("popup_media_download"), () => sent({ type: "media-download", tab: tab.id, url: m.url })),
      ]),
    ),
  );
  $("links").onclick = () => sent({ type: "phone-links", tab: tab.id });
  $("page").hidden = false;
}

function decoded(url) {
  const last = url.split(/[?#]/)[0].split("/").filter(Boolean).pop() || url;
  try {
    return decodeURIComponent(last);
  } catch {
    return last;
  }
}

async function sent(message) {
  say("");
  const r = (await ask(message)) || {};
  if (r.ok) done();
  else say(whyNot(r.why));
}

// ---- the connection ------------------------------------------------------------------------------

$("code-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const r = await ask({ type: "phone-connect", code: $("code").value });
  $("code-said").hidden = r.ok;
  $("code-said").textContent = r.ok ? "" : t(r.why === "code" ? "phone_code_bad" : "phone_failed");
  if (r.ok) {
    $("code").value = "";
    done();
  } else {
    $("code").focus();
  }
});
$("asked-yes").addEventListener("click", async () => {
  await ask({ type: "phone-confirm" });
  // What waited meanwhile goes now.
  if (sending) await start();
  else await show();
});
// Return sends it, as in a field of one line.
$("code").addEventListener("keydown", (e) => {
  if (e.key !== "Enter") return;
  e.preventDefault();
  $("code-form").requestSubmit();
});

$("take").addEventListener("change", async () => {
  await ask({ type: "pause", paused: !$("take").checked });
  await show();
});
$("disconnect").addEventListener("click", () => $("ask").showModal());
$("ask-cancel").addEventListener("click", () => $("ask").close());
$("ask-ok").addEventListener("click", async () => {
  $("ask").close();
  await ask({ type: "phone-disconnect" });
  await show();
});

// ---- access to web sites -------------------------------------------------------------------------

const ALL_SITES = { origins: ["<all_urls>"] };
async function showAccess() {
  $("access").hidden = Boolean(await ext.permissions.contains(ALL_SITES).catch(() => true));
}
// Asked in the tap itself: Firefox refuses it after an await.
$("access-allow").addEventListener("click", () => {
  Promise.resolve(ext.permissions.request(ALL_SITES)).catch(() => false).then(showAccess);
});
showAccess();

// Another download while this page is open: it goes with the next link.
ext.runtime.onMessage.addListener((m, sender) => {
  if (!m || m.type !== "phone-more" || sender.id !== ext.runtime.id || !sending) return;
  // The browser is still asking about the first: the page holds this one, for the link after.
  if (going) show();
  else if (firefox && opened) ask({ type: "phone-again", here: true });
  else start();
});

if (sending) start();
else show();
