package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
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

    @Test
    fun `a colour is opaque`() {
        assertEquals(0xFF0C1A33.toInt(), Look.color("#0c1a33"))
        assertNull(Look.color("0c1a33"))
        assertNull(Look.color("#0c1a3"))
        assertNull(Look.color("#0c1a3g"))
    }
}
