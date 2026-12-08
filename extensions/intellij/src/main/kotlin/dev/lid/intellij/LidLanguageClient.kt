package dev.lid.intellij

import com.google.gson.JsonObject
import com.intellij.openapi.project.Project
import com.redhat.devtools.lsp4ij.ServerStatus
import com.redhat.devtools.lsp4ij.client.LanguageClientImpl
import dev.lid.intellij.navigator.LidNavigatorListener
import dev.lid.intellij.status.CheckSummary
import dev.lid.intellij.status.LidCheckSummaryService
import org.eclipse.lsp4j.jsonrpc.services.JsonNotification

/** Notifications `lid-lsp` sends beyond the standard protocol. */
interface LidClientProtocol {
    @JsonNotification("lid/checkSummary")
    fun checkSummary(summary: CheckSummary)

    /** The server reloaded the project; params are `{}`. */
    @JsonNotification("lid/graphChanged")
    fun graphChanged(params: JsonObject?)
}

/**
 * Receives `lid/checkSummary` for the status bar, and passes `lid/graphChanged`
 * and server status changes to the Navigator over [LidNavigatorListener.TOPIC].
 */
class LidLanguageClient(project: Project) : LanguageClientImpl(project), LidClientProtocol {
    override fun checkSummary(summary: CheckSummary) {
        LidCheckSummaryService.getInstance(project).update(summary)
    }

    override fun graphChanged(params: JsonObject?) {
        navigator().graphChanged()
    }

    override fun handleServerStatusChanged(serverStatus: ServerStatus) {
        super.handleServerStatusChanged(serverStatus)
        // A summary is only good while the server that sent it runs.
        if (serverStatus != ServerStatus.started) {
            LidCheckSummaryService.getInstance(project).update(null)
        }
        navigator().serverStatusChanged(serverStatus)
    }

    /** Status changes still arrive while the project closes; nobody listens then. */
    private fun navigator(): LidNavigatorListener =
        if (project.isDisposed) object : LidNavigatorListener {}
        else project.messageBus.syncPublisher(LidNavigatorListener.TOPIC)
}
