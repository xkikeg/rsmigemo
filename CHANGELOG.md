# Changelog

All notable changes to this project are documented in this file. The format
is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and
this project adheres to [Semantic Versioning](https://semver.org/).

## [0.2.0] - 2026-12-04

The first usable release: a Rust port of
[C/Migemo](https://github.com/koron/cmigemo). (0.1.0 only reserved the
crate name.)

### Added

- `Migemo` and `MigemoBuilder`: expand a romaji query into a regular
  expression matching its hiragana and katakana readings, their full-width
  and half-width forms, and the dictionary words read that way.
- Patterns in `regex`-crate syntax by default, plus cmigemo's default, Vim
  and Emacs syntaxes, or a custom `Syntax`.
- `Dictionary` and `DictionaryBuilder`, reading cmigemo's `migemo-dict` text
  dictionaries in UTF-8, CP932 or EUC-JP.
- Static dictionaries (`migemo-sdict`): read, and written byte-identical to
  cmigemo's.
- `ConversionTable`, reading cmigemo's `*.dat` conversion tables. The four
  standard tables are built in with the default `embedded-tables` feature.
- Strict loading (`LoadOptions::strict`, `MigemoBuilder::strict`,
  `Dictionary::parse_strict`, `ConversionTable::parse_strict`, …), which
  rejects malformed files instead of repairing them.
- `zstd` feature: read `.zst`-compressed dictionaries.
- `regex` feature: `Migemo::regex` returns a compiled `regex::Regex`.
- The `rsmigemo` command, with the same flags as `cmigemo` plus `--strict`.

[0.2.0]: https://github.com/xkikeg/rsmigemo/releases/tag/v0.2.0
