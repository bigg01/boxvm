package io.github.bigg01.boxvm;

import com.intellij.execution.ExecutionException;
import com.intellij.ide.impl.TrustedProjects;
import com.intellij.notification.NotificationGroupManager;
import com.intellij.notification.NotificationType;
import com.intellij.openapi.application.ApplicationManager;
import com.intellij.openapi.progress.ProgressIndicator;
import com.intellij.openapi.progress.Task;
import com.intellij.openapi.project.Project;
import com.intellij.openapi.ui.Messages;
import com.intellij.openapi.util.text.StringUtil;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;
import org.jetbrains.plugins.terminal.TerminalToolWindowManager;

import java.nio.file.Path;
import java.util.List;

/** What the menu and the tool window do. Call these on the UI thread. */
final class Sandboxes {
    interface Work {
        /** Runs in the background; what it returns runs on the UI thread afterwards. */
        @Nullable Runnable run(@NotNull ProgressIndicator indicator) throws ExecutionException;
    }

    private Sandboxes() {}

    static void background(@NotNull Project project, @NotNull String title, @NotNull Work work) {
        new Task.Backgroundable(project, title, true) {
            private Runnable then;

            @Override
            public void run(@NotNull ProgressIndicator indicator) {
                indicator.setIndeterminate(true);
                try {
                    then = work.run(indicator);
                } catch (ExecutionException e) {
                    // The message may contain text from the sandbox or the project.
                    NotificationGroupManager.getInstance().getNotificationGroup("boxvm")
                        .createNotification("boxvm", StringUtil.escapeXmlEntities(String.valueOf(e.getMessage())), NotificationType.ERROR).notify(project);
                }
            }

            @Override
            public void onSuccess() {
                if (then != null) then.run();
            }
        }.queue();
    }

    static void command(@NotNull Project project, @NotNull String title, @NotNull List<String> args, @NotNull Runnable then) {
        background(project, title, i -> {
            Cli.run(null, i, args);
            return then;
        });
    }

    /** Starts the sandbox that shares the project, or creates one, and opens its terminal. */
    static void startProject(@NotNull Project project, @NotNull Runnable changed) {
        String base = project.getBasePath();
        if (base == null) return;
        background(project, "Looking for the sandbox of this project", i -> {
            List<Cli.Sandbox> all = Cli.list();
            List<Cli.Sandbox> existing = Cli.sharing(all, Path.of(base));
            if (existing.size() == 1) return () -> start(project, existing.get(0).name(), changed);
            if (!existing.isEmpty()) {
                return () -> {
                    String[] names = existing.stream().map(Cli.Sandbox::name).toArray(String[]::new);
                    int n = Messages.showChooseDialog(project, "Several sandboxes share this project:", "Start Sandbox", null, names, names[0]);
                    if (n >= 0) start(project, names[n], changed);
                };
            }
            List<Cli.Profile> profiles = Cli.parseProfiles(Cli.run(null, null, List.of("profile", "ls")));
            boolean trusted = TrustedProjects.isTrusted(project);
            String file = trusted ? Cli.settingsFile(Path.of(base)) : null;
            return () -> {
                CreateDialog d = new CreateDialog(project, Cli.nameFor(Path.of(base).getFileName().toString()), all, profiles, file);
                if (!d.showAndGet()) return;
                String name = d.name();
                List<String> args = Cli.createArgs(name, d.profile(), trusted);
                background(project, "Creating sandbox " + name, j -> {
                    Cli.run(base, j, args);
                    return () -> {
                        changed.run();
                        terminal(project, name);
                    };
                });
            };
        });
    }

    private static void start(Project project, String name, Runnable changed) {
        command(project, "Starting sandbox " + name, List.of("start", name), () -> {
            changed.run();
            terminal(project, name);
        });
    }

    static void terminal(@NotNull Project project, @NotNull String name) {
        String program;
        try {
            program = Cli.program();
        } catch (ExecutionException e) {
            Messages.showErrorDialog(project, e.getMessage(), "boxvm");
            return;
        }
        ApplicationManager.getApplication().assertIsDispatchThread();
        TerminalToolWindowManager.getInstance(project).createShellWidget(project.getBasePath(), "boxvm: " + name, true, true)
            .sendCommandToExecute(Cli.quote(program) + " shell " + name);
    }

    static void delete(@NotNull Project project, @NotNull String name, @NotNull Runnable changed) {
        int answer = Messages.showOkCancelDialog(project, "Delete sandbox " + name + " and its disk? Shared directories stay as they are.",
            "Delete Sandbox", "Delete", Messages.getCancelButton(), Messages.getWarningIcon());
        if (answer == Messages.OK) command(project, "Deleting sandbox " + name, List.of("rm", "--force", name), changed);
    }
}
