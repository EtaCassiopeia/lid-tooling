package dev.lid.intellij.structure

import com.intellij.ide.structureView.StructureViewBuilder
import com.intellij.lang.LanguageStructureViewBuilder
import com.intellij.lang.PsiStructureViewFactory
import com.intellij.openapi.diagnostic.logger
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.intellij.psi.PsiFile
import com.redhat.devtools.lsp4ij.features.documentSymbol.LSPDocumentSymbolStructureViewFactory
import dev.lid.intellij.LidDocumentMatcher
import java.io.File
import java.io.IOException

/**
 * Structure view for Markdown files. A spec file of a LID project gets the
 * language server's outline, one entry per spec; every other Markdown file
 * keeps the Markdown plugin's heading outline.
 *
 * lsp4ij registers its document-symbol structure view only for plain-text
 * and TextMate files, and IntelliJ asks just the first factory registered
 * for a language, so this one is registered first and delegates.
 */
class LidSpecStructureViewFactory : PsiStructureViewFactory {
    private val lsp = LSPDocumentSymbolStructureViewFactory()

    override fun getStructureViewBuilder(psiFile: PsiFile): StructureViewBuilder? {
        val file = psiFile.virtualFile
        if (file != null && LidDocumentMatcher().match(file, psiFile.project) && isProjectSpecFile(file, psiFile.project)) {
            return lsp.getStructureViewBuilder(psiFile)
        }
        return LanguageStructureViewBuilder.getInstance()
            .allForLanguage(psiFile.language)
            .firstOrNull { it !is LidSpecStructureViewFactory }
            ?.getStructureViewBuilder(psiFile)
    }

    private fun isProjectSpecFile(file: VirtualFile, project: Project): Boolean {
        val base = project.basePath ?: return false
        return isProjectSpecFile(base, file.path) { readIndex(base) }
    }

    private fun readIndex(base: String): String =
        try {
            File(base, "docs/arrows/index.yaml").readText()
        } catch (e: IOException) {
            logger<LidSpecStructureViewFactory>().warn("cannot read index.yaml; showing headings", e)
            ""
        }
}

/**
 * Whether [file] is a spec file of the project at [base]. [index] gives the
 * text of its `index.yaml`, read only when the file's name does not settle it.
 */
internal fun isProjectSpecFile(base: String, file: String, index: () -> String): Boolean {
    val path = file.removePrefix("$base/")
    return isSpecFile(path, schema1 = false) || (isSpecFile(path, schema1 = true) && isSchema1(index()))
}

/**
 * Whether the server has an outline of specs for the Markdown file at [path],
 * relative to the project. In a [schema1] project that is every file under
 * `docs/specs/` but the ones lid-core skips: hidden ones, `README.md` and
 * those that start with `_`. A spec file elsewhere that only
 * an arrow doc's `### EARS` list names is not recognised here.
 */
internal fun isSpecFile(path: String, schema1: Boolean): Boolean {
    val name = path.substringAfterLast('/')
    return name.endsWith("-specs.md") ||
        schema1 &&
        path.startsWith("docs/specs/") &&
        name.endsWith(".md") &&
        !name.equals("README.md", ignoreCase = true) &&
        !name.startsWith("_") &&
        "/." !in path
}

private val SCHEMA_1 = Regex("""^schema_version:\s*1\s*(#.*)?$""", RegexOption.MULTILINE)

/** Whether [index], the text of `index.yaml`, is of the flat LID 1.0 layout. */
internal fun isSchema1(index: String): Boolean = SCHEMA_1.containsMatchIn(index)
