"use strict";

const vscode = require("vscode");
const cp = require("child_process");

/** Minimal Content-Length JSON-RPC 2.0 client over stdio. */
class LspClient
{
  constructor(command, output, diagCollection)
  {
    this.command = command;
    this.output = output;
    this.diagCollection = diagCollection;
    this.proc = null;
    this.nextId = 1;
    this.pending = new Map();
    this.rxBuf = Buffer.alloc(0);
    this.initialized = false;
  }

  start(rootUri)
  {
    this.proc = cp.spawn(this.command, ["lsp", "--stdio"], { stdio: ["pipe", "pipe", "pipe"] });
    this.proc.on("error", (err) =>
    {
      this.output.appendLine(`LSP error: ${err.message}`);
      this._rejectAll(err);
    });
    this.proc.on("exit", (code) =>
    {
      this.initialized = false;
      this._rejectAll(new Error(`LSP exited (${code})`));
    });
    this.proc.stdout.on("data", (chunk) => this._onData(chunk));
    this.proc.stderr.on("data", (chunk) => this.output.append(chunk.toString("utf8")));
    return this.request("initialize", {
      processId: process.pid,
      rootUri: rootUri || null,
      capabilities: {
        textDocument: {
          synchronization: { didSave: true },
          hover: { contentFormat: ["markdown", "plaintext"] },
          completion: { completionItem: { snippetSupport: false } },
          publishDiagnostics: {},
        },
      },
    }).then(() =>
    {
      this.initialized = true;
      this.notify("initialized", {});
    });
  }

  _rejectAll(err)
  {
    for (const { reject } of this.pending.values()) reject(err);
    this.pending.clear();
  }

  _send(payload)
  {
    if (!this.proc?.stdin || this.proc.stdin.destroyed) return;
    const body = JSON.stringify(payload);
    const frame = `Content-Length: ${Buffer.byteLength(body, "utf8")}\r\n\r\n${body}`;
    this.proc.stdin.write(frame, "utf8");
  }

  request(method, params)
  {
    const id = this.nextId++;
    return new Promise((resolve, reject) =>
    {
      this.pending.set(id, { resolve, reject });
      this._send({ jsonrpc: "2.0", id, method, params });
    });
  }

  notify(method, params)
  {
    this._send({ jsonrpc: "2.0", method, params });
  }

  _onData(chunk)
  {
    this.rxBuf = Buffer.concat([this.rxBuf, chunk]);
    while (true)
    {
      const sep = this.rxBuf.indexOf("\r\n\r\n");
      if (sep === -1) break;
      const hdr = this.rxBuf.slice(0, sep).toString("ascii");
      const match = /Content-Length:\s*(\d+)/i.exec(hdr);
      if (!match)
      {
        this.rxBuf = this.rxBuf.slice(sep + 4);
        continue;
      }
      const total = sep + 4 + Number(match[1]);
      if (this.rxBuf.length < total) break;
      const msg = JSON.parse(this.rxBuf.slice(sep + 4, total).toString("utf8"));
      this.rxBuf = this.rxBuf.slice(total);
      this._handleMessage(msg);
    }
  }

  _handleMessage(msg)
  {
    if (msg.id !== undefined && this.pending.has(msg.id))
    {
      const { resolve, reject } = this.pending.get(msg.id);
      this.pending.delete(msg.id);
      if (msg.error) reject(new Error(msg.error.message || "LSP error"));
      else resolve(msg.result);
    }
    else if (msg.method === "textDocument/publishDiagnostics" && msg.params)
    {
      const sevMap = { 1: 0, 2: 1, 3: 2, 4: 3 };
      const items = (msg.params.diagnostics || []).map((d) =>
      {
        const r = d.range || { start: { line: 0, character: 0 }, end: { line: 0, character: 1 } };
        const range = new vscode.Range(r.start.line, r.start.character, r.end.line, r.end.character);
        const diag = new vscode.Diagnostic(range, d.message || "", sevMap[d.severity] ?? 0);
        diag.source = d.source || "tython";
        if (d.code !== undefined) diag.code = d.code;
        return diag;
      });
      this.diagCollection.set(vscode.Uri.parse(msg.params.uri), items);
    }
  }

  async stop()
  {
    if (!this.proc) return;
    const proc = this.proc;
    this.proc = null;
    try
    {
      await Promise.race([this.request("shutdown", null), new Promise((r) => setTimeout(r, 800))]);
      this.notify("exit", null);
    }
    catch
    {
      /* ignore teardown errors */
    }
    finally
    {
      if (!proc.killed) proc.kill();
      this.diagCollection.clear();
    }
  }
}

module.exports = { LspClient };
