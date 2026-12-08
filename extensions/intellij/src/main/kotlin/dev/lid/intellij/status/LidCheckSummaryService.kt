package dev.lid.intellij.status

import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.components.Service
import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.WindowManager

/** The server's last `lid/checkSummary` for a project, shown by [LidStatusWidget]. */
@Service(Service.Level.PROJECT)
class LidCheckSummaryService(private val project: Project) {
    @Volatile
    var summary: CheckSummary? = null
        private set

    /** Store [summary] (`null` while the server is not running) and repaint the widget. */
    fun update(summary: CheckSummary?) {
        this.summary = summary
        ApplicationManager.getApplication().invokeLater({
            WindowManager.getInstance().getStatusBar(project)?.updateWidget(LidStatusWidget.ID)
        }, project.disposed)
    }

    companion object {
        fun getInstance(project: Project): LidCheckSummaryService = project.getService(LidCheckSummaryService::class.java)
    }
}
