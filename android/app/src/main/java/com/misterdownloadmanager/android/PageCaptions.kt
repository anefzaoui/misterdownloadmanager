package com.misterdownloadmanager.android

/**
 * The caption files a page asked for (#2736): a page's own player often loads them itself, so
 * they are nowhere in the page or in the stream yt-dlp reads. They go to Download video with the
 * video, as the desktop's browser add-on sends them; which of them are a video's captions, and
 * in what language, is the app's to say (phonebrowser.rs, `captions`).
 *
 * Told by an address's ending alone: WebView doesn't show what an answer's type is. Asked from
 * WebView's threads. Plain Kotlin (no Android class), so it can be checked on a computer's JVM.
 */
class PageCaptions {
    /** A caption file's address, and what the page sent with its request. */
    data class Asked(val url: String, val referer: String?, val origin: String?)

    private val asked = LinkedHashMap<String, Asked>()

    /** The page asked for `url`, with `headers`: kept when it is a caption file's, [MOST] at most. */
    @Synchronized
    fun requested(url: String, headers: Map<String, String>?) {
        if (!isCaption(url) || url in asked || asked.size >= MOST) return
        fun sent(name: String) = headers?.entries?.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
        asked[url] = Asked(url, sent("Referer"), sent("Origin"))
    }

    /** Another page: none of its captions yet. */
    @Synchronized
    fun clear() = asked.clear()

    /** Those of the page so far, in the order it asked for them. */
    @Synchronized
    fun all(): List<Asked> = asked.values.toList()

    companion object {
        /** A stream's captions can come in many small pieces: kept to a number no page's files reach. */
        const val MOST = 200

        private val ENDINGS = listOf(".vtt", ".srt", ".ass", ".ssa", ".ttml", ".dfxp")

        /** Whether `url` is a web address ending as a caption file's does. */
        fun isCaption(url: String): Boolean {
            if (!url.startsWith("http://") && !url.startsWith("https://")) return false
            val path = url.substringBefore('#').substringBefore('?').lowercase()
            return ENDINGS.any { path.endsWith(it) }
        }

        /** What an address says of where in the same video it starts, not of which video it is. */
        private val PLACE = setOf("t", "time", "start", "seek", "position", "autoplay", "muted")

        /**
         * Whether a page moving from address `from` to `to` by itself (`history.pushState`,
         * `replaceState`) still shows the same video, so its stream and captions stay: the same
         * path, or one with a title or a `/` put after it, and no value of the query changed but
         * the place in the video. Another one (`/watch?v=1`, `/watch?v=2`) starts with neither.
         */
        fun sameVideo(from: String, to: String): Boolean {
            fun path(url: String) = url.substringBefore('#').substringBefore('?').trimEnd('/')
            fun query(url: String) = url.substringBefore('#').substringAfter('?', "").split('&')
                .filter { it.isNotEmpty() }
                .associate { it.substringBefore('=').lowercase() to it.substringAfter('=', "") }
            val (a, b) = listOf(path(from), path(to)).sortedBy { it.length }
            if (a != b && !b.startsWith("$a-")) return false
            val (old, new) = query(from) to query(to)
            return old.all { (name, value) -> name in PLACE || new[name].let { it == null || it == value } }
        }

        /**
         * The page's own `<track>` captions, asked of it when Video found is tapped (a player adds
         * them as it starts): those of the video that plays, else of the one that played, else of
         * every video. An array of `track` (true), `url`, `lang`, `name`.
         */
        val TRACKS_JS = """
            (function(){
              var vs = Array.from(document.querySelectorAll('video'));
              var on = vs.filter(function(v){ return !v.paused; });
              if (!on.length) on = vs.filter(function(v){ return v.currentTime > 0; });
              if (!on.length) on = vs;
              var out = [];
              on.forEach(function(v){ v.querySelectorAll('track').forEach(function(t){
                if (out.length < 32 && t.src && (t.kind === 'subtitles' || t.kind === 'captions'))
                  out.push({ track: true, url: t.src, lang: t.srclang, name: t.label }); }); });
              return out;
            })()
        """.trimIndent()
    }
}
