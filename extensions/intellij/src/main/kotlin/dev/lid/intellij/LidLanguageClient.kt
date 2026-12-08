package dev.lid.intellij

import com.intellij.openapi.project.Project
import com.redhat.devtools.lsp4ij.ServerStatus
import com.redhat.devtools.lsp4ij.client.LanguageClientImpl
import dev.lid.intellij.status.CheckSummary
import dev.lid.intellij.status.LidCheckSummaryService
import org.eclipse.lsp4j.jsonrpc.services.JsonNotification

/** Notifications `lid-lsp` sends beyond the standard protocol. */
interface LidClientProtocol {
    @JsonNotification("lid/checkSummary")
    fun checkSummary(summary: CheckSummary)
}

/** Receives `lid/checkSummary` for the status bar. */
class LidLanguageClient(project: Project) : LanguageClientImpl(project), LidClientProtocol {
    override fun checkSummary(summary: CheckSummary) {
        LidCheckSummaryService.getInstance(project).update(summary)
    }

    override fun handleServerStatusChanged(serverStatus: ServerStatus) {
        super.handleServerStatusChanged(serverStatus)
        // A summary is only good while the server that sent it runs.
        if (serverStatus != ServerStatus.started) {
            LidCheckSummaryService.getInstance(project).update(null)
        }
    }
}
