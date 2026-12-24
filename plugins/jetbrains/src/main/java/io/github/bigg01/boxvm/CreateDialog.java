package io.github.bigg01.boxvm;

import com.intellij.openapi.project.Project;
import com.intellij.openapi.ui.ComboBox;
import com.intellij.openapi.ui.DialogWrapper;
import com.intellij.openapi.ui.ValidationInfo;
import com.intellij.ui.SimpleListCellRenderer;
import com.intellij.ui.components.JBTextField;
import com.intellij.util.ui.FormBuilder;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

import javax.swing.JComponent;
import java.util.List;

final class CreateDialog extends DialogWrapper {
    private final JBTextField name;
    private final ComboBox<Cli.Profile> profile = new ComboBox<>();
    private final List<Cli.Sandbox> existing;

    CreateDialog(@NotNull Project project, String suggested, List<Cli.Sandbox> existing, List<Cli.Profile> profiles, @Nullable String settingsFile) {
        super(project);
        this.existing = existing;
        name = new JBTextField(suggested, 30);
        profile.addItem(null);
        profiles.forEach(profile::addItem);
        String none = settingsFile == null ? "None: defaults, no network" : "None: settings from " + settingsFile;
        profile.setRenderer(SimpleListCellRenderer.create((label, p, index) ->
            label.setText(p == null ? none : p.description().isEmpty() ? p.name() : p.name() + " – " + p.description())));
        setTitle("New Sandbox for This Project");
        setOKButtonText("Create");
        init();
    }

    @Override
    protected JComponent createCenterPanel() {
        return FormBuilder.createFormBuilder().addLabeledComponent("Name:", name).addLabeledComponent("Profile:", profile).getPanel();
    }

    @Override
    public JComponent getPreferredFocusedComponent() {
        return name;
    }

    @Override
    protected @Nullable ValidationInfo doValidate() {
        if (!Cli.validName(name())) return new ValidationInfo("Use up to 40 letters, digits, - or _", name);
        if (existing.stream().anyMatch(s -> s.name().equals(name()))) return new ValidationInfo("This sandbox exists and does not share the project", name);
        return null;
    }

    String name() {
        return name.getText().trim();
    }

    @Nullable String profile() {
        Cli.Profile p = profile.getItem();
        return p == null ? null : p.name();
    }
}
