package com.misterdownloadmanager.android

import java.util.concurrent.ExecutorService
import java.util.concurrent.atomic.AtomicInteger

/** What became of something the browser hands to MDM ([Handing]). */
sealed interface Sent {
    /** MDM took it. */
    object Went : Sent

    /** MDM doesn't run: it asks for it once its screen starts. */
    object Waits : Sent

    /** MDM was asked and hasn't answered yet. */
    object UnderWay : Sent

    /** MDM didn't take it, and why. */
    data class Refused(val why: String) : Sent
}

/**
 * Downloads, videos and addresses on their way from the browser to MDM ([AppLink.send]), in order,
 * each asked once.
 *
 * MDM may be busy for longer than the browser's main thread can wait. It stops waiting then, and
 * the question goes on: asked again, or kept for later beside it, a download would come twice; given
 * up, it might never come. Only what MDM certainly didn't get is kept for it ([takeWaiting]).
 * Plain Kotlin, so it can be checked on a computer's JVM.
 */
class Handing(
    private val thread: ExecutorService,
    private val most: Int,
    private val ask: (op: String, what: String) -> Answer,
) {
    private val waiting = ArrayList<Pair<String, String>>()
    private val underWay = AtomicInteger()

    /**
     * `what` handed over, waiting no longer than `ms` for the answer, and not at all behind one MDM
     * still owes an answer for. [Sent.UnderWay]: `late` gets what became of it, once, on [thread].
     */
    fun send(ms: Long, op: String, what: String, late: (Sent) -> Unit): Sent {
        // Counted before it is asked, so that `late` can't come first.
        val wait = if (underWay.getAndIncrement() > 0) 0 else ms
        val sent = answerOrLate(wait, thread, { became(op, what, ask(op, what)) }) {
            underWay.decrementAndGet()
            late(it)
        } ?: return Sent.UnderWay
        underWay.decrementAndGet()
        return sent
    }

    private fun became(op: String, what: String, a: Answer): Sent = when (a) {
        is Answer.Said -> a.text?.let { Sent.Refused(it) } ?: Sent.Went
        is Answer.Silent -> {
            synchronized(waiting) { if (waiting.size < most) waiting += op to what }
            Sent.Waits
        }
    }

    /** What waits for MDM, once. */
    fun takeWaiting(): List<Pair<String, String>> = synchronized(waiting) {
        waiting.toList().also { waiting.clear() }
    }
}

/**
 * What the browser still has to say once its screen is in front: MDM gives each of these once, and
 * it may come when the screen has gone. All on the main thread.
 */
class Sayings {
    class Saying(val text: String, /** With View, to MDM's Downloads. */ val view: Boolean)

    private val kept = ArrayList<Saying>()

    /** The screen in front, told that there is something; null: none is. */
    var screen: (() -> Unit)? = null

    fun add(s: Saying) {
        kept += s
        screen?.invoke()
    }

    /** The next one, once. */
    fun next(): Saying? = if (kept.isEmpty()) null else kept.removeAt(0)
}
