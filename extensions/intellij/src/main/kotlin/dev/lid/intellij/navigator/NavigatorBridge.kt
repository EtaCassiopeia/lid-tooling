package dev.lid.intellij.navigator

import com.google.gson.Gson
import com.google.gson.GsonBuilder
import com.google.gson.JsonElement
import com.google.gson.JsonNull
import com.google.gson.JsonObject
import com.google.gson.JsonParseException
import com.google.gson.JsonParser
import com.redhat.devtools.lsp4ij.ServerStatus
import org.eclipse.lsp4j.ExecuteCommandParams
import org.eclipse.lsp4j.ServerCapabilities
import org.eclipse.lsp4j.jsonrpc.ResponseErrorException

// The IntelliJ side of the Navigator bridge that needs no IDE: the envelope
// the page and the panel exchange (extensions/navigator-ui/README.md), the
// methods the page may send, the capability check and the HTML shell.

/** A message from the page, as far as the host needs to understand it. */
sealed interface PageMessage {
    /** Forward [method] to the server and answer with the same [id]. */
    data class Lsp(val id: Long, val method: String, val params: JsonElement) : PageMessage

    /** Open the absolute [path], at the 1-based [line] if given. */
    data class OpenFile(val path: String, val line: Int?) : PageMessage

    /** The page is listening: tell it whether it can reach a Navigator-capable server. */
    data object Ready : PageMessage
}

/** A page `lsp` message, checked and turned into the server call it stands for. */
sealed interface LspCall {
    data class Graph(val params: JsonObject) : LspCall

    data class ExecuteCommand(val params: ExecuteCommandParams) : LspCall

    /** Not forwarded; the page gets [message] as `lspError`. */
    data class Rejected(val message: String) : LspCall
}

/** Where a page request goes; see [NavigatorBridge.requestRoute]. */
sealed interface RequestRoute {
    data object StartIfNeeded : RequestRoute

    /** Answered with `lspError` [message], not sent. */
    data class Refuse(val message: String) : RequestRoute
}

object NavigatorBridge {
    /** The only requests the page may send to the language server. */
    val LSP_METHODS: Set<String> = setOf("lid/graph", "workspace/executeCommand")

    /** The `lidNavigator` protocol version the bundled page speaks. */
    const val PROTOCOL_VERSION = 1

    const val SERVER_UNSUPPORTED =
        "This lid-lsp does not support the Navigator; update it or clear lid.serverPath"
    const val SERVER_STARTING = "The LID language server is starting…"
    const val SERVER_DISABLED =
        "The LID language server is disabled. Enable it in the Language Servers tool window, or in Settings → Languages & Frameworks → Language Servers."
    const val SERVER_NOT_RUNNING =
        "The LID language server is not running. Check the Language Servers tool window, or restart the LID server there."

    /** Nulls kept: a `null` result is still a result. */
    private val gson: Gson = GsonBuilder().serializeNulls().create()

    /**
     * Parse a page message. Null for anything that is not a well-formed
     * envelope: there is nobody to answer, so the caller only logs it.
     */
    fun parse(json: String): PageMessage? {
        val obj = try {
            JsonParser.parseString(json) as? JsonObject
        } catch (_: JsonParseException) {
            null
        } ?: return null
        return when (obj.string("type")) {
            "ready" -> PageMessage.Ready
            "openFile" -> obj.string("path")?.let { PageMessage.OpenFile(it, obj.int("line")) }
            "lsp" -> {
                val id = obj.long("id") ?: return null
                val method = obj.string("method") ?: return null
                PageMessage.Lsp(id, method, obj.get("params") ?: JsonNull.INSTANCE)
            }
            else -> null
        }
    }

    /** Check an `lsp` message against the allowlist and the params each method takes. */
    fun lspCall(method: String, params: JsonElement): LspCall = when (method) {
        "lid/graph" ->
            if (params is JsonObject) LspCall.Graph(params)
            else LspCall.Rejected("LID Navigator: lid/graph params must be an object")
        "workspace/executeCommand" -> executeCommand(params)
        else -> LspCall.Rejected("LID Navigator: $method is not allowed")
    }

    private fun executeCommand(params: JsonElement): LspCall {
        val obj = params as? JsonObject
        val command = obj?.string("command")
            ?: return LspCall.Rejected("LID Navigator: workspace/executeCommand needs a command")
        val arguments = when (val args = obj.get("arguments")) {
            null, is JsonNull -> emptyList()
            // Each argument stays a JsonElement, so LSP4J sends an object as an object.
            else -> args.takeIf { it.isJsonArray }?.asJsonArray?.toList<Any>()
                ?: return LspCall.Rejected("LID Navigator: workspace/executeCommand arguments must be an array")
        }
        return LspCall.ExecuteCommand(ExecuteCommandParams(command, arguments))
    }

    /** True when the server's `capabilities.experimental` advertises the protocol the page speaks. */
    fun supportsNavigator(experimental: Any?): Boolean {
        val tree = when (experimental) {
            null -> return false
            is JsonElement -> experimental
            else -> gson.toJsonTree(experimental)
        }
        val version = (tree as? JsonObject)
            ?.getAsJsonObjectOrNull("lidNavigator")
            ?.get("version")
            ?.takeIf { it.isJsonPrimitive && it.asJsonPrimitive.isNumber }
            ?: return false
        return version.asDouble == PROTOCOL_VERSION.toDouble()
    }

    /**
     * What the page should be told about the server: the `graphChanged` or
     * `serverUnavailable` message to post, or null to post nothing.
     *
     * [status] is LSP4IJ's status for the server (null when it is not
     * registered), [enabled] whether its definition is enabled (a server the
     * user stopped, LSP4IJ disabled after crashes, or disabled in settings is
     * not), [startRequested] whether this panel has just started it and is
     * waiting for it, [capabilities] those of the started server, if any, and
     * [graphShown] whether the page has been told it can fetch the graph.
     *
     * An enabled server that is down while a graph is shown (LSP4IJ stops an
     * idle server) changes nothing on the page: the graph stays, and the next
     * request starts the server again. Nor does a server on its way up
     * replace a shown graph with "starting".
     */
    fun availability(
        status: ServerStatus?,
        enabled: Boolean,
        startRequested: Boolean,
        capabilities: ServerCapabilities?,
        graphShown: Boolean,
    ): String? = when {
        !enabled -> serverUnavailable(SERVER_DISABLED)
        status == ServerStatus.started -> when {
            // Status flips before the started item is listed; the next status change or ready syncs again.
            capabilities == null -> if (graphShown) null else serverUnavailable(SERVER_STARTING)
            supportsNavigator(capabilities.experimental) -> graphChanged()
            else -> serverUnavailable(SERVER_UNSUPPORTED)
        }
        graphShown && status != null -> null
        status in STARTING || (status == ServerStatus.none && startRequested) -> serverUnavailable(SERVER_STARTING)
        else -> serverUnavailable(SERVER_NOT_RUNNING)
    }

    /**
     * How a page request reaches the server: through LSP4IJ's
     * `getLanguageServer`, which starts an enabled server that is down (a
     * user action in an open Navigator is reason enough), or not at all.
     */
    fun requestRoute(enabled: Boolean): RequestRoute =
        if (enabled) RequestRoute.StartIfNeeded else RequestRoute.Refuse(SERVER_DISABLED)

    private val STARTING = setOf(
        ServerStatus.checking_installed,
        ServerStatus.installing,
        ServerStatus.installed,
        ServerStatus.starting,
    )

    // ── Host to page ─────────────────────────────────────────────────────────

    fun lspResult(id: Long, result: Any?): String = message("lspResult") {
        addProperty("id", id)
        add("result", toTree(result))
    }

    fun lspError(id: Long, message: String): String = message("lspError") {
        addProperty("id", id)
        addProperty("message", message)
    }

    /**
     * The answer to page request [id], whose server call ended in [result] or
     * [error]. If [result] cannot be turned into JSON the page still gets an
     * answer, an error, and [onBuildFailure] is told why.
     */
    fun answer(id: Long, result: Any?, error: Throwable?, onBuildFailure: (RuntimeException) -> Unit = {}): String = try {
        if (error == null) lspResult(id, result) else lspError(id, errorMessage(error))
    } catch (e: RuntimeException) {
        onBuildFailure(e)
        lspError(id, errorMessage(e))
    }

    /** A JSON-RPC error's own message (the page shows it), else the root cause's. */
    private fun errorMessage(error: Throwable): String {
        val chain = generateSequence(error) { it.cause }
        chain.filterIsInstance<ResponseErrorException>().firstOrNull()?.let { return it.responseError.message }
        val root = chain.last()
        return root.message ?: root.toString()
    }

    fun graphChanged(): String = message("graphChanged") {}

    fun serverUnavailable(message: String): String = message("serverUnavailable") {
        addProperty("message", message)
    }

    /**
     * The script that delivers [messageJson] to the page as a `message` event.
     * [messageJson] is Gson output, which is a valid JavaScript expression
     * (Gson escapes U+2028/U+2029 and HTML characters).
     */
    fun dispatchScript(messageJson: String): String =
        "window.dispatchEvent(new MessageEvent('message',{data:$messageJson}));"

    private fun toTree(value: Any?): JsonElement = when (value) {
        null -> JsonNull.INSTANCE
        is JsonElement -> value
        else -> gson.toJsonTree(value)
    }

    private fun message(type: String, fill: JsonObject.() -> Unit): String =
        gson.toJson(JsonObject().apply { addProperty("type", type); fill() })

    // ── Shell ────────────────────────────────────────────────────────────────

    /**
     * The page's shell. [postMessage] is the body of `window.__lidPostMessage`,
     * which has the JSON-encoded message in `msgJson` (a `JBCefJSQuery` inject);
     * [bundle] is `navigator/navigator.js`, inlined; [root] is the project root
     * as a file URI, which the page passes as `lid/graph`'s `root`.
     */
    fun shellHtml(root: String, postMessage: String, bundle: String): String {
        // An inline script ends at the first `</script`; the bundle must not contain one.
        require(!bundle.contains("</script", ignoreCase = true)) { "navigator.js contains </script" }
        return """<!DOCTYPE html>
<html lang="en">
<head><meta charset="UTF-8"></head>
<body data-root="${attr(root)}">
<script>
window.__lidPostMessage = function (message) { var msgJson = JSON.stringify(message); $postMessage };
</script>
<script>
$bundle
</script>
</body>
</html>"""
    }

    private fun attr(s: String) =
        s.replace("&", "&amp;").replace("\"", "&quot;").replace("<", "&lt;").replace(">", "&gt;")

    private fun JsonObject.string(key: String): String? =
        get(key)?.takeIf { it.isJsonPrimitive && it.asJsonPrimitive.isString }?.asString

    private fun JsonObject.long(key: String): Long? =
        get(key)?.takeIf { it.isJsonPrimitive && it.asJsonPrimitive.isNumber }?.asLong

    private fun JsonObject.int(key: String): Int? =
        get(key)?.takeIf { it.isJsonPrimitive && it.asJsonPrimitive.isNumber }?.asInt

    private fun JsonObject.getAsJsonObjectOrNull(key: String): JsonObject? = get(key) as? JsonObject
}
