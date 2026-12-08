package dev.lid.intellij.highlight

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

class LidAnnotatorTest {
    private fun ids(text: String) =
        LidAnnotator.findCitations(text).flatMap { c -> c.ids.map { text.substring(it) } }

    @Test
    fun `every ID of a comma list is cited`() =
        assertEquals(listOf("AUTH-001", "AUTH-002"), ids("// @spec AUTH-001, AUTH-002"))

    @Test
    fun `whitespace-separated lists and multiple keywords`() =
        assertEquals(listOf("A-1", "A-2", "B-3"), ids("// @spec A-1 A-2 @spec B-3"))

    @Test
    fun `prose after the list is not cited`() =
        assertEquals(listOf("AUTH-001"), ids("// @spec AUTH-001 — hashes with sha: SHA-256"))

    @Test
    fun `tokens without a digit are skipped`() =
        assertEquals(listOf("AUTH-1"), ids("@spec AUTH-UI, AUTH-1"))

    @Test
    fun `keyword range covers @spec`() {
        val text = "x // @spec A-1"
        assertEquals("@spec", text.substring(LidAnnotator.findCitations(text).single().keyword))
    }
}
