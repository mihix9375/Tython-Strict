"""Zero-dependency Language Server Protocol (LSP) implementation for Tython."""

from tython.lsp.server import TythonLanguageServer, serve_stdio

__all__ = ["TythonLanguageServer", "serve_stdio"]
