// Configuration for `npm test` (@vscode/test-cli). Set VSCODE_EXECUTABLE to test against an
// installed VS Code instead of downloading one.
import { defineConfig } from "@vscode/test-cli";

const executable = process.env.VSCODE_EXECUTABLE;
const version = process.env.VSCODE_VERSION ?? "stable";

export default defineConfig({
  files: "out/test/suite/**/*.test.js",
  workspaceFolder: "../../examples/inventory",
  ...(executable ? { useInstallation: { fromPath: executable } } : { version }),
  launchArgs: ["--disable-extensions"],
  mocha: { ui: "tdd", timeout: 120000 },
});
