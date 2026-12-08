package dev.lid.intellij.ui

import dev.lid.intellij.ui.Ide.js
import dev.lid.intellij.ui.Ide.waitFor
import dev.lid.intellij.ui.Ide.waitUntil
import org.junit.jupiter.api.AfterAll
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeAll
import org.junit.jupiter.api.Order
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.TestInstance
import java.io.File
import java.nio.file.Files
import java.time.Duration

/** docs/intellij.md § Settings and § Actions. */
@Order(3)
@TestInstance(TestInstance.Lifecycle.PER_CLASS)
class SettingsAndActionsTest {
    // Plugin classes live in the plugin's class loader, not the robot's.
    private val plugin = """
        var pluginLoader = com.intellij.ide.plugins.PluginManagerCore
            .getPlugin(com.intellij.openapi.extensions.PluginId.getId('dev.lid')).getPluginClassLoader();
        function pluginClass(name) { return java.lang.Class.forName(name, true, pluginLoader); }
        var settings = com.intellij.openapi.application.ApplicationManager.getApplication()
            .getService(pluginClass('dev.lid.intellij.settings.LidSettings'));
    """.trimIndent()

    @BeforeAll
    fun ready() = Ide.awaitProject()

    @AfterAll
    fun resetSetting() = applyServerPath("")

    private fun applyServerPath(path: String) = Ide.run(
        """
        $plugin
        var c = pluginClass('dev.lid.intellij.settings.LidConfigurable').getDeclaredConstructor().newInstance();
        c.createComponent();
        // Load the new value into the page's field, as typing it would, then apply.
        settings.setServerPath(${Ide.jsString(path)});
        c.reset();
        c.apply();
        c.disposeUIResources();
        """.trimIndent(),
    )

    @Test
    @Order(1)
    fun settingsPageIsUnderTools() {
        val found = js(
            """
            var eps = com.intellij.openapi.options.Configurable.APPLICATION_CONFIGURABLE.getExtensionList();
            var out = 'none';
            for (var i = 0; i < eps.size(); i++) {
                var ep = eps.get(i);
                if (String(ep.id) === 'dev.lid.settings') { out = String(ep.parentId) + '/' + String(ep.displayName); }
            }
            out;
            """.trimIndent(),
        )
        assertTrue(found == "tools/LID", "LID settings page under Tools: $found")
    }

    @Test
    @Order(2)
    fun serverPathSettingChoosesTheServerBinary() {
        val real = File(System.getenv("LID_BIN_DIR") ?: File("../../target/debug").canonicalPath, "lid-lsp")
        assertTrue(real.canExecute(), "lid-lsp under test not found at $real")
        val dir = Files.createTempDirectory("lid-srv").toFile()
        val marker = File(dir, "started")
        val wrapper = File(dir, "lid-lsp-wrapper").apply {
            writeText("#!/bin/sh\necho started >> '${marker.path}'\nexec '${real.path}' \"$@\"\n")
            setExecutable(true)
        }

        applyServerPath(wrapper.path)
        // Opening a LID file makes sure a server is wanted for this project.
        Ide.open("src/Auth.java")
        waitUntil("the configured lid-lsp to be started", Duration.ofSeconds(60)) { marker.exists() }
        // And it is a working server: diagnostics still arrive.
        waitFor("error from the restarted server", Duration.ofSeconds(60)) {
            Ide.highlights("src/Auth.java").firstOrNull { it.severity == "ERROR" && it.text.contains("AUTH-998") }
        }
    }

    @Test
    @Order(3)
    fun initializeReportsLidcFailure() {
        // The fixture already has docs/arrows/index.yaml, so lidc init refuses.
        Ide.run(
            """
            var am = com.intellij.openapi.actionSystem.ActionManager.getInstance();
            var frame = com.intellij.openapi.wm.WindowManager.getInstance().getFrame(project);
            am.tryToExecute(am.getAction('lid.initProject'), null, frame.getRootPane(), 'MainMenu', true);
            """.trimIndent(),
        )
        val message = waitFor("an error notification from Initialize LID Project", Duration.ofSeconds(30)) {
            js(
                """
                var ns = com.intellij.notification.NotificationsManager.getNotificationsManager()
                    .getNotificationsOfType(com.intellij.notification.Notification, project);
                var out = '';
                for (var i = 0; i < ns.length; i++) {
                    if (String(ns[i].getGroupId()) === 'LID' && ns[i].getType() == com.intellij.notification.NotificationType.ERROR) {
                        out = String(ns[i].getContent());
                    }
                }
                out;
                """.trimIndent(),
            ).takeIf { it.isNotBlank() }
        }
        assertTrue(message.contains("already exists"), "lidc's own message is shown: $message")
    }
}
