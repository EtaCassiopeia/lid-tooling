package dev.lid.intellij.status

import com.intellij.openapi.project.Project
import com.intellij.openapi.startup.ProjectActivity
import com.redhat.devtools.lsp4ij.LanguageServerManager
import dev.lid.intellij.LidLanguageServerFactory
import dev.lid.intellij.isLidProject

/**
 * Start the server when a LID project opens, so the status bar shows its
 * check before any mapped file is opened. LSP4IJ otherwise starts it on the
 * first one, and so does `start` without `forceStart`.
 */
class LidStartupActivity : ProjectActivity {
    override suspend fun execute(project: Project) {
        if (isLidProject(project)) {
            LanguageServerManager.getInstance(project).start(
                LidLanguageServerFactory.SERVER_ID,
                LanguageServerManager.StartOptions().setForceStart(true),
            )
        }
    }
}
