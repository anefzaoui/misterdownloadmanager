package com.misterdownloadmanager.android

import com.misterdownloadmanager.android.PageDownloads.To
import org.junit.Assert.assertEquals
import org.junit.Test

/** Every download a page starts reaches MDM, also once the browser's screen has closed (#3964). */
class PageDownloadsTest {
    @Test
    fun `a folder in eight parts gives all eight`() {
        val d = PageDownloads()
        // The screen closes at the first, and is gone after the second or so.
        val went = (1..8).map { d.next(screen = it <= 2) }
        assertEquals(List(2) { To.SCREEN } + List(6) { To.MDM }, went)
    }

    @Test
    fun `a page nobody looks at can't start downloads without end`() {
        val d = PageDownloads(most = 3)
        assertEquals(listOf(To.MDM, To.MDM, To.MDM, To.NOWHERE, To.NOWHERE), (1..5).map { d.next(false) })
    }

    @Test
    fun `back on the screen, the page may go on`() {
        val d = PageDownloads(most = 1)
        assertEquals(To.MDM, d.next(false))
        assertEquals(To.NOWHERE, d.next(false))
        assertEquals(To.SCREEN, d.next(true))
        assertEquals(To.MDM, d.next(false))
    }

    @Test
    fun `an unnamed download leaves the server free to name the file`() {
        val url = "https://example.org/files/example.iso/download?x=1"
        assertEquals(null, PageDownloads.name(url, null) { "download.bin" })
        assertEquals(null, PageDownloads.name(url, "attachment") { "downloadfile.bin" })
        assertEquals("example.iso", PageDownloads.name(url, null) { "example.iso" })
    }

    @Test
    fun `a real binary name wins even at a download link`() {
        val url = "https://example.org/download"
        val header = "attachment; filename=\"download.bin\""
        assertEquals("download.bin", PageDownloads.name(url, header) { error("already named") })
        val both = "$header; filename*=UTF-8''release%20%2B.iso"
        assertEquals("release +.iso", PageDownloads.name(url, both) { error("already named") })
        for (path in listOf("download.bin?x=1", "watch?next=/download", "file#path/download")) {
            assertEquals("download.bin", PageDownloads.name("https://example.org/$path", null) { "download.bin" })
        }
    }
}
