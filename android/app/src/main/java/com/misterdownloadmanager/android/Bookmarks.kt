package com.misterdownloadmanager.android

import java.io.InputStream
import java.io.PushbackInputStream
import java.io.Reader
import java.nio.charset.CharacterCodingException
import java.nio.charset.Charset
import java.nio.charset.CodingErrorAction
import java.text.Normalizer
import java.util.concurrent.atomic.AtomicLong

/** What the browser's bookmarks are made of. An item never changes: a change makes a new tree ([BookmarkTree]). */
sealed interface BookmarkItem {
    /** Its number while the app runs; the file has none. */
    val id: Long
    val name: String

    /** When it was made, in seconds since 1970; 0 when not known. */
    val added: Long
}

data class Bookmark(
    override val id: Long,
    override val name: String,
    val url: String,
    override val added: Long = 0,
) : BookmarkItem

data class BookmarkFolder(
    override val id: Long,
    override val name: String,
    val children: List<BookmarkItem> = emptyList(),
    override val added: Long = 0,
) : BookmarkItem {
    /** How many bookmarks are in it, its folders' included. */
    fun count(): Int = children.sumOf { if (it is BookmarkFolder) it.count() else 1 }

    /** How many items are in it, its folders and theirs included. */
    fun items(): Int = children.sumOf { if (it is BookmarkFolder) 1 + it.items() else 1 }

    /** How many letters their names and addresses have. */
    fun letters(): Long = children.sumOf {
        it.name.length + when (it) {
            is Bookmark -> it.url.length.toLong()
            is BookmarkFolder -> it.letters()
        }
    }
}

/** All the bookmarks. [root] is the list itself: it has no name, and can't be moved or deleted. */
class BookmarkTree(val root: BookmarkFolder = BookmarkFolder(ROOT, "")) {
    class Hit(val item: BookmarkItem, val path: List<BookmarkFolder>)

    /** `over`: what wasn't taken because the list is full. */
    class Merged(val tree: BookmarkTree, val added: Int, val same: Int, val over: Int)

    val isEmpty: Boolean get() = root.children.isEmpty()

    fun folder(id: Long): BookmarkFolder? = find(id) as? BookmarkFolder

    fun find(id: Long): BookmarkItem? {
        fun look(at: BookmarkItem): BookmarkItem? =
            if (at.id == id) at else (at as? BookmarkFolder)?.children?.firstNotNullOfOrNull { look(it) }
        return look(root)
    }

    /** The folder `id` is in; null for the root, and for what isn't here. */
    fun parent(id: Long): BookmarkFolder? {
        fun look(at: BookmarkFolder): BookmarkFolder? =
            if (at.children.any { it.id == id }) at
            else at.children.firstNotNullOfOrNull { c -> (c as? BookmarkFolder)?.let { look(it) } }
        return look(root)
    }

    /** The first bookmark of this very address. */
    fun of(url: String): Bookmark? {
        fun look(at: BookmarkFolder): Bookmark? = at.children.firstNotNullOfOrNull {
            when (it) {
                is Bookmark -> it.takeIf { b -> b.url == url }
                is BookmarkFolder -> look(it)
            }
        }
        return look(root)
    }

    fun add(item: BookmarkItem, into: Long): BookmarkTree = edit(into) { it.copy(children = it.children + item) }

    fun remove(id: Long): BookmarkTree {
        val from = parent(id) ?: return this
        return edit(from.id) { f -> f.copy(children = f.children.filter { it.id != id }) }
    }

    /** `item` in the place of the one with its number, moved to the end of folder `into` when it isn't there yet. */
    fun put(item: BookmarkItem, into: Long): BookmarkTree {
        val from = parent(item.id) ?: return this
        if (from.id == into) {
            return edit(into) { f -> f.copy(children = f.children.map { if (it.id == item.id) item else it }) }
        }
        // Never into itself or a folder inside it, which would take it out of the tree.
        if (into !in places(except = item.id).map { it.first.id }) return this
        return remove(item.id).add(item, into)
    }

    /** Every folder with its depth, the root first, without `except` and what is in it: where an item can go. */
    fun places(except: Long? = null): List<Pair<BookmarkFolder, Int>> {
        val out = ArrayList<Pair<BookmarkFolder, Int>>()
        fun walk(f: BookmarkFolder, depth: Int) {
            if (f.id == except) return
            out += f to depth
            f.children.forEach { if (it is BookmarkFolder) walk(it, depth + 1) }
        }
        walk(root, 0)
        return out
    }

    /** The items under `from` whose name or address has every word of `words`, whatever their case and accents. */
    fun search(words: String, from: Long = ROOT): List<Hit> {
        val wanted = plain(words).split(' ').filter { it.isNotEmpty() }
        val out = ArrayList<Hit>()
        fun walk(f: BookmarkFolder, path: List<BookmarkFolder>) {
            for (c in f.children) {
                val text = plain(if (c is Bookmark) c.name + " " + c.url else c.name)
                if (wanted.all { it in text }) out += Hit(c, path)
                if (c is BookmarkFolder) walk(c, path + c)
            }
        }
        if (wanted.isNotEmpty()) folder(from)?.let { walk(it, emptyList()) }
        return out
    }

    /**
     * `other`'s items added to these: into the folder of the same name at the same place where
     * there is one, and without a bookmark whose address that folder has already. The same file
     * taken twice adds nothing the second time. The list grows to `most` items and `text` letters:
     * one that only just fits the phone's memory would end the app at every later start.
     */
    fun merge(other: BookmarkFolder, most: Int = BookmarkFile.MOST, text: Long = BookmarkFile.MOST_TEXT): Merged {
        var added = 0
        var same = 0
        var over = 0
        var items = root.items()
        var letters = root.letters()
        fun fits(length: Int): Boolean {
            if (items >= most || letters + length > text) return false
            items++
            letters += length
            return true
        }
        fun into(mine: BookmarkFolder, theirs: BookmarkFolder): BookmarkFolder {
            val children = ArrayList(mine.children)
            val known = children.filterIsInstance<Bookmark>().mapTo(HashSet()) { it.url }
            val folders = HashMap<String, Int>()
            children.forEachIndexed { i, c -> if (c is BookmarkFolder) folders.putIfAbsent(c.name, i) }
            for (c in theirs.children) {
                when (c) {
                    is Bookmark -> if (c.url in known) same++ else if (fits(c.name.length + c.url.length)) {
                        known += c.url
                        children += c
                        added++
                    } else over++
                    is BookmarkFolder -> {
                        val at = folders[c.name]
                        if (at != null) {
                            children[at] = into(children[at] as BookmarkFolder, c)
                        } else if (!fits(c.name.length)) {
                            over += 1 + c.items()
                        } else {
                            folders[c.name] = children.size
                            children += into(c.copy(children = emptyList()), c)
                        }
                    }
                }
            }
            return mine.copy(children = children)
        }
        val root = into(root, other)
        return Merged(BookmarkTree(root), added, same, over)
    }

    private fun edit(id: Long, change: (BookmarkFolder) -> BookmarkFolder): BookmarkTree {
        fun walk(f: BookmarkFolder): BookmarkFolder {
            if (f.id == id) return change(f)
            var other = false
            val children = f.children.map { c ->
                if (c is BookmarkFolder) walk(c).also { if (it !== c) other = true } else c
            }
            return if (other) f.copy(children = children) else f
        }
        val now = walk(root)
        return if (now === root) this else BookmarkTree(now)
    }

    companion object {
        const val ROOT = 0L
        private const val MAX_NAME = 1000

        /** The longest address a bookmark has; servers refuse longer ones. */
        const val MAX_ADDRESS = 8192
        private val ids = AtomicLong(ROOT)
        private val marks = Regex("\\p{Mn}+")
        private val web = Regex("^https?://[^/?#\\\\\\s]+.*", RegexOption.IGNORE_CASE)

        fun newId(): Long = ids.incrementAndGet()

        fun now(): Long = System.currentTimeMillis() / 1000

        /** A name on one line, without the spaces around it. */
        fun cleanName(name: String): String {
            val s = name.map { if (it.isISOControl() || it == '\u2028' || it == '\u2029') ' ' else it }.joinToString("").trim()
            if (s.length <= MAX_NAME) return s
            val end = if (s[MAX_NAME - 1].isHighSurrogate()) MAX_NAME - 1 else MAX_NAME
            return s.substring(0, end).trim()
        }

        /**
         * `text` as an address a bookmark may have, http or https only, else null: a bookmark of
         * another kind (javascript:, file:, a browser's own pages) could run in the page shown or
         * open nothing here.
         */
        fun webAddress(text: String): String? =
            text.filterNot { it.isISOControl() }.trim().replace(" ", "%20").takeIf { it.length <= MAX_ADDRESS && web.matches(it) }

        private fun plain(s: String): String =
            marks.replace(Normalizer.normalize(s, Normalizer.Form.NFKD), "").lowercase(java.util.Locale.ROOT)
    }
}

/**
 * The bookmarks file every browser imports and exports ("NETSCAPE-Bookmark-file-1", an HTML page
 * of nested lists). MDM keeps its own bookmarks in it too ([BookmarkStore]).
 */
object BookmarkFile {
    /**
     * What wasn't taken: `left`, not a web address; `over`, bookmarks and folders past the most
     * one file may bring, and addresses that are too long.
     */
    class Read(val root: BookmarkFolder, val left: Int, val over: Int)

    /** The most a list may hold, bookmarks and folders together, so that a broken file can't fill the phone's memory. */
    const val MOST = 100_000

    /** The most letters their names and addresses may have together. */
    const val MOST_TEXT = 16_000_000L

    /** Folders deeper than this put their bookmarks in the last one. */
    private const val DEEPEST = 100
    /** An address as the file writes it, where one letter may take several. */
    private const val LONGEST = 6 * BookmarkTree.MAX_ADDRESS

    fun write(root: BookmarkFolder, out: Appendable) {
        out.append("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n")
        out.append("<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n")
        out.append("<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n")
        // One item on a line: Chromium reads the file line by line.
        fun list(f: BookmarkFolder, depth: Int) {
            val pad = "    ".repeat(depth)
            out.append(pad).append("<DL><p>\n")
            for (c in f.children) {
                val date = if (c.added > 0) " ADD_DATE=\"${c.added}\"" else ""
                when (c) {
                    is Bookmark -> out.append("$pad    <DT><A HREF=\"").append(escaped(c.url))
                        .append("\"$date>").append(escaped(c.name)).append("</A>\n")
                    is BookmarkFolder -> {
                        out.append("$pad    <DT><H3$date>").append(escaped(c.name)).append("</H3>\n")
                        list(c, depth + 1)
                    }
                }
            }
            out.append(pad).append("</DL><p>\n")
        }
        list(root, 0)
    }

    fun text(root: BookmarkFolder): String = StringBuilder().also { write(root, it) }.toString()

    /**
     * A bookmarks file as folders and bookmarks; null when it isn't one. Read as it comes, so the
     * pictures browsers put in it (`ICON`) are never held in memory.
     */
    fun read(input: Reader, most: Int = MOST, text: Long = MOST_TEXT): Read? = Reading(input.buffered(), most, text).run()

    /**
     * [read] of a file from anywhere, `open`ed again when needed. UTF-8 as browsers write it now,
     * UTF-16 by its mark; what isn't UTF-8 is an old program's file, in the encoding it names or
     * else in windows-1252.
     */
    fun read(open: () -> InputStream): Read? {
        try {
            return open().use { raw ->
                val input = PushbackInputStream(raw.buffered(), 3)
                val head = ByteArray(3)
                var n = 0
                while (n < head.size) {
                    val got = input.read(head, n, head.size - n)
                    if (got < 0) break
                    n += got
                }
                input.unread(head, 0, n)
                val (a, b) = head[0].toInt() and 0xFF to (head[1].toInt() and 0xFF)
                val wide = n >= 2 && ((a == 0xFF && b == 0xFE) || (a == 0xFE && b == 0xFF))
                // Java's UTF-16 reads the mark itself; UTF-8 says when it isn't UTF-8.
                val decoder = (if (wide) Charsets.UTF_16 else Charsets.UTF_8).newDecoder()
                    .onMalformedInput(if (wide) CodingErrorAction.REPLACE else CodingErrorAction.REPORT)
                    .onUnmappableCharacter(CodingErrorAction.REPLACE)
                read(input.reader(decoder))
            }
        } catch (e: CharacterCodingException) {
            val named = open().use { it.buffered().reader(Charsets.ISO_8859_1).run { CharArray(2048).let { c -> String(c, 0, maxOf(0, read(c))) } } }
            return open().use { read(it.reader(encoding(named))) }
        }
    }

    private val charset = Regex("charset\\s*=\\s*[\"']?([A-Za-z0-9_.:-]{1,40})", RegexOption.IGNORE_CASE)

    private fun encoding(head: String): Charset {
        val name = charset.find(head)?.groupValues?.get(1)
        // UTF-8 and UTF-16 by name: it isn't, or its mark had said so.
        if (name != null && !name.startsWith("utf", ignoreCase = true)) {
            runCatching { Charset.forName(name) }.getOrNull()?.let { return it }
        }
        return Charset.forName("windows-1252")
    }

    private fun InputStream.reader(decoder: java.nio.charset.CharsetDecoder): Reader = java.io.InputStreamReader(this, decoder)

    private class Open(val name: String, val added: Long) {
        val children = ArrayList<Any>()

        fun done(id: Long): BookmarkFolder = BookmarkFolder(
            id,
            name,
            children.map { if (it is Open) it.done(BookmarkTree.newId()) else it as Bookmark },
            added,
        )
    }

    private class Reading(private val input: Reader, private val most: Int, private val mostText: Long) {
        private var c = input.read()
        private var ours = false
        private var taken = 0
        private var letters = 0L
        private var left = 0
        private var over = 0
        private val stack = arrayListOf(Open("", 0))

        /** Lists open deeper than the stack goes. */
        private var deeper = 0

        /** The folder just named, whose list comes next. */
        private var named: Open? = null

        /** The bookmark or folder whose name is being read: its tag (`a`, `h3`), its text, address and date. */
        private var tag = ""
        private val text = StringBuilder()
        private var href = ""
        private var cut = false
        private var date = 0L

        private fun next() {
            c = input.read()
        }

        fun run(): Read? {
            while (c != -1) {
                if (c != '<'.code) {
                    keep(c.toChar())
                    next()
                    continue
                }
                next()
                when {
                    c == '!'.code -> declaration()
                    c == '/'.code -> {
                        next()
                        val name = word()
                        skipTo('>')
                        closed(name)
                    }
                    c != -1 && c.toChar().isLetter() -> opened(word())
                    else -> keep('<')
                }
            }
            finish()
            return if (ours) Read(stack[0].done(BookmarkTree.ROOT), left, over) else null
        }

        private fun keep(ch: Char) {
            if (tag.isNotEmpty() && text.length < 10_000) text.append(ch)
        }

        private fun word(): String {
            val s = StringBuilder()
            while (c != -1 && c.toChar().isLetterOrDigit()) {
                if (s.length < 20) s.append(c.toChar().lowercaseChar())
                next()
            }
            return s.toString()
        }

        private fun skipTo(end: Char) {
            while (c != -1 && c != end.code) next()
            next()
        }

        /** `<!DOCTYPE …>`, which says that it is a bookmarks file, or a comment. */
        private fun declaration() {
            next()
            val s = StringBuilder()
            val comment = c == '-'.code
            while (c != -1) {
                s.append(c.toChar())
                val over = c == '>'.code && (!comment || (s.length >= 5 && s.endsWith("-->")))
                next()
                if (over) break
                // Only the end of a comment, and the start of a declaration, are looked at.
                if (comment && s.length > 64) s.delete(5, s.length - 3) else if (s.length > 200) s.setLength(200)
            }
            if (!comment && s.contains("netscape-bookmark-file", ignoreCase = true)) ours = true
        }

        /** A tag's attributes, up to its end: only an address and a date are kept. */
        private fun attributes(): Map<String, String> {
            val out = HashMap<String, String>()
            while (c != -1 && c != '>'.code) {
                val name = StringBuilder()
                while (c != -1 && c != '='.code && c != '>'.code && !c.toChar().isWhitespace()) {
                    if (name.length < 20) name.append(c.toChar().lowercaseChar())
                    next()
                }
                while (c != -1 && c.toChar().isWhitespace()) next()
                if (c != '='.code) continue
                next()
                while (c != -1 && c.toChar().isWhitespace()) next()
                val quote = c.takeIf { it == '"'.code || it == '\''.code }
                if (quote != null) next()
                val key = name.toString()
                val wanted = key == "href" || key == "add_date"
                val value = StringBuilder()
                while (c != -1 && (if (quote != null) c != quote else c != '>'.code && !c.toChar().isWhitespace())) {
                    if (wanted && value.length <= LONGEST) value.append(c.toChar())
                    next()
                }
                if (quote != null) next()
                if (wanted) out[key] = unescaped(value.toString())
                if (key == "href" && value.length > LONGEST) out["cut"] = ""
            }
            next()
            return out
        }

        private fun opened(name: String) {
            val with = attributes()
            when (name) {
                "a", "h3" -> {
                    finish()
                    tag = name
                    href = with["href"].orEmpty()
                    cut = "cut" in with
                    date = seconds(with["add_date"])
                }
                "dl" -> {
                    finish()
                    val into = named
                    named = null
                    if (stack.size > DEEPEST) {
                        // Its bookmarks go in the folder it is in (where it was the last put).
                        if (into != null) {
                            stack.last().children.run { removeAt(size - 1) }
                            taken--
                        }
                        deeper++
                    } else stack += into ?: stack.last()
                }
                "dt", "dd", "hr" -> finish()
            }
        }

        private fun closed(name: String) {
            when (name) {
                "a", "h3" -> finish()
                "dl" -> {
                    finish()
                    named = null
                    if (deeper > 0) deeper-- else if (stack.size > 1) stack.removeAt(stack.size - 1)
                }
            }
        }

        /** The bookmark or folder being read is whole. */
        private fun finish() {
            if (tag.isEmpty()) return
            val name = BookmarkTree.cleanName(unescaped(text.toString()))
            val into = stack.last().children
            named = null
            if (tag == "h3") {
                if (fits(name.length)) named = Open(name, date).also { into += it } else over++
            } else {
                val url = if (cut) null else BookmarkTree.webAddress(href)
                when {
                    url != null -> {
                        val shown = name.ifEmpty { url.take(200) }
                        if (fits(shown.length + url.length)) into += Bookmark(BookmarkTree.newId(), shown, url, date) else over++
                    }
                    // A web address after all, too long to keep.
                    (cut || href.length > BookmarkTree.MAX_ADDRESS) && href.trimStart().startsWith("http", ignoreCase = true) -> over++
                    else -> left++
                }
            }
            tag = ""
            text.setLength(0)
        }

        private fun fits(length: Int): Boolean {
            if (taken >= most || letters + length > mostText) return false
            taken++
            letters += length
            return true
        }

        /** Some programs write milliseconds or microseconds where seconds belong. */
        private fun seconds(s: String?): Long {
            var n = s?.trim()?.toLongOrNull() ?: return 0
            while (n > 99_999_999_999) n /= 1000
            return n.coerceAtLeast(0)
        }
    }

    private fun escaped(s: String): String =
        s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;")

    private val entity = Regex("&(#[0-9]{1,7}|#[xX][0-9a-fA-F]{1,6}|amp|lt|gt|quot|apos|nbsp);")

    private fun unescaped(s: String): String = if ('&' !in s) s else entity.replace(s) { m ->
        val e = m.groupValues[1]
        when (e) {
            "amp" -> "&"
            "lt" -> "<"
            "gt" -> ">"
            "quot" -> "\""
            "apos" -> "'"
            "nbsp" -> " "
            else -> {
                val code = if (e[1] == 'x' || e[1] == 'X') e.drop(2).toInt(16) else e.drop(1).toInt()
                if (code in 1..0x10FFFF && code !in 0xD800..0xDFFF) String(Character.toChars(code)) else m.value
            }
        }
    }
}
