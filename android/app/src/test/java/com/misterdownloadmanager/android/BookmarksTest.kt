package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.random.Random

/** The browser's bookmarks: the tree, the file every browser reads, and where MDM keeps them. */
class BookmarksTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val now = Executor { it.run() }

    private fun mark(name: String, url: String, added: Long = 0) = Bookmark(BookmarkTree.newId(), name, url, added)

    private fun dir(name: String, vararg items: BookmarkItem, added: Long = 0) =
        BookmarkFolder(BookmarkTree.newId(), name, items.toList(), added)

    private fun tree(vararg items: BookmarkItem) = BookmarkTree(BookmarkFolder(BookmarkTree.ROOT, "", items.toList()))

    private fun read(text: String, most: Int = BookmarkFile.MOST) = BookmarkFile.read(text.reader(), most)

    /** What a person sees of them: names, addresses, dates and folders, without the numbers. */
    private fun shown(f: BookmarkFolder): String = f.children.joinToString(", ", "[", "]") {
        when (it) {
            is Bookmark -> "${it.name}=${it.url}@${it.added}"
            is BookmarkFolder -> "${it.name}@${it.added}${shown(it)}"
        }
    }

    private val top = "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n"

    // ---- the file ----

    @Test
    fun `what is written reads back the same, whatever the names hold`() {
        val bits = listOf("a", "Z", " ", "&", "<", ">", "\"", "'", "&amp;", "</A>", "<DL>", "&#39;", "é", "ا", "日本", "😀", "=", "/", ";", "-->")
        val r = Random(20261224)
        fun name(): String = BookmarkTree.cleanName(buildString { repeat(1 + r.nextInt(8)) { append(bits.random(r)) } }).ifEmpty { "x" }
        fun items(depth: Int): Array<BookmarkItem> = Array(r.nextInt(5)) {
            if (depth < 5 && r.nextInt(3) == 0) dir(name(), *items(depth + 1), added = r.nextLong(2_000_000_000))
            else mark(name(), "https://${r.nextInt(99)}.example/?a=1&b=\"${r.nextInt()}\"&amp;<>'#x", r.nextLong(2_000_000_000))
        }
        repeat(300) {
            val t = tree(*items(0))
            val back = read(BookmarkFile.text(t.root))!!
            assertEquals(shown(t.root), shown(back.root))
            assertEquals(0, back.left)
        }
    }

    /** The files in src/test/resources: MDM's own, and what Firefox made of it. */
    private fun fixture(name: String) = javaClass.getResource("/bookmarks/$name")!!.readText()

    private fun sample() = tree(
        dir(
            "Reading & <notes>",
            mark("\"Quoted\" & <b>", "https://site.example/a?x=1&y=2#part", 1_766_500_000),
            dir("Empty", added = 1_766_500_001),
            dir("مجلد", mark("日本語のページ", "https://xn--wgv71a.example/%E6%97%A5", 1_766_500_002), added = 1_766_500_003),
            added = 1_766_500_004,
        ),
        mark("Plain page", "http://10.0.2.2:8090/", 1_766_500_005),
    )

    @Test
    fun `MDM's own file stays as other browsers were seen to read it`() {
        assertEquals(fixture("mdm.html").replace("\r\n", "\n"), BookmarkFile.text(sample().root))
    }

    @Test
    fun `Firefox's own export of the same bookmarks reads the same`() {
        val back = read(fixture("firefox.html"))!!
        val found = BookmarkTree(back.root)
        // Firefox has its own folders around them (its menu, its toolbar).
        val home = back.root.children.let { all ->
            if (all.any { it.name == "Reading & <notes>" }) back.root
            else found.places().first { p -> p.first.children.any { it.name == "Reading & <notes>" } }.first
        }
        val mine = home.children.filter { it.name == "Reading & <notes>" || it.name == "Plain page" }
        assertEquals(shown(sample().root), shown(BookmarkFolder(0, "", mine)))
    }

    @Test
    fun `a Chromium file, with its bar, pictures and upper case`() {
        val r = read(
            "<!DOCTYPE NETSCAPE-Bookmark-file-1>\r\n<!-- This is an automatically generated file.\r\n     It will be read and overwritten.\r\n     DO NOT EDIT! -->\r\n" +
                "<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\r\n<TITLE>Bookmarks</TITLE>\r\n<H1>Bookmarks</H1>\r\n<DL><p>\r\n" +
                "    <DT><H3 ADD_DATE=\"1700000000\" LAST_MODIFIED=\"0\" PERSONAL_TOOLBAR_FOLDER=\"true\">Bookmarks bar</H3>\r\n    <DL><p>\r\n" +
                "        <DT><A HREF=\"https://one.example/\" ADD_DATE=\"1700000001\" ICON=\"data:image/png;base64,iVBORw0KGgo=\">One &amp; only</A>\r\n    </DL><p>\r\n" +
                "    <DT><A HREF=\"https://two.example/\" ADD_DATE=\"1700000002\">Two</A>\r\n</DL><p>\r\n",
        )!!
        assertEquals(
            "[Bookmarks bar@1700000000[One & only=https://one.example/@1700000001], Two=https://two.example/@1700000002]",
            shown(r.root),
        )
    }

    @Test
    fun `untidy files - no quotes, no end tags, notes, milliseconds, an empty folder before a page`() {
        val r = read(
            top + "<dl><dt><h3>Empty</h3><dt><a href=https://a.example/x add_date='1700000000123'>A<DD>a note with <b>tags</b>" +
                "<dt><a tags=\"x > y\" href='HTTPS://B.example/ path'>a < <i>b</i></a><hr><dt><a href=\"https://c.example/\"></a></dl>",
        )!!
        assertEquals(
            "[Empty@0[], A=https://a.example/x@1700000000, a < b=HTTPS://B.example/%20path@0, https://c.example/=https://c.example/@0]",
            shown(r.root),
        )
    }

    @Test
    fun `only web addresses come in, and the rest is counted`() {
        val others = listOf("javascript:alert(1)", " JavaScript:alert(1)", "java\nscript:alert(1)", "place:sort=8", "chrome://settings", "file:///sdcard/a.html", "data:text/html,hi", "https://", "https:///x", "about:blank", "")
        val r = read(top + "<DL><p>" + others.joinToString("") { "<DT><A HREF=\"$it\">x</A>\n" } + "<DT><A HREF=\"https://ok.example\">ok</A></DL>")!!
        assertEquals("[ok=https://ok.example@0]", shown(r.root))
        assertEquals(others.size, r.left)
    }

    @Test
    fun `another file isn't taken for bookmarks`() {
        assertNull(read(""))
        assertNull(read("<!DOCTYPE html><html><body><a href=\"https://a.example/\">a</a></body></html>"))
        assertNull(read("\u0000\u0001PK<<<<!<!-"))
        assertNotNull(read(top))
    }

    @Test
    fun `a file cut anywhere gives what came before the cut and never fails`() {
        val whole = BookmarkFile.text(sample().root)
        for (i in whole.indices) read(whole.substring(0, i))?.let { assertTrue(it.root.count() <= 3) }
    }

    @Test
    fun `a huge or endless file is held to a limit`() {
        val many = top + "<DL>" + "<DT><A HREF=\"https://a.example/\">a</A>\n".repeat(50) + "</DL>"
        assertEquals(20, read(many, most = 20)!!.root.children.size)
        assertEquals(30, read(many, most = 20)!!.over)
        assertEquals(0, read(many, most = 20)!!.left)
        // Folders in folders without end: the bookmark is kept, the depth isn't.
        val deep = top + "<DL>" + "<DT><H3>f</H3><DL>".repeat(20_000) + "<DT><A HREF=\"https://a.example/\">a</A>"
        val r = read(deep)!!
        assertEquals(1, r.root.count())
        assertTrue(BookmarkTree(r.root).places().last().second <= 100)
    }

    /** `head`, then `line` again and again, `times` of it: a file too big to hold. */
    private fun long(head: String, line: String, times: Int) = object : java.io.Reader() {
        private var at = 0L
        override fun close() {}
        override fun read(to: CharArray, off: Int, len: Int): Int {
            val end = head.length + line.length.toLong() * times
            if (at >= end) return -1
            val n = minOf(len.toLong(), end - at).toInt()
            for (i in 0 until n) {
                val p = at + i
                to[off + i] = if (p < head.length) head[p.toInt()] else line[((p - head.length) % line.length).toInt()]
            }
            at += n
            return n
        }
    }

    @Test
    fun `a million folders are held to the same limit, and the rest is counted`() {
        for (line in listOf("<DT><H3>f</H3>\n", "<DT><H3>f</H3><DL></DL>\n")) {
            val r = BookmarkFile.read(long("$top<DL>", line, 1_000_000))!!
            assertEquals(BookmarkFile.MOST, r.root.items())
            assertEquals(1_000_000 - BookmarkFile.MOST, r.over)
            assertEquals(0, r.left)
        }
        // One in the other, and lists without a name.
        val deep = BookmarkFile.read(long("$top<DL>", "<DT><H3>f</H3><DL>", 1_000_000))!!
        assertTrue(deep.root.items() <= 101)
        assertEquals(0, BookmarkFile.read(long(top, "<DL>", 1_000_000))!!.root.items())
    }

    @Test
    fun `an address of a megabyte isn't kept, and one browsers use is`() {
        fun one(url: String) = read("$top<DL><DT><A HREF=\"$url\">x</A><DT><A HREF=\"https://ok.example/\">ok</A></DL>")!!
        val big = one("https://a.example/" + "a".repeat(1 shl 20))
        assertEquals("[ok=https://ok.example/@0]", shown(big.root))
        assertEquals(1, big.over)
        // Cut where it stops being read, it could look short again.
        assertEquals(1, one("https://a.example/" + "&#0000097;".repeat(100_000)).over)
        assertEquals(1, one("data:text/html," + "a".repeat(1 shl 20)).left)
        val fits = "https://a.example/" + "a".repeat(BookmarkTree.MAX_ADDRESS - 18)
        assertEquals(2, one(fits).root.count())
        assertEquals(1, one(fits + "a").root.count())
    }

    @Test
    fun `the letters of all of them together have a limit too`() {
        val line = "<DT><A HREF=\"https://a.example/${"a".repeat(8000)}\">x</A>\n"
        val r = BookmarkFile.read(long("$top<DL>", line, 10_000))!!
        assertTrue(r.root.letters() <= BookmarkFile.MOST_TEXT)
        assertEquals(10_000, r.root.count() + r.over)
        assertTrue(r.over > 0)
    }

    @Test
    fun `files in the encodings browsers and old programs write`() {
        val page = "$top<DL><DT><A HREF=\"https://a.example/\">Café – “été” €</A></DL>"
        val want = "[Café – “été” €=https://a.example/@0]"
        fun of(bytes: ByteArray) = shown(BookmarkFile.read { bytes.inputStream() }!!.root)
        assertEquals(want, of(page.toByteArray()))
        assertEquals(want, of(("\uFEFF" + page).toByteArray()))
        assertEquals(want, of(("\uFEFF" + page).toByteArray(Charsets.UTF_16LE)))
        assertEquals(want, of(("\uFEFF" + page).toByteArray(Charsets.UTF_16BE)))
        assertEquals(want, of(page.toByteArray(charset("windows-1252"))))
        // It says UTF-8 and isn't.
        assertEquals(want, of(page.replace("<TITLE>", "<META CONTENT=\"text/html; charset=UTF-8\"><TITLE>").toByteArray(charset("windows-1252"))))
        val russian = "$top<META CONTENT=\"text/html; charset=windows-1251\"><DL><DT><A HREF=\"https://a.example/\">Закладки</A></DL>"
        assertEquals("[Закладки=https://a.example/@0]", of(russian.toByteArray(charset("windows-1251"))))
        // The letter that isn't UTF-8 far into the file.
        val far = "$top<DL>${"<DT><A HREF=\"https://b.example/\">b</A>".repeat(5000)}<DT><A HREF=\"https://a.example/\">é</A></DL>"
        assertTrue(of(far.toByteArray(charset("windows-1252"))).endsWith("é=https://a.example/@0]"))
        assertNull(BookmarkFile.read { ByteArray(0).inputStream() })
        assertNull(BookmarkFile.read { byteArrayOf(-1).inputStream() })
        assertNull(BookmarkFile.read { byteArrayOf(-1, -2).inputStream() })
    }

    // ---- the tree ----

    @Test
    fun `importing file after file doesn't grow the list past its limit`() {
        fun file(n: Int) = dir("", *Array(10) { mark("m", "https://a.example/$n/$it") }, dir("f$n", mark("in", "https://b.example/")))
        var t = BookmarkTree()
        var over = 0
        repeat(5) { t = t.merge(file(it), most = 25).also { m -> over += m.over }.tree }
        assertEquals(25, t.root.items())
        assertEquals(5 * 12 - 25, over)
        val byText = BookmarkTree().merge(file(0), text = 60)
        assertTrue(byText.tree.root.letters() <= 60 && byText.over > 0)
        // What is there already is still known as such.
        assertEquals(11, t.merge(file(0), most = 25).same)
    }

    @Test
    fun `fifty thousand bookmarks are kept, found and changed`() {
        val store = File(folder.root, "b.html")
        val s = BookmarkStore(store, now) { throw AssertionError("trouble") }
        s.change { t -> t.merge(dir("", *Array(500) { f -> dir("f$f", *Array(100) { mark("page $f-$it", "https://a.example/$f/$it") }) })).tree }
        val next = BookmarkStore(store, now) {}
        assertEquals(50_000, next.tree().root.count())
        val hit = next.tree().search("page 499-99").single()
        next.change { it.remove(hit.item.id) }
        assertEquals(49_999, BookmarkStore(store, now) {}.tree().root.count())
    }

    @Test
    fun `importing the same file twice adds nothing the second time`() {
        val mine = tree(mark("Mine", "https://two.example/"), dir("Work", mark("One", "https://one.example/")))
        val theirs = dir("", mark("Two", "https://two.example/"), dir("Work", mark("One again", "https://one.example/"), mark("Three", "https://three.example/"), dir("Deep", mark("Four", "https://four.example/"))))
        val first = mine.merge(theirs)
        assertEquals(2, first.added)
        assertEquals(2, first.same)
        assertEquals(
            "[Mine=https://two.example/@0, Work@0[One=https://one.example/@0, Three=https://three.example/@0, Deep@0[Four=https://four.example/@0]]]",
            shown(first.tree.root),
        )
        val again = first.tree.merge(theirs)
        assertEquals(0, again.added)
        assertEquals(4, again.same)
        assertEquals(shown(first.tree.root), shown(again.tree.root))
    }

    @Test
    fun `moved, renamed, deleted`() {
        val a = mark("A", "https://a.example/")
        val inner = dir("Inner", a)
        val outer = dir("Outer", inner)
        val t = tree(outer, mark("B", "https://b.example/"))
        assertEquals("Inner", t.parent(a.id)!!.name)
        val moved = t.put(a.copy(name = "A2"), BookmarkTree.ROOT)
        assertEquals("[Outer@0[Inner@0[]], B=https://b.example/@0, A2=https://a.example/@0]", shown(moved.root))
        // Renamed in its place.
        assertEquals("[Outer@0[Inner@0[Z=https://a.example/@0]], B=https://b.example/@0]", shown(t.put(a.copy(name = "Z"), inner.id).root))
        // A folder never goes into itself or a folder of its own: it would leave the tree.
        assertSame(t, t.put(outer, inner.id))
        assertSame(t, t.put(outer, outer.id))
        assertEquals(listOf("", "Outer", "Inner"), t.places().map { it.first.name })
        assertEquals(listOf(""), t.places(except = outer.id).map { it.first.name })
        assertEquals("[B=https://b.example/@0]", shown(t.remove(outer.id).root))
        assertSame(t, t.remove(12345678))
    }

    @Test
    fun `find looks through every folder, whatever the case and accents`() {
        val t = tree(dir("Musique", mark("Écoute d'été", "https://radio.example/live")), mark("News", "https://news.example/"))
        fun names(q: String) = t.search(q).map { it.item.name }
        assertEquals(listOf("Écoute d'été"), names("ete ECOUTE"))
        assertEquals(listOf("Écoute d'été"), names("RADIO.example"))
        assertEquals(listOf("Musique"), t.search("live").single().path.map { it.name })
        assertEquals(listOf("Musique"), names("musi"))
        assertEquals(emptyList<String>(), names("ete news"))
        assertEquals(emptyList<String>(), names("  "))
    }

    // ---- where they are kept ----

    @Test
    fun `kept for the next start, folders and order too`() {
        val file = File(folder.root, "b.html")
        val s = BookmarkStore(file, now) { throw AssertionError("trouble") }
        assertTrue(s.tree().isEmpty)
        assertFalse(file.exists())
        val f = dir("F")
        s.change { it.add(f, BookmarkTree.ROOT) }
        s.change { it.add(mark("A", "https://a.example/", 5), f.id) }
        s.change { it.add(mark("B", "https://b.example/", 6), BookmarkTree.ROOT) }
        val next = BookmarkStore(file, now) {}
        assertEquals("[F@0[A=https://a.example/@5], B=https://b.example/@6]", shown(next.tree().root))
        assertNull(next.kept())
        assertEquals(listOf("b.html"), folder.root.list()!!.toList())
    }

    @Test
    fun `an app stopped while writing leaves the last whole file`() {
        val file = File(folder.root, "b.html")
        BookmarkStore(file, now) {}.change { it.add(mark("A", "https://a.example/"), BookmarkTree.ROOT) }
        File(folder.root, "b.html.part").writeText(top.take(30))
        val s = BookmarkStore(file, now) {}
        assertEquals(1, s.tree().root.count())
        s.change { it.add(mark("B", "https://b.example/"), BookmarkTree.ROOT) }
        assertEquals(2, BookmarkStore(file, now) {}.tree().root.count())
    }

    @Test
    fun `a file that can't be read is put aside, never written over`() {
        val file = File(folder.root, "b.html")
        repeat(2) { i ->
            file.writeText("rubbish $i")
            val s = BookmarkStore(file, now) {}
            assertTrue(s.tree().isEmpty)
            assertEquals("rubbish $i", s.kept()!!.readText())
            s.change { it.add(mark("A", "https://a.example/"), BookmarkTree.ROOT) }
            assertEquals(1, BookmarkStore(file, now) {}.tree().root.count())
            assertEquals("rubbish $i", File(folder.root, "b.html.unreadable-${i + 1}").readText())
        }
        // Said at every start until the person deletes them, the newest first.
        val s = BookmarkStore(file, now) {}
        assertEquals("rubbish 1", s.kept()!!.readText())
        s.dropKept()
        assertEquals("rubbish 0", s.kept()!!.readText())
        s.dropKept()
        assertNull(s.kept())
        assertEquals(1, BookmarkStore(file, now) {}.tree().root.count())
    }

    @Test
    fun `a change that can't be written is said, kept, and written with the next one`() {
        val dir = File(folder.root, "gone")
        var said = 0
        val s = BookmarkStore(File(dir, "b.html"), now) { said++ }
        s.change { it.add(mark("A", "https://a.example/"), BookmarkTree.ROOT) }
        assertEquals(1, said)
        assertEquals(1, s.tree().root.count())
        dir.mkdirs()
        s.change { it.add(mark("B", "https://b.example/"), BookmarkTree.ROOT) }
        assertEquals(1, said)
        assertEquals(2, BookmarkStore(File(dir, "b.html"), now) {}.tree().root.count())
    }

    @Test
    fun `changes from several threads are all kept`() {
        val file = File(folder.root, "b.html")
        val writer = Executors.newSingleThreadExecutor()
        val s = BookmarkStore(file, writer) {}
        val hands = (0 until 4).map { h -> Thread { repeat(50) { i -> s.change { it.add(mark("$h-$i", "https://a.example/$h/$i"), BookmarkTree.ROOT) } } } }
        hands.forEach { it.start() }
        hands.forEach { it.join() }
        writer.shutdown()
        assertTrue(writer.awaitTermination(60, TimeUnit.SECONDS))
        assertEquals(200, BookmarkStore(file, now) {}.tree().root.count())
    }
}
