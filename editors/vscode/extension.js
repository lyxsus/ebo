"use strict";

const { isAbsolute } = require("node:path");

function serverOptions(command) {
  if (command !== "rdfx" && !isAbsolute(command)) {
    throw new Error("Set rdfx.serverPath to an absolute executable path or rdfx.");
  }
  // Executable clients use stdio by default. Specifying a transport explicitly
  // would also append an extra command-line flag.
  return { command, args: ["lsp"] };
}

let client;

function clientOptions(graphAccess, trusted) {
  const enabled = trusted && graphAccess === "openDocuments";
  const documentSelector = [
    { language: "rdfx", scheme: "file" },
    { language: "rdfx", scheme: "untitled" },
  ];
  if (enabled) documentSelector.push({ scheme: "file", pattern: "**/*.ttl" });
  return {
    documentSelector,
    initializationOptions: { graphAccess: enabled ? "openDocuments" : "off" },
  };
}

async function activate(context) {
  const vscode = require("vscode");
  const { LanguageClient } = require("vscode-languageclient/node");
  const config = vscode.workspace.getConfiguration("rdfx");
  const command = config.get("serverPath", "rdfx");
  const options = clientOptions(config.get("graphAccess"), vscode.workspace.isTrusted);
  context.subscriptions.push(vscode.commands.registerCommand("rdfx.openEvidence", async (link) => {
    const source = vscode.workspace.textDocuments.find((d) => d.uri.toString() === link?.uri);
    if (!source || source.version !== link.version) {
      return vscode.window.showInformationMessage("RDFx evidence changed. Request the proof again.");
    }
    const r = link.range;
    const selection = r && new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
    await vscode.window.showTextDocument(source, { selection: selection || undefined });
  }));
  client = new LanguageClient("rdfx", "RDFx", serverOptions(command), options);
  await client.start();
}

async function deactivate() {
  await client?.stop();
  client = undefined;
}

module.exports = { activate, deactivate, serverOptions, clientOptions };
