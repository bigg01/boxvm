package io.github.bigg01.boxvm;

import com.intellij.execution.ExecutionException;
import com.intellij.ide.util.PropertiesComponent;
import com.intellij.openapi.actionSystem.ActionManager;
import com.intellij.openapi.progress.EmptyProgressIndicator;
import com.intellij.openapi.progress.ProcessCanceledException;
import com.intellij.testFramework.PlatformTestUtil;
import com.intellij.testFramework.fixtures.BasePlatformTestCase;
import com.intellij.toolWindow.ToolWindowHeadlessManagerImpl;
import com.intellij.openapi.util.Disposer;

import java.nio.file.Files;
import java.nio.file.Path;
import java.util.List;
import java.util.concurrent.TimeUnit;

public class BoxvmTest extends BasePlatformTestCase {
    private static final String LIST = "[{\"name\":\"a\",\"status\":\"running\",\"image\":\"x\",\"cpus\":2,\"memory_mib\":2048,"
        + "\"mounts\":[{\"source\":\"%s\",\"target\":\"/w\",\"read_only\":false,\"hide\":[],\"protect\":[]}],\"network\":{\"default\":\"deny\"}}]";

    private Path dir;

    @Override
    protected void setUp() throws Exception {
        super.setUp();
        dir = Files.createTempDirectory("boxvm-jetbrains").toRealPath();
    }

    @Override
    protected void tearDown() throws Exception {
        try {
            PropertiesComponent.getInstance().unsetValue("io.github.bigg01.boxvm.path");
            com.intellij.openapi.util.io.FileUtil.delete(dir);
        } finally {
            super.tearDown();
        }
    }

    private void use(String program) {
        PropertiesComponent.getInstance().setValue("io.github.bigg01.boxvm.path", program);
    }

    private void fake(String script) throws Exception {
        Path p = Files.writeString(dir.resolve("boxvm"), "#!/bin/sh\n" + script + "\n");
        assertTrue(p.toFile().setExecutable(true));
        use(p.toString());
    }

    public void testFindsTheProgramButNotInRelativeDirectories() throws Exception {
        assertNull(Cli.find("", ".:bin", dir.toString()));
        fake("");
        assertEquals(dir + "/boxvm", Cli.find("", "bin:" + dir, "/nonexistent"));
        assertEquals("/x", Cli.find("/x", null, "/nonexistent"));
    }

    public void testNamesAndArguments() {
        assertEquals("my-app-2-0", Cli.nameFor("My App_2.0!"));
        assertTrue(Cli.validName("a_B-1"));
        for (String n : List.of("", "-a", "_a", "a b", "a;b", "a\n", "x".repeat(41))) assertFalse(n, Cli.validName(n));
        assertEquals(List.of("code", "a", "--editor=none", "--profile=node"), Cli.createArgs("a", "node", true));
        assertEquals(List.of("code", "a", "--editor=none", "--no-config"), Cli.createArgs("a", null, false));
        assertEquals("'/a b'\"'\"'c'", Cli.quote("/a b'c"));
    }

    public void testReadsOutput() throws Exception {
        List<Cli.Sandbox> all = Cli.parseList(LIST.formatted(dir));
        assertEquals(1, Cli.sharing(all, dir).size());
        assertEmpty(Cli.sharing(all, dir.getParent()));
        assertEquals(List.of(new Cli.Profile("node", "built-in", "Node.js: npm"), new Cli.Profile("mine", "yours", "")),
            Cli.parseProfiles("node         built-in  Node.js: npm\nmine         yours     \n"));
    }

    public void testReportsTheLastMessage() throws Exception {
        fake("echo 'boxvm: creating' >&2; echo 'boxvm: no such image' >&2; exit 1");
        try {
            Cli.run(null, null, List.of("x"));
            fail();
        } catch (ExecutionException e) {
            assertEquals("no such image", e.getMessage());
        }
    }

    public void testCancellingLetsTheProgramCleanUp() throws Exception {
        fake("trap 'echo gone > " + dir + "/gone; exit 1' TERM; echo > " + dir + "/ready; while :; do sleep 0.05; done");
        var indicator = new EmptyProgressIndicator();
        var run = com.intellij.openapi.application.ApplicationManager.getApplication().executeOnPooledThread(() -> {
            try {
                Cli.run(null, indicator, List.of("x"));
                return false;
            } catch (ProcessCanceledException e) {
                return true;
            }
        });
        PlatformTestUtil.waitWithEventsDispatching("not started", () -> Files.exists(dir.resolve("ready")), 10);
        indicator.cancel();
        assertTrue(run.get(10, TimeUnit.SECONDS));
        PlatformTestUtil.waitWithEventsDispatching("not cleaned up", () -> Files.exists(dir.resolve("gone")), 10);
    }

    public void testToolWindowShowsSandboxes() throws Exception {
        fake("echo '" + LIST.formatted(dir) + "'");
        assertInstanceOf(ActionManager.getInstance().getAction("boxvm.StartProject"), StartProjectAction.class);
        SandboxPanel panel = new SandboxPanel(getProject(), new ToolWindowHeadlessManagerImpl.MockToolWindow(getProject()));
        Disposer.register(getTestRootDisposable(), panel);
        PlatformTestUtil.waitWithEventsDispatching("not shown", () -> panel.shown().size() == 1, 10);
        assertEquals("a", panel.shown().get(0).name());
    }

    public void testUnderstandsTheRealProgram() throws Exception {
        String bin = System.getenv("BOXVM_TEST_BIN");
        if (bin == null || bin.isEmpty()) return;
        use(bin);
        assertNotNull(Cli.list());
        assertTrue(Cli.parseProfiles(Cli.run(null, null, List.of("profile", "ls"))).stream().anyMatch(p -> p.name().equals("node")));
    }
}
