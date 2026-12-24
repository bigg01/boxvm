package io.github.bigg01.boxvm;

import com.intellij.ide.util.PropertiesComponent;
import com.intellij.openapi.fileChooser.FileChooserDescriptorFactory;
import com.intellij.openapi.options.Configurable;
import com.intellij.openapi.ui.TextFieldWithBrowseButton;
import com.intellij.util.ui.FormBuilder;
import org.jetbrains.annotations.NotNull;

import javax.swing.JComponent;
import javax.swing.JPanel;

/** Settings | Tools | boxvm. Kept for the whole IDE and not in the project,
 *  because a project must not choose a program to run. */
public final class BoxvmConfigurable implements Configurable {
    private static final String KEY = "io.github.bigg01.boxvm.path";
    private TextFieldWithBrowseButton field;

    static @NotNull String path() {
        return PropertiesComponent.getInstance().getValue(KEY, "");
    }

    @Override
    public String getDisplayName() {
        return "boxvm";
    }

    @Override
    public JComponent createComponent() {
        field = new TextFieldWithBrowseButton();
        field.addActionListener(e -> {
            var f = com.intellij.openapi.fileChooser.FileChooser.chooseFile(FileChooserDescriptorFactory.createSingleFileNoJarsDescriptor(), null, null);
            if (f != null) field.setText(f.getPath());
        });
        return FormBuilder.createFormBuilder()
            .addLabeledComponent("Path of boxvm:", field)
            .addTooltip("If empty, it is searched in PATH and ~/.local/bin")
            .addComponentFillVertically(new JPanel(), 0)
            .getPanel();
    }

    @Override
    public boolean isModified() {
        return !field.getText().trim().equals(path());
    }

    @Override
    public void apply() {
        PropertiesComponent.getInstance().setValue(KEY, field.getText().trim(), "");
    }

    @Override
    public void reset() {
        field.setText(path());
    }

    @Override
    public void disposeUIResources() {
        field = null;
    }
}
