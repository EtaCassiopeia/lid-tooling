package dev.lid.intellij.status

import java.net.URI
import java.nio.file.Path
import java.nio.file.Paths

/**
 * `lid/checkSummary`: the result of the server's last full check. LSP4J
 * fills it with Gson, which skips constructors, so every field is nullable
 * or defaulted on read.
 *
 * The strings match the VS Code extension's `check-summary.ts`, which
 * shows the clean `LID ✓` as a check-mark icon before `LID`, and whose
 * tooltip ends with what its click does. Keep the two in step.
 */
data class CheckSummary(
    val status: String? = null,
    val errors: Int = 0,
    val warnings: Int = 0,
    val infos: Int = 0,
    /** The load error's text, for `loadError` only. */
    val message: String? = null,
    val files: List<FileSummary>? = null,
) {
    val fileList: List<FileSummary> get() = files.orEmpty()

    fun text(): String = when (status) {
        "noProject" -> "LID"
        "loadError" -> "LID: load error"
        else -> countsText(errors, warnings, infos).let { if (it.isEmpty()) "LID ✓" else "LID: $it" }
    }

    fun tooltip(): String = when (status) {
        "noProject" -> "No docs/arrows/index.yaml found"
        "loadError" -> message ?: "The LID project failed to load"
        else -> countsText(errors, warnings, infos).let {
            if (it.isEmpty()) {
                "lidc check: no findings."
            } else {
                "lidc check: $it in ${plural(fileList.size, "file")}. Click to list the files."
            }
        }
    }
}

data class FileSummary(
    val uri: String? = null,
    val errors: Int = 0,
    val warnings: Int = 0,
    val infos: Int = 0,
) {
    /** `src/auth.ts — 1 error, 2 warnings`, relative to [basePath] when under it. */
    fun label(basePath: String?): String {
        val path = path()?.toString() ?: uri.orEmpty()
        val rel = basePath?.let { base ->
            val p = Paths.get(path)
            val b = Paths.get(base)
            if (p.startsWith(b)) b.relativize(p).toString() else null
        } ?: path
        return "$rel — ${countsText(errors, warnings, infos)}"
    }

    fun path(): Path? = uri?.let { runCatching { Paths.get(URI(it)) }.getOrNull() }
}

private fun plural(n: Int, word: String) = "$n $word${if (n == 1) "" else "s"}"

/** `2 errors, 1 warning`: the non-zero counts, errors first. */
fun countsText(errors: Int, warnings: Int, infos: Int): String = listOfNotNull(
    plural(errors, "error").takeIf { errors > 0 },
    plural(warnings, "warning").takeIf { warnings > 0 },
    plural(infos, "info").takeIf { infos > 0 },
).joinToString(", ")
