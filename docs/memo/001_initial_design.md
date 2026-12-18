# Tython 作業メモ 001: 初期設計・アーキテクチャ方針

更新日: 2026-12-18

## 1. 背景と目的
- 構文やスタイルは Python / mypy / ruff に寄せつつ、TypeScript のような厳格さと快適さ（`const`/`let`、`interface`、インライン辞書型、`unknown`、制御フロー絞り込み、危険構文禁止、境界ランタイム検証）を持つ Python 向けトランスパイラ `tython` を構築する。
- 拡張子は `.typy`（Astral 製型チェッカー `ty` コマンドおよび既存 Typhon プロジェクトの `.ty` 等との衝突回避のため）、CLI は `tython` とし、`pip` 配布可能な `src/tython/` パッケージ構成とする。

## 2. 参考にした公式設計
- **TypeScript (`microsoft/TypeScript`)**
  - パイプライン分離: `Lexer(Scanner) -> Parser -> Binder -> Checker -> Emitter`
  - 厳格デフォルト: 暗黙 `Any` 禁止（`unknown` 採用）、`strictNullChecks`、`noUncheckedIndexedAccess`（`list`/`dict` 添字を `T | None` 扱い）、`exactOptionalPropertyTypes` 思想、Exhaustiveness Check。
- **Python (`python/cpython` / PEP 695 / Ruff)**
  - `tokenize` + `ast.parse` による Python 3.12+ 式・構文との完全整合。
  - 出力は Python 3.12+ 準拠の可読コード（`Protocol`、`TypedDict`、`NotRequired`、`Final`、`type X = ...`）とし、`ruff` でそのまま検査・整形できる状態を保つ（ロックインしない設計）。

## 3. モジュール分割計画（各ファイル 100〜200 行未満）
- `src/tython/diagnostics.py`: 診断情報データ型・フォーマット・例外
- `src/tython/typesys.py`: 型表現クラス群（Primitive, Literal, Unknown, Never, Union, List, Dict, Tuple, TypedDictShape, InterfaceType, FuncType, ClassType, TypeVar）
- `src/tython/subtyping.py`: 構造的部分型・割当可能性判定・型文字列変換
- `src/tython/type_parser.py`: Tython 型式パーサ（`{ "id": int, "name"?: str }` 等）
- `src/tython/nodes.py`: Tython AST ノード定義
- `src/tython/parser.py`: `tokenize` + `ast.parse` ハイブリッド文・ブロックパーサ
- `src/tython/binder.py`: スコープ管理、シンボル解決、`const` 再代入禁止、重複宣言検出
- `src/tython/checker.py`: 静的型検査、Narrowing（`is not None` / `isinstance`）、安全添字検査、危険動的構文禁止
- `src/tython/emitter.py`: `.py` / `.pyi` コード生成および `@boundary` 実行時型ガード生成
- `src/tython/runtime.py`: 生成コードが使う軽量ランタイム型検証ヘルパ（またはスタンドアロン埋め込み）
- `src/tython/cli.py`: `tython check` / `tython build` / `tython run`

## 4. 未決・次の確認
- `.venv` への `pytest` 導入（キャッシュ有無確認、必要ならネットワーク許可を依頼）。
- 各モジュールをサブエージェントで分担実装し、差分・行数・`pytest`・`ruff`・実サンプル実行を検証する。
