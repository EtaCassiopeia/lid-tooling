package dev.lid.intellij.ui

import dev.lid.intellij.ui.Ide.action
import dev.lid.intellij.ui.Ide.highlights
import dev.lid.intellij.ui.Ide.js
import dev.lid.intellij.ui.Ide.open
import dev.lid.intellij.ui.Ide.waitFor
import dev.lid.intellij.ui.Ide.waitUntil
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Order
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.TestInstance
import java.io.File
import java.time.Duration

/**
 * docs/intellij.md § Language server features: Rename. Runs last because it
 * rewrites the fixture (each run starts from a fresh copy of it).
 */
@Order(4)
@TestInstance(TestInstance.Lifecycle.PER_CLASS)
class RenameTest {
    private val specs = "docs/intent/auth/auth-specs.md"

    // The rename dialog is modal. Its field and buttons are driven from the
    // robot's thread through invokeAndWait/invokeLater with the dialog's own
    // modality, which is what makes the document change behind setText
    // write-safe.
    private val dialog = """
        var app = com.intellij.openapi.application.ApplicationManager.getApplication();
        var MS = com.intellij.openapi.application.ModalityState;
        function renameDialog() {
            var ws = java.awt.Window.getWindows();
            for (var i = 0; i < ws.length; i++) {
                if (!ws[i].isShowing()) { continue; }
                var dw = com.intellij.openapi.ui.DialogWrapper.findInstance(ws[i]);
                if (dw != null && /LSPRenameRefactoringDialog$/.test(String(dw.getClass().getName()))) { return dw; }
            }
            return null;
        }
        function nameField(c) {
            if (c instanceof com.intellij.ui.EditorTextField) { return c; }
            if (c instanceof java.awt.Container) {
                var ch = c.getComponents();
                for (var i = 0; i < ch.length; i++) { var f = nameField(ch[i]); if (f != null) { return f; } }
            }
            return null;
        }
        function inDialog(dw, fn, wait) {
            var r = new java.lang.Runnable({ run: fn });
            var ms = MS.stateForComponent(dw.getContentPane());
            if (wait) { app.invokeAndWait(r, ms); } else { app.invokeLater(r, ms); }
        }
        // LSP4IJ drops the failure of a rename it cannot apply, and the future
        // of the answer once the file closes. Keep it for the report.
        function note(what, stack) {
            var log = java.lang.System.getProperties().get('lid.documentLog');
            var d = java.lang.System.getProperties().get('lid.document');
            var line = java.lang.System.currentTimeMillis() + ' ' + what + ' stamp=' + d.getModificationStamp()
                + ' sequence=' + d.getModificationSequence()
                + ' unsaved=' + com.intellij.openapi.fileEditor.FileDocumentManager.getInstance().isDocumentUnsaved(d);
            if (stack) {
                var st = java.lang.Thread.currentThread().getStackTrace(); var f = [];
                for (var i = 0; i < st.length; i++) {
                    var n = String(st[i]);
                    if (!/mozilla|remoterobot|reflect|jdk.internal/.test(n)) { f.push(n); }
                }
                line += '\n        at ' + f.slice(0, 45).join('\n        at ');
            }
            log.add(line);
        }
        function watchDocument() {
            var d = editor().getDocument();
            java.lang.System.getProperties().put('lid.document', d);
            java.lang.System.getProperties().put('lid.documentLog', new java.util.concurrent.CopyOnWriteArrayList());
            note('before OK', false);
            d.addDocumentListener(new com.intellij.openapi.editor.event.DocumentListener({
                beforeDocumentChange: function (e) { note('before change', false); },
                documentChanged: function (e) {
                    note('changed at ' + e.getOffset() + ' [' + String(e.getOldFragment()).substring(0, 60) + '] -> ['
                        + String(e.getNewFragment()).substring(0, 60) + '] whole=' + e.isWholeTextReplaced(), true);
                },
            }));
        }
        function keepRenameAnswer() {
            var file = com.intellij.psi.PsiDocumentManager.getInstance(project).getPsiFile(editor().getDocument());
            var support = lsp4ij('LSPFileSupport')
                .getMethod('getSupport', [com.intellij.psi.PsiFile]).invoke(null, [file]);
            java.lang.System.getProperties().put('lid.renameAnswer', support.getRenameSupport().getFuture());
        }
    """.trimIndent()

    @BeforeAll
    fun ready() {
        Ide.awaitProject()
        // NavigatorTest rewrote the spec file on disk; load that into the
        // IDE's documents before rename edits land on them.
        Ide.writeSafe("com.intellij.openapi.vfs.VirtualFileManager.getInstance().syncRefresh();")
        // SettingsAndActionsTest restarted the server: wait until it serves again.
        waitUntil("the server started", Duration.ofSeconds(60)) { Ide.serverStatus() == "started" }
        open("src/Auth.java")
        waitFor("error on AUTH-998 from the running server", Duration.ofSeconds(60)) {
            highlights("src/Auth.java").firstOrNull { it.severity == "ERROR" && it.text.contains("AUTH-998") }
        }
    }

    @AfterEach
    fun tidy() {
        // A failed test must not leave a modal dialog up for the next one.
        js(
            """
            $dialog
            var dw = renameDialog();
            if (dw != null) { inDialog(dw, function () { dw.doCancelAction(); }, true); }
            'ok';
            """.trimIndent(),
            edt = false,
        )
        Ide.escape()
        Ide.closeAllEditors()
    }

    /** Text of the rename dialog's name field, once the dialog is showing. */
    private fun dialogText(): String = waitFor("the rename dialog", Duration.ofSeconds(30)) {
        js(
            """
            $dialog
            var dw = renameDialog();
            var out = '<no dialog>';
            if (dw != null) {
                var f = nameField(dw.getContentPane());
                if (f != null) { out = String(f.getText()); }
            }
            out;
            """.trimIndent(),
            edt = false,
        ).takeUnless { it == "<no dialog>" }
    }

    /** The rename handlers the IDE offers at the caret, for failure messages. */
    private fun renameHandlers(): String = js(
        """
        var dc = com.intellij.ide.DataManager.getInstance().getDataContext(editor().getContentComponent());
        var hs = com.intellij.refactoring.rename.RenameHandlerRegistry.getInstance().getRenameHandlers(dc);
        var out = [];
        for (var i = 0; i < hs.size(); i++) { out.push(String(hs.get(i).getClass().getName())); }
        out.join(', ') || 'none';
        """.trimIndent(),
    )

    private fun dialogShowing(): Boolean =
        js("$dialog\nrenameDialog() != null ? 'yes' : 'no';", edt = false) == "yes"

    /**
     * Rename the ID under the caret at [needle] (+[shift]) in [rel] to
     * [newName] through the Rename action and its dialog, then save. Returns
     * the name the dialog was seeded with.
     */
    private fun rename(rel: String, needle: String, shift: Int, newName: String): String {
        open(rel, needle, shift = shift)
        // LSP4IJ offers rename only once the opened file is connected to the
        // server; before that the action is disabled and does nothing.
        waitUntil("LSP rename available in $rel") { renameHandlers().contains("LSPRenameHandler") }
        action("RenameElement")
        val placeholder = try {
            dialogText()
        } catch (e: AssertionError) {
            throw AssertionError("no LSP rename dialog; rename handlers: ${renameHandlers()}; on screen:\n${Ide.visibleText()}", e)
        }
        js(
            """
            $dialog
            var dw = renameDialog();
            inDialog(dw, function () { nameField(dw.getContentPane()).setText(${Ide.jsString(newName)}); }, true);
            java.lang.System.getProperties().remove('lid.renameAnswer');
            inDialog(dw, function () { watchDocument(); }, true);
            inDialog(dw, function () { note('OK', false); dw.clickDefaultButton(); keepRenameAnswer(); note('after OK', false); }, false);
            'ok';
            """.trimIndent(),
            edt = false,
        )
        try {
            waitUntil("the rename dialog to close") { !dialogShowing() }
        } catch (e: AssertionError) {
            throw AssertionError("rename dialog still open with name '${dialogText()}'", e)
        }
        // The edits are applied after the dialog closes; save until every
        // file on disk has them. LSP4IJ reports a refused edit in a hint that
        // closes after a few seconds, so note any text that appears meanwhile.
        val before = Ide.visibleText().lines().toSet()
        val appeared = linkedSetOf<String>()
        try {
            waitUntil("the rename edits saved") {
                Ide.visibleText().lines().filterTo(appeared) { it.isNotBlank() && it !in before }
                Ide.saveAll()
                disk(specs).contains("**$newName**") && filesContaining(placeholder).isEmpty()
            }
        } catch (e: AssertionError) {
            throw AssertionError(renameReport(placeholder, newName, appeared), e)
        }
        outcomes += "$newName: ${renameAnswer()}\n${documentLog()}"
        return placeholder
    }

    private val outcomes = mutableListOf<String>()

    private fun documentLog(): String = js(
        "$dialog\nnote('report', false); java.lang.String.join('\\n', java.lang.System.getProperties().get('lid.documentLog'));",
        edt = false,
    )

    /** Temporary: apply the kept answer again, and show what is thrown. */
    private fun applyAgain(): String = js(
        """
        var app = com.intellij.openapi.application.ApplicationManager.getApplication();
        var out = 'nothing thrown';
        app.invokeAndWait(new java.lang.Runnable({ run: function () {
            com.intellij.openapi.command.WriteCommandAction.runWriteCommandAction(project, new java.lang.Runnable({ run: function () {
                try {
                    var edits = java.lang.System.getProperties().get('lid.renameAnswer').getNow(null);
                    var apply = lsp4ij('LSPIJUtils').getMethod('applyWorkspaceEdit', [java.lang.Class.forName(
                        'org.eclipse.lsp4j.WorkspaceEdit', true, edits.get(0).edit().getClass().getClassLoader())]);
                    apply.invoke(null, [edits.get(0).edit()]);
                } catch (e) {
                    var w = new java.io.StringWriter();
                    if (e.javaException) { e.javaException.printStackTrace(new java.io.PrintWriter(w)); }
                    out = String(e) + String(w);
                }
            } }));
        } }), com.intellij.openapi.application.ModalityState.nonModal());
        out;
        """.trimIndent(),
        edt = false,
    )

    /**
     * What became of the answer to the last rename in LSP4IJ, which applies it
     * only if the request was not cancelled and no document has changed since.
     */
    private fun renameAnswer(): String = js(
        """
        var app = com.intellij.openapi.application.ApplicationManager.getApplication();
        var out = [];
        function describe() {
            var answer = java.lang.System.getProperties().get('lid.renameAnswer');
            if (answer == null) { out.push('no request was kept'); return; }
            if (!answer.isDone()) { out.push('not answered'); return; }
            if (answer.isCancelled()) { out.push('cancelled'); return; }
            if (answer.isCompletedExceptionally()) {
                try { answer.getNow(null); } catch (e) { out.push('failed: ' + (e.javaException || e)); }
                return;
            }
            var edits = answer.getNow(null);
            out.push('answered by ' + (edits == null ? 0 : edits.size()) + ' server(s)');
            for (var i = 0; edits != null && i < edits.size(); i++) {
                var refusal = edits.get(i).snapshot().validate(edits.get(i).edit());
                out.push(refusal == null ? 'the edit could still be applied' : 'the edit is refused: ' + refusal);
            }
        }
        // The check of the edit needs write access.
        app.invokeAndWait(new java.lang.Runnable({ run: function () {
            app.runWriteAction(new java.lang.Runnable({ run: function () {
                try { describe(); } catch (e) { out.push('not readable: ' + (e.javaException || e)); }
            } }));
        } }), com.intellij.openapi.application.ModalityState.nonModal());
        // A rename that waits for the write lock is not applied either.
        var stacks = java.lang.Thread.getAllStackTraces().entrySet().iterator();
        while (stacks.hasNext()) {
            var stack = stacks.next();
            var frames = java.util.Arrays.asList(stack.getValue());
            if (/lsp4ij\.features\.rename/.test(String(frames))) {
                out.push('still running in ' + stack.getKey().getName() + ': ' + String(frames));
            }
        }
        out.join('\n');
        """.trimIndent(),
        edt = false,
    )

    /** What the IDE shows after a rename that never reached disk. */
    private fun renameReport(placeholder: String, newName: String, appeared: Set<String>): String {
        val onScreen = Ide.visibleText()
        val answer = runCatching { renameAnswer() }.getOrElse { "not readable: ${it.message}" }
        val inEditor = Ide.read(specs).contains("**$newName**")
        val lspLog = System.getenv("UI_LSP_LOG_DIR")?.let { "$it (in CI, the intellij-ide-log artifact)" } ?: "not recorded"
        return """
            |the rename to $newName never reached disk
            |server: ${Ide.serverStatus()}
            |answer in LSP4IJ: $answer
            |$specs document has $newName: $inEditor
            |files with $placeholder: ${filesContaining(placeholder)}
            |files with $newName: ${filesContaining(newName)}
            |unsaved documents: ${Ide.unsavedDocuments()}
            |lid-lsp traffic: $lspLog
            |document: ${runCatching { documentLog() }.getOrElse { it.message }}
            |applied again: ${runCatching { applyAgain() }.getOrElse { it.message }}
            |shown while waiting:
            |${appeared.joinToString("\n")}
            |on screen:
            |$onScreen
        """.trimMargin()
    }

    private fun disk(rel: String) = File(Ide.projectDir, rel).readText()

    private fun filesContaining(id: String): List<String> =
        listOf("docs", "src", "tests")
            .flatMap { File(Ide.projectDir, it).walk().filter(File::isFile).toList() }
            .filter { it.readText().contains(id) }
            .map { it.relativeTo(Ide.projectDir).path }

    private fun errors(rel: String, id: String) =
        highlights(rel).filter { it.severity == "ERROR" && (it.text.contains(id) || it.description.contains(id)) }

    /**
     * Wait until Go to Declaration on [id] in src/session.rs lands on its spec
     * line. Only a server that reloaded after the rename knows [id].
     */
    private fun awaitDefinitionOf(id: String) {
        val line = disk(specs).lines().indexOfFirst { it.contains("**$id**") }
        check(line >= 0) { "$id is not defined in $specs" }
        waitUntil("definition of $id to reach $specs:$line", Duration.ofSeconds(60)) {
            // The jump is asynchronous, and against a stale index it does nothing: ask again.
            open("src/session.rs", id)
            action("GotoDeclaration")
            (1..8).any {
                Thread.sleep(250)
                Ide.caret() == "$specs:$line"
            }
        }
        Ide.closeAllEditors()
    }

    /**
     * Wait for the server to have reloaded, then check that no error on
     * [newId] is or comes back on screen: src/Auth.java shows its
     * unknown-citation error on AUTH-998 and none on [newId], and the files
     * in [alsoClean] show no LID error.
     */
    private fun awaitNoStaleErrors(newId: String, alsoClean: List<String>) {
        // Without the rename there is nothing stale to clear, so this would pass vacuously.
        assertTrue(filesContaining(newId).isNotEmpty(), "the rename to $newId did not happen")
        awaitDefinitionOf(newId)
        val authCitesNewId = disk("src/Auth.java").contains(newId)
        open("src/Auth.java")
        waitUntil("AUTH-998 error and no error on $newId in src/Auth.java") {
            highlights("src/Auth.java").any { it.severity == "ERROR" && it.text.contains("AUTH-998") } &&
                errors("src/Auth.java", newId).isEmpty()
        }
        // The editor may still show the highlights from before it was closed,
        // so the first clean sample can come before any new publish: hold it,
        // so a stale publish that follows is seen.
        if (authCitesNewId) holds("no error on $newId in src/Auth.java") { errors("src/Auth.java", newId).isEmpty() }
        // The server has reloaded, but the IDE may still show, or be about to
        // show, what it published before: hold each file's condition for a few
        // seconds, so a stale publish inside that window is seen.
        for (rel in alsoClean) {
            open(rel)
            holds("no LID error in $rel") { errors(rel, "AUTH-").isEmpty() }
        }
        open(specs)
        holds("no error on $newId in the spec file") { errors(specs, newId).isEmpty() }
    }

    private fun holds(what: String, probe: () -> Boolean) {
        val until = System.nanoTime() + Duration.ofSeconds(3).toNanos()
        while (System.nanoTime() < until) {
            assertTrue(probe(), what)
            Thread.sleep(250)
        }
    }

    @Test
    @Order(1)
    fun renameFromACitationRewritesEveryFile() {
        assertEquals("AUTH-001", rename("src/Auth.java", "AUTH-001", shift = 2, newName = "AUTH-101"))

        assertTrue(
            Regex("""\*\*AUTH-101\*\*: The system shall hash""").containsMatchIn(disk(specs)),
            "spec line renamed:\n${disk(specs)}",
        )
        for (rel in listOf("src/Auth.java", "src/auth.ts", "tests/auth.test.ts")) {
            assertTrue(disk(rel).contains("// @spec AUTH-101"), "$rel:\n${disk(rel)}")
        }
        for (rel in listOf("src/session.rs", "src/Login.kt")) {
            assertTrue(disk(rel).contains("// @spec AUTH-101, AUTH-002"), "$rel:\n${disk(rel)}")
        }
        assertEquals(emptyList<String>(), filesContaining("AUTH-001"))
    }

    @Test
    @Order(2)
    fun noStaleErrorsAfterRenameFromCitation() = awaitNoStaleErrors("AUTH-101", listOf("src/session.rs"))

    @Test
    @Order(3)
    fun renameFromTheDefinitionRewritesEveryFile() {
        assertEquals("AUTH-002", rename(specs, "**AUTH-002**", shift = 3, newName = "AUTH-102"))

        assertTrue(disk(specs).contains("**AUTH-102**"), "spec line renamed:\n${disk(specs)}")
        for (rel in listOf("src/session.rs", "src/Login.kt")) {
            assertTrue(disk(rel).contains("// @spec AUTH-101, AUTH-102"), "$rel:\n${disk(rel)}")
        }
        assertEquals(emptyList<String>(), filesContaining("AUTH-002"))
    }

    @Test
    @Order(4)
    fun noStaleErrorsAfterRenameFromDefinition() {
        awaitNoStaleErrors("AUTH-102", listOf("src/session.rs", "src/Login.kt"))
        throw AssertionError("PROBE outcomes:\n" + outcomes.joinToString("\n"))
    }
}
