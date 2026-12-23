// OpenCode plugin: registers the boxvm MCP server.
// Install: copy to ~/.config/opencode/plugins/ or .opencode/plugins/
export const Boxvm = async () => ({
  config: async (config) => {
    config.mcp ??= {};
    config.mcp.boxvm ??= { type: "local", command: ["boxvm", "mcp"], enabled: true };
  },
});
