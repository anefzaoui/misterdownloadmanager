package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** The look the app says (crates/app/src/phonelook.rs `Look::word`), read. */
class LookTest {
    @Test
    fun `a look is its kind and four colours`() {
        val look = Look.read("phone-black;#fdfbff;#000000;#f1f0f7;#17181c")!!
        assertEquals(Look.Kind.PHONE_BLACK, look.kind)
        assertEquals(0xFFFDFBFF.toInt(), look.page(dark = false))
        assertEquals(0xFF000000.toInt(), look.page(dark = true))
        assertEquals(0xFFF1F0F7.toInt(), look.sheet(dark = false))
        assertEquals(0xFF17181C.toInt(), look.sheet(dark = true))
        assertEquals(Look.Kind.BLACK, Look.read("black;#fbfcfe;#000000;#eef1f6;#0f1c33")!!.kind)
        assertEquals(Look.Kind.PHONE, Look.read("phone;#fbfcfe;#111111;#eef1f6;#0f1c33")!!.kind)
    }

    @Test
    fun `MDM's own look, and anything unknown, changes nothing`() {
        for (word in listOf(null, "", "mdm", "sepia;#000000;#000000;#000000;#000000", "black", "black;#000000;#000000;#000000", "black;#000000;#000000;#000000;navy")) {
            assertNull(word, Look.read(word))
        }
    }

    /** The launch screen is the page's very colour: the steps `phonelook.rs` takes for its page and accent. */
    @Test
    fun `the launch screen has the page's colour`() {
        fun colors(folder: String) = java.io.File("src/main/res/$folder/colors.xml").readText()
        for ((folder, page, accent) in listOf(
            Triple("values-v31", "system_neutral1_10", "system_accent1_600"),
            Triple("values-night-v31", "system_neutral1_900", "system_accent1_200"),
        )) {
            val text = colors(folder)
            assertTrue(folder, "<color name=\"mdm_page_phone\">@android:color/$page</color>" in text)
            assertTrue(folder, "<color name=\"mdm_primary_phone\">@android:color/$accent</color>" in text)
        }
        assertTrue("<color name=\"mdm_page_black\">#000000</color>" in colors("values-night"))
    }

    @Test
    fun `a colour is opaque`() {
        assertEquals(0xFF0C1A33.toInt(), Look.color("#0c1a33"))
        assertNull(Look.color("0c1a33"))
        assertNull(Look.color("#0c1a3"))
        assertNull(Look.color("#0c1a3g"))
    }
}
