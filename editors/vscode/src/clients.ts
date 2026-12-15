// One language server per Ebe project. `ebe lsp` serves the project found from its working
// directory, so a workspace holding several projects (the ebe repository has a dozen under
// examples/) gets one client per `ebe.toml`, started lazily when a file of it is opened.

import * as path from "path";
import * as vscode from "vscode";
import {
  LanguageClient,
  LanguageClientOptions,
  Middleware,
  ServerOptions,
  State,
} from "vscode-languageclient/node";
import { requireEbe } from "./binary";
import { findRoot, rootOf, sameRoot } from "./roots";
import { initializationOptions } from "./serverCommands";

/** Middleware methods whose first argument is the document they act on. */
const DOCUMENT_METHODS = [
  "didOpen",
  "didSave",
  "didClose",
  "willSave",
  "willSaveWaitUntil",
  "provideCompletionItem",
  "provideHover",
  "provideSignatureHelp",
  "provideDefinition",
  "provideReferences",
  "provideDocumentHighlights",
  "provideDocumentSymbols",
  "provideDocumentFormattingEdits",
  "provideDocumentRangeFormattingEdits",
  "provideOnTypeFormattingEdits",
  "provideRenameEdits",
  "prepareRename",
  "provideDocumentSemanticTokens",
  "provideDocumentSemanticTokensEdits",
  "provideDocumentRangeSemanticTokens",
  "provideCodeActions",
  "provideCodeLenses",
  "provideDocumentLinks",
  "provideFoldingRanges",
  "provideTypeDefinition",
  "provideImplementation",
  "provideDeclaration",
  "provideInlayHints",
] as const;

/**
 * Middleware that lets a client act only on the files of its own project. Document selectors
 * are globs, which cannot leave out a nested project (`app/` and `app/deps/geometry/`), so
 * without this both servers would answer for files of the inner one.
 */
function ownershipMiddleware(root: string): Middleware {
  const owns = (document: vscode.TextDocument | undefined): boolean => {
    if (!document) {
      return false;
    }
    const docRoot = rootOf(document);
    return docRoot !== undefined && sameRoot(docRoot, root);
  };
  const middleware: Record<string, unknown> = {};
  for (const method of DOCUMENT_METHODS) {
    middleware[method] = (...args: unknown[]) => {
      const next = args[args.length - 1] as (...rest: unknown[]) => unknown;
      return owns(args[0] as vscode.TextDocument) ? next(...args.slice(0, -1)) : undefined;
    };
  }
  // the server puts "Run test" and "Debug" above each test, unless the setting says not to
  const ownedLenses = middleware.provideCodeLenses as (...args: unknown[]) => unknown;
  middleware.provideCodeLenses = (...args: unknown[]) =>
    vscode.workspace.getConfiguration("ebe").get<boolean>("testCodeLens", true) ? ownedLenses(...args) : [];
  middleware.didChange = (
    event: vscode.TextDocumentChangeEvent,
    next: (event: vscode.TextDocumentChangeEvent) => Promise<void>,
  ) => (owns(event.document) ? next(event) : Promise.resolve());
  middleware.handleDiagnostics = (
    uri: vscode.Uri,
    diagnostics: vscode.Diagnostic[],
    next: (uri: vscode.Uri, diagnostics: vscode.Diagnostic[]) => void,
  ) => {
    const docRoot = uri.scheme === "file" ? findRoot(uri.fsPath) : undefined;
    if (docRoot === undefined || sameRoot(docRoot, root)) {
      next(uri, diagnostics);
    }
  };
  return middleware as Middleware;
}

/** A glob matching every file under `root`, with forward slashes as VS Code globs expect. */
function rootPattern(root: string): string {
  return `${root.replace(/\\/g, "/").replace(/\/$/, "")}/**/*`;
}

function isInside(child: string, parent: string): boolean {
  const relative = path.relative(parent, child);
  return relative !== "" && !relative.startsWith("..") && !path.isAbsolute(relative);
}

function createTraceChannel(): vscode.LogOutputChannel {
  const channel = vscode.window.createOutputChannel("Ebe Trace");
  const logLevelChanged = new vscode.EventEmitter<vscode.LogLevel>();
  const write = (message: string) => channel.appendLine(message);
  return {
    name: channel.name,
    // Let ebe.trace.server control tracing independently of VS Code's global log level.
    logLevel: vscode.LogLevel.Info,
    onDidChangeLogLevel: logLevelChanged.event,
    trace: write,
    debug: write,
    info: write,
    warn: write,
    error: write,
    append: (value) => channel.append(value),
    appendLine: write,
    replace: (value) => channel.replace(value),
    clear: () => channel.clear(),
    show: channel.show.bind(channel),
    hide: () => channel.hide(),
    dispose: () => {
      logLevelChanged.dispose();
      channel.dispose();
    },
  };
}

export interface LspPin {
  target?: string;
  features?: string[];
  noDefaultFeatures?: boolean;
}

interface ActiveConfiguration {
  label: string;
  mode: "follow" | "pinned";
  configuration: LspPin;
}

interface ProjectClient {
  root: string;
  client: LanguageClient;
  arguments: string[];
  configuration?: ActiveConfiguration;
}

export class ClientManager implements vscode.Disposable {
  private readonly clients = new Map<string, ProjectClient>();
  private readonly sessionPins = new Map<string, LspPin | null>();
  private configurationUpdate = Promise.resolve();
  private readonly starting = new Map<string, Promise<LanguageClient | undefined>>();
  private readonly warnedNoRoot = new Set<string>();
  private readonly stateEmitter = new vscode.EventEmitter<void>();
  private traceChannel: vscode.LogOutputChannel | undefined;

  /** Fires whenever a client starts, stops or changes state. */
  readonly onDidChangeState = this.stateEmitter.event;

  constructor(private readonly output: vscode.LogOutputChannel) {}

  private key(root: string): string {
    const resolved = path.resolve(root);
    return process.platform === "win32" ? resolved.toLowerCase() : resolved;
  }

  /** The client serving `root`, if one is running. */
  get(root: string): LanguageClient | undefined {
    return this.clients.get(this.key(root))?.client;
  }

  configuration(root: string): ActiveConfiguration | undefined {
    return this.clients.get(this.key(root))?.configuration;
  }

  private argumentsFor(root: string): string[] {
    const key = this.key(root);
    const pin = this.sessionPins.has(key)
      ? this.sessionPins.get(key)
      : vscode.workspace.getConfiguration("ebe", vscode.Uri.file(root)).get<LspPin | null>("lsp.configuration");
    const args = ["lsp"];
    if (pin) {
      args.push("--target", pin.target?.trim() || "host");
      const features = [...new Set((pin.features ?? []).flatMap((value) => value.split(/[ ,]+/)).filter(Boolean))].sort();
      if (features.length) {
        args.push("--features", features.join(","));
      }
      if (pin.noDefaultFeatures) {
        args.push("--no-default-features");
      }
    }
    return args;
  }

  async setConfiguration(root: string, pin: LspPin | null): Promise<void> {
    const uri = vscode.Uri.file(root);
    if (vscode.workspace.getWorkspaceFolder(uri)) {
      await vscode.workspace.getConfiguration("ebe", uri).update(
        "lsp.configuration",
        pin,
        vscode.ConfigurationTarget.WorkspaceFolder,
      );
    } else {
      this.sessionPins.set(this.key(root), pin);
    }
    await this.refreshConfiguration();
    await this.start(root);
  }

  refreshConfiguration(): Promise<void> {
    this.configurationUpdate = this.configurationUpdate.catch(() => undefined).then(async () => {
      await Promise.all(this.starting.values());
      const changed = [...this.clients.values()].filter((entry) =>
        JSON.stringify(entry.arguments) !== JSON.stringify(this.argumentsFor(entry.root)),
      );
      for (const { root } of changed) {
        await this.stop(root);
        await this.start(root);
      }
    });
    return this.configurationUpdate;
  }

  roots(): string[] {
    return [...this.clients.values()].map((entry) => entry.root);
  }

  /** Every running client with its project root. */
  entries(): { root: string; client: LanguageClient }[] {
    return [...this.clients.values()];
  }

  /** Starts the server for the document's project, if it is an Ebe file and has none yet. */
  async ensureFor(document: vscode.TextDocument): Promise<void> {
    if (document.languageId !== "ebe" || document.uri.scheme !== "file") {
      return;
    }
    const root = findRoot(document.uri.fsPath);
    if (!root) {
      const dir = path.dirname(document.uri.fsPath);
      if (!this.warnedNoRoot.has(dir)) {
        this.warnedNoRoot.add(dir);
        this.output.warn(`no ebe.toml found above ${document.uri.fsPath}; language features are off for it`);
        void vscode.window.showWarningMessage(
          `Ebe: no ebe.toml found above ${path.basename(document.uri.fsPath)}, so language features are off for it. Run \`ebe new <name>\` to create a project.`,
        );
      }
      return;
    }
    await this.start(root);
  }

  /** Starts (or returns) the client for `root`. */
  async start(root: string): Promise<LanguageClient | undefined> {
    const key = this.key(root);
    const existing = this.clients.get(key);
    if (existing) {
      return existing.client;
    }
    const pending = this.starting.get(key);
    if (pending) {
      return pending;
    }
    const promise = this.launch(root).finally(() => this.starting.delete(key));
    this.starting.set(key, promise);
    return promise;
  }

  private async launch(root: string): Promise<LanguageClient | undefined> {
    const ebe = requireEbe();
    if (!ebe) {
      return undefined;
    }
    const config = vscode.workspace.getConfiguration("ebe");
    const trace = config.get<string>("trace.server", "off");
    if (trace !== "off" && !this.traceChannel) {
      this.traceChannel = createTraceChannel();
    }
    const args = this.argumentsFor(root);
    const serverOptions: ServerOptions = {
      command: ebe,
      // no `transport`: with one, the client would append `--stdio`, which `ebe lsp` rejects
      args,
      options: { cwd: root, env: process.env },
    };
    const clientOptions: LanguageClientOptions = {
      documentSelector: [{ scheme: "file", language: "ebe", pattern: rootPattern(root) }],
      workspaceFolder: vscode.workspace.getWorkspaceFolder(vscode.Uri.file(root)),
      outputChannel: this.output,
      traceOutputChannel: trace === "off" ? undefined : this.traceChannel,
      diagnosticCollectionName: `ebe:${root}`,
      middleware: ownershipMiddleware(root),
      // the commands are the extension's, registered once for all the servers (see there)
      initializationOptions: initializationOptions(),
    };
    const name = path.basename(root);
    const client = new LanguageClient(`ebe:${root}`, `Ebe (${name})`, serverOptions, clientOptions);
    const entry: ProjectClient = { root, client, arguments: args };
    client.onDidChangeState(({ newState }) => {
      if (newState === State.Stopped) {
        entry.configuration = undefined;
      }
      this.stateEmitter.fire();
    });
    client.onNotification("ebe/lspConfiguration", (configuration: ActiveConfiguration) => {
      entry.configuration = configuration;
      this.stateEmitter.fire();
    });
    this.clients.set(this.key(root), entry);
    this.output.info(`starting \`${ebe} ${args.join(" ")}\` in ${root}`);
    try {
      await client.start();
      if (trace !== "off") {
        await client.setTrace(trace === "verbose" ? 2 : 1);
      }
    } catch (error) {
      this.output.error(`the language server for ${root} failed to start: ${String(error)}`);
      void vscode.window.showErrorMessage(`Ebe: the language server for ${name} failed to start. See the Ebe output for details.`, "Show Output").then(
        (choice) => choice && this.output.show(),
      );
    }
    this.stateEmitter.fire();
    // Re-register servers of projects nested inside this one, so that for their files VS Code
    // prefers them (equal-score providers go to the most recently registered).
    for (const other of this.clients.values()) {
      if (isInside(other.root, root)) {
        await this.restartClient(other.client);
      }
    }
    return client;
  }

  private async restartClient(client: LanguageClient): Promise<void> {
    try {
      if (client.state === State.Running) {
        await client.restart();
      } else {
        await client.start();
      }
    } catch (error) {
      this.output.error(`restart failed: ${String(error)}`);
    }
  }

  /** Stops and forgets the client for `root`; it starts again when a file of it is opened. */
  async stop(root: string): Promise<void> {
    const key = this.key(root);
    const entry = this.clients.get(key);
    if (!entry) {
      return;
    }
    this.clients.delete(key);
    try {
      await entry.client.stop();
    } catch (error) {
      this.output.error(`stopping the server for ${root} failed: ${String(error)}`);
    }
    this.stateEmitter.fire();
  }

  /** Restarts the given projects' servers (all of them when `roots` is omitted). */
  async restart(roots?: string[]): Promise<void> {
    const targets = roots ?? this.roots();
    for (const root of targets) {
      await this.stop(root);
    }
    for (const root of targets) {
      await this.start(root);
    }
    // documents of projects that had no server (for instance because `ebe` was missing)
    for (const document of vscode.workspace.textDocuments) {
      await this.ensureFor(document);
    }
  }

  /** Stops the servers of projects inside a removed workspace folder. */
  async stopUnder(folder: vscode.WorkspaceFolder): Promise<void> {
    for (const root of this.roots()) {
      if (sameRoot(root, folder.uri.fsPath) || isInside(root, folder.uri.fsPath)) {
        await this.stop(root);
      }
    }
  }

  async dispose(): Promise<void> {
    const all = [...this.clients.values()];
    this.clients.clear();
    await Promise.all(all.map((entry) => entry.client.stop().catch(() => undefined)));
    this.stateEmitter.dispose();
    this.traceChannel?.dispose();
  }
}
