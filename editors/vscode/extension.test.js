"use strict";

const assert = require("node:assert/strict");
const { spawnSync } = require("node:child_process");
const { resolve } = require("node:path");
const { readFileSync } = require("node:fs");
const test = require("node:test");
const { serverOptions, clientOptions } = require("./extension");
const { contributes, icon } = require("./package.json");

test("Ebo activates for .ebo with a machine-scoped executable", () => {
  const [lang] = contributes.languages;
  assert.equal(lang.id, "ebo");
  assert.deepEqual(lang.extensions, [".ebo"]);
  assert.equal(require(lang.configuration).comments.lineComment, "#");
  const setting = contributes.configuration.properties["ebo.serverPath"];
  assert.equal(setting.scope, "machine");
  assert.deepEqual(serverOptions(setting.default), { command: "ebo", args: ["lsp"] });
  assert.throws(() => serverOptions("./workspace-command"));
});

test("Ebo branding and indentation defaults are registered", () => {
  const [lang] = contributes.languages;
  const mark = readFileSync(resolve(__dirname, "../../website/mark.svg"));
  for (const theme of ["light", "dark"]) {
    assert.deepEqual(readFileSync(resolve(__dirname, lang.icon[theme])), mark);
  }
  const png = readFileSync(resolve(__dirname, icon));
  assert.equal(png.subarray(0, 8).toString("hex"), "89504e470d0a1a0a");
  assert.equal(png.readUInt32BE(16), 128);
  assert.equal(png.readUInt32BE(20), 128);
  assert.deepEqual(contributes.configurationDefaults["[ebo]"], {
    "editor.tabSize": 4,
    "editor.insertSpaces": true,
    "editor.detectIndentation": false,
  });
});

test("configured server formats an unsaved document over stdio", () => {
  const binary = process.env.EBO_BIN || resolve(__dirname, "../../target/debug/ebo");
  const { command, args } = serverOptions(binary);
  const uri = "untitled:untitled-1";
  const input = [
    { id: 1, method: "initialize", params: { capabilities: {} } },
    { method: "initialized", params: {} },
    { method: "textDocument/didOpen", params: {
      textDocument: { uri, version: 1, languageId: "ebo", text: "bo:Person.# note" },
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
  const settings = contributes.configuration.properties["ebo.graphAccess"];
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
