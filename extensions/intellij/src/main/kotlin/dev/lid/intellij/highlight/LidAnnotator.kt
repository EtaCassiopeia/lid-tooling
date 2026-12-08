package dev.lid.intellij.highlight

import com.intellij.lang.annotation.AnnotationHolder
import com.intellij.lang.annotation.Annotator
import com.intellij.lang.annotation.HighlightSeverity
import com.intellij.openapi.editor.colors.TextAttributesKey
import com.intellij.openapi.util.TextRange
import com.intellij.psi.PsiElement
import com.intellij.psi.PsiFile
import java.io.File

class LidAnnotator : Annotator {

    override fun annotate(element: PsiElement, holder: AnnotationHolder) {
        if (element !is PsiFile) return
        // Registered for every language: stay out of non-LID projects.
        val base = element.project.basePath ?: return
        if (!File(base, "docs/arrows/index.yaml").isFile) return
        val text = element.text

        for (c in findCitations(text)) {
            highlight(holder, c.keyword, LidTextAttributeKeys.SPEC_KEYWORD)
            for (id in c.ids) highlight(holder, id, LidTextAttributeKeys.SPEC_ID)
        }

        // - [x] **AUTH-001**: text  in *-specs.md files
        if (element.name.endsWith("-specs.md")) {
            for (match in DEFINITION_PATTERN.findAll(text)) {
                highlight(holder, match.groups[1]!!.range, LidTextAttributeKeys.SPEC_STATUS)
                highlight(holder, match.groups[2]!!.range, LidTextAttributeKeys.SPEC_ID)
            }
        }
    }

    // IntRange from Kotlin regex is inclusive on both ends; TextRange end is exclusive.
    private fun highlight(holder: AnnotationHolder, range: IntRange, key: TextAttributesKey) {
        holder.newSilentAnnotation(HighlightSeverity.INFORMATION)
            .range(TextRange(range.first, range.last + 1))
            .textAttributes(key)
            .create()
    }

    /** One `@spec` keyword and the IDs of the list that follows it. */
    data class Citation(val keyword: IntRange, val ids: List<IntRange>)

    companion object {
        private const val ID = """[A-Z][A-Z0-9]*(?:-[A-Z0-9]+)+\b"""

        // The citation grammar of lid-core's find_citations_in_line: the IDs,
        // separated by commas and/or whitespace, directly after `@spec`.
        private val CITATION_LIST = Regex("""(@spec)\b\s+($ID(?:(?:\s*,\s*|\s+)$ID)*)""")
        private val ID_IN_LIST = Regex(ID)

        // Matches: - [ ] **AUTH-001**:  or  - [x] **AUTH-001**:  or  - [D] **AUTH-001**:
        private val DEFINITION_PATTERN =
            Regex("""-\s+\[([xD ])\]\s+\*\*([A-Z][A-Z0-9]*(?:-[A-Z0-9]+)*-\d+)\*\*""")

        /** Citations in [text]; IDs without a digit are not spec IDs and are skipped. */
        fun findCitations(text: String): List<Citation> =
            CITATION_LIST.findAll(text).map { m ->
                val list = m.groups[2]!!
                Citation(
                    keyword = m.groups[1]!!.range,
                    ids = ID_IN_LIST.findAll(list.value)
                        .filter { id -> id.value.any(Char::isDigit) }
                        .map { id -> (list.range.first + id.range.first)..(list.range.first + id.range.last) }
                        .toList(),
                )
            }.toList()
    }
}
