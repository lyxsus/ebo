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

async function activate() {
  const vscode = require("vscode");
  const { LanguageClient } = require("vscode-languageclient/node");
  const command = vscode.workspace.getConfiguration("rdfx").get("serverPath", "rdfx");
  client = new LanguageClient("rdfx", "RDFx", serverOptions(command), {
    documentSelector: [
      { language: "rdfx", scheme: "file" },
      { language: "rdfx", scheme: "untitled" },
    ],
  });
  await client.start();
}

async function deactivate() {
  await client?.stop();
  client = undefined;
}

module.exports = { activate, deactivate, serverOptions };
