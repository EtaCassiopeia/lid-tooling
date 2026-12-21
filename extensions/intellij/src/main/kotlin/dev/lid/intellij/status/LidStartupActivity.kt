package dev.lid.intellij.status

import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.diagnostic.logger
import com.intellij.openapi.project.Project
import com.intellij.openapi.startup.ProjectActivity
import com.intellij.openapi.util.text.StringUtil
import com.redhat.devtools.lsp4ij.LanguageServerManager
import com.redhat.devtools.lsp4ij.LanguageServersRegistry
import com.redhat.devtools.lsp4ij.server.LanguageServerException
import dev.lid.intellij.LidLanguageServerFactory
import dev.lid.intellij.isLidProject

/**
 * Start the server when a LID project opens, so the status bar shows its
 * check before any mapped file is opened. LSP4IJ otherwise starts it on the
 * first one, and so does `start` without `forceStart`.
 */
class LidStartupActivity : ProjectActivity {
    override suspend fun execute(project: Project) {
        startLidServer(project)
    }
}

/** False when the user stopped the server, LSP4IJ disabled it after crashes, or it is disabled in settings. */
internal fun lidServerEnabled(project: Project): Boolean =
    LanguageServersRegistry.getInstance().getServerDefinition(LidLanguageServerFactory.SERVER_ID)?.isEnabled(project) == true

/**
 * Start lid-lsp in [project] now, if it is a LID project, rather than when the
 * first mapped file opens. With [restart], a running server is restarted, so a
 * new binary takes effect. A server the user stopped (disabled) is left alone;
 * a failure to start is reported in a notification.
 */
fun startLidServer(project: Project, restart: Boolean = false) {
    if (!isLidProject(project)) return
    // LSP4IJ's start enables a disabled server unless told not to.
    if (!lidServerEnabled(project)) {
        logger<LidStartupActivity>().info("LID: the language server is disabled; not starting it")
        return
    }
    try {
        LanguageServerManager.getInstance(project).start(
            LidLanguageServerFactory.SERVER_ID,
            // forceRestart restarts the running server in place, so there is
            // no separate stop for this start to race.
            LanguageServerManager.StartOptions().setForceStart(true).setForceRestart(restart),
        )
    } catch (e: LanguageServerException) {
        logger<LidStartupActivity>().warn("LID: could not start the language server", e)
        // Notification content is HTML.
        val reason = StringUtil.escapeXmlEntities(e.message ?: e.toString())
        NotificationGroupManager.getInstance()
            .getNotificationGroup("LID")
            .createNotification("Could not start the LID language server: $reason", NotificationType.WARNING)
            .notify(project)
    }
}
