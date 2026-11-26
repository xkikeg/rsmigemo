//! End-to-end queries against the test fixture.

mod common;

use std::path::{Path, PathBuf};

use common::TempDir;
use migemo::{
    ConversionTable, Dictionary, Encoding, Error, Migemo, MigemoBuilder, ParseErrorKind, Syntax,
    TableKind,
};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/migemo-dict");
const SDICT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/migemo-sdict");
const ROMA2HIRA: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/data/roma2hira.dat");

/// Like the C test: the fixture dictionary plus roma2hira only.
fn builder() -> MigemoBuilder {
    let mut builder = Migemo::builder();
    for kind in TableKind::ALL {
        builder = builder.table(kind, ConversionTable::empty());
    }
    builder.table_file(TableKind::Roma2Hira, ROMA2HIRA).unwrap()
}

fn check(migemo: &Migemo) {
    assert_eq!(migemo.query("ak"), "(?:[悪明朱秋紅赤]|ak|あ[かきくけこっ])");
    assert_eq!(migemo.query("n"), "[nなにぬねのん]");
    assert_eq!(migemo.query(""), "");
}

#[test]
fn text_dictionary() {
    let migemo = builder().dictionary_file(FIXTURE).unwrap().build();
    assert!(migemo.has_dictionary());
    check(&migemo);
}

#[test]
fn static_dictionary() {
    let text = builder().dictionary_file(FIXTURE).unwrap().build();
    let mut sdict = Vec::new();
    text.dictionary().write_sdict(&mut sdict).unwrap();
    let migemo = builder()
        .dictionary(Dictionary::from_sdict(&sdict).unwrap())
        .build();
    check(&migemo);
}

#[cfg(feature = "embedded-tables")]
#[test]
fn open_uses_sibling_and_embedded_tables() {
    // tests/data has no *.dat files, so the built-in tables are used.
    let migemo = Migemo::open(FIXTURE).unwrap();
    assert_eq!(migemo.query("aka"), "(?:[朱紅赤]|aka|あか|アカ|ａｋａ|ｱｶ)");
}

#[test]
fn merged_dictionaries() {
    let extra = Dictionary::parse("あかい\t赤い\nあお\t青\n").unwrap();
    let migemo = builder()
        .dictionary_file(FIXTURE)
        .unwrap()
        .dictionary(extra)
        .build();
    assert_eq!(migemo.query("ao"), "(?:青|ao|あお)");
    assert_eq!(migemo.query("ak"), "(?:[悪明朱秋紅赤]|ak|あ[かきくけこっ])");
}

#[test]
fn merged_dictionary_files() {
    // The second file is read straight into the merging builder.
    let migemo = builder()
        .dictionary_file(FIXTURE)
        .unwrap()
        .dictionary_file(SDICT)
        .unwrap()
        .dictionary(Dictionary::parse("あお\t青\n").unwrap())
        .build();
    check(&migemo);
    assert_eq!(migemo.query("ao"), "(?:青|ao|あお)");
}

/// A copy of the fixture dictionary in `dir`.
fn fixture(dir: &TempDir) -> PathBuf {
    dir.write("migemo-dict", std::fs::read(FIXTURE).unwrap())
}

#[test]
fn open_reads_sibling_tables() {
    let dir = TempDir::new("siblings");
    let dict = fixture(&dir);
    dir.write("roma2hira.dat", "a\tあ\nka\tか\n");
    let migemo = Migemo::open(&dict).unwrap();
    assert!(migemo.has_dictionary());
    let roma2hira = migemo.table(TableKind::Roma2Hira);
    assert_eq!(roma2hira.convert_all("aka"), ["あか"]);
    // Only the file's entries: `ki` passes through unconverted.
    assert_eq!(roma2hira.convert_all("ki"), ["ki"]);
    // The other tables have no file, so they fall back.
    assert_eq!(
        migemo.table(TableKind::Hira2Kata).is_empty(),
        !cfg!(feature = "embedded-tables")
    );
}

#[test]
fn sibling_tables_keep_entries_before_a_bad_line() {
    let dir = TempDir::new("bad-sibling");
    let dict = fixture(&dir);
    let table = dir.write("roma2hira.dat", "a\tあ\nka\nki\tき\n");
    let migemo = builder()
        .dictionary_file(&dict)
        .unwrap()
        .sibling_tables(&dict)
        .unwrap()
        .build();
    let roma2hira = migemo.table(TableKind::Roma2Hira);
    assert_eq!(roma2hira.convert_all("a"), ["あ"]);
    assert_eq!(roma2hira.convert_all("ki"), ["ki"], "after the bad line");

    // `table_file` reports the bad line instead.
    let err = builder()
        .table_file(TableKind::Roma2Hira, &table)
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 2,
                kind: ParseErrorKind::MissingValue,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn sibling_tables_of_a_bare_file_name() {
    // A path with no directory looks in the current one; this crate's root
    // has no tables, so nothing changes.
    let migemo = builder()
        .sibling_tables(Path::new("migemo-dict"))
        .unwrap()
        .build();
    assert!(migemo.table(TableKind::Hira2Kata).is_empty());
}

#[test]
fn explicit_encoding() {
    let dir = TempDir::new("cp932");
    // あか<TAB>赤 in CP932.
    let dict = dir.write("migemo-dict", b"\x82\xa0\x82\xa9\t\x90\xd4\n");
    let migemo = builder()
        .encoding(Encoding::Cp932)
        .dictionary_file(&dict)
        .unwrap()
        .build();
    assert_eq!(
        migemo.dictionary().lookup("あか").collect::<Vec<_>>(),
        ["赤"]
    );
}

#[test]
fn accessors_and_syntax() {
    let migemo = builder()
        .dictionary_file(FIXTURE)
        .unwrap()
        .syntax(Syntax::vim())
        .build();
    assert_eq!(migemo.syntax(), &Syntax::vim());
    assert!(!migemo.dictionary().is_empty());
    assert_eq!(migemo.query("ak"), migemo.query_with("ak", &Syntax::vim()));
    assert_ne!(
        migemo.query("ak"),
        migemo.query_with("ak", &Syntax::cmigemo())
    );
}

#[test]
fn nul_is_a_literal_segment() {
    let migemo = builder().dictionary_file(FIXTURE).unwrap().build();
    assert_eq!(
        migemo.query("ak\0n"),
        format!("{}\0{}", migemo.query("ak"), migemo.query("n"))
    );
    assert_eq!(migemo.query("\0"), "\0");
}

#[test]
fn no_dictionary() {
    let migemo = builder().build();
    assert!(!migemo.has_dictionary());
    assert!(migemo.dictionary().is_empty());
    assert_eq!(migemo.query("ak"), "(?:ak|あ[かきくけこっ])");
}
