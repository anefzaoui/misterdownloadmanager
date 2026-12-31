package com.misterdownloadmanager.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What tells the browser add-on's link from every other, and what is taken from it. */
class AddOnLinkTest {
    private val view = "android.intent.action.VIEW"

    @Test
    fun theSealedTextIsTaken() {
        assertEquals("AbZ09-_", AddOnLink.sealed(view, "mdm-addon://handoff/AbZ09-_"))
    }

    @Test
    fun anythingElseIsNotIts() {
        for (a in listOf("https://files.example/mdm-addon://handoff/AA", "magnet:?xt=a", "mdm-addon", "", "content://handoff/AA")) {
            assertNull(a, AddOnLink.sealed(view, a))
        }
        assertNull(AddOnLink.sealed(view, null))
        assertNull(AddOnLink.sealed("android.intent.action.SEND", "mdm-addon://handoff/AA"))
        assertNull(AddOnLink.sealed(null, "mdm-addon://handoff/AA"))
    }

    @Test
    fun aLinkThatHoldsNoneIsStillIts() {
        val bad = listOf(
            "mdm-addon:", "mdm-addon://handoff/", "mdm-addon://other/AA", "mdm-addon://handoff/A A", "mdm-addon://handoff/AA?b=1",
            "mdm-addon://handoff/AA#b", "mdm-addon://handoff/AA==", "mdm-addon://handoff/\u00e9", "mdm-addon://handoff/" + "A".repeat(64 * 1024 + 1),
        )
        for (a in bad) assertEquals(a.take(40), "", AddOnLink.sealed(view, a))
    }
}
