package com.misterdownloadmanager.android

/**
 * What a page asked for that may be its video ([PageVideos]): addresses only, noted as the page's
 * own requests go by; nothing is asked of a site here. At most [MAX] addresses, so a page open for
 * hours stays small. Called from WebView's request threads and the main one.
 */
internal class PageNotes(private val clock: () -> Long) {
    enum class Kind { STREAM, FILE, MAYBE }

    data class Ask(
        val url: String,
        val kind: Kind,
        val referer: String? = null,
        val origin: String? = null,
        /** Asked by a script (`fetch`, `XMLHttpRequest`), not by a `<video>`. */
        val fetched: Boolean = false,
        /** Named by a page's script only; `referer` is then its frame's origin. */
        val claimed: Boolean = false,
        internal val at: Long = 0,
        internal val part: Int = 0,
    )

    data class Source(val url: String, val label: String)

    data class Player(
        val sources: List<Source>,
        val streamed: Boolean,
        val height: Int,
        val length: Double,
        val keys: Boolean,
        val quiet: Boolean,
    )

    private val asks = LinkedHashMap<String, Ask>()
    private val hosts = LinkedHashSet<String>()
    private val players = LinkedHashMap<String, List<Player>>()

    /** Counts the page's own moves (`history.pushState`): a video of the part before isn't offered. */
    private var part = 0

    @Synchronized
    fun clear() {
        asks.clear()
        hosts.clear()
        players.clear()
        part = 0
    }

    /**
     * The page moved to another of its addresses without loading one. What it asked for before is
     * the last address's, but for the moment before this call (the next video's playlist may be
     * asked for first). It is kept: a player may only have written its place into the address.
     */
    @Synchronized
    fun moved() {
        part++
        val since = clock() - MOMENT
        for (e in asks.entries) if (e.value.at >= since) e.setValue(e.value.copy(part = part))
    }

    /** A request of the page's that wasn't blocked. */
    @Synchronized
    fun request(address: String, method: String, headers: Map<String, String>): Boolean {
        host(address)?.let { if (hosts.size < MAX_HOSTS) hosts.add(it) }
        if (method != "GET") return false
        fun header(name: String) = headers.entries.firstOrNull { it.key.equals(name, ignoreCase = true) }?.value
        val range = header("Range")
        val element = range == "bytes=0-" || header("Accept-Encoding")?.contains("identity;q=1") == true
        val kind = kind(address, header("Accept").orEmpty()) ?: return false
        if (kind == Kind.MAYBE && (element || range != null)) return false
        return add(Ask(address, kind, header("Referer"), header("Origin"), fetched = kind == Kind.FILE && !element))
    }

    /** What the script in the frame at `origin` said of its players and of the playlists it asked for. */
    @Synchronized
    fun said(frame: String, origin: String?, seen: List<Player>, asked: List<String>) {
        if (frame !in players && players.size >= MAX_FRAMES) return
        players[frame] = seen
        val from = origin?.takeIf { it.startsWith("http") }?.let { "$it/" }
        for (s in seen.flatMap { it.sources }) {
            val kind = if (kind(s.url, "") == Kind.STREAM) Kind.STREAM else Kind.FILE
            val known = asks[s.url]
            if (known == null) add(Ask(s.url, kind, from, claimed = true))
            // A player's own file, whoever asked for it.
            else if (known.kind != Kind.STREAM) asks[s.url] = known.copy(kind = kind, fetched = false)
        }
        for (a in asked) {
            val kind = kind(a, "")
            if (a !in asks && (kind == Kind.STREAM || kind == Kind.MAYBE)) add(Ask(a, kind, from, claimed = true))
        }
    }

    private fun add(ask: Ask): Boolean {
        if (ask.url.length > MAX_ADDRESS || !(ask.url.startsWith("http://") || ask.url.startsWith("https://"))) return false
        val known = asks[ask.url]
        if (known != null) {
            // Asked again: the part of the page shown now plays it. A request says more than a script.
            val better = if (known.claimed && !ask.claimed) ask.copy(fetched = ask.fetched && known.fetched) else known
            asks[ask.url] = better.copy(at = clock(), part = part)
            return false
        }
        if (asks.size >= MAX) {
            val out = asks.values.firstOrNull { it.kind == Kind.MAYBE } ?: asks.values.firstOrNull { it.fetched } ?: asks.values.first()
            asks.remove(out.url)
        }
        asks[ask.url] = ask.copy(at = clock(), part = part)
        return ask.kind != Kind.MAYBE
    }

    @Synchronized
    fun players(): List<Player> = players.values.flatten().take(MAX_PLAYERS)

    @Synchronized
    fun hosts(): List<String> = hosts.toList()

    /** The addresses of the page's part shown; the ones before it only while a player still plays. */
    @Synchronized
    fun asks(): List<Ask> {
        val now = asks.values.filter { it.part == part }
        if (now.any { it.kind != Kind.MAYBE } || players().none { it.streamed || it.sources.isNotEmpty() }) return now
        val last = asks.values.filter { it.kind != Kind.MAYBE }.maxOfOrNull { it.part } ?: return now
        return asks.values.filter { it.part >= last }
    }

    /** Whether there is something to look at: a playlist, a player's file, a protected player. */
    fun found(): Boolean = asks().any { it.kind == Kind.STREAM || it.kind == Kind.FILE } || players().any { it.keys } ||
        (asks().isNotEmpty() && players().any { it.streamed })

    companion object {
        const val MAX = 60
        const val MAX_HOSTS = 200
        const val MAX_FRAMES = 30
        const val MAX_PLAYERS = 40
        const val MAX_ADDRESS = 8192
        const val MOMENT = 2000L

        private val STREAMS = setOf("m3u8", "mpd")
        private val FILES = setOf("mp4", "webm", "mov", "m4v", "mkv")
        /** A stream's pieces, and what is never a video. */
        private val NEVER = setOf(
            "ts", "m4s", "m4f", "cmfv", "cmfa", "cmft", "m4a", "aac", "mp3", "vtt", "srt", "key", "bin",
            "js", "mjs", "css", "json", "wasm", "map", "html", "htm", "svg", "png", "jpg", "jpeg", "gif", "webp",
            "avif", "ico", "woff", "woff2", "ttf", "otf",
        )
        private val PIECE = Regex("[?&](?:range|bytestart|byterange)=", RegexOption.IGNORE_CASE)
        private val PLAYLIST = Regex("m3u8|mpd|hls|dash(?!board)|manifest|playlist|master", RegexOption.IGNORE_CASE)

        /** What an address may be, by its own words; null: no video's. */
        fun kind(url: String, accept: String): Kind? {
            if (!url.startsWith("http://") && !url.startsWith("https://")) return null
            val whole = url.substringBefore('#')
            val path = whole.substringBefore('?').substringAfter("://").substringAfter('/', "")
            val ext = path.substringAfterLast('/').substringAfterLast('.', "").lowercase()
            return when {
                ext in STREAMS -> Kind.STREAM
                ext in NEVER || PIECE.containsMatchIn(whole) -> null
                ext in FILES || accept.startsWith("video/") -> Kind.FILE
                PLAYLIST.containsMatchIn(path + "?" + whole.substringAfter('?', "")) -> Kind.MAYBE
                else -> null
            }
        }

        fun host(url: String): String? =
            url.substringAfter("://", "").substringBefore('/').substringBefore('?').substringBefore('#').substringAfterLast('@')
                .replace(Regex(":\\d+$"), "").lowercase().ifEmpty { null }
    }
}
