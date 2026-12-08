package dev.lid.intellij.highlight

import dev.lid.intellij.highlight.LidSemanticTokensColorsProvider.Companion.lidKey
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Test

class LidSemanticTokensColorsProviderTest {
    @Test
    fun `the spec keyword gets LID_SPEC_KEYWORD`() =
        assertEquals(LidTextAttributeKeys.SPEC_KEYWORD, lidKey("keyword", listOf("lidSpec")))

    @Test
    fun `cited and declared IDs get LID_SPEC_ID`() {
        assertEquals(LidTextAttributeKeys.SPEC_ID, lidKey("type", listOf("lidSpec")))
        assertEquals(LidTextAttributeKeys.SPEC_ID, lidKey("type", listOf("declaration", "lidSpec")))
    }

    @Test
    fun `status markers get LID_SPEC_STATUS`() =
        assertEquals(LidTextAttributeKeys.SPEC_STATUS, lidKey("enumMember", listOf("lidSpec")))

    @Test
    fun `tokens without lidSpec are left to the default mapping`() {
        assertNull(lidKey("keyword", emptyList()))
        assertNull(lidKey("type", listOf("declaration")))
        assertNull(lidKey("variable", listOf("lidSpec")))
    }
}
