package dev.lid.intellij

import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.redhat.devtools.lsp4ij.LanguageServerFactory
import com.redhat.devtools.lsp4ij.client.LanguageClientImpl
import com.redhat.devtools.lsp4ij.server.OSProcessStreamConnectionProvider
import com.redhat.devtools.lsp4ij.server.StreamConnectionProvider
import dev.lid.intellij.navigator.LidLanguageServerApi
import dev.lid.intellij.settings.LidBinaries
import org.eclipse.lsp4j.services.LanguageServer

class LidLanguageServerFactory : LanguageServerFactory {
    override fun createConnectionProvider(project: Project): StreamConnectionProvider =
        LidLanguageServer(project)

    override fun createLanguageClient(project: Project): LanguageClientImpl = LidLanguageClient(project)

    /** Adds `lid/graph` to the server proxy. */
    override fun getServerInterface(): Class<out LanguageServer> = LidLanguageServerApi::class.java

    companion object {
        /** The `<server id>` in plugin.xml. */
        const val SERVER_ID = "dev.lid.lsp"
    }
}

private class LidLanguageServer(project: Project) : OSProcessStreamConnectionProvider() {
    init {
        setCommandLine(
            GeneralCommandLine(LidBinaries.lidLsp())
                .withWorkDirectory(project.basePath),
        )
    }

    /** Ask for `lid/checkSummary`, the result of the last full check. */
    override fun getInitializationOptions(rootUri: VirtualFile?): Any = mapOf("checkSummary" to true)
}
