package com.misterdownloadmanager.android

import android.app.Dialog
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.util.Log
import android.util.TypedValue
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.view.inputmethod.EditorInfo
import android.widget.BaseAdapter
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ListView
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import java.io.File
import java.lang.ref.WeakReference
import java.util.concurrent.Executors
import kotlin.concurrent.thread

/** The phone's one [BookmarkStore], in the app's own storage; it outlives the browser's screen. */
object AppBookmarks {
    private val main = Handler(Looper.getMainLooper())
    private val writer = Executors.newSingleThreadExecutor { Thread(it, "mdm-bookmarks") }
    private var screen = WeakReference<BookmarksUi>(null)

    /** Searches run here: one through many thousands of bookmarks would hold the screen. */
    val finder = Executors.newSingleThreadExecutor { Thread(it, "mdm-bookmarks-find") }

    lateinit var store: BookmarkStore
        private set

    /** The browser opened: the bookmarks are read in the background; `ui` says what goes wrong with them. */
    fun start(context: Context, ui: BookmarksUi) {
        screen = WeakReference(ui)
        if (::store.isInitialized) return
        store = BookmarkStore(File(context.applicationContext.filesDir, "browser-bookmarks.html"), writer) {
            Log.w(Browser.TAG, "the bookmarks weren't written")
            main.post { screen.get()?.notSaved() }
        }
        writer.execute { store.tree() }
    }
}

/**
 * The bookmarks on the browser's screen: the menu's rows, the list with its folders and its
 * search, the page a bookmark or a folder is changed on, and the files they come from and go to.
 */
class BookmarksUi(private val screen: BrowserActivity) {
    private val k: Tokens get() = screen.k
    private val store: BookmarkStore get() = AppBookmarks.store

    /** What one of these pages shows, kept when the screen is drawn again (the phone turned, or went dark). */
    sealed interface State

    private class Showing(val folder: Long, var words: String = "", var at: Int = 0) : State

    /** `id`: what is changed; null for a new folder. */
    private class Editing(val id: Long?, val isFolder: Boolean, var name: String, var url: String, var into: Long) : State

    private class Layer(context: Context, val state: State) : FrameLayout(context) {
        /** Its list read again, after a change. */
        var redraw: () -> Unit = {}
        var list: ListView? = null
    }

    private fun tr(s: String) = Browser.tr(s)
    private fun tr(s: String, vararg a: Pair<String, Any>) = Browser.tr(s, *a)

    // Android's own pickers, which open in Downloads: no storage permission is asked for.
    private val downloads: Uri = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:Download")

    private val opener = screen.registerForActivityResult(object : ActivityResultContracts.OpenDocument() {
        override fun createIntent(context: Context, input: Array<String>): Intent =
            super.createIntent(context, input).putExtra(DocumentsContract.EXTRA_INITIAL_URI, downloads)
    }) { uri -> if (uri != null) bringIn(uri) }

    private val saver = screen.registerForActivityResult(object : ActivityResultContracts.CreateDocument("text/html") {
        override fun createIntent(context: Context, input: String): Intent =
            super.createIntent(context, input).putExtra(DocumentsContract.EXTRA_INITIAL_URI, downloads)
    }) { uri -> if (uri != null) sendOut(uri) }

    /** What [saver] was opened for: the file that couldn't be read, not the bookmarks. */
    private var sendKept = false

    // ---- the browser's menu ----

    /**
     * The menu's rows: the page added (or changed, when it is a bookmark already), and the list.
     * A private tab's page isn't offered: nothing of a private tab is kept.
     */
    fun menuRows(sheet: LinearLayout, tab: BrowserTab?) {
        val url = tab?.takeIf { !it.private }?.let { BookmarkTree.webAddress(it.url) }
        if (url != null) {
            val known = store.tree().of(url)
            if (known == null) screen.sheetRow(sheet, Glyph.Kind.BOOKMARK, tr("Add bookmark")) { add(url, tab?.title.orEmpty()) }
            else screen.sheetRow(sheet, Glyph.Kind.EDIT, tr("Edit bookmark")) { edit(known) }
        }
        screen.sheetRow(sheet, Glyph.Kind.LIST, tr("Bookmarks")) { list(Showing(BookmarkTree.ROOT), push = true) }
    }

    private fun add(url: String, title: String) {
        val made = Bookmark(BookmarkTree.newId(), nameOf(title, url), url, BookmarkTree.now())
        store.change { it.add(made, BookmarkTree.ROOT) }
        screen.snackbar(tr("Bookmark added"), tr("Edit")) { store.tree().find(made.id)?.let { edit(it) } }
    }

    private fun nameOf(title: String, url: String): String =
        BookmarkTree.cleanName(title).ifEmpty { Browser.host(url) ?: url }

    // ---- the pages, kept while the screen is drawn again ----

    fun states(layers: List<View>): List<State> = layers.filterIsInstance<Layer>().map { l ->
        (l.state as? Showing)?.at = l.list?.firstVisiblePosition ?: 0
        l.state
    }

    fun reopen(states: List<State>) = states.forEach {
        when (it) {
            is Showing -> list(it, push = false)
            is Editing -> editor(it, push = false)
        }
    }

    private fun redraw() = screen.layers().forEach { (it as? Layer)?.redraw?.invoke() }

    // ---- the list ----

    private fun list(s: Showing, push: Boolean) {
        val folder = store.tree().folder(s.folder) ?: return
        val home = s.folder == BookmarkTree.ROOT
        val layer = Layer(screen, s)
        val rows = Rows()
        val list = ListView(screen).apply {
            adapter = rows
            divider = null
            itemsCanFocus = true
            clipToPadding = false
            setSelector(android.R.color.transparent)
            setPadding(0, 0, 0, bottomInset() + k.dp(16))
        }
        val nothing = k.label("", 16f, k.muted).apply {
            gravity = Gravity.CENTER
            textAlignment = View.TEXT_ALIGNMENT_CENTER
            setPadding(k.dp(32), k.dp(64), k.dp(32), k.dp(16))
        }
        fun shown(hits: List<BookmarkTree.Hit>, searching: Boolean) {
            rows.show(hits)
            nothing.text = when {
                searching -> tr("Nothing found")
                home -> tr("No bookmarks yet. Open a page, then choose Add bookmark in the browser's menu.")
                else -> tr("This folder is empty")
            }
            nothing.visibility = if (rows.count == 0) View.VISIBLE else View.GONE
            list.visibility = if (rows.count == 0) View.GONE else View.VISIBLE
        }
        var asked = 0
        fun fill(then: () -> Unit = {}) {
            val tree = store.tree()
            val words = s.words
            // An answer that comes after the words changed again isn't shown.
            val mine = ++asked
            if (words.isBlank()) {
                shown(tree.folder(s.folder)?.children.orEmpty().map { BookmarkTree.Hit(it, emptyList()) }, searching = false)
                then()
                return
            }
            AppBookmarks.finder.execute {
                val hits = if (mine == asked) tree.search(words, s.folder) else return@execute
                screen.runOnUiThread {
                    if (mine == asked) {
                        shown(hits, searching = true)
                        then()
                    }
                }
            }
        }
        val warning = k.label(tr("Your bookmarks couldn't be read, so the list started again. The old file is kept: tap here to export or delete it."), 14f, k.warn).apply {
            minHeight = k.dp(48)
            gravity = Gravity.CENTER_VERTICAL
            background = k.ripple(null)
            setPaddingRelative(k.dp(16), k.dp(8), k.dp(16), k.dp(8))
            setOnClickListener { keptMenu() }
        }
        val field = field(tr("Find in bookmarks"), s.words) {
            s.words = it
            fill { list.setSelection(0) }
        }.apply { imeOptions = EditorInfo.IME_ACTION_DONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI }
        val body = LinearLayout(screen).apply { orientation = LinearLayout.VERTICAL }
        body.addView(field, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply {
            setMargins(k.dp(16), k.dp(12), k.dp(16), k.dp(8))
        })
        body.addView(warning, k.matchWrap())
        body.addView(nothing, k.matchWrap())
        body.addView(list, LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1f))
        val menu = k.iconButton(Glyph.Kind.MENU, tr("More")) { listMenu(s.folder) }
        layer.addView(screen.page(if (home) tr("Bookmarks") else folder.name, listOf(menu), body, scrolls = false), k.frameMatch())
        layer.redraw = {
            warning.visibility = if (home && store.kept() != null) View.VISIBLE else View.GONE
            fill()
        }
        layer.list = list
        val at = s.at
        layer.redraw()
        fill { list.setSelection(at) }
        screen.overlay(layer, "bookmarks", push)
    }

    private fun listMenu(folder: Long) {
        screen.sheet { s ->
            screen.sheetRow(s, Glyph.Kind.FOLDER, tr("New folder")) { editor(Editing(null, true, "", "", folder), push = true) }
            if (folder != BookmarkTree.ROOT) return@sheet
            screen.sheetRow(s, Glyph.Kind.DOWNLOAD, tr("Import from a file")) {
                // Some file apps know a bookmarks file only as text, or not at all.
                launch { opener.launch(arrayOf("text/html", "application/xhtml+xml", "text/plain", "application/octet-stream")) }
            }
            if (!store.tree().isEmpty) screen.sheetRow(s, Glyph.Kind.EXPORT, tr("Export to a file")) {
                sendKept = false
                launch { saver.launch("bookmarks-${java.time.LocalDate.now()}.html") }
            }
        }
    }

    /** The file that couldn't be read: taken out, for a program that may still read it, or deleted. */
    private fun keptMenu() {
        screen.sheet { s ->
            screen.sheetRow(s, Glyph.Kind.EXPORT, tr("Export the old file")) {
                sendKept = true
                launch { saver.launch("bookmarks-old.html") }
            }
            screen.sheetRow(s, Glyph.Kind.DELETE, tr("Delete the old file")) { askDropKept() }
        }
    }

    private fun askDropKept() {
        screen.sheet { s ->
            s.addView(k.label(tr("Delete the old file?"), 22f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8)) }, k.matchWrap())
            s.addView(k.label(tr("The bookmarks in it can't be brought back then. Export it first if you may need it."), 16f).apply {
                setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8))
            }, k.matchWrap())
            buttons(s, pill(tr("Delete"), k.grid, k.warn) {
                (s.tag as? Dialog)?.dismiss()
                store.dropKept()
                redraw()
            })
        }
    }

    /** The browser's button, as tall as a finger needs (48 dp). */
    private fun pill(label: String, fill: Int, ink: Int, onClick: () -> Unit) =
        screen.pillButton(label, fill, ink, onClick).apply { minHeight = k.dp(48) }

    private fun itemMenu(item: BookmarkItem) {
        screen.sheet { s ->
            s.addView(k.label(item.name, 14f, k.muted).apply {
                maxLines = 2
                ellipsize = TextUtils.TruncateAt.END
                setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8))
            }, k.matchWrap())
            when (item) {
                is Bookmark -> {
                    screen.sheetRow(s, Glyph.Kind.ADD, tr("Open in new tab")) { openIn(item.url, inPrivate = false) }
                    screen.sheetRow(s, Glyph.Kind.PRIVATE, tr("Open in private tab")) { openIn(item.url, inPrivate = true) }
                    screen.sheetRow(s, Glyph.Kind.EDIT, tr("Edit bookmark")) { edit(item) }
                    screen.sheetRow(s, Glyph.Kind.COPY, tr("Copy address")) { screen.copy(item.url) }
                    screen.sheetRow(s, Glyph.Kind.SHARE, tr("Share")) { screen.share(item.url, item.name) }
                }
                is BookmarkFolder -> screen.sheetRow(s, Glyph.Kind.EDIT, tr("Edit folder")) { edit(item) }
            }
            screen.sheetRow(s, Glyph.Kind.DELETE, tr("Delete")) { askDelete(item) }
        }
    }

    private fun openIn(url: String, inPrivate: Boolean) {
        screen.closeLayers()
        screen.show(screen.openTab(url, inPrivate, null))
    }

    private fun tapped(item: BookmarkItem) {
        when (item) {
            is BookmarkFolder -> {
                screen.hideKeyboard()
                list(Showing(item.id), push = true)
            }
            // In the tab being looked at, a private one too.
            is Bookmark -> {
                screen.closeLayers()
                val tab = BrowserTabs.current
                if (tab == null) screen.show(screen.openTab(item.url, false, null)) else screen.load(tab, item.url)
            }
        }
    }

    private fun askDelete(item: BookmarkItem) {
        screen.sheet { s ->
            s.addView(k.label(if (item is BookmarkFolder) tr("Delete this folder?") else tr("Delete this bookmark?"), 22f).apply {
                setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8))
            }, k.matchWrap())
            s.addView(k.label(item.name, 16f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8)) }, k.matchWrap())
            if (item is BookmarkFolder && item.children.isNotEmpty()) {
                s.addView(k.label(tr("Everything in it is deleted too. Bookmarks: {n}", "n" to item.count()), 14f, k.muted).apply {
                    setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8))
                }, k.matchWrap())
            }
            buttons(s, pill(tr("Delete"), k.grid, k.warn) {
                (s.tag as? Dialog)?.dismiss()
                store.change { it.remove(item.id) }
                redraw()
            })
        }
    }

    /** Cancel, then `act`, at a sheet's end. */
    private fun buttons(s: LinearLayout, act: View) {
        val row = LinearLayout(screen).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.END
            setPaddingRelative(k.dp(24), k.dp(8), k.dp(24), 0)
        }
        row.addView(pill(tr("Cancel"), k.grid, k.text) { (s.tag as? Dialog)?.dismiss() })
        row.addView(act, LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT).apply { marginStart = k.dp(8) })
        s.addView(row, k.matchWrap())
    }

    // ---- a bookmark or a folder changed ----

    private fun edit(item: BookmarkItem) {
        val into = store.tree().parent(item.id)?.id ?: return
        editor(Editing(item.id, item is BookmarkFolder, item.name, (item as? Bookmark)?.url.orEmpty(), into), push = true)
    }

    private fun editor(e: Editing, push: Boolean) {
        val layer = Layer(screen, e)
        val body = LinearLayout(screen).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(k.dp(16), k.dp(8), k.dp(16), bottomInset() + k.dp(24))
        }
        val wrong = k.label("", 14f, k.warn).apply {
            visibility = View.GONE
            accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
            setPadding(0, k.dp(8), 0, 0)
        }
        fun named(label: String, f: EditText) {
            f.id = View.generateViewId()
            body.addView(k.label(label, 14f, k.muted).apply {
                labelFor = f.id
                setPadding(0, k.dp(16), 0, k.dp(6))
            }, k.matchWrap())
            body.addView(f, k.matchWrap())
        }
        val name = field("", e.name) {
            e.name = it
            wrong.visibility = View.GONE
        }
        named(tr("Name"), name)
        if (!e.isFolder) {
            named(tr("Address"), field("", e.url) {
                e.url = it
                wrong.visibility = View.GONE
            }.apply {
                inputType = InputType.TYPE_TEXT_VARIATION_URI or InputType.TYPE_CLASS_TEXT
                textDirection = View.TEXT_DIRECTION_LTR
            })
        }
        body.addView(wrong, k.matchWrap())
        val place = TextView(screen).apply {
            setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
            setTextColor(k.text)
            gravity = Gravity.CENTER_VERTICAL
            textAlignment = View.TEXT_ALIGNMENT_VIEW_START
            minHeight = k.dp(48)
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
            background = k.ripple(k.round(k.field, 12f), k.round(-1, 12f))
            setPaddingRelative(k.dp(16), k.dp(10), k.dp(16), k.dp(10))
            setCompoundDrawablesRelativeWithIntrinsicBounds(Glyph(Glyph.Kind.FOLDER, k.muted, k.dp(24)), null, Glyph(Glyph.Kind.DOWN, k.muted, k.dp(24)), null)
            compoundDrawablePadding = k.dp(12)
        }
        fun placed() {
            // The folder it was to go in may be gone meanwhile: the list itself then.
            val into = store.tree().folder(e.into) ?: store.tree().root
            e.into = into.id
            place.text = folderName(into)
            place.contentDescription = tr("Folder") + ": " + folderName(into)
        }
        placed()
        place.setOnClickListener {
            screen.hideKeyboard()
            pickFolder(e) { placed() }
        }
        body.addView(k.label(tr("Folder"), 14f, k.muted).apply { setPadding(0, k.dp(16), 0, k.dp(6)) }, k.matchWrap())
        body.addView(place, k.matchWrap())
        val save = pill(tr("Save"), k.accent, k.onAccent) {
            val why = save(e)
            if (why == null) {
                screen.hideKeyboard()
                screen.closeOverlay(back = true)
                redraw()
            } else {
                wrong.text = why
                wrong.visibility = View.VISIBLE
            }
        }
        val title = if (!e.isFolder) tr("Edit bookmark") else if (e.id == null) tr("New folder") else tr("Edit folder")
        layer.addView(screen.page(title, listOf(save), body), k.frameMatch())
        layer.redraw = { placed() }
        screen.overlay(layer, "bookmark", push)
        if (e.id == null && push) {
            name.requestFocus()
            screen.showKeyboard(name)
        }
    }

    /** Written into the list; else why not. */
    private fun save(e: Editing): String? {
        val typed = BookmarkTree.cleanName(e.name)
        if (e.isFolder) {
            if (typed.isEmpty()) return tr("Type a name for the folder.")
            store.change { t ->
                val old = e.id?.let { t.folder(it) }
                when {
                    old != null -> t.put(old.copy(name = typed), e.into)
                    e.id == null -> t.add(BookmarkFolder(BookmarkTree.newId(), typed, added = BookmarkTree.now()), e.into)
                    else -> t
                }
            }
            return null
        }
        val url = BrowserActivity.address(e.url)?.let { BookmarkTree.webAddress(it) }
            ?: return tr("Type a web address, such as example.com.")
        store.change { t ->
            val old = e.id?.let { t.find(it) } as? Bookmark
            if (old == null) t else t.put(old.copy(name = typed.ifEmpty { nameOf("", url) }, url = url), e.into)
        }
        return null
    }

    private fun folderName(f: BookmarkFolder) = if (f.id == BookmarkTree.ROOT) tr("Bookmarks") else f.name

    private fun pickFolder(e: Editing, picked: () -> Unit) {
        screen.sheet { s ->
            s.addView(k.label(tr("Folder"), 22f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8)) }, k.matchWrap())
            // A folder isn't offered itself, nor what is in it.
            for ((f, depth) in store.tree().places(except = e.id)) {
                val on = f.id == e.into
                val check = if (on) ImageView(screen).apply { setImageDrawable(Glyph(Glyph.Kind.CHECK, k.accent, k.dp(24))) } else null
                s.addView(k.row(Glyph.Kind.FOLDER, folderName(f), null, check) {
                    (s.tag as? Dialog)?.dismiss()
                    e.into = f.id
                    picked()
                }.apply {
                    // Deep folders stop moving in, so a name keeps its room.
                    setPaddingRelative(k.dp(16 + 20 * minOf(depth, 6)), k.dp(8), k.dp(16), k.dp(8))
                    isSelected = on
                }, k.matchWrap())
            }
        }
    }

    // ---- files ----

    private fun launch(open: () -> Unit) = try {
        open()
    } catch (e: ActivityNotFoundException) {
        Log.w(Browser.TAG, "no file app", e)
        say(tr("Bookmarks"), tr("This phone has no app to choose files with."))
    }

    private fun bringIn(uri: Uri) {
        val app = screen.applicationContext
        thread(name = "mdm-bookmarks-import") {
            var left = 0
            var over = 0
            var merged: BookmarkTree.Merged? = null
            val opened = try {
                BookmarkFile.read { checkNotNull(app.contentResolver.openInputStream(uri)) }?.let { r ->
                    left = r.left
                    over = r.over
                    store.change { t -> t.merge(r.root).also { merged = it }.tree }
                }
                true
            } catch (e: Exception) {
                // Another app's file: it may be gone, or its app may fail in any way.
                Log.w(Browser.TAG, "a bookmarks file", e)
                false
            } catch (e: OutOfMemoryError) {
                // The list is as it was (a change that fails changes nothing), and downloads go on.
                Log.w(Browser.TAG, "a bookmarks file too big for this phone")
                false
            }
            val m = merged
            over += m?.over ?: 0
            screen.runOnUiThread {
                if (screen.isFinishing || screen.isDestroyed) return@runOnUiThread
                redraw()
                when {
                    !opened -> say(tr("Import from a file"), tr("The file couldn't be read."))
                    m == null -> say(tr("Import from a file"), tr("This isn't a bookmarks file. In your other browser, export the bookmarks to an HTML file, then choose that file here."))
                    else -> say(
                        tr("Import from a file"),
                        listOfNotNull(
                            tr("Bookmarks added: {n}", "n" to m.added),
                            if (m.same > 0) tr("Already in your bookmarks: {n}", "n" to m.same) else null,
                            if (left > 0) tr("Left out, not web pages: {n}", "n" to left) else null,
                            if (over > 0) tr("Left out, too many or too long: {n}", "n" to over) else null,
                        ).joinToString("\n"),
                    )
                }
            }
        }
    }

    private fun sendOut(uri: Uri) {
        val app = screen.applicationContext
        val root = store.tree().root
        val old = if (sendKept) store.kept() else null
        val wanted = sendKept
        sendKept = false
        thread(name = "mdm-bookmarks-export") {
            val done = try {
                // "wt": a longer file chosen to be written over keeps nothing of its own.
                checkNotNull(app.contentResolver.openOutputStream(uri, "wt")).use { out ->
                    if (wanted) checkNotNull(old).inputStream().use { it.copyTo(out) } else {
                        val w = out.writer().buffered()
                        BookmarkFile.write(root, w)
                        w.flush()
                    }
                }
                true
            } catch (e: Exception) {
                Log.w(Browser.TAG, "the bookmarks' export", e)
                false
            }
            screen.runOnUiThread {
                if (screen.isFinishing || screen.isDestroyed) return@runOnUiThread
                say(
                    tr("Export to a file"),
                    if (!done) tr("The file couldn't be written.")
                    else if (wanted) tr("The old file was exported.")
                    else tr("Bookmarks in the file: {n}", "n" to root.count()),
                )
            }
        }
    }

    /** Told by the store: the last change is only in memory. */
    fun notSaved() {
        if (screen.isFinishing || screen.isDestroyed) return
        say(tr("Bookmarks"), tr("Your last change couldn't be saved. The phone may be out of space: free some, then change a bookmark again."))
    }

    /** Said in a sheet: these pages lie over the browser's own messages. */
    private fun say(title: String, text: String) {
        screen.sheet { s ->
            s.addView(k.label(title, 22f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(8)) }, k.matchWrap())
            s.addView(k.label(text, 16f).apply { setPaddingRelative(k.dp(24), 0, k.dp(24), k.dp(16)) }, k.matchWrap())
            val row = LinearLayout(screen).apply { gravity = Gravity.END; setPaddingRelative(k.dp(24), 0, k.dp(24), 0) }
            row.addView(pill(tr("OK"), k.accent, k.onAccent) { (s.tag as? Dialog)?.dismiss() })
            s.addView(row, k.matchWrap())
        }
    }

    // ---- views ----

    private fun bottomInset(): Int =
        // On its side the screen's own padding holds it (BrowserActivity's insets).
        if (screen.isWide) 0
        else ViewCompat.getRootWindowInsets(screen.window.decorView)?.getInsets(WindowInsetsCompat.Type.navigationBars())?.bottom ?: 0

    private fun field(hint: String, value: String, changed: (String) -> Unit) = EditText(screen).apply {
        this.hint = hint
        setSingleLine()
        setTextSize(TypedValue.COMPLEX_UNIT_SP, 16f)
        setTextColor(k.text)
        setHintTextColor(k.muted)
        textAlignment = View.TEXT_ALIGNMENT_VIEW_START
        background = k.round(k.field, 12f)
        minHeight = k.dp(48)
        setPaddingRelative(k.dp(16), k.dp(10), k.dp(16), k.dp(10))
        setText(value)
        addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun onTextChanged(s: CharSequence?, a: Int, b: Int, c: Int) {}
            override fun afterTextChanged(s: Editable?) = changed(s?.toString().orEmpty())
        })
    }

    /** The list's rows, their views used again as it scrolls: a phone may hold thousands of bookmarks. */
    private inner class Rows : BaseAdapter() {
        private var hits: List<BookmarkTree.Hit> = emptyList()

        fun show(now: List<BookmarkTree.Hit>) {
            hits = now
            notifyDataSetChanged()
        }

        override fun getCount() = hits.size
        override fun getItem(at: Int) = hits[at]
        override fun getItemId(at: Int) = hits[at].item.id
        override fun getView(at: Int, old: View?, parent: ViewGroup): View = ((old as? Row) ?: Row(screen)).apply { show(hits[at]) }
    }

    private inner class Row(context: Context) : LinearLayout(context) {
        private val mark = Glyph(Glyph.Kind.BOOKMARK, k.muted, k.dp(24))
        private val folder = Glyph(Glyph.Kind.FOLDER, k.accent, k.dp(24))
        private val icon = ImageView(context).apply { importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO }
        private val name = k.label("", 16f).apply { maxLines = 2; ellipsize = TextUtils.TruncateAt.END }
        private val about = k.label("", 14f, k.muted).apply { setSingleLine(); ellipsize = TextUtils.TruncateAt.END }
        private lateinit var item: BookmarkItem
        private val more: ImageButton = k.iconButton(Glyph.Kind.MENU, tr("More"), k.muted) { itemMenu(item) }

        init {
            orientation = HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            minimumHeight = k.dp(72)
            setPaddingRelative(k.dp(16), k.dp(8), k.dp(4), k.dp(8))
            background = k.ripple(null)
            addView(icon, LinearLayout.LayoutParams(k.dp(24), k.dp(24)).apply { marginEnd = k.dp(16) })
            val texts = LinearLayout(context).apply { orientation = VERTICAL; addView(name); addView(about) }
            addView(texts, LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f))
            addView(more)
            setOnClickListener { tapped(item) }
            setOnLongClickListener { itemMenu(item); true }
        }

        fun show(hit: BookmarkTree.Hit) {
            item = hit.item
            icon.setImageDrawable(if (hit.item is BookmarkFolder) folder else mark)
            name.text = hit.item.name
            val bidi = androidx.core.text.BidiFormatter.getInstance(Browser.rtl)
            val what = when (val i = hit.item) {
                is Bookmark -> bidi.unicodeWrap(Browser.host(i.url) ?: i.url)
                is BookmarkFolder -> tr("Bookmarks: {n}", "n" to i.count())
            }
            // Found by a search: the folders it is in too.
            about.text = (listOf(what) + hit.path.map { bidi.unicodeWrap(it.name) }).joinToString(" · ")
            more.contentDescription = tr("More") + ": " + hit.item.name
        }
    }

    // ---- a debug build's pictures (tools/shots/android.sh) ----

    /** `what` as a person reaches it by hand, over the browser (`show:browser-bookmarks…`). */
    fun demo(what: String) {
        val top = store.tree().root.children
        if (what == "bookmarks-page-menu") return screen.menuSheet()
        list(Showing(BookmarkTree.ROOT, if (what == "bookmarks-find") "wiki" else ""), push = false)
        when (what) {
            "bookmarks-edit" -> top.lastOrNull { it is Bookmark }?.let { edit(it) }
            "bookmarks-delete" -> top.firstOrNull { it is BookmarkFolder }?.let { askDelete(it) }
            "bookmarks-menu" -> listMenu(BookmarkTree.ROOT)
        }
    }
}
