package io.github.bigg01.boxvm;

import com.google.gson.Gson;
import com.google.gson.JsonParseException;
import com.google.gson.annotations.SerializedName;
import com.intellij.execution.ExecutionException;
import com.intellij.execution.configurations.GeneralCommandLine;
import com.intellij.execution.process.CapturingProcessHandler;
import com.intellij.execution.process.ProcessEvent;
import com.intellij.execution.process.ProcessListener;
import com.intellij.execution.process.ProcessOutput;
import com.intellij.openapi.progress.ProgressIndicator;
import com.intellij.openapi.util.Key;
import org.jetbrains.annotations.NotNull;
import org.jetbrains.annotations.Nullable;

import java.io.File;
import java.io.IOException;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

/** Everything goes through the boxvm program. Do not call {@link #run} on the UI thread. */
final class Cli {
    record Mount(String source, String target, @SerializedName("read_only") boolean readOnly) {}

    record Sandbox(String name, String status, String image, int cpus, @SerializedName("memory_mib") long memoryMib, List<Mount> mounts) {
        boolean running() {
            return "running".equals(status);
        }
    }

    record Profile(String name, String kind, String description) {}

    private static final Pattern PROFILE = Pattern.compile("(\\S+)\\s+(built-in|yours)\\s*(.*)");
    private static final Pattern NAME = Pattern.compile("[A-Za-z0-9][A-Za-z0-9_-]{0,39}");

    private Cli() {}

    /** The configured program, or the one in PATH or ~/.local/bin, which an IDE
     *  started from the desktop often lacks in PATH. */
    static @Nullable String find(@NotNull String configured, @Nullable String path, @NotNull String home) {
        if (!configured.isEmpty()) return configured;
        for (String dir : ((path == null ? "" : path) + File.pathSeparator + home + "/.local/bin").split(File.pathSeparator)) {
            // Relative entries would search the project directory.
            if (!dir.startsWith("/")) continue;
            Path p = Path.of(dir, "boxvm");
            if (Files.isRegularFile(p) && Files.isExecutable(p)) return p.toString();
        }
        return null;
    }

    static @NotNull String program() throws ExecutionException {
        String path = new GeneralCommandLine().getParentEnvironment().get("PATH");
        String p = find(BoxvmConfigurable.path(), path, System.getProperty("user.home"));
        if (p == null) throw new ExecutionException("boxvm was not found. Install it, or set its path in Settings | Tools | boxvm.");
        return p;
    }

    /** Returns the output. If the indicator is cancelled, stops boxvm and throws. */
    static @NotNull String run(@Nullable String dir, @Nullable ProgressIndicator indicator, @NotNull List<String> args) throws ExecutionException {
        GeneralCommandLine c = new GeneralCommandLine(program()).withParameters(args).withCharset(StandardCharsets.UTF_8);
        if (dir != null) c.withWorkDirectory(dir);
        CapturingProcessHandler h = new CapturingProcessHandler(c) {
            @Override
            protected void destroyProcessImpl() {
                // SIGTERM lets boxvm remove what it created halfway; the default here is SIGKILL.
                getProcess().destroy();
            }
        };
        if (indicator == null) return result(h.runProcess(60_000));
        h.addProcessListener(new ProcessListener() {
            @Override
            public void onTextAvailable(@NotNull ProcessEvent event, @NotNull Key type) {
                String s = event.getText().trim();
                if (s.startsWith("boxvm: ")) indicator.setText2(s.substring(7));
            }
        });
        ProcessOutput o = h.runProcessWithProgressIndicator(indicator);
        indicator.checkCanceled();
        return result(o);
    }

    private static String result(ProcessOutput o) throws ExecutionException {
        if (o.isTimeout()) throw new ExecutionException("boxvm did not answer in time");
        if (o.getExitCode() == 0) return o.getStdout();
        throw new ExecutionException(lastMessage(o.getStderr(), o.getExitCode()));
    }

    static String lastMessage(String stderr, int code) {
        String e = stderr.trim();
        String last = e.substring(e.lastIndexOf('\n') + 1);
        if (last.startsWith("boxvm: ")) last = last.substring(7);
        return last.isEmpty() ? "boxvm ended with code " + code : last;
    }

    static @NotNull List<Sandbox> list() throws ExecutionException {
        return parseList(run(null, null, List.of("ls", "--json")));
    }

    static List<Sandbox> parseList(String json) throws ExecutionException {
        try {
            Sandbox[] all = new Gson().fromJson(json, Sandbox[].class);
            return all == null ? List.of() : List.of(all);
        } catch (JsonParseException e) {
            throw new ExecutionException("unexpected output of boxvm ls", e);
        }
    }

    /** Lines of `boxvm profile`: name, built-in or yours, description. */
    static List<Profile> parseProfiles(String text) {
        List<Profile> all = new ArrayList<>();
        for (String line : text.split("\n")) {
            Matcher m = PROFILE.matcher(line);
            if (m.matches()) all.add(new Profile(m.group(1), m.group(2), m.group(3)));
        }
        return all;
    }

    /** Same as `name_for` in src/code.rs. */
    static String nameFor(String dir) {
        StringBuilder s = new StringBuilder();
        dir.toLowerCase(Locale.ROOT).codePoints().limit(40)
            .forEach(c -> s.append(c >= 'a' && c <= 'z' || c >= '0' && c <= '9' ? (char) c : '-'));
        return s.toString().replaceAll("^-+|-+$", "");
    }

    /** Same as `valid_name` in src/config.rs. */
    static boolean validName(String name) {
        return NAME.matcher(name).matches();
    }

    /** Sandboxes that share exactly this directory. */
    static List<Sandbox> sharing(List<Sandbox> all, Path dir) {
        Path real;
        try {
            real = dir.toRealPath();
        } catch (IOException e) {
            real = dir;
        }
        String wanted = real.toString();
        return all.stream().filter(s -> s.mounts().stream().anyMatch(m -> m.source().equals(wanted))).toList();
    }

    /** The settings file of a project that boxvm would use, if any. */
    static @Nullable String settingsFile(Path dir) {
        for (String f : List.of("boxvm.toml", ".devcontainer/devcontainer.json", ".devcontainer.json")) {
            if (Files.exists(dir.resolve(f))) return f;
        }
        return null;
    }

    /** Creates a sandbox that shares the current directory, and starts it. */
    static List<String> createArgs(String name, @Nullable String profile, boolean trusted) {
        List<String> args = new ArrayList<>(List.of("code", name, "--editor=none"));
        if (profile != null) args.add("--profile=" + profile);
        if (!trusted) args.add("--no-config");
        return args;
    }

    /** For a POSIX shell, which fish understands too. */
    static String quote(String s) {
        return "'" + s.replace("'", "'\"'\"'") + "'";
    }
}
