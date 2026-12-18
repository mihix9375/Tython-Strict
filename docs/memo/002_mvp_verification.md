# Tython 作業メモ 002: MVP v0.1 実装・検証記録

更新日: 2026-12-18

## 1. 実施したアーキテクチャ分割
すべての Python ファイルを 200 行未満（最大 198 行）に維持しつつ、以下の層を実装した。
- **パーサ層**: `type_parser.py`, `parser.py`, `parser_utils.py`, `decl_parser.py`, `class_parser.py`, `ctrl_parser.py`, `stmt_parser.py`
  - `tokenize` + `ast.parse`（行オフセット補正付き）のハイブリッドにより、`const`/`let`、`interface`、`type`、インライン辞書型 `{ "id": int, "name"?: str }` と Python 3.12 式を両立。
- **部分型・ランタイム層**: `subtyping.py`, `_subtyping_struct.py`, `runtime.py`
  - 厳格な `bool != int` 分離、`unknown` 隔離、`TypedDictShape` / `InterfaceType` の構造的部分型判定、スタンドアロン埋め込み可能な `_tython_check` 検証関数を実装。
- **Binder / Checker 層**: `binder.py`, `_type_resolve.py`, `_type_subst.py`, `_decl_bind.py`, `checker.py`, `narrowing.py` およびチェッカー群
  - 暗黙 `Any` 禁止（TY201）、`const` 不変（TY203）、`unknown` 隔離（TY205）、`None` 絞り込み・早期リターン Narrowing（TY206）、`dict` / オプショナルキー安全添字（TY207）、網羅戻り値検査（TY208）、過剰プロパティ検査（TY209）、危険動的構文禁止（TY301/TY302）を実装。
- **Emitter / CLI 層**: `emitter.py`, `pyi_emitter.py`, `_shape_collect.py`, `_type_emit.py`, `_boundary_emit.py`, `_emit_common.py`, `_stmt_emit.py`, `cli.py`
  - PEP 695 `type`、`Protocol`、`TypedDict` + `NotRequired`、`Final`、`@boundary` の `_tython_check` 自動展開、`.pyi` スタブ出力、`tython check/build/run` CLI を実装。

## 2. 検証結果（2026-12-18）
- 行数チェック: `src\tython\`（46 ファイル）および `tests\`（4 ファイル）全 50 ファイルが 200 行未満（最大 198 行）。
- `ruff check E:\research\Tython\src\tython E:\research\Tython\tests`: エラー 0 件（`All checks passed!`）。
- `E:\research\Tython\.venv\Scripts\pytest.exe E:\research\Tython\tests -v`: 38 件すべて通過。
- `uv pip install -e E:\research\Tython`: 成功（`tython==0.1.0`）。
- 実サンプル `sample.typy` / `bad.typy` CLI 実地検証:
  - `tython.exe check sample.typy` -> exit code 0
  - `tython.exe build sample.typy --emit-pyi` -> `.py` / `.pyi` 生成、生成 `.py` に対する `ruff check` 通過
  - `tython.exe run sample.typy` -> `tython-demo:User<Alice>`, `OK`, `Bob#7x2` 出力
  - 生成 `.py` の `register({'id': 1}, True)` 実行 -> `TypeError: register(count): expected int, got bool`
  - `tython.exe check bad.typy` -> exit code 1（TY201, TY203, TY204, TY206, TY207, TY301 を検出）

## 3. 今後の拡張候補（MVP v0.2 以降）
- `match` / `case` 文とタグ付きユニオンの網羅性チェック（Exhaustiveness Check）
- 複数モジュール間インポート（他 `.typy` や外部 `.pyi` スタブの型解決）
- ジェネリック関数・クラスの型引数推論強化
- Language Server Protocol (LSP) サーバーと最小 VS Code 拡張
