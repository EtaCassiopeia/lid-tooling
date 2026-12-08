package dev.lid.intellij.highlight

import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.psi.PsiFile
import com.redhat.devtools.lsp4ij.features.semanticTokens.DefaultSemanticTokensColorsProvider

/**
 * Colours lid-lsp's semantic tokens with the LID keys, so highlighting comes
 * from the server's parser while colour-scheme customisations of
 * `LID_SPEC_*` (Settings › Editor › Color Scheme › LID) keep applying.
 *
 * The server marks every LID token with the `lidSpec` modifier; anything
 * else is left to LSP4IJ's default mapping.
 */
class LidSemanticTokensColorsProvider : DefaultSemanticTokensColorsProvider() {
    override fun getTextAttributesKey(tokenType: String, tokenModifiers: List<String>, file: PsiFile): TextAttributesKey? =
        lidKey(tokenType, tokenModifiers) ?: super.getTextAttributesKey(tokenType, tokenModifiers, file)

    companion object {
        const val LID_SPEC = "lidSpec"

        /** The LID key for a `lidSpec` token, or null for any other token. */
        fun lidKey(tokenType: String, tokenModifiers: List<String>): TextAttributesKey? {
            if (LID_SPEC !in tokenModifiers) return null
            return when (tokenType) {
                "keyword" -> LidTextAttributeKeys.SPEC_KEYWORD
                "type" -> LidTextAttributeKeys.SPEC_ID
                "enumMember" -> LidTextAttributeKeys.SPEC_STATUS
                else -> null
            }
        }
    }
}
