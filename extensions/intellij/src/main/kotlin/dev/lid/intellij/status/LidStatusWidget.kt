package dev.lid.intellij.status

import com.intellij.openapi.fileEditor.OpenFileDescriptor
import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.popup.JBPopupFactory
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.vfs.VfsUtil
import com.intellij.openapi.wm.StatusBar
import com.intellij.openapi.wm.StatusBarWidget
import com.intellij.openapi.wm.StatusBarWidgetFactory
import com.intellij.ui.SimpleListCellRenderer
import com.intellij.ui.awt.RelativePoint
import com.intellij.util.Consumer
import dev.lid.intellij.isLidProject
import java.awt.Component
import java.awt.event.MouseEvent
import javax.swing.JList

/**
 * The findings count of the server's last full check. A click lists the
 * files with findings; choosing one opens it, which shows its diagnostics.
 * (LSP4IJ keeps no diagnostics for closed files, so the Problems tool
 * window cannot list them.)
 */
class LidStatusWidget(private val project: Project) : StatusBarWidget, StatusBarWidget.TextPresentation {
    override fun ID(): String = ID

    override fun getPresentation(): StatusBarWidget.WidgetPresentation = this

    private fun summary(): CheckSummary? = LidCheckSummaryService.getInstance(project).summary

    override fun getText(): String = summary()?.text() ?: "LID"

    override fun getTooltipText(): String = summary()?.tooltip() ?: "Waiting for the first check"

    override fun getAlignment(): Float = Component.CENTER_ALIGNMENT

    override fun getClickConsumer(): Consumer<MouseEvent> = Consumer { event ->
        val files = summary()?.fileList.orEmpty()
        if (files.isEmpty()) return@Consumer
        JBPopupFactory.getInstance()
            .createPopupChooserBuilder(files)
            .setTitle("LID Check Findings")
            .setRenderer(
                object : SimpleListCellRenderer<FileSummary>() {
                    override fun customize(
                        list: JList<out FileSummary>,
                        value: FileSummary?,
                        index: Int,
                        selected: Boolean,
                        hasFocus: Boolean,
                    ) {
                        text = value?.label(project.basePath).orEmpty()
                    }
                },
            )
            .setItemChosenCallback { open(it) }
            .createPopup()
            .show(RelativePoint(event))
    }

    private fun open(file: FileSummary) {
        val vf = file.path()?.let { VfsUtil.findFile(it, true) } ?: return
        OpenFileDescriptor(project, vf).navigate(true)
    }

    override fun install(statusBar: StatusBar) {}

    override fun dispose() {}

    companion object {
        const val ID = "dev.lid.checkSummary"
    }
}

class LidStatusWidgetFactory : StatusBarWidgetFactory {
    override fun getId(): String = LidStatusWidget.ID

    override fun getDisplayName(): String = "LID Check Summary"

    override fun isAvailable(project: Project): Boolean = isLidProject(project)

    override fun createWidget(project: Project): StatusBarWidget = LidStatusWidget(project)

    override fun disposeWidget(widget: StatusBarWidget) = Disposer.dispose(widget)

    override fun canBeEnabledOn(statusBar: StatusBar): Boolean = true
}
