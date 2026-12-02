package to.iris.hapstore

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DisplayTextTest {
    private val id = "garden.field.notes"

    @Test fun ordinaryNamesAndVersionsStayReadable() {
        for (text in listOf("Field Notes Software", "1.4.0", "Collect your notes.")) {
            assertEquals(text, text.displayText(id))
        }
    }

    @Test fun machineIdentifiersDoNotBecomeLabelsOrDescriptions() {
        for (text in listOf(id, "Author ${"cd".repeat(32)}", "From npub1${"q".repeat(59)}",
                "Use dev.example.other", "Forward to note1${"q".repeat(59)}",
                "Download https://example.test/record", "Err java.lang.IllegalStateException",
                "Field\u202e notes")) {
            assertNull(text, text.displayText(id))
        }
    }
}
