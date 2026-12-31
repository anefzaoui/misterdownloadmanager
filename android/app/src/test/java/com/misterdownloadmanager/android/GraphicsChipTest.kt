package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Which phones draw pages without their graphics chip from the first start on, and who can change that (#2736). */
class GraphicsChipTest {
    @Test
    fun `only the chips and the Android versions known to freeze`() {
        for (chip in listOf("Mali-G52", "Mali-G52 MC2", "Mali-G57 MC2", "Mali-G68", "Mali-G615 MC2")) {
            assertTrue(chip, GraphicsChip.freezes(chip, 34))
            assertTrue(chip, GraphicsChip.freezes(chip, 37))
            assertFalse("$chip on Android 13", GraphicsChip.freezes(chip, 33))
        }
        val others = listOf(
            null, "", "Mali-G5", "Mali-G51", "Mali-G520", "Mali-G610", "Mali-G71", "Mali-G78", "Mali-G715", "Mali-T830",
            "Immortalis-G615", "Adreno (TM) 619", "PowerVR Rogue GE8320", "Android Emulator OpenGL ES Translator (Mali-G57)",
        )
        for (chip in others) assertFalse("$chip", GraphicsChip.freezes(chip, 36))
    }

    @Test
    fun `the first page of such a phone is drawn without the chip`() {
        assertTrue(DrawChoice.software(null, null, freezes = true))
        assertTrue(DrawChoice.software(null, "133 a", freezes = true))
        assertTrue(DrawChoice.fromStart(null, "133 a", freezes = true))
        assertFalse("nothing to look at", DrawChoice.looks(null, "133 a", freezes = true))
        assertFalse("any other phone", DrawChoice.software(null, "133 a", freezes = false))
    }

    @Test
    fun `an update doesn't give such a chip another first freeze`() {
        val found = DrawChoice.found("133 a")
        assertTrue(DrawChoice.software(found, "134 a", freezes = true))
        assertTrue(DrawChoice.fromStart(found, "134 a", freezes = true))
        assertFalse("found out in this version, as before", DrawChoice.fromStart(found, "133 a", freezes = true))
    }

    @Test
    fun `a person's choice stays theirs on such a phone`() {
        val no = DrawChoice.byHand(false, "133 a")
        assertFalse(DrawChoice.software(no, "133 a", freezes = true))
        assertFalse("after an update too", DrawChoice.software(no, "134 a", freezes = true))
        assertTrue("watched again then, as on any phone", DrawChoice.looks(no, "134 a", freezes = true))
        val yes = DrawChoice.byHand(true, "133 a")
        assertTrue(DrawChoice.software(yes, "134 a", freezes = true))
        assertFalse("theirs, not MDM's", DrawChoice.fromStart(yes, "134 a", freezes = true))
        // Every kept value, chip and version: at most one reason to draw without the chip is given.
        for (kept in listOf(null, no, yes, DrawChoice.found("133 a"), DrawChoice.found(null))) {
            for (version in listOf(null, "133 a", "134 a")) {
                val both = DrawChoice.isFound(kept, version) && DrawChoice.fromStart(kept, version, freezes = true)
                assertEquals("$kept $version", false, both)
            }
        }
    }
}
