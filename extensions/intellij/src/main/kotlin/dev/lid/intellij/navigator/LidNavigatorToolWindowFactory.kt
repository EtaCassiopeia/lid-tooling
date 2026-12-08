package dev.lid.intellij.navigator

import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.ui.content.ContentFactory
import java.io.File

class LidNavigatorToolWindowFactory : ToolWindowFactory, DumbAware {

    override fun shouldBeAvailable(project: Project): Boolean {
        val base = project.basePath ?: return false
        return File(base, "docs/arrows/index.yaml").exists()
    }

    override fun createToolWindowContent(project: Project, toolWindow: ToolWindow) {
        val panel = LidNavigatorPanel(project)
        val content = ContentFactory.getInstance().createContent(panel, "", false)
        content.setDisposer(panel)
        toolWindow.contentManager.addContent(content)
    }
}
