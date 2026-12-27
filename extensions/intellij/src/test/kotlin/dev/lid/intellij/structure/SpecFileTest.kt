package dev.lid.intellij.structure

import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

/** Which Markdown files get the server's outline instead of their headings. */
class SpecFileTest {
    @Test
    fun aFileNamedAsSpecsIsASpecFileAnywhere() {
        for (schema1 in listOf(true, false)) {
            assertTrue(isSpecFile("docs/intent/auth/auth-specs.md", schema1))
            assertTrue(isSpecFile("elsewhere/auth-specs.md", schema1))
        }
    }

    @Test
    fun markdownUnderDocsSpecsIsASpecFileOnlyInSchema1() {
        for (path in listOf("docs/specs/auth.md", "docs/specs/web/auth.md")) {
            assertTrue(isSpecFile(path, schema1 = true), path)
            assertFalse(isSpecFile(path, schema1 = false), path)
        }
    }

    @Test
    fun filesTheServerDoesNotLoadAsSpecsKeepTheirHeadings() {
        val others = listOf(
            "docs/specs/README.md",
            "docs/specs/readme.md",
            "docs/specs/_draft.md",
            "docs/specs/.drafts/auth.md",
            "docs/specs/auth.txt",
            "docs/llds/auth.md",
            "sub/docs/specs/auth.md",
        )
        for (path in others) {
            assertFalse(isSpecFile(path, schema1 = true), path)
        }
    }

    @Test
    fun theIndexDecidesForAFileUnderDocsSpecs() {
        val file = "/work/shop/docs/specs/auth.md"
        assertTrue(isProjectSpecFile("/work/shop", file) { "schema_version: 1\n" })
        assertFalse(isProjectSpecFile("/work/shop", file) { "schema_version: 2\n" })
        assertFalse(isProjectSpecFile("/work", file) { "schema_version: 1\n" })
    }

    @Test
    fun theIndexIsNotReadWhenTheNameSettlesIt() {
        val unread = { error("read the index") }
        assertTrue(isProjectSpecFile("/work", "/work/docs/intent/auth/auth-specs.md", unread))
        assertFalse(isProjectSpecFile("/work", "/work/README.md", unread))
    }

    @Test
    fun schema1IsReadFromTheIndex() {
        assertTrue(isSchema1("schema_version: 1\narrows: {}\n"))
        assertTrue(isSchema1("# index\r\nschema_version:  1  # flat\r\narrows: {}\r\n"))
        assertFalse(isSchema1("schema_version: 2\narrows: {}\n"))
        assertFalse(isSchema1("schema_version: 10\n"))
        assertFalse(isSchema1("# schema_version: 1\nschema_version: 2\n"))
        assertFalse(isSchema1(""))
    }
}
