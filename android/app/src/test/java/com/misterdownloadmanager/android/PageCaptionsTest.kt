package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The caption files a page's player asks for are kept for Download video (#2736). */
class PageCaptionsTest {
    @Test
    fun `a player's caption file is kept with what the page sent`() {
        val c = PageCaptions()
        c.requested("https://cdn.example/42/en.vtt?t=1", mapOf("referer" to "https://player.example/", "Origin" to "https://player.example"))
        c.requested("https://cdn.example/42/en.vtt?t=1", null)
        c.requested("https://cdn.example/42/de.SRT", emptyMap())
        c.requested("https://cdn.example/42/seg-1.ts", null)
        assertEquals(
            listOf(
                PageCaptions.Asked("https://cdn.example/42/en.vtt?t=1", "https://player.example/", "https://player.example"),
                PageCaptions.Asked("https://cdn.example/42/de.SRT", null, null),
            ),
            c.all(),
        )
    }

    @Test
    fun `the next page starts with none`() {
        val c = PageCaptions()
        c.requested("https://cdn.example/42/en.vtt", null)
        c.clear()
        assertEquals(emptyList<PageCaptions.Asked>(), c.all())
    }

    @Test
    fun `told by the address's ending, not by its query`() {
        assertTrue(PageCaptions.isCaption("https://a.example/s/en.ttml#x"))
        assertFalse(PageCaptions.isCaption("https://a.example/play?file=en.vtt"))
        assertFalse(PageCaptions.isCaption("blob:https://a.example/en.vtt"))
        assertFalse(PageCaptions.isCaption("file:///sdcard/en.vtt"))
    }

    @Test
    fun `the same video at another place, or its title put in the address`() {
        val at = "https://a.example/watch?v=1"
        assertTrue(PageCaptions.sameVideo(at, "https://a.example/watch?v=1&t=30"))
        assertTrue(PageCaptions.sameVideo("$at&t=30", "$at&t=60#comments"))
        assertTrue(PageCaptions.sameVideo("$at&utm_source=x", at))
        assertTrue(PageCaptions.sameVideo("https://a.example/v/12", "https://a.example/v/12-the-title/"))
    }

    @Test
    fun `another video's stream and captions are its own`() {
        assertFalse(PageCaptions.sameVideo("https://a.example/watch?v=1", "https://a.example/watch?v=2"))
        assertFalse(PageCaptions.sameVideo("https://a.example/v/1", "https://a.example/v/12"))
        assertFalse(PageCaptions.sameVideo("https://a.example/v/1", "https://a.example/v/2"))
        assertFalse(PageCaptions.sameVideo("https://a.example/", "https://a.example/v/2"))
    }

    @Test
    fun `no more than a number no page's files reach`() {
        val c = PageCaptions()
        repeat(PageCaptions.MOST + 50) { c.requested("https://a.example/p$it.vtt", null) }
        assertEquals(PageCaptions.MOST, c.all().size)
    }
}
