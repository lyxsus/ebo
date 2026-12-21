"use strict";

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const { resolve } = require("node:path");
const test = require("node:test");
const { serverOptions, clientOptions } = require("./extension");
const { contributes } = require("./package.json");

test("RDFx activates for .rdfx with a machine-scoped executable", () => {
  const [lang] = contributes.languages;
  assert.equal(lang.id, "rdfx");
  assert.deepEqual(lang.extensions, [".rdfx"]);
  assert.equal(require(lang.configuration).comments.lineComment, "#");
  const setting = contributes.configuration.properties["rdfx.serverPath"];
  assert.equal(setting.scope, "machine");
  assert.deepEqual(serverOptions(setting.default), { command: "rdfx", args: ["lsp"] });
  assert.throws(() => serverOptions("./workspace-command"));
});

test("configured server formats an unsaved document over stdio", () => {
  const binary = process.env.RDFX_BIN || resolve(__dirname, "../../target/debug/rdfx");
  const { command, args } = serverOptions(binary);
  const uri = "untitled:untitled-1";
  const input = [
    { id: 1, method: "initialize", params: { capabilities: {} } },
    { method: "initialized", params: {} },
    { method: "textDocument/didOpen", params: {
      textDocument: { uri, version: 1, languageId: "rdfx", text: "bo:Person.# note" },
    } },
    { id: 2, method: "textDocument/formatting", params: {
      textDocument: { uri }, options: { tabSize: 4, insertSpaces: true },
    } },
    { id: 3, method: "shutdown" },
    { method: "exit" },
  ].map(message => {
    const body = JSON.stringify({ jsonrpc: "2.0", ...message });
    return "Content-Length: " + Buffer.byteLength(body) + "\r\n\r\n" + body;
  }).join("");
  const result = spawnSync(command, args, { input, encoding: "utf8", timeout: 10000 });
  assert.ifError(result.error);
  assert.equal(result.status, 0, result.stderr);
  const frames = result.stdout.split(/Content-Length: \d+\r\n\r\n/).slice(1).map(JSON.parse);
  assert.equal(frames[0].result.capabilities.documentFormattingProvider, true);
  assert.deepEqual(frames[1].params.diagnostics, []);
  assert.equal(frames[2].result[0].newText, "bo: Person. # note\n");
  assert.equal(frames[3].id, 3);
});

test("graph evidence requires both an explicit user choice and workspace trust", () => {
  const settings = contributes.configuration.properties["rdfx.graphAccess"];
  assert.equal(settings.default, "off");
  assert.equal(settings.scope, "machine");
  for (const [mode, trusted, enabled] of [
    [settings.default, true, false],
    ["openDocuments", false, false],
    ["openDocuments", true, true],
  ]) {
    const options = clientOptions(mode, trusted);
    assert.equal(options.documentSelector.some((d) => d.pattern === "**/*.ttl"), enabled);
    assert.equal(options.initializationOptions.graphAccess, enabled ? "openDocuments" : "off");
  }
});
