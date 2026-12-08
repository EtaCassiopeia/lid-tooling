package dev.lid.intellij.status

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test

/** The same cases as the VS Code extension's `check-summary.test.ts`. */
class CheckSummaryTest {
    private fun files(n: Int) = List(n) { FileSummary("file:///f$it") }

    @Test
    fun `a clean check is a check mark`() {
        val s = CheckSummary("checked", files = emptyList())
        assertEquals("LID ✓", s.text())
        assertEquals("lidc check: no findings.", s.tooltip())
    }

    @Test
    fun `errors and warnings, errors first, with the file count`() {
        val s = CheckSummary("checked", errors = 2, warnings = 2, files = files(3))
        assertEquals("LID: 2 errors, 2 warnings", s.text())
        assertEquals("lidc check: 2 errors, 2 warnings in 3 files. Click to list the files.", s.tooltip())
    }

    @Test
    fun `one of each is singular`() {
        val s = CheckSummary("checked", errors = 1, warnings = 1, infos = 1, files = files(1))
        assertEquals("LID: 1 error, 1 warning, 1 info", s.text())
        assertEquals("lidc check: 1 error, 1 warning, 1 info in 1 file. Click to list the files.", s.tooltip())
    }

    @Test
    fun `warnings or infos only`() {
        assertEquals("LID: 3 warnings", CheckSummary("checked", warnings = 3).text())
        assertEquals("LID: 3 infos", CheckSummary("checked", infos = 3).text())
    }

    @Test
    fun `a load error carries its message`() {
        val s = CheckSummary("loadError", errors = 1, message = "bad yaml", files = files(1))
        assertEquals("LID: load error", s.text())
        assertEquals("bad yaml", s.tooltip())
    }

    @Test
    fun `no project is plain LID`() {
        val s = CheckSummary("noProject")
        assertEquals("LID", s.text())
        assertEquals("No docs/arrows/index.yaml found", s.tooltip())
    }

    @Test
    fun `missing fields from Gson read as empty`() {
        // Gson skips constructors, so absent fields are null, not defaults.
        val s = CheckSummary(status = "checked", files = null)
        assertEquals(emptyList<FileSummary>(), s.fileList)
        assertEquals("LID ✓", s.text())
    }

    @Test
    fun `a file label is relative to the project base`() {
        val f = FileSummary("file:///repo/src/auth.ts", errors = 1, warnings = 2)
        assertEquals("src/auth.ts — 1 error, 2 warnings", f.label("/repo"))
        assertEquals("/elsewhere/x.md — 1 info", FileSummary("file:///elsewhere/x.md", infos = 1).label("/repo"))
    }
}
