"use strict";

const vscode = require("vscode");
const { LspClient } = require("./lsp_client");

let client = null;

function sendDidOpen(doc)
{
  if (!client?.initialized || doc.languageId !== "typy") return;
  client.notify("textDocument/didOpen", {
    textDocument: {
      uri: doc.uri.toString(),
      languageId: "typy",
      version: doc.version,
      text: doc.getText(),
    },
  });
}

function formatHover(res)
{
  const c = res?.contents;
  if (!c) return null;
  const text = typeof c === "string"
    ? c
    : Array.isArray(c)
      ? c.map((x) => (typeof x === "string" ? x : x.value)).join("\n\n")
      : c.value;
  return text ? new vscode.Hover(new vscode.MarkdownString(text)) : null;
}

/** Activate the Tython Strict VS Code extension. */
function activate(context)
{
  const cfg = vscode.workspace.getConfiguration("tython");
  if (!cfg.get("enableLsp", true)) return;
  const output = vscode.window.createOutputChannel("Tython Strict");
  const diags = vscode.languages.createDiagnosticCollection("tython");
  const rootUri = vscode.workspace.workspaceFolders?.[0]?.uri.toString() || null;
  client = new LspClient(cfg.get("executablePath", "tython"), output, diags);
  client.start(rootUri)
    .then(() => vscode.workspace.textDocuments.forEach(sendDidOpen))
    .catch((err) => output.appendLine(`LSP init failed: ${err.message}`));

  const posParams = (doc, pos) => ({
    textDocument: { uri: doc.uri.toString() },
    position: { line: pos.line, character: pos.character },
  });

  context.subscriptions.push(
    output,
    diags,
    vscode.workspace.onDidOpenTextDocument(sendDidOpen),
    vscode.workspace.onDidChangeTextDocument((e) =>
    {
      if (client?.initialized && e.document.languageId === "typy")
        client.notify("textDocument/didChange", {
          textDocument: { uri: e.document.uri.toString(), version: e.document.version },
          contentChanges: [{ text: e.document.getText() }],
        });
    }),
    vscode.workspace.onDidSaveTextDocument((doc) =>
    {
      if (client?.initialized && doc.languageId === "typy")
        client.notify("textDocument/didSave", {
          textDocument: { uri: doc.uri.toString() },
          text: doc.getText(),
        });
    }),
    vscode.workspace.onDidCloseTextDocument((doc) =>
    {
      if (doc.languageId !== "typy") return;
      diags.delete(doc.uri);
      if (client?.initialized)
        client.notify("textDocument/didClose", { textDocument: { uri: doc.uri.toString() } });
    }),
    vscode.languages.registerHoverProvider("typy", {
      async provideHover(doc, pos)
      {
        if (!client?.initialized) return null;
        const res = await client.request("textDocument/hover", posParams(doc, pos)).catch(() => null);
        return formatHover(res);
      },
    }),
    vscode.languages.registerCompletionItemProvider("typy", {
      async provideCompletionItems(doc, pos)
      {
        if (!client?.initialized) return [];
        const res = await client.request("textDocument/completion", posParams(doc, pos))
          .catch(() => null);
        return (Array.isArray(res) ? res : res?.items || []).map((it) =>
        {
          const item = new vscode.CompletionItem(it.label, it.kind ? it.kind - 1 : undefined);
          if (it.detail) item.detail = it.detail;
          if (it.documentation) item.documentation = it.documentation.value || it.documentation;
          return item;
        });
      },
    }, ".", ":"),
  );
}

/** Deactivate and terminate the Tython LSP child process. */
async function deactivate()
{
  if (!client) return;
  const active = client;
  client = null;
  await active.stop();
}

module.exports = { activate, deactivate };
