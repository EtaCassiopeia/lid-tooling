package dev.lid.intellij.navigator

import com.google.gson.JsonNull
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import com.redhat.devtools.lsp4ij.ServerStatus
import org.eclipse.lsp4j.ServerCapabilities
import org.eclipse.lsp4j.jsonrpc.ResponseErrorException
import org.eclipse.lsp4j.jsonrpc.messages.ResponseError
import org.eclipse.lsp4j.jsonrpc.messages.ResponseErrorCode
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertThrows
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import java.io.File
import java.util.concurrent.CompletionException

/** The envelope of extensions/navigator-ui/README.md § Bridge, host side. */
class NavigatorBridgeTest {
    private fun obj(json: String) = JsonParser.parseString(json).asJsonObject

    // ── Page to host ─────────────────────────────────────────────────────────

    @Test
    fun `ready, openFile and lsp messages parse`() {
        assertEquals(PageMessage.Ready, NavigatorBridge.parse("""{"type":"ready"}"""))
        assertEquals(PageMessage.OpenFile("/p/a.md", 3), NavigatorBridge.parse("""{"type":"openFile","path":"/p/a.md","line":3}"""))
        assertEquals(PageMessage.OpenFile("/p/a.md", null), NavigatorBridge.parse("""{"type":"openFile","path":"/p/a.md"}"""))
        assertEquals(
            PageMessage.Lsp(7, "lid/graph", obj("""{"root":"file:///p"}""")),
            NavigatorBridge.parse("""{"type":"lsp","id":7,"method":"lid/graph","params":{"root":"file:///p"}}"""),
        )
    }

    @Test
    fun `an lsp message without params carries JSON null`() {
        assertEquals(PageMessage.Lsp(1, "lid/graph", JsonNull.INSTANCE), NavigatorBridge.parse("""{"type":"lsp","id":1,"method":"lid/graph"}"""))
    }

    @Test
    fun `malformed or unknown messages are null`() {
        for (json in listOf("", "not json", "[]", "\"ready\"", """{"type":"graph"}""", """{"type":"openFile"}""", """{"type":"lsp","method":"lid/graph"}""", """{"type":"lsp","id":"1","method":"lid/graph"}""", """{"type":"lsp","id":1}""")) {
            assertNull(NavigatorBridge.parse(json), json)
        }
    }

    @Test
    fun `lid graph is forwarded with its params object`() {
        val call = NavigatorBridge.lspCall("lid/graph", obj("{}"))
        assertEquals(LspCall.Graph(JsonObject()), call)
    }

    @Test
    fun `lid graph params must be an object`() {
        assertInstanceOf(LspCall.Rejected::class.java, NavigatorBridge.lspCall("lid/graph", JsonNull.INSTANCE))
        assertInstanceOf(LspCall.Rejected::class.java, NavigatorBridge.lspCall("lid/graph", JsonParser.parseString("[]")))
    }

    @Test
    fun `executeCommand keeps its single argument a JSON object`() {
        val call = NavigatorBridge.lspCall(
            "workspace/executeCommand",
            obj("""{"command":"lid.navigator.updateSegment","arguments":[{"segmentId":"auth","status":"AUDITED"}]}"""),
        )
        val params = (call as LspCall.ExecuteCommand).params
        assertEquals("lid.navigator.updateSegment", params.command)
        assertEquals(listOf(obj("""{"segmentId":"auth","status":"AUDITED"}""")), params.arguments)
    }

    @Test
    fun `executeCommand needs a command and an argument array`() {
        for (params in listOf("{}", """{"command":1}""", """{"command":"x","arguments":{}}""")) {
            assertInstanceOf(LspCall.Rejected::class.java, NavigatorBridge.lspCall("workspace/executeCommand", obj(params)), params)
        }
        assertInstanceOf(LspCall.Rejected::class.java, NavigatorBridge.lspCall("workspace/executeCommand", JsonNull.INSTANCE))
    }

    @Test
    fun `only the two Navigator methods are forwarded`() {
        for (method in listOf("shutdown", "exit", "textDocument/rename", "lid/graphX")) {
            val call = NavigatorBridge.lspCall(method, obj("{}"))
            assertEquals(LspCall.Rejected("LID Navigator: $method is not allowed"), call)
        }
        assertEquals(setOf("lid/graph", "workspace/executeCommand"), NavigatorBridge.LSP_METHODS)
    }

    // ── Capability ───────────────────────────────────────────────────────────

    @Test
    fun `the Navigator needs experimental lidNavigator version 1`() {
        assertTrue(NavigatorBridge.supportsNavigator(obj("""{"lidNavigator":{"version":1}}""")))
        assertTrue(NavigatorBridge.supportsNavigator(mapOf("lidNavigator" to mapOf("version" to 1))))
        assertFalse(NavigatorBridge.supportsNavigator(null))
        assertFalse(NavigatorBridge.supportsNavigator(obj("{}")))
        assertFalse(NavigatorBridge.supportsNavigator(obj("""{"lidNavigator":{"version":2}}""")))
        assertFalse(NavigatorBridge.supportsNavigator(obj("""{"lidNavigator":{"version":"1"}}""")))
        assertFalse(NavigatorBridge.supportsNavigator(obj("""{"lidNavigator":true}""")))
    }

    // ── Host to page ─────────────────────────────────────────────────────────

    @Test
    fun `replies are JSON envelopes`() {
        assertEquals(obj("""{"type":"lspResult","id":4,"result":{"message":"ok"}}"""), obj(NavigatorBridge.lspResult(4, obj("""{"message":"ok"}"""))))
        assertEquals(obj("""{"type":"lspResult","id":4,"result":null}"""), obj(NavigatorBridge.lspResult(4, null)))
        assertEquals(obj("""{"type":"lspError","id":5,"message":"bad"}"""), obj(NavigatorBridge.lspError(5, "bad")))
        assertEquals(obj("""{"type":"graphChanged"}"""), obj(NavigatorBridge.graphChanged()))
        assertEquals(obj("""{"type":"serverUnavailable","message":"gone"}"""), obj(NavigatorBridge.serverUnavailable("gone")))
    }

    @Test
    fun `a successful result is answered with lspResult`() {
        assertEquals(
            obj("""{"type":"lspResult","id":4,"result":{"message":"ok"}}"""),
            obj(NavigatorBridge.answer(4, obj("""{"message":"ok"}"""), null)),
        )
    }

    @Test
    fun `a result that cannot be serialised is answered with lspError`() {
        // Gson refuses a java.lang.Class; the rest of the test means nothing if it ever accepts one.
        assertThrows(RuntimeException::class.java) { NavigatorBridge.lspResult(7, String::class.java) }

        val failures = mutableListOf<RuntimeException>()
        val reply = obj(NavigatorBridge.answer(7, String::class.java, null) { failures += it })
        assertEquals("lspError", reply["type"].asString)
        assertEquals(7, reply["id"].asLong)
        assertTrue(reply["message"].asString.isNotBlank())
        assertEquals(1, failures.size)
    }

    @Test
    fun `a JSON-RPC error answers with the server's own message`() {
        val error = ResponseErrorException(ResponseError(ResponseErrorCode.InvalidParams, "bad root", null))
        // With a cause of its own, so the root cause's message is not the server's.
        error.initCause(IllegalStateException("inner"))
        assertEquals(
            obj("""{"type":"lspError","id":5,"message":"bad root"}"""),
            obj(NavigatorBridge.answer(5, null, CompletionException(error))),
        )
    }

    @Test
    fun `another failure answers with the root cause's message`() {
        assertEquals(
            obj("""{"type":"lspError","id":6,"message":"inner"}"""),
            obj(NavigatorBridge.answer(6, null, RuntimeException("outer", IllegalStateException("inner")))),
        )
    }

    @Test
    fun `message text cannot break out of the dispatch script`() {
        val nasty = "\"'}));alert(1);//</script> \\"
        val json = NavigatorBridge.lspError(1, nasty)
        val script = NavigatorBridge.dispatchScript(json)
        assertEquals("window.dispatchEvent(new MessageEvent('message',{data:$json}));", script)
        assertFalse(json.contains("</script>"), json)
        assertFalse(json.contains(" "), json)
        assertEquals(nasty, obj(json).get("message").asString)
    }

    // ── Shell ────────────────────────────────────────────────────────────────

    @Test
    fun `the shell defines the bridge before the bundle and escapes the root`() {
        val html = NavigatorBridge.shellHtml("file:///a%20b/\"x\"", "cefQuery(msgJson);", "console.log('page');")
        assertTrue(html.contains("""data-root="file:///a%20b/&quot;x&quot;""""), html)
        val bridge = html.indexOf("window.__lidPostMessage = function (message) { var msgJson = JSON.stringify(message); cefQuery(msgJson); };")
        assertTrue(bridge >= 0, html)
        assertTrue(html.indexOf("console.log('page');") > bridge, html)
    }

    @Test
    fun `a bundle with a closing script tag is refused`() {
        assertThrows(IllegalArgumentException::class.java) {
            NavigatorBridge.shellHtml("file:///p", "", "var s = '</script>';")
        }
    }

    // ── Server availability ──────────────────────────────────────────────────

    private val navigatorCaps = ServerCapabilities().apply { experimental = obj("""{"lidNavigator":{"version":1}}""") }
    private val oldCaps = ServerCapabilities()

    private fun unavailable(message: String) = NavigatorBridge.serverUnavailable(message)

    private fun availability(
        status: ServerStatus?,
        enabled: Boolean = true,
        startRequested: Boolean = false,
        caps: ServerCapabilities? = null,
        graphShown: Boolean = false,
    ) = NavigatorBridge.availability(status, enabled, startRequested, caps, graphShown)

    @Test
    fun `a started Navigator-capable server gets the graph`() {
        assertEquals(NavigatorBridge.graphChanged(), availability(ServerStatus.started, caps = navigatorCaps))
    }

    @Test
    fun `a started server without the capability is unsupported`() {
        assertEquals(unavailable(NavigatorBridge.SERVER_UNSUPPORTED), availability(ServerStatus.started, caps = oldCaps))
    }

    @Test
    fun `a started server not listed yet is still starting`() {
        assertEquals(unavailable(NavigatorBridge.SERVER_STARTING), availability(ServerStatus.started, caps = null))
    }

    @Test
    fun `starting and installing statuses are starting`() {
        for (status in listOf(ServerStatus.starting, ServerStatus.checking_installed, ServerStatus.installing, ServerStatus.installed)) {
            assertEquals(unavailable(NavigatorBridge.SERVER_STARTING), availability(status), status.name)
        }
    }

    @Test
    fun `none is starting only right after this panel started the server`() {
        assertEquals(unavailable(NavigatorBridge.SERVER_STARTING), availability(ServerStatus.none, startRequested = true))
        assertEquals(unavailable(NavigatorBridge.SERVER_NOT_RUNNING), availability(ServerStatus.none))
    }

    @Test
    fun `stopping, stopped, not installed or unregistered is not running`() {
        for (status in listOf(ServerStatus.stopping, ServerStatus.stopped, ServerStatus.not_installed, null)) {
            assertEquals(unavailable(NavigatorBridge.SERVER_NOT_RUNNING), availability(status, startRequested = true, caps = navigatorCaps), "$status")
        }
    }

    @Test
    fun `a disabled server says so whatever its status, graph or not`() {
        for (status in listOf(ServerStatus.none, ServerStatus.stopped, ServerStatus.started)) {
            for (graphShown in listOf(false, true)) {
                assertEquals(
                    unavailable(NavigatorBridge.SERVER_DISABLED),
                    availability(status, enabled = false, startRequested = true, caps = navigatorCaps, graphShown = graphShown),
                    "$status, graphShown=$graphShown",
                )
            }
        }
    }

    @Test
    fun `an idle stop of an enabled server leaves a shown graph alone`() {
        for (status in listOf(ServerStatus.stopping, ServerStatus.stopped, ServerStatus.none)) {
            assertNull(availability(status, graphShown = true), status.name)
        }
    }

    @Test
    fun `a restart under a shown graph does not post starting`() {
        for (status in listOf(ServerStatus.starting, ServerStatus.installing)) {
            assertNull(availability(status, startRequested = true, graphShown = true), status.name)
        }
        assertNull(availability(ServerStatus.started, caps = null, graphShown = true))
    }

    @Test
    fun `started again under a shown graph refreshes it once`() {
        assertEquals(NavigatorBridge.graphChanged(), availability(ServerStatus.started, caps = navigatorCaps, graphShown = true))
        assertEquals(unavailable(NavigatorBridge.SERVER_UNSUPPORTED), availability(ServerStatus.started, caps = oldCaps, graphShown = true))
    }

    @Test
    fun `an unregistered server is not running even under a graph`() {
        assertEquals(unavailable(NavigatorBridge.SERVER_NOT_RUNNING), availability(null, graphShown = true))
    }

    @Test
    fun `a request to an enabled server goes through getLanguageServer, which starts it if down`() {
        assertEquals(RequestRoute.StartIfNeeded, NavigatorBridge.requestRoute(enabled = true))
    }

    @Test
    fun `a request to a disabled server is refused with the disabled message`() {
        assertEquals(RequestRoute.Refuse(NavigatorBridge.SERVER_DISABLED), NavigatorBridge.requestRoute(enabled = false))
    }

    // ── The real bundle ──────────────────────────────────────────────────────

    @Test
    fun `the built navigator bundle fits in the shell`() {
        // Gradle builds extensions/navigator-ui before the tests and passes its output.
        val path = System.getProperty("lid.navigatorBundle")
        assertTrue(!path.isNullOrEmpty(), "lid.navigatorBundle is set by the Gradle test task")
        val bundle = File(path!!).readText()
        val html = NavigatorBridge.shellHtml("file:///p", "cefQuery(msgJson);", bundle)
        assertTrue(html.contains(bundle))
    }
}
