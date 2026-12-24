package com.misterdownloadmanager.android

import android.app.Dialog
import android.widget.LinearLayout

/** What the look for a page's videos ([PageVideos], one per edition) uses of the browser's screen. */
interface VideoScreen {
    val tokens: Tokens
    fun sheet(fill: (LinearLayout) -> Unit): Dialog
    fun say(text: String)
    /** A file started: said, with View. */
    fun started(name: String)
    /** MDM's own screen in front, for the Download video window just asked for. */
    fun front()
    /** Download video for the page itself (yt-dlp's look at it). */
    fun byPage(tab: BrowserTab)
}
