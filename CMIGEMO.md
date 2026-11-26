# rsmigemo and C/Migemo

rsmigemo is a Rust port of [C/Migemo](https://github.com/koron/cmigemo)
by MURAOKA Taro. The algorithms, the data formats and the conversion tables
all come from it, and so does most of the test suite. Thanks to its author
and contributors.

This page maps rsmigemo's modules to the C sources they port and lists
where the two behave differently. Source comments describe rsmigemo on its
own terms; look here for the correspondence.

## Modules

| rsmigemo        | cmigemo                                   |
|-----------------|-------------------------------------------|
| `encoding.rs`   | `charset.c` (`charset_detect_buf`)        |
| `syntax.rs`     | `migemo_set_operator`, `migemo_set_escape_chars` in `migemo.c` |
| `convert.rs`    | `romaji.c`; its tests are from `test/romaji.c` |
| `dict/mod.rs`   | `mtree.c`; the trie layout is `stree.c`'s (`stree_fill_mnode`) |
| `dict/sdict.rs` | `stree.c` |
| `dict/text.rs`  | `mtree_load` in `mtree.c` |
| `io.rs`         | `ioreader_*.c` |
| `main.rs`       | `src/main.c` (the `cmigemo` command); `-r/--rust`, `-c/--cmigemo` and `--strict` are new |
| `migemo.rs`     | `migemo.c`; `tests/migemo.rs` is from `test/migemo.c` |
| `options.rs`    | (none: strict loading is new) |
| `pattern.rs`    | `rxgen.c`; its tests are from `test/rxgen.c` |

## Differences

- **Encoding detection.** The scoring is the same, but UTF-8 is validated
  by the Rust standard library, which rejects overlong forms, surrogates,
  code points above U+10FFFF and 5- and 6-byte sequences. cmigemo accepts
  them, so such files can be detected differently. Well-formed files are
  detected the same way.
- **EUC-JP.** Six JIS X 0208 codes (`〜‖−¢£¬`) decode to their JIS forms,
  as with glibc `iconv`, not to the Microsoft forms the WHATWG decoder uses.
  cmigemo converts nothing: it matches the bytes as they are.
- **Dictionary whitespace.** Whitespace at the end of a reading or a word
  in a text dictionary is dropped, as at the start. cmigemo keeps it, so a
  word written `烏賊 ` only matches before a space. The standard dictionary
  has none.
- **Character classes.** cmigemo escapes inside `[…]` with the same set as
  outside, which breaks some classes: `+ - .` give `[\+-\.]`, a range that
  also matches `,`, and in POSIX ERE, Emacs and Vim the `\` adds a literal
  backslash. rsmigemo has a separate `Syntax::class_escape`. With
  cmigemo's default and Emacs syntax nothing is escaped in a class and `\ ] ^ -` are
  written outside it (`([+.]|-)`). With Vim only `\ ] ^ -` are escaped
  (`[+\-.]`). Patterns without ASCII symbols in a class are the same.
- **Conversion-table `REMAIN`.** A `REMAIN` must be shorter than its key,
  or the line is an error (lenient loading keeps the lines before it). Such
  a rule (`a x a`) makes cmigemo loop forever on a query. Every rule in the
  standard tables shrinks.
- **Strict loading.** `LoadOptions::strict` and `--strict` reject invalid
  bytes, malformed static dictionaries, NUL in text dictionaries and
  conversion-table entries that can never apply. cmigemo has no such mode; the
  default, lenient loading accepts what cmigemo accepts.
- **sdict byte order.** rsmigemo reads and writes little-endian. cmigemo
  uses the native byte order, which is little-endian on every platform it
  ships on, so the files are the same.
- **Command line.** An argument that is not an option is an error (cmigemo
  ignores it, so a forgotten `-w` started the interactive prompt), and
  `--sdict` rejects a text dictionary. Explicit dictionary paths are opened
  as given instead of being checked for a regular file first, so pipes such
  as `<(zcat dict.gz)` work. The default syntax is the `regex` crate's
  (`-r`); `-c/--cmigemo` gives cmigemo's default. With several syntax flags
  the last one wins, where cmigemo prefers `-v`, then `-e`. Long options
  also take their value after `=` (`--dict=FILE`), as with Cargo.
