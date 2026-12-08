package dev.lid.intellij.settings

import com.intellij.openapi.components.BaseState
import com.intellij.openapi.components.Service
import com.intellij.openapi.components.SimplePersistentStateComponent
import com.intellij.openapi.components.State
import com.intellij.openapi.components.Storage
import com.intellij.openapi.components.service

/** Application-wide plugin settings (Settings → Tools → LID). */
@Service(Service.Level.APP)
@State(name = "LidSettings", storages = [Storage("lid.xml")])
class LidSettings : SimplePersistentStateComponent<LidSettings.Options>(Options()) {
    class Options : BaseState() {
        /** `lid.serverPath`: the lid-lsp binary to run; blank means bundled, then PATH. */
        var serverPath by string()
    }

    var serverPath: String
        get() = state.serverPath.orEmpty()
        set(value) {
            state.serverPath = value.trim().ifEmpty { null }
        }

    companion object {
        fun getInstance(): LidSettings = service()
    }
}
