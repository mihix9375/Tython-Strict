# Tython 作業メモ 003: v0.2 機能拡張（可視性・複数モジュール・LSP・公開整備）計画

更新日: 2026-12-18

## 1. 実施した拡張ステップ
1. **Step 1（完了）**: `match` / `case` 構文・パターン束縛・タグ付きユニオン網羅性チェック（`TY210`）・`block_terminates` 連携。
2. **Step 2（実施中）**: `private` / `public` アクセス修飾子＋複数 `.typy` モジュール解決＋`.pyi` スタブ読み込み。
   - 公開名衝突調査結果: PyPI に `tython` と `tython-lang` が存在するため、PyPI 配布名は `tython-strict`、リポジトリは `https://github.com/mihix9375/Tython-Strict` を採用。
   - 基盤更新: `ctrl_nodes.py` へ制御ノードを分離して `nodes.py` から再エクスポートし、`nodes.py` / `decl_nodes.py` / `typesys.py`（`FieldSpec.is_private`, `ClassType.private_methods`, `ModuleType`）を拡張。
3. **Step 3**: `tython lsp`（stdio JSON-RPC 2.0 診断・ホバー・補完）および最小 VS Code 拡張（`editors/vscode/`）。
4. **Step 4**: `pyproject.toml`（`tython-strict`）・`LICENSE`・`README.md`・`.github/workflows/ci.yml` & `publish.yml` 整備。

## 2. Step 2〜4 完了・実地検証記録（2026-12-18）
- `tests\test_union_literal.py` を追加し、タグ付きユニオンへの辞書リテラル直接渡し（`_union_lit.py`）の静的型検査バグを修正。
- `_boundary_emit.py` に `_wrap_spec` を追加し、生成 Python の `@boundary` ガード行も 100 文字以内（`ruff` 0 エラー）へ整形。
- `pyi_emitter.py` に `_filter_used_imports` を追加し、`.pyi` スタブ内の未使用インポート（`F401`）を除外。
- `editors\vscode\extension.js` / `lsp_client.js` をルール 4（改行 `{}` / 1 行 `if` 簡略）に合わせ分割し、`node --check` 通過。
- `ruff check E:\research\Tython`: `All checks passed!`
- `pytest E:\research\Tython\tests -q`: `57 passed in 1.28s`
- 2 ファイル実サンプル（`domain.typy` + `main.typy`）の `tython-strict check` / `build --emit-pyi` / `ruff check multi_out` / `run` すべて通過。
