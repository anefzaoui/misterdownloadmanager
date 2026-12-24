package com.misterdownloadmanager.android

/**
 * The link the browser add-on opens to hand MDM a download (#2743): `mdm-addon://handoff/` and a
 * sealed text only MDM can open. Any app or web page may open such a link: what is in it counts
 * only when a browser connected in Settings sealed it, which the app checks
 * (crates/remote/src/addon.rs).
 *
 * Plain Kotlin (no Android class), so it can be checked on a computer's JVM.
 */
object AddOnLink {
    private const val VIEW = "android.intent.action.VIEW"
    const val SCHEME = "mdm-addon"
    private const val START = "$SCHEME://handoff/"

    /** Longer than any browser passes on (Firefox cuts a link at 25,000 characters). */
    private const val MAX = 64 * 1024

    /**
     * The sealed text of the intent's address: empty for a link of this scheme that holds none
     * the app could read; null when the intent is something else.
     */
    fun sealed(action: String?, address: String?): String? {
        if (action != VIEW || address == null) return null
        if (!address.substringBefore(':').equals(SCHEME, ignoreCase = true)) return null
        val text = address.removePrefix(START)
        val whole = text.length in 1..MAX && text.all { it in 'A'..'Z' || it in 'a'..'z' || it in '0'..'9' || it == '-' || it == '_' }
        return if (whole) text else ""
    }
}
