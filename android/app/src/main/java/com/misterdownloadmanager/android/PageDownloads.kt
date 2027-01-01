package com.misterdownloadmanager.android

/**
 * Where the downloads a tab's page starts go (#3964).
 *
 * At a page's first download the browser's screen closes, to show MDM's question about it, and the
 * page goes on without a screen. One that starts several (Google Drive gives a big folder as
 * several zip files) starts the rest then: they used to go to the closed screen, so nowhere.
 * They go to MDM itself, which asks about each, as about the first.
 *
 * With no screen the person can't stop the page, so no more than [most] are taken until the page
 * starts one with a screen again. Plain Kotlin, so it can be checked on a computer's JVM.
 */
class PageDownloads(private val most: Int = 50) {
    enum class To {
        /** The browser's screen, which says what is wrong, or goes to MDM's question. */
        SCREEN,

        /** MDM itself. */
        MDM,

        /** Nowhere: the page started too many with nobody looking at it. */
        NOWHERE,
    }

    private var unseen = 0

    /** The page starts a download; `screen`: the browser has a screen to give it to. */
    fun next(screen: Boolean): To = when {
        screen -> {
            unseen = 0
            To.SCREEN
        }
        unseen < most -> {
            unseen++
            To.MDM
        }
        else -> To.NOWHERE
    }

    companion object {
        /** Prefer Content-Disposition (RFC 6266, `filename*` first). Null lets MDM ask the server. */
        fun name(url: String, disposition: String?, guess: () -> String): String? {
            if (disposition != null) {
                Regex("filename\\*\\s*=\\s*([^']*)'[^']*'([^;]+)", RegexOption.IGNORE_CASE).find(disposition)?.let { m ->
                    val charset = m.groupValues[1].ifBlank { "UTF-8" }
                    runCatching { java.net.URLDecoder.decode(m.groupValues[2].trim().replace("+", "%2B"), charset) }
                        .getOrNull()?.takeIf { it.isNotBlank() }?.let { return it }
                }
                Regex("filename\\s*=\\s*\"([^\"]+)\"", RegexOption.IGNORE_CASE).find(disposition)?.let { return it.groupValues[1] }
                Regex("filename\\s*=\\s*([^;\\s]+)", RegexOption.IGNORE_CASE).find(disposition)?.let { return it.groupValues[1] }
            }
            val name = guess()
            // A link like /files/example.iso/download can get a made-up .bin name.
            // Passing that name to MDM would skip its check for the real file name.
            if (name.equals("download.bin", ignoreCase = true) || name.equals("downloadfile.bin", ignoreCase = true)) {
                val path = runCatching { java.net.URI(url).rawPath }.getOrNull()
                if (path?.trimEnd('/')?.endsWith("/download", ignoreCase = true) == true) return null
            }
            return name
        }
    }
}
