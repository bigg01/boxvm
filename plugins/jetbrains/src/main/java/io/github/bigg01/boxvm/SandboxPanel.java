package io.github.bigg01.boxvm;

import com.intellij.execution.ExecutionException;
import com.intellij.icons.AllIcons;
import com.intellij.openapi.Disposable;
import com.intellij.openapi.actionSystem.ActionManager;
import com.intellij.openapi.actionSystem.ActionUpdateThread;
import com.intellij.openapi.actionSystem.AnActionEvent;
import com.intellij.openapi.actionSystem.DefaultActionGroup;
import com.intellij.openapi.application.ApplicationManager;
import com.intellij.openapi.project.DumbAwareAction;
import com.intellij.openapi.project.Project;
import com.intellij.openapi.ui.SimpleToolWindowPanel;
import com.intellij.openapi.wm.ToolWindow;
import com.intellij.ui.ColoredListCellRenderer;
import com.intellij.ui.CollectionListModel;
import com.intellij.ui.DoubleClickListener;
import com.intellij.ui.PopupHandler;
import com.intellij.ui.SimpleTextAttributes;
import com.intellij.ui.components.JBList;
import com.intellij.ui.components.JBScrollPane;
import org.jetbrains.annotations.NotNull;

import javax.swing.Icon;
import javax.swing.JList;
import javax.swing.ListSelectionModel;
import javax.swing.Timer;
import java.awt.event.MouseEvent;
import java.util.List;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.function.Consumer;
import java.util.function.Predicate;

final class SandboxPanel extends SimpleToolWindowPanel implements Disposable {
    private static final int REFRESH_MS = 5000;

    private final CollectionListModel<Cli.Sandbox> model = new CollectionListModel<>();
    private final JBList<Cli.Sandbox> list = new JBList<>(model);
    private final AtomicBoolean busy = new AtomicBoolean();
    private final Timer timer;
    private volatile boolean disposed;

    SandboxPanel(@NotNull Project project, @NotNull ToolWindow window) {
        super(true, true);
        list.setSelectionMode(ListSelectionModel.SINGLE_SELECTION);
        list.setCellRenderer(new ColoredListCellRenderer<>() {
            @Override
            protected void customizeCellRenderer(@NotNull JList<? extends Cli.Sandbox> l, Cli.Sandbox s, int index, boolean selected, boolean focus) {
                setIcon(s.running() ? AllIcons.RunConfigurations.TestState.Run : AllIcons.Actions.Suspend);
                append(s.name());
                append("  " + s.status() + ", " + s.cpus() + " CPUs, " + s.memoryMib() + " MiB", SimpleTextAttributes.GRAYED_ATTRIBUTES);
                setToolTipText(s.image());
            }
        });

        DefaultActionGroup selected = new DefaultActionGroup(
            action("Start", AllIcons.Actions.Execute, s -> !s.running(), s -> Sandboxes.command(project, "Starting sandbox " + s.name(), List.of("start", s.name()), this::refresh)),
            action("Stop", AllIcons.Actions.Suspend, Cli.Sandbox::running, s -> Sandboxes.command(project, "Stopping sandbox " + s.name(), List.of("stop", s.name()), this::refresh)),
            action("Open Terminal", AllIcons.Debugger.Console, s -> true, s -> Sandboxes.terminal(project, s.name())),
            action("Delete", AllIcons.Actions.GC, s -> true, s -> Sandboxes.delete(project, s.name(), this::refresh)));
        DefaultActionGroup all = new DefaultActionGroup();
        all.add(ActionManager.getInstance().getAction("boxvm.StartProject"));
        all.addSeparator();
        all.add(selected); // shown inline, as it is not a popup
        all.addSeparator();
        all.add(new DumbAwareAction("Refresh", null, AllIcons.Actions.Refresh) {
            @Override
            public void actionPerformed(@NotNull AnActionEvent e) {
                refresh();
            }
        });

        var toolbar = ActionManager.getInstance().createActionToolbar("boxvm", all, true);
        toolbar.setTargetComponent(this);
        setToolbar(toolbar.getComponent());
        setContent(new JBScrollPane(list));
        PopupHandler.installPopupMenu(list, selected, "boxvm.popup");
        new DoubleClickListener() {
            @Override
            protected boolean onDoubleClick(@NotNull MouseEvent event) {
                Cli.Sandbox s = list.getSelectedValue();
                if (s != null) Sandboxes.terminal(project, s.name());
                return s != null;
            }
        }.installOn(list);

        timer = new Timer(REFRESH_MS, e -> {
            if (window.isVisible()) refresh();
        });
        timer.start();
        refresh();
    }

    private DumbAwareAction action(String text, Icon icon, Predicate<Cli.Sandbox> enabled, Consumer<Cli.Sandbox> run) {
        return new DumbAwareAction(text, null, icon) {
            @Override
            public void actionPerformed(@NotNull AnActionEvent e) {
                Cli.Sandbox s = list.getSelectedValue();
                if (s != null) run.accept(s);
            }

            @Override
            public void update(@NotNull AnActionEvent e) {
                Cli.Sandbox s = list.getSelectedValue();
                e.getPresentation().setEnabled(s != null && enabled.test(s));
            }

            @Override
            public @NotNull ActionUpdateThread getActionUpdateThread() {
                return ActionUpdateThread.EDT;
            }
        };
    }

    /** Can be called on any thread. */
    void refresh() {
        if (disposed || !busy.compareAndSet(false, true)) return;
        ApplicationManager.getApplication().executeOnPooledThread(() -> {
            List<Cli.Sandbox> found = List.of();
            String empty = "No sandboxes yet";
            try {
                found = Cli.list();
            } catch (ExecutionException e) {
                empty = e.getMessage();
            } finally {
                busy.set(false);
            }
            List<Cli.Sandbox> now = found;
            String text = empty;
            ApplicationManager.getApplication().invokeLater(() -> show(now, text), o -> disposed);
        });
    }

    private void show(List<Cli.Sandbox> now, String empty) {
        list.getEmptyText().setText(empty);
        if (now.equals(model.getItems())) return;
        Cli.Sandbox old = list.getSelectedValue();
        model.replaceAll(now);
        for (int i = 0; old != null && i < now.size(); i++) {
            if (now.get(i).name().equals(old.name())) list.setSelectedIndex(i);
        }
    }

    List<Cli.Sandbox> shown() {
        return model.getItems();
    }

    @Override
    public void dispose() {
        disposed = true;
        timer.stop();
    }
}
