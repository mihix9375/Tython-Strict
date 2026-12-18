# Tython Strict for VS Code

Syntax highlighting and Language Server Protocol (LSP) integration for Tython (`.typy`) files.

## Prerequisites

Install `tython-strict` so that `tython` is available on your `PATH` (or configure `tython.executablePath`):

```bash
pip install tython-strict
```

## Running in Development Host (F5)

1. Open `editors/vscode` in VS Code.
2. Press **F5** to launch an **Extension Development Host** window.
3. Open any `.typy` file to activate syntax highlighting, diagnostics, hover types, and completions.

## Local Installation

Copy the `editors/vscode` folder into your VS Code extensions directory:

- **macOS / Linux**:
  ```bash
  cp -r editors/vscode ~/.vscode/extensions/tython-strict-vscode-0.1.0
  ```
- **Windows (PowerShell)**:
  ```powershell
  Copy-Item -Recurse editors\vscode "$env:USERPROFILE\.vscode\extensions\tython-strict-vscode-0.1.0"
  ```

Restart VS Code after copying.

## Settings

| Setting | Default | Description |
| --- | --- | --- |
| `tython.executablePath` | `"tython"` | Path to the `tython` CLI executable. |
| `tython.enableLsp` | `true` | Enable or disable the `tython lsp --stdio` language server. |
