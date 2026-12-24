package com.misterdownloadmanager.android

import com.misterdownloadmanager.android.PageNotes.Kind
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** What a page's requests and players leave to look at once Video found is tapped. */
class PageNotesTest {
    private var now = 10_000L
    private val notes = PageNotes { now }
    private val site = "https://site.test"

    private fun ask(address: String, vararg headers: Pair<String, String>) = notes.request(address, "GET", mapOf(*headers))
    private fun urls() = notes.asks().map { it.url }
    private fun player(vararg sources: String, streamed: Boolean = false, keys: Boolean = false) =
        PageNotes.Player(sources.map { PageNotes.Source(it, "") }, streamed, 0, 0.0, keys, false)

    @Test
    fun `an address says what it may be`() {
        for ((address, kind) in listOf(
            "$site/v/master.m3u8?t=1" to Kind.STREAM,
            "$site/v/A.MPD" to Kind.STREAM,
            "$site/film.mp4#t=3" to Kind.FILE,
            "$site/api/playlist?id=3" to Kind.MAYBE,
            "$site/get?f=index.m3u8" to Kind.MAYBE,
            "$site/v/seg1.ts" to null,
            "$site/v/seg1.m4s" to null,
            "$site/film.mp4?range=0-99" to null,
            "$site/film.mp4?a=1&bytestart=5" to null,
            "$site/master.js" to null,
            "$site/dashboard" to null,
            "$site/" to null,
            "https://playlist.test/a" to null,
            "blob:$site/1" to null,
        )) assertEquals(address, kind, PageNotes.kind(address, ""))
        assertEquals(Kind.FILE, PageNotes.kind("$site/get/9", "video/webm,*/*;q=0.5"))
        assertNull(PageNotes.kind("$site/seg.ts", "video/mp2t"))
    }

    @Test
    fun `a request keeps its own referrer, a post is none`() {
        assertTrue(ask("$site/a.m3u8", "referer" to "$site/watch", "Origin" to site))
        assertEquals("$site/watch", notes.asks().single().referer)
        assertEquals(site, notes.asks().single().origin)
        assertFalse(notes.request("$site/b.m3u8", "POST", emptyMap()))
        assertEquals(listOf("$site/a.m3u8"), urls())
        assertEquals(listOf("site.test"), notes.hosts())
    }

    @Test
    fun `a file is a script's until a player names it`() {
        ask("$site/part.mp4")
        ask("$site/film.mp4", "Range" to "bytes=0-")
        assertEquals(listOf(true, false), notes.asks().map { it.fetched })
        notes.said("1", site, listOf(player("$site/part.mp4", "https://cdn.test/watch?id=1")), emptyList())
        assertEquals(listOf(false, false, false), notes.asks().map { it.fetched })
        // Never seen as a request: its cookies wait for its own frame's origin.
        val named = notes.asks().last()
        assertTrue(named.claimed)
        assertEquals("$site/", named.referer)
        // Then the request itself comes.
        ask("https://cdn.test/watch?id=1", "Accept" to "video/*", "Referer" to "$site/")
        assertFalse(notes.asks().last().claimed)
    }

    @Test
    fun `the page's next address leaves the last one's video behind`() {
        ask("$site/one.m3u8")
        now += 60_000
        ask("$site/two.m3u8")
        now += 100
        notes.moved()
        assertEquals("asked just before the move: the new part's", listOf("$site/two.m3u8"), urls())
        now += 60_000
        notes.moved()
        assertEquals("nothing asked, nothing playing", emptyList<String>(), urls())
        assertFalse(notes.found())
        notes.said("1", site, listOf(player(streamed = true)), emptyList())
        assertEquals("a player plays on, only the address changed", listOf("$site/two.m3u8"), urls())
        notes.clear()
        assertEquals(emptyList<String>(), urls())
        assertEquals(emptyList<String>(), notes.hosts())
    }

    @Test
    fun `a page open for hours keeps a bounded list and its stream`() {
        ask("$site/film.m3u8")
        for (i in 1..500) ask("$site/api/playlist?page=$i")
        assertEquals(PageNotes.MAX, notes.asks().size)
        assertTrue("$site/film.m3u8" in urls())
        for (i in 1..100) notes.said("$i", site, listOf(player()), emptyList())
        assertEquals(PageNotes.MAX_FRAMES, notes.players().size)
    }

    @Test
    fun `what shows the button`() {
        assertFalse(notes.found())
        ask("$site/api/playlist?id=1")
        assertFalse("an address that may be anything", notes.found())
        notes.said("1", site, listOf(player(streamed = true)), emptyList())
        assertTrue("with a player fed by a script", notes.found())
        notes.clear()
        notes.said("1", site, listOf(player(streamed = true)), emptyList())
        assertFalse("a player alone: the page is looked up as before", notes.found())
        notes.said("1", site, listOf(player(streamed = true, keys = true)), emptyList())
        assertTrue("a protected one is said", notes.found())
    }

    @Test
    fun hosts() {
        assertEquals("a.test", PageNotes.host("https://u:p@A.test:8443/x?y#z"))
        assertEquals("a.test", PageNotes.host("https://a.test?x=/b"))
        assertNull(PageNotes.host("nothing"))
    }
}
