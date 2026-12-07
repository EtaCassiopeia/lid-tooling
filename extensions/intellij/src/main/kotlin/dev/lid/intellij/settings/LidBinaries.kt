package dev.lid.intellij.settings

import dev.lid.intellij.LidLanguageServerFactory
import java.io.File

/**
 * Where to find lid-lsp and lidc.
 *
 * lid-lsp: the `lid.serverPath` setting, else the binary bundled in the
 * plugin's `server/` folder, else `lid-lsp` on PATH. lidc is not bundled:
 * it is taken from beside a configured lid-lsp, else from PATH.
 */
object LidBinaries {
    fun lidLsp(): String = resolveServer(LidSettings.getInstance().serverPath, bundledServer())

    fun lidc(): String = resolveLidc(LidSettings.getInstance().serverPath)

    internal fun resolveServer(configured: String, bundled: File?): String = when {
        configured.isNotBlank() -> configured
        bundled != null && bundled.canExecute() -> bundled.absolutePath
        else -> "lid-lsp"
    }

    internal fun resolveLidc(configuredServer: String): String {
        if (configuredServer.isNotBlank()) {
            val name = if (isWindows()) "lidc.exe" else "lidc"
            val sibling = File(configuredServer).absoluteFile.parentFile?.resolve(name)
            if (sibling != null && sibling.canExecute()) return sibling.path
        }
        return "lidc"
    }

    /** Installed layout: `<plugin-root>/lib/<name>.jar` and `<plugin-root>/server/<binary>`. */
    private fun bundledServer(): File? = runCatching {
        val jar = LidLanguageServerFactory::class.java.protectionDomain?.codeSource?.location?.toURI()?.let(::File)
        jar?.takeIf { it.isFile }?.parentFile?.parentFile?.resolve("server/${platformBinaryName()}")
    }.getOrNull()

    private fun isWindows() = System.getProperty("os.name").lowercase().contains("win")

    private fun platformBinaryName(): String {
        val os = System.getProperty("os.name").lowercase()
        val arch = System.getProperty("os.arch").lowercase()
        return when {
            os.contains("win") -> "lid-lsp-x86_64-pc-windows-msvc.exe"
            os.contains("mac") && arch in listOf("aarch64", "arm64") -> "lid-lsp-aarch64-apple-darwin"
            os.contains("mac") -> "lid-lsp-x86_64-apple-darwin"
            else -> "lid-lsp-x86_64-unknown-linux-gnu"
        }
    }
}
