package io.github.bigg01.boxvm;

import com.intellij.openapi.project.DumbAware;
import com.intellij.openapi.project.Project;
import com.intellij.openapi.util.Key;
import com.intellij.openapi.wm.ToolWindow;
import com.intellij.openapi.wm.ToolWindowFactory;
import com.intellij.ui.content.ContentFactory;
import org.jetbrains.annotations.NotNull;

public final class SandboxToolWindow implements ToolWindowFactory, DumbAware {
    private static final Key<SandboxPanel> PANEL = Key.create("boxvm.panel");

    @Override
    public void createToolWindowContent(@NotNull Project project, @NotNull ToolWindow window) {
        SandboxPanel panel = new SandboxPanel(project, window);
        var content = ContentFactory.getInstance().createContent(panel, null, false);
        content.setDisposer(panel);
        window.getContentManager().addContent(content);
        project.putUserData(PANEL, panel);
    }

    /** Does nothing if the tool window was never opened. */
    static void refresh(@NotNull Project project) {
        SandboxPanel p = project.getUserData(PANEL);
        if (p != null) p.refresh();
    }
}
