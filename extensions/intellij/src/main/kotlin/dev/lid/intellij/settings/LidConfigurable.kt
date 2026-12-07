package dev.lid.intellij.settings

import com.intellij.openapi.fileChooser.FileChooserDescriptorFactory
import com.intellij.openapi.options.Configurable
import com.intellij.openapi.project.ProjectManager
import com.intellij.openapi.ui.TextFieldWithBrowseButton
import com.intellij.util.ui.FormBuilder
import com.redhat.devtools.lsp4ij.LanguageServerManager
import dev.lid.intellij.LidLanguageServerFactory
import javax.swing.JComponent

/** Settings → Tools → LID. */
class LidConfigurable : Configurable {
    private var field: TextFieldWithBrowseButton? = null

    override fun getDisplayName() = "LID"

    override fun createComponent(): JComponent {
        val f = TextFieldWithBrowseButton().apply {
            addBrowseFolderListener(null, FileChooserDescriptorFactory.createSingleFileNoJarsDescriptor())
        }
        field = f
        return FormBuilder.createFormBuilder()
            .addLabeledComponent("Language server path (lid.serverPath):", f)
            .addComponentToRightColumn(
                com.intellij.ui.components.JBLabel(
                    "Leave empty to use the bundled lid-lsp, then lid-lsp on PATH. lidc is looked up beside it.",
                ).apply { componentStyle = com.intellij.util.ui.UIUtil.ComponentStyle.SMALL },
            )
            .addComponentFillVertically(javax.swing.JPanel(), 0)
            .panel
    }

    override fun isModified() = field?.text?.trim().orEmpty() != LidSettings.getInstance().serverPath

    override fun apply() {
        LidSettings.getInstance().serverPath = field?.text.orEmpty()
        // Restart the server everywhere so the new binary takes effect.
        for (project in ProjectManager.getInstance().openProjects) {
            val manager = LanguageServerManager.getInstance(project)
            manager.stop(LidLanguageServerFactory.SERVER_ID)
            manager.start(LidLanguageServerFactory.SERVER_ID)
        }
    }

    override fun reset() {
        field?.text = LidSettings.getInstance().serverPath
    }

    override fun disposeUIResources() {
        field = null
    }
}
