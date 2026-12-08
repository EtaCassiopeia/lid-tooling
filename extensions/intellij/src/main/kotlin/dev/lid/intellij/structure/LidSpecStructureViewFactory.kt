package dev.lid.intellij.structure

import com.intellij.ide.structureView.StructureViewBuilder
import com.intellij.lang.LanguageStructureViewBuilder
import com.intellij.lang.PsiStructureViewFactory
import com.intellij.psi.PsiFile
import com.redhat.devtools.lsp4ij.features.documentSymbol.LSPDocumentSymbolStructureViewFactory
import dev.lid.intellij.LidDocumentMatcher

/**
 * Structure view for Markdown files. A spec file (`*-specs.md` in a LID
 * project) gets the language server's outline, one entry per spec; every
 * other Markdown file keeps the Markdown plugin's heading outline.
 *
 * lsp4ij registers its document-symbol structure view only for plain-text
 * and TextMate files, and IntelliJ asks just the first factory registered
 * for a language, so this one is registered first and delegates.
 */
class LidSpecStructureViewFactory : PsiStructureViewFactory {
    private val lsp = LSPDocumentSymbolStructureViewFactory()

    override fun getStructureViewBuilder(psiFile: PsiFile): StructureViewBuilder? {
        val file = psiFile.virtualFile
        if (file != null && isSpecFile(file.name) && LidDocumentMatcher().match(file, psiFile.project)) {
            return lsp.getStructureViewBuilder(psiFile)
        }
        return LanguageStructureViewBuilder.getInstance()
            .allForLanguage(psiFile.language)
            .firstOrNull { it !is LidSpecStructureViewFactory }
            ?.getStructureViewBuilder(psiFile)
    }

    companion object {
        fun isSpecFile(name: String): Boolean = name.endsWith("-specs.md")
    }
}
