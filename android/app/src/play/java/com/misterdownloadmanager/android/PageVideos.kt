package com.misterdownloadmanager.android

import android.webkit.WebView

/** The page's own requests aren't looked at for videos in the Google Play edition: nothing here. */
@Suppress("UNUSED_PARAMETER")
internal class PageVideos(tab: BrowserTab) {
    val found get() = false
    fun attach(web: WebView) {}
    fun request(address: String, method: String, headers: Map<String, String>) {}
    fun pageStarted() {}
    fun moved() {}
    fun show(screen: VideoScreen): Boolean = false
}
