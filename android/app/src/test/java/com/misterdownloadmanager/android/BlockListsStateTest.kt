package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** The block lists as the settings say them, before and after the browser has opened (#2736). */
class BlockListsStateTest {
    private val yesterday = 1_798_000_000L

    @Test
    fun `lists downloaded in an earlier run are there before the browser opens`() {
        assertEquals("ready", BlockListsState.of(loaded = false, updating = false, failed = false, updated = yesterday))
    }

    @Test
    fun `lists never downloaded aren't`() {
        assertEquals("none", BlockListsState.of(loaded = false, updating = false, failed = false, updated = 0))
        assertEquals("updating", BlockListsState.of(loaded = false, updating = true, failed = false, updated = 0))
        assertEquals("failed", BlockListsState.of(loaded = false, updating = false, failed = true, updated = 0))
    }

    @Test
    fun `lists the blocker couldn't read, and that couldn't be downloaded again, aren't there`() {
        assertEquals("failed", BlockListsState.of(loaded = false, updating = false, failed = true, updated = yesterday))
    }

    @Test
    fun `lists in use stay there while they are updated, or when that fails`() {
        assertEquals("ready", BlockListsState.of(loaded = true, updating = true, failed = false, updated = yesterday))
        assertEquals("ready", BlockListsState.of(loaded = true, updating = false, failed = true, updated = yesterday))
    }

    @Test
    fun `nothing starts by itself while blocking is off`() {
        assertFalse(BlockListsState.wanted(adBlock = false, asked = false))
        assertTrue(BlockListsState.wanted(adBlock = false, asked = true))
        assertTrue(BlockListsState.wanted(adBlock = true, asked = false))
    }

    private val sources = setOf("easylist.txt", "easyprivacy.txt")

    @Test
    fun `a refused list alone is tried again even with both old files on disk`() {
        for (refused in sources) {
            var pending: Set<String>? = null
            val calls = mutableListOf<String>()
            var loads = 0
            fun attempt(names: Set<String>, fail: String?) = BlockListsState.update(
                names,
                remember = { pending = it },
                fetch = { calls.add(it); it != fail },
                rebuild = { loads++; true },
            )
            val forced = BlockListsState.needed(sources, null, force = true, due = false) { true }
            assertFalse(attempt(forced!!, refused))
            assertEquals(1, loads) // The list that arrived is already in use.
            assertEquals(setOf(refused), pending)
            calls.clear()
            // An automatic retry or a restart, whether the previous full update was recent or not.
            for (due in listOf(false, true)) {
                assertEquals(setOf(refused), BlockListsState.needed(sources, pending, false, due) { true })
            }
            assertTrue(attempt(pending!!, null))
            assertEquals(listOf(refused), calls)
            assertEquals(2, loads)
        }
    }

    @Test
    fun `a failed rebuild is retried without downloading the same files`() {
        var pending: Set<String>? = null
        assertFalse(BlockListsState.update(sources, { pending = it }, { true }, { false }))
        val retry = BlockListsState.needed(sources, pending, force = false, due = true) { true }
        assertEquals(emptySet<String>(), retry)
        assertTrue(BlockListsState.update(retry!!, {}, { error("unexpected download") }, { true }))
    }

    @Test
    fun `a recent update cannot hide a missing file`() {
        assertEquals(null, BlockListsState.needed(sources, null, false, false) { true })
        val missing = BlockListsState.needed(sources, null, false, false) { it == "easylist.txt" }
        assertEquals(setOf("easyprivacy.txt"), missing)
        assertEquals(sources, BlockListsState.needed(sources, null, false, true) { true })
    }
}
