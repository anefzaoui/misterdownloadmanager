package com.misterdownloadmanager.android

import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/**
 * #2736: what the browser hands to a busy MDM: the one who hands it over goes on, and MDM gets it
 * once. Where MDM is `blocked`, these tests would never end if the answer was waited for.
 */
class HandingTest {
    private val thread = Executors.newSingleThreadExecutor()
    private val blocked = CountDownLatch(1)
    private val taken = Collections.synchronizedList(ArrayList<String>())
    private val late = LinkedBlockingQueue<Sent>()

    @After
    fun end() {
        blocked.countDown()
        thread.shutdownNow()
    }

    private fun handing(most: Int = 50, answer: (String) -> Answer) = Handing(thread, most) { _, what -> answer(what) }

    private fun lateOne() = late.poll(60, TimeUnit.SECONDS)

    @Test
    fun `an answer in time`() {
        val h = handing { if (it == "no") Answer.Said("not from there") else Answer.Said(null) }
        assertEquals(Sent.Went, h.send(60_000, "download", "a", late::add))
        assertEquals(Sent.Refused("not from there"), h.send(60_000, "download", "no", late::add))
        assertEquals(emptyList<Any>(), h.takeWaiting())
        assertEquals(0, late.size)
    }

    @Test
    fun `a blocked MDM gets each download once, in order, and none is kept beside`() {
        val h = handing { taken += it; blocked.await(); Answer.Said(null) }
        assertEquals(Sent.UnderWay, h.send(50, "download", "a", late::add))
        // Behind one without an answer the wait is none at all: this one would be ten minutes.
        assertEquals(Sent.UnderWay, h.send(600_000, "download", "b", late::add))
        // MDM's screen starts meanwhile and asks what waits: nothing, or they would come twice.
        assertEquals(emptyList<Any>(), h.takeWaiting())
        blocked.countDown()
        assertEquals(Sent.Went, lateOne())
        assertEquals(Sent.Went, lateOne())
        assertEquals(listOf("a", "b"), taken)
        assertEquals(emptyList<Any>(), h.takeWaiting())
        assertEquals(Sent.Went, h.send(60_000, "download", "c", late::add))
    }

    @Test
    fun `one that MDM ended over waits for it`() {
        val h = handing { blocked.await(); Answer.Silent("DeadObjectException") }
        assertEquals(Sent.UnderWay, h.send(50, "download", "a", late::add))
        blocked.countDown()
        assertEquals(Sent.Waits, lateOne())
        assertEquals(listOf("download" to "a"), h.takeWaiting())
        assertEquals("once", emptyList<Any>(), h.takeWaiting())
    }

    @Test
    fun `a late no is told`() {
        val h = handing { blocked.await(); Answer.Said("not from there") }
        assertEquals(Sent.UnderWay, h.send(50, "download", "a", late::add))
        blocked.countDown()
        assertEquals(Sent.Refused("not from there"), lateOne())
    }

    @Test
    fun `no more than the most wait`() {
        val h = handing(most = 2) { Answer.Silent("not running") }
        for (one in listOf("a", "b", "c")) assertEquals(Sent.Waits, h.send(60_000, "download", one, late::add))
        assertEquals(listOf("a", "b"), h.takeWaiting().map { it.second })
    }

    @Test
    fun `an answer goes to the one who waits or to late, never to both`() {
        repeat(200) { n ->
            val given = LinkedBlockingQueue<Int>()
            val now = answerOrLate(if (n % 2 == 0) 0 else 1, thread, { n }, given::add)
            val got = now ?: given.poll(60, TimeUnit.SECONDS)
            assertEquals(n, got)
            assertEquals(0, given.size)
        }
    }

    @Test
    fun `what comes while no screen is there is said by the next one, once`() {
        val s = Sayings()
        s.add(Sayings.Saying("opened again", view = false))
        val said = ArrayList<String>()
        s.screen = { s.next()?.let { said += it.text } }
        s.add(Sayings.Saying("Downloading Talk.mp4", view = true))
        s.screen?.invoke()
        s.screen?.invoke()
        assertEquals(listOf("opened again", "Downloading Talk.mp4"), said)
        assertNull(s.next())
    }
}
