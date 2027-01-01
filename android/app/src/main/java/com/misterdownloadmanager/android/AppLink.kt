package com.misterdownloadmanager.android

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean

/**
 * What the browser asks of MDM's own process ([AppLine] answers there): the interface's words,
 * downloads, videos and links for the engine, the block lists' downloads. In the browser's process.
 *
 * MDM may be busy: starting, waiting for the phone's storage, holding a lock. The browser's main
 * thread never waits long for it (the `_MS` limits below): a browser that does stands still with it, and
 * [BrowserWatch] would end a healthy one. What can be told later isn't waited for at all.
 */
object AppLink {
    private val line = Line("app", "").apply { hold = true }
    private val context: Context get() = Browser.context

    /** For what needs no answer, in the order it was said. */
    private val later by lazy {
        Executors.newSingleThreadExecutor { r -> Thread(r, "mdm-to-app").apply { isDaemon = true } }
    }

    /** For what the main thread waits for, a little: one MDM doesn't answer holds only this thread. */
    private val asking by lazy {
        Executors.newSingleThreadExecutor { r -> Thread(r, "mdm-ask-app").apply { isDaemon = true } }
    }
    private val main = Handler(Looper.getMainLooper())

    private fun ask(op: String, vararg a: String?): Answer = line.ask(context, false, op, *a)

    private fun said(op: String, vararg a: String?): String? = (ask(op, *a) as? Answer.Said)?.text

    /**
     * Whether MDM runs (null: it doesn't); [CLOSED] when the browser isn't to open again by itself
     * ([BrowserLink]). Busy, it runs: the browser opens.
     */
    fun hello(): String? = when (val a = answerWithin(HELLO_MS, asking) { ask("hello") }) {
        null -> {
            Log.w(Browser.TAG, "MDM is busy: the browser opens without its answer")
            ""
        }
        is Answer.Said -> a.text
        is Answer.Silent -> null
    }

    /**
     * The browser's words and the Look (phonebrowser.rs `texts_json`); null while MDM doesn't run, or
     * is busy: `late` then gets them on the main thread. `first`: it has none yet, and waits longer.
     * Not asked again while an answer is still owed: that one goes to its own `late`.
     */
    fun texts(first: Boolean, late: (String) -> Unit): String? {
        if (!wordsAsked.compareAndSet(false, true)) return null
        val now = answerOrLate(
            if (first) HELLO_MS else WORDS_MS,
            asking,
            { ask("texts").also { wordsAsked.set(false) } },
        ) { a -> (a as? Answer.Said)?.text?.let { main.post { late(it) } } }
        return (now as? Answer.Said)?.text
    }

    private val wordsAsked = AtomicBoolean()

    /**
     * Times (a JSON array) in MDM's words ([Browser.times]); null while MDM doesn't run or is
     * busy. Asked as a page is made, on the main thread, which never waits longer for it:
     * [BrowserWatch] would take that for a browser standing still.
     */
    fun times(times: String): String? = answerWithin(WORDS_MS, asking) { said("times", times) }

    /** What the browser still has to say ([askNotices], an answer that came late). */
    val sayings = Sayings()

    private fun say(text: String, view: Boolean) = main.post { sayings.add(Sayings.Saying(text, view)) }

    /**
     * What the browser says once it was opened again after it stood still, and what Download video,
     * opened from here, added ([BrowserNative.nativeNotice]), with View. MDM gives each once, so
     * the answer isn't waited for: it goes to [sayings] whenever it comes.
     */
    fun askNotices() = later.execute {
        said("openedAgain")?.let { say(it, view = false) }
        said("notice")?.let { say(it, view = true) }
    }

    /** Why this edition doesn't offer `url`, in the interface's language; null when it does. */
    fun refused(url: String): String? {
        // Whether is the edition's, the same here; the words are in the language MDM's process has.
        val own = BrowserNative.nativeRefused(url) ?: return null
        return answerWithin(WORDS_MS, asking) { said("refused", url) } ?: own
    }

    fun fetchList(url: String, path: String): String? = when (val a = ask("fetchList", url, path)) {
        is Answer.Said -> a.text
        is Answer.Silent -> "MDM: ${a.why}"
    }

    /** Something Settings → Browser shows changed: MDM's copy of it ([BrowserFigures]). */
    fun figures(all: Map<String, String>) = later.execute { ask("figures", JSONObject(all).toString()) }

    /** The sites' cookies kept for Download video forgotten: MDM's own files. */
    fun forgetSignIns() = later.execute {
        val a = line.ask(context, true, "forgetSignIns")
        if (a is Answer.Silent) Log.w(Browser.TAG, "Download video's sign-ins weren't cleared: ${a.why}")
    }

    /** The browser stands still and is about to end ([BrowserWatch]). */
    fun stoodStill(hadPrivate: Boolean) {
        ask("stoodStill", if (hadPrivate) "1" else "0")
    }

    // ---- what goes to the engine ----

    private val handing by lazy {
        val thread = Executors.newSingleThreadExecutor { r -> Thread(r, "mdm-hand-app").apply { isDaemon = true } }
        Handing(thread, MOST_WAITING) { op, what ->
            ask(op, what).also { if (it is Answer.Silent) Log.w(Browser.TAG, "$op waits for MDM's screen: ${it.why}") }
        }
    }

    /**
     * A download, a video, an address or a page of MDM's (`op`) handed over, once. While MDM is busy
     * it stays under way ([Sent.UnderWay]), and `late` gets what became of it on the main thread;
     * without one, only why MDM didn't take it is said.
     */
    fun send(op: String, what: String, late: ((Sent) -> Unit)? = null): Sent {
        val sent = handing.send(HAND_MS, op, what) { became ->
            Log.i(Browser.TAG, "$op: MDM answered late (${became.javaClass.simpleName})")
            when {
                late != null -> main.post { late(became) }
                became is Sent.Refused -> say(became.why, view = false)
            }
        }
        if (sent == Sent.UnderWay) Log.w(Browser.TAG, "$op: MDM is busy and hasn't answered yet")
        return sent
    }

    /** What MDM wasn't there to take, once, as a JSON array of `[op, what]`: it asks for it as its screen starts ([BrowserLink.screenStarted]). */
    fun takeWaiting(): String {
        val all = JSONArray()
        for ((op, what) in handing.takeWaiting()) all.put(JSONArray().put(op).put(what))
        return all.toString()
    }

    /**
     * A page's Click'n'Load post, asked once. The page waits for the answer, the browser doesn't:
     * `answered` gets it on the main thread.
     */
    fun clickNLoad(path: String, body: String, origin: String, private: Boolean, answered: (String) -> Unit) = later.execute {
        val a = said("clickNLoad", path, body, origin, if (private) "1" else "0")
            ?: JSONObject().put("reply", "failed: MDM isn't running").toString()
        main.post { answered(a) }
    }

    fun clickNLoadShown() = later.execute { ask("clickNLoadShown") }

    const val CLOSED = "closed"

    /** As many as a page may start with nobody looking ([PageDownloads]). */
    private const val MOST_WAITING = 50

    // How long the main thread waits for MDM's answer. An answer takes a few ms; Android calls the
    // browser "not responding" after 5 s, and BrowserWatch ends it after 8. A screen's opening asks
    // for hello, then for the words: 2 s together at most, whatever MDM does.

    /** Without these the browser opens without its words: worth a second, once. */
    private const val HELLO_MS = 1_000L

    /** It has others to show meanwhile (the last words, plain dates). */
    private const val WORDS_MS = 300L

    /** A tap's answer; after it, the download goes on its way by itself. */
    private const val HAND_MS = 500L
}
