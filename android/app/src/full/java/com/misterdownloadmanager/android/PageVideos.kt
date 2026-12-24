package com.misterdownloadmanager.android

import android.app.Dialog
import android.content.res.ColorStateList
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.text.TextUtils
import android.util.Log
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.LinearLayout
import android.widget.ProgressBar
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONArray
import org.json.JSONObject

/** The native side (crates/android/src/pagevideo.rs, crates/app/src/android/pagevideo.rs). */
internal object PageVideoNative {
    /** The sheet's own words (JSON). */
    external fun texts(): String
    /** 1 when yt-dlp has a reader for this page. */
    external fun known(url: String): Int
    /** The videos of a page from what it asked for (JSON to JSON), null on bad notes. Asks its servers. */
    external fun find(json: String): String?
    /** A quality tapped, to MDM: null when it went, else why not. */
    external fun take(json: String): String?
}

/**
 * The videos of a tab's page, found from what the page itself loads, for sites yt-dlp has no
 * reader for (#2743, #2737). While the page is open only addresses are noted ([PageNotes]), from
 * the requests WebView shows the app and from a script that says which players the page has; the
 * playlists are read once Video found is tapped, and the sheet lists each video's qualities.
 *
 * The full edition's: the Google Play edition's class of this name does nothing (src/play), and
 * tools/android/update_lab.py's no-page-video checks that it carries none of this.
 */
internal class PageVideos(private val tab: BrowserTab) {
    private val notes = PageNotes { SystemClock.elapsedRealtime() }
    private val main = Handler(Looper.getMainLooper())

    /** The page's frames that said something, to ask again on a tap. */
    private val frames = LinkedHashMap<String, JavaScriptReplyProxy>()

    val found get() = notes.found()

    /** The page's side, for the pages `web` loads from here on. Without it (an old WebView) the requests alone tell. */
    fun attach(web: WebView) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) ||
            !WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
        ) {
            Log.w(Browser.TAG, "the page's players aren't seen: they need a newer Android System WebView")
            return
        }
        WebViewCompat.addWebMessageListener(web, PORT, setOf("*")) { _, message, origin, _, reply ->
            // A page can send bytes instead of text, whose `data` throws.
            val text = if (message.type == WebMessageCompat.TYPE_STRING) message.data else null
            if (text != null && text.length <= MAX_MESSAGE) said(text, origin.toString(), reply)
        }
        WebViewCompat.addDocumentStartJavaScript(web, JS, setOf("*"))
    }

    fun pageStarted() {
        notes.clear()
        frames.clear()
    }

    fun moved() = notes.moved()

    /** A request the page made and the ad blocker let through (WebView's request threads). */
    fun request(address: String, method: String, headers: Map<String, String>) {
        if (notes.request(address, method, headers)) main.post { tab.screen?.tabChanged(tab) }
    }

    private fun said(text: String, origin: String, reply: JavaScriptReplyProxy) {
        val o = try {
            JSONObject(text)
        } catch (e: org.json.JSONException) {
            return
        }
        val frame = o.optString("frame").take(40)
        if (frame in frames || frames.size < PageNotes.MAX_FRAMES) frames[frame] = reply
        val blocking = Browser.blocking(Browser.host(tab.page))
        // An advertisement's video by the block lists: a player may name one it never got.
        fun ad(url: String) = blocking && BrowserNative.nativeBlock(url, tab.page, "*/*", 0) == 1
        val players = objects(o.optJSONArray("players")).take(PageNotes.MAX_PLAYERS).map { p ->
            PageNotes.Player(
                sources = objects(p.optJSONArray("sources")).take(12)
                    .map { PageNotes.Source(it.optString("url"), it.optString("label").take(40)) }
                    .filter { (it.url.startsWith("http://") || it.url.startsWith("https://")) && !ad(it.url) },
                streamed = p.optBoolean("streamed"),
                height = p.optInt("height").coerceIn(0, 8640),
                length = p.optDouble("length", 0.0).takeIf { it.isFinite() && it > 0 } ?: 0.0,
                keys = p.optBoolean("keys"),
                quiet = p.optBoolean("quiet"),
            )
        }
        val asked = o.optJSONArray("asked")
        val had = notes.found()
        notes.said(frame, origin, players, (0 until minOf(asked?.length() ?: 0, PageNotes.MAX)).map { asked!!.optString(it) }.filterNot { ad(it) })
        if (notes.found() != had) tab.screen?.tabChanged(tab)
    }

    private fun objects(a: JSONArray?): List<JSONObject> = (0 until (a?.length() ?: 0)).mapNotNull { a!!.optJSONObject(it) }

    /**
     * Video found was tapped: the sheet with the page's videos. False when there is nothing of its
     * own to show (a site yt-dlp reads itself, a page with only a player): the page is then looked
     * up as before.
     */
    fun show(screen: VideoScreen): Boolean {
        val page = shown()
        if (!notes.found() || PageVideoNative.known(page) == 1) return false
        val k = screen.tokens
        val words = JSONObject(PageVideoNative.texts())
        lateinit var list: LinearLayout
        val dialog = screen.sheet { s ->
            s.addView(k.label(Browser.tr("Video found"), 22f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8)) })
            list = LinearLayout(s.context).apply { orientation = LinearLayout.VERTICAL }
            list.addView(LinearLayout(s.context).apply {
                gravity = Gravity.CENTER_VERTICAL
                minimumHeight = k.dp(72)
                setPaddingRelative(k.dp(24), k.dp(8), k.dp(24), k.dp(8))
                addView(ProgressBar(context).apply {
                    indeterminateTintList = ColorStateList.valueOf(k.accent)
                    importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
                }, LinearLayout.LayoutParams(k.dp(24), k.dp(24)).apply { marginEnd = k.dp(16) })
                addView(k.label(words.optString("looking"), 16f).apply { accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE })
            }, k.matchWrap())
            s.addView(list, k.matchWrap())
        }
        // Each frame says how its players are now (their length, a DRM key asked for since), then
        // the playlists are read, off the main thread.
        for (f in frames.values) runCatching { f.postMessage("look") }
        main.postDelayed({
            if (!dialog.isShowing) return@postDelayed
            captions { captions ->
                if (!dialog.isShowing) return@captions
                val json = describe(page)
                Thread({
                    val found = PageVideoNative.find(json)
                    main.post { fill(screen, dialog, list, page, found, captions) }
                }, "page-videos").start()
            }
        }, ANSWER)
        return true
    }

    /**
     * The address of the page WebView has: `tab.url` is already the next one's while a slow page
     * loads, and what was noted is this one's.
     */
    private fun shown(): String = tab.web?.url ?: tab.url

    /**
     * The captions of the page's player, to `then` on the main thread, for the video tapped:
     * none yet. The tab's own (`BrowserTab.captions`) go here, and from the row's `captions` to
     * the command in `Take::command` (crates/app/src/android/pagevideo.rs).
     */
    private fun captions(then: (JSONArray) -> Unit) = then(JSONArray())

    /**
     * What the page asked for, for the native side; each address with the cookies the browser has
     * for it, unless its request didn't say who asked: whose they are to send is told there.
     */
    private fun describe(page: String): String {
        val asks = JSONArray()
        for (a in notes.asks()) {
            asks.put(
                JSONObject().put("url", a.url).put("kind", a.kind.name.lowercase(java.util.Locale.ROOT))
                    .put("referer", a.referer ?: JSONObject.NULL).put("origin", a.origin ?: JSONObject.NULL)
                    .put("cookies", a.referer?.let { tab.cookies(a.url) } ?: JSONObject.NULL)
                    .put("fetched", a.fetched).put("claimed", a.claimed),
            )
        }
        val players = JSONArray()
        for (p in notes.players()) {
            val sources = JSONArray()
            for (s in p.sources) sources.put(JSONObject().put("url", s.url).put("label", s.label))
            players.put(
                JSONObject().put("sources", sources).put("streamed", p.streamed).put("height", p.height)
                    .put("length", p.length).put("keys", p.keys).put("quiet", p.quiet),
            )
        }
        return JSONObject().put("page", page).put("title", tab.title).put("user_agent", tab.userAgent())
            .put("private", tab.private).put("hosts", JSONArray(notes.hosts())).put("asks", asks).put("players", players)
            .toString()
    }

    private fun fill(screen: VideoScreen, dialog: Dialog, list: LinearLayout, page: String, found: String?, captions: JSONArray) {
        // Closed meanwhile, its screen gone, or the page left: nothing opens by itself.
        if (!dialog.isShowing || !list.isAttachedToWindow) return
        val videos = objects(found?.let { JSONObject(it).optJSONArray("videos") })
        val here = shown().substringBefore('#') == page.substringBefore('#') && tab.screen === screen
        if (!here || videos.isEmpty()) {
            dialog.dismiss()
            if (here) screen.byPage(tab)
            return
        }
        val k = screen.tokens
        list.removeAllViews()
        for (v in videos) {
            val title = v.optString("title")
            val drm = v.optBoolean("protected")
            list.addView(k.label(title, 16f, bold = true).apply {
                maxLines = 2
                ellipsize = TextUtils.TruncateAt.END
                setPaddingRelative(k.dp(24), k.dp(12), k.dp(24), 0)
            }, k.matchWrap())
            if (!v.isNull("detail")) {
                list.addView(k.label(v.optString("detail"), 14f, k.muted).apply { setPaddingRelative(k.dp(24), k.dp(2), k.dp(24), k.dp(if (drm) 12 else 4)) }, k.matchWrap())
            }
            for (r in objects(v.optJSONArray("rows"))) {
                val take = r.getJSONObject("take")
                val stream = take.optBoolean("stream")
                val label = r.optString("title")
                val detail = if (r.isNull("detail")) null else r.optString("detail")
                list.addView(k.row(if (stream) Glyph.Kind.VIDEO else Glyph.Kind.DOWNLOAD, label, detail, null) {
                    dialog.dismiss()
                    val why = PageVideoNative.take(take.put("captions", captions).toString())
                    if (why != null) screen.say(why) else if (stream) screen.front() else screen.started(title)
                }.apply { contentDescription = listOfNotNull(label, detail, title).joinToString(", ") }, k.matchWrap())
            }
        }
        // The page's own look-up too, but never as a way round a protected video.
        if (videos.any { !it.optBoolean("protected") }) {
            list.addView(k.row(Glyph.Kind.VIDEO, Browser.tr("More qualities and formats"), null, null) {
                dialog.dismiss()
                screen.byPage(tab)
            }, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT))
        }
    }

    companion object {
        private const val PORT = "mdmPageVideos"
        private const val MAX_MESSAGE = 512 * 1024
        /** How long the page's frames have to answer a tap's question. */
        private const val ANSWER = 250L

        /**
         * The page's side, at each document's start, in every frame: which players it has (their
         * addresses, picture's height, length, whether they asked for a DRM key) and the playlists
         * its scripts asked for, which a service worker may keep from the app. It only looks: no
         * function of the page is replaced, and nothing is asked of a site.
         */
        val JS = """
            (function(){
              var port = window.$PORT; if (!port || window.__mdmPageVideos) return; window.__mdmPageVideos = 1;
              var frame = Math.random().toString(36).slice(2), keyed = new WeakSet(), last = '', timer = null;
              var LIST = /m3u8|\.mpd|hls|dash(?!board)|manifest|playlist|master/i;
              function each(root, deep, all) {
                root.querySelectorAll('video').forEach(function(v) { if (all.indexOf(v) < 0) all.push(v); });
                if (deep > 0) root.querySelectorAll('*').forEach(function(e) { if (e.shadowRoot) each(e.shadowRoot, deep - 1, all); });
                return all; }
              function word(s) { return s.getAttribute('label') || s.getAttribute('res') || s.getAttribute('size') || s.getAttribute('data-res') || s.getAttribute('title') || ''; }
              function player(v) {
                var got = [], seen = {}, now = v.currentSrc || v.src || '';
                function add(u, w) { if (/^https?:/i.test(u) && !seen[u]) { seen[u] = 1; got.push({ url: u, label: w }); } }
                v.querySelectorAll('source').forEach(function(s) { add(s.src || '', word(s)); });
                add(now, '');
                return { sources: got.slice(0, 12), streamed: /^blob:/i.test(now) || !!v.srcObject, height: v.videoHeight || 0,
                  length: isFinite(v.duration) ? v.duration : 0, keys: keyed.has(v) || !!v.mediaKeys,
                  quiet: v.muted && v.loop && !v.controls }; }
              function tell(always) {
                timer = null;
                if (!document.documentElement) return;
                var asked = [];
                try { performance.getEntriesByType('resource').forEach(function(e) {
                  if ((e.initiatorType === 'fetch' || e.initiatorType === 'xmlhttprequest' || e.initiatorType === 'video') && LIST.test(e.name)) asked.push(e.name); }); } catch (e) {}
                var said = { players: each(document, 3, []).slice(0, 40).map(player), asked: asked.slice(-60) };
                var now = JSON.stringify(said);
                if (now === last && !always) return;
                if (!said.players.length && !asked.length && window.top !== window && !always) return;
                last = now; said.frame = frame; port.postMessage(JSON.stringify(said)); }
              function soon() { if (!timer) timer = setTimeout(tell, 300); }
              port.onmessage = function(e) { if (e.data === 'look') tell(true); };
              ['loadstart', 'loadedmetadata', 'durationchange', 'playing'].forEach(function(n) {
                window.addEventListener(n, function(e) { if (e.target instanceof HTMLVideoElement) soon(); }, true); });
              window.addEventListener('encrypted', function(e) { if (e.target instanceof HTMLVideoElement) { keyed.add(e.target); soon(); } }, true);
              document.addEventListener('DOMContentLoaded', soon); window.addEventListener('load', soon);
            })();
        """.trimIndent()
    }
}
