package dev.lid.intellij.navigator

import com.intellij.util.messages.Topic
import com.redhat.devtools.lsp4ij.ServerStatus

/** What the Navigator panel hears from the language client, on the project bus. */
interface LidNavigatorListener {
    /** The server sent `lid/graphChanged`: the page should re-request the graph. */
    fun graphChanged() {}

    /** The server started, stopped or restarted. */
    fun serverStatusChanged(status: ServerStatus) {}

    companion object {
        @JvmField
        @Topic.ProjectLevel
        val TOPIC: Topic<LidNavigatorListener> =
            Topic.create("LID Navigator", LidNavigatorListener::class.java)
    }
}
