package dev.lid.intellij.navigator

import com.google.gson.JsonElement
import com.google.gson.JsonObject
import org.eclipse.lsp4j.jsonrpc.services.JsonRequest
import org.eclipse.lsp4j.services.LanguageServer
import java.util.concurrent.CompletableFuture

/**
 * `lid-lsp`'s requests beyond the standard protocol. LSP4IJ builds the server
 * proxy from this interface (see `LidLanguageServerFactory.getServerInterface`).
 */
interface LidLanguageServerApi : LanguageServer {
    /**
     * The Navigator graph. [params] is `{ root? }` and must be an object:
     * the server rejects a request without params.
     */
    @JsonRequest("lid/graph")
    fun graph(params: JsonObject): CompletableFuture<JsonElement>
}
