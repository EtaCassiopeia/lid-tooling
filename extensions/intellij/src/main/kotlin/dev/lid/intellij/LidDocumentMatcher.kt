package dev.lid.intellij

import com.intellij.openapi.project.Project
import com.intellij.openapi.vfs.VirtualFile
import com.redhat.devtools.lsp4ij.DocumentMatcher
import java.io.File

class LidDocumentMatcher : DocumentMatcher {
    override fun match(file: VirtualFile, project: Project): Boolean = isLidProject(project)
}

/** Whether [project] is a LID project: it has `docs/arrows/index.yaml`. */
fun isLidProject(project: Project): Boolean =
    project.basePath?.let { File(it, "docs/arrows/index.yaml").exists() } ?: false
val probe: Int = "does not compile"
