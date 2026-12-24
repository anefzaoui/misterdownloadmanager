package com.misterdownloadmanager.android

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.concurrent.Executor

/**
 * The bookmarks in `file`, the common bookmarks file ([BookmarkFile]), in the app's own storage:
 * an update of the app keeps it, uninstalling it doesn't. Every change is written at once, on
 * `writer`'s thread, beside the file and then in its place, so the app stopped at any moment
 * leaves the bookmarks as they were before the change or after it.
 *
 * `trouble` is told, on `writer`'s thread, when they couldn't be written; the next change tries again.
 */
class BookmarkStore(private val file: File, private val writer: Executor, private val trouble: () -> Unit) {
    private var tree: BookmarkTree? = null
    private var written: BookmarkTree? = null

    /** The file was there and couldn't be read: it was put aside, and the list starts empty. */
    @Volatile
    var unreadable = false
        private set

    /** What couldn't be read couldn't be put aside either: it isn't written over. */
    private var blocked = false

    @Synchronized
    fun tree(): BookmarkTree = tree ?: load().also {
        tree = it
        written = it
    }

    fun change(edit: (BookmarkTree) -> BookmarkTree) {
        synchronized(this) {
            val now = tree()
            val then = edit(now)
            if (then === now) return
            tree = then
        }
        writer.execute { save() }
    }

    private fun load(): BookmarkTree {
        if (!file.exists()) return BookmarkTree()
        val read = try {
            file.reader().use { BookmarkFile.read(it, most = Int.MAX_VALUE) }
        } catch (e: IOException) {
            null
        }
        if (read != null) return BookmarkTree(read.root)
        unreadable = true
        blocked = !file.renameTo(aside())
        return BookmarkTree()
    }

    /** A name no earlier unreadable file has. */
    private fun aside(): File =
        generateSequence(1) { it + 1 }.map { File("${file.path}.unreadable-$it") }.first { !it.exists() }

    private fun save() {
        val now = synchronized(this) { tree.takeIf { it !== written } } ?: return
        val part = File(file.path + ".part")
        val ok = !blocked && try {
            part.outputStream().use { out ->
                val w = out.writer().buffered()
                BookmarkFile.write(now.root, w)
                w.flush()
                out.fd.sync()
            }
            Files.move(part.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
            true
        } catch (e: IOException) {
            part.delete()
            false
        }
        if (ok) synchronized(this) { written = now } else trouble()
    }
}
