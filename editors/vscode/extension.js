"use strict";

const { isAbsolute } = require("node:path");

function serverOptions(command) {
  if (command !== "ebo" && !isAbsolute(command)) {
    throw new Error("Set ebo.serverPath to an absolute executable path or ebo.");
  }
  // Executable clients use stdio by default. Specifying a transport explicitly
  // would also append an extra command-line flag.
  return { command, args: ["lsp"] };
}

let client;

function clientOptions(graphAccess, trusted) {
  const enabled = trusted && graphAccess === "openDocuments";
  const documentSelector = [
    { language: "ebo", scheme: "file" },
    { language: "ebo", scheme: "untitled" },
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
  const config = vscode.workspace.getConfiguration("ebo");
  const command = config.get("serverPath", "ebo");
  const options = clientOptions(config.get("graphAccess"), vscode.workspace.isTrusted);
  context.subscriptions.push(vscode.commands.registerCommand("ebo.openEvidence", async (link) => {
    const source = vscode.workspace.textDocuments.find((d) => d.uri.toString() === link?.uri);
    if (!source || source.version !== link.version) {
      return vscode.window.showInformationMessage("Ebo evidence changed. Request the proof again.");
    }
    const r = link.range;
    const selection = r && new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
    await vscode.window.showTextDocument(source, { selection: selection || undefined });
  }));
  client = new LanguageClient("ebo", "Ebo", serverOptions(command), options);
  await client.start();
}

async function deactivate() {
  await client?.stop();
  client = undefined;
}

module.exports = { activate, deactivate, serverOptions, clientOptions };
