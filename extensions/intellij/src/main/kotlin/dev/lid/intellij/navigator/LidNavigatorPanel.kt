package dev.lid.intellij.navigator

import com.intellij.openapi.Disposable
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.diagnostic.logger
import com.intellij.openapi.fileEditor.OpenFileDescriptor
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.ui.jcef.JBCefApp
import com.intellij.ui.jcef.JBCefBrowser
import com.intellij.ui.jcef.JBCefBrowserBase
import com.intellij.ui.jcef.JBCefJSQuery
import com.redhat.devtools.lsp4ij.LanguageServerItem
import com.redhat.devtools.lsp4ij.LanguageServerManager
import com.redhat.devtools.lsp4ij.ServerStatus
import dev.lid.intellij.LidLanguageServerFactory
import org.eclipse.lsp4j.jsonrpc.ResponseErrorException
import java.awt.BorderLayout
import java.nio.file.Path
import java.util.concurrent.CompletableFuture
import javax.swing.JLabel
import javax.swing.JPanel
import javax.swing.SwingConstants

/**
 * The Intent Navigator tool window: a JCEF browser hosting the shared page
 * (extensions/navigator-ui, bundled as `navigator/navigator.js`).
 *
 * The panel only relays: the page asks `lid-lsp` for the graph (`lid/graph`)
 * and sends edits as `workspace/executeCommand`; the panel forwards both to
 * the LSP4IJ server and posts the answer back. The server's `lid/graphChanged`
 * notification, which [dev.lid.intellij.LidLanguageClient] publishes on
 * [LidNavigatorListener.TOPIC], tells the page to re-request the graph.
 */
class LidNavigatorPanel(private val project: Project) : JPanel(BorderLayout()), Disposable {

    private var browser: JBCefBrowser? = null

    /** Set once the page has said `ready`; nothing is posted before. */
    @Volatile
    private var pageReady = false

    init {
        if (!JBCefApp.isSupported()) {
            add(
                JLabel(
                    "<html><center>JCEF not supported.<br>Use a JetBrains Runtime (JBR) to enable the Intent Navigator.</center></html>",
                    SwingConstants.CENTER,
                ),
            )
        } else {
            val b = JBCefBrowser()
            browser = b
            Disposer.register(this, b)
            val query = JBCefJSQuery.create(b as JBCefBrowserBase)
            Disposer.register(b, query)
            query.addHandler { json ->
                onPageMessage(json)
                null
            }

            project.messageBus.connect(this).subscribe(
                LidNavigatorListener.TOPIC,
                object : LidNavigatorListener {
                    override fun graphChanged() {
                        if (pageReady) post(NavigatorBridge.graphChanged())
                    }

                    override fun serverStatusChanged(status: ServerStatus) {
                        if (pageReady) sync(start = false)
                    }
                },
            )

            add(b.component, BorderLayout.CENTER)
            b.loadHTML(shell(query.inject("msgJson")))
        }
    }

    private fun shell(postMessage: String): String {
        val bundle = javaClass.getResource("/navigator/navigator.js")?.readText()
            ?: error("navigator/navigator.js is missing from the plugin")
        val root = project.basePath?.let { Path.of(it).toUri().toString() } ?: ""
        return NavigatorBridge.shellHtml(root, postMessage, bundle)
    }

    // ── Page messages ────────────────────────────────────────────────────────

    private fun onPageMessage(json: String) {
        when (val msg = NavigatorBridge.parse(json)) {
            null -> LOG.warn("LID Navigator: ignoring malformed page message")
            PageMessage.Ready -> {
                pageReady = true
                sync(start = true)
            }
            is PageMessage.OpenFile -> openFile(msg.path, msg.line)
            is PageMessage.Lsp -> forward(msg)
        }
    }

    /**
     * Tell the page whether it can reach a Navigator-capable server: if so it
     * gets `graphChanged` and fetches the graph. While the server is still
     * starting the page says so, and the `started` status change syncs again.
     * With [start], a server that is not running is started (the page has just
     * opened); a status change never starts one, so a server the user stopped
     * stays stopped.
     */
    private fun sync(start: Boolean) {
        if (start && serverStatus() in NOT_RUNNING) {
            LanguageServerManager.getInstance(project).start(LidLanguageServerFactory.SERVER_ID, LanguageServerManager.StartOptions().setForceStart(true))
        }
        server().whenComplete { item, error ->
            when {
                item != null ->
                    post(
                        if (NavigatorBridge.supportsNavigator(item.serverCapabilities?.experimental)) {
                            NavigatorBridge.graphChanged()
                        } else {
                            NavigatorBridge.serverUnavailable(NavigatorBridge.SERVER_UNSUPPORTED)
                        },
                    )
                error == null && serverStatus() in STARTING ->
                    post(NavigatorBridge.serverUnavailable(NavigatorBridge.SERVER_STARTING))
                else -> {
                    if (error != null) LOG.warn("LID Navigator: no language server", error)
                    post(NavigatorBridge.serverUnavailable(NavigatorBridge.SERVER_NOT_RUNNING))
                }
            }
        }
    }

    private fun forward(msg: PageMessage.Lsp) {
        val send: (LidLanguageServerApi) -> CompletableFuture<*> =
            when (val call = NavigatorBridge.lspCall(msg.method, msg.params)) {
                is LspCall.Rejected -> {
                    post(NavigatorBridge.lspError(msg.id, call.message))
                    return
                }
                is LspCall.Graph -> { api -> api.graph(call.params) }
                is LspCall.ExecuteCommand -> { api -> api.workspaceService.executeCommand(call.params) }
            }
        server()
            .thenCompose { item ->
                val api = item?.server as? LidLanguageServerApi
                    ?: throw IllegalStateException(NavigatorBridge.SERVER_NOT_RUNNING)
                send(api)
            }
            .whenComplete { result, error ->
                post(
                    if (error == null) NavigatorBridge.lspResult(msg.id, result)
                    else NavigatorBridge.lspError(msg.id, errorMessage(error)),
                )
            }
    }

    /** The running, initialized server; null when there is none. */
    private fun server(): CompletableFuture<LanguageServerItem?> =
        LanguageServerManager.getInstance(project)
            .getLanguageServer(LidLanguageServerFactory.SERVER_ID)
            .thenCompose { item ->
                item?.initializedServer?.thenApply<LanguageServerItem?> { item }
                    ?: CompletableFuture.completedFuture(null)
            }

    /** Null when the server is not registered. */
    private fun serverStatus(): ServerStatus? =
        LanguageServerManager.getInstance(project).getServerStatus(LidLanguageServerFactory.SERVER_ID)

    private fun openFile(path: String, line: Int?) {
        ApplicationManager.getApplication().invokeLater {
            if (project.isDisposed) return@invokeLater
            val vf = LocalFileSystem.getInstance().refreshAndFindFileByPath(path) ?: return@invokeLater
            val desc = if (line != null && line > 0) OpenFileDescriptor(project, vf, line - 1, 0)
            else OpenFileDescriptor(project, vf)
            desc.navigate(true)
        }
    }

    private fun post(messageJson: String) {
        val b = browser ?: return
        if (b.isDisposed) return
        b.cefBrowser.executeJavaScript(NavigatorBridge.dispatchScript(messageJson), b.cefBrowser.url ?: "about:blank", 0)
    }

    override fun dispose() {
        pageReady = false
        browser = null
    }

    private companion object {
        val LOG = logger<LidNavigatorPanel>()
        val NOT_RUNNING = setOf(ServerStatus.none, ServerStatus.stopped)
        val STARTING = setOf(ServerStatus.none, ServerStatus.checking_installed, ServerStatus.installing, ServerStatus.installed, ServerStatus.starting)

        /** A JSON-RPC error's own message (the page shows it), else the failure's. */
        fun errorMessage(error: Throwable): String {
            val chain = generateSequence(error) { it.cause }
            chain.filterIsInstance<ResponseErrorException>().firstOrNull()?.let { return it.responseError.message }
            val root = chain.last()
            return root.message ?: root.toString()
        }
    }
}
