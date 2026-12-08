package dev.lid.intellij

import com.intellij.execution.configurations.GeneralCommandLine
import com.intellij.openapi.project.Project
import com.redhat.devtools.lsp4ij.LanguageServerFactory
import com.redhat.devtools.lsp4ij.server.OSProcessStreamConnectionProvider
import com.redhat.devtools.lsp4ij.server.StreamConnectionProvider
import dev.lid.intellij.settings.LidBinaries

class LidLanguageServerFactory : LanguageServerFactory {
    override fun createConnectionProvider(project: Project): StreamConnectionProvider =
        LidLanguageServer(project)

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
}
