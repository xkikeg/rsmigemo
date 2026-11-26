//! Strict loading against files on disk.

mod common;

use common::TempDir;
use migemo::{
    ConversionTable, Dictionary, Encoding, Error, LoadOptions, Migemo, ParseErrorKind, TableKind,
};

#[test]
fn malformed_text_dictionary() {
    let dir = TempDir::new("strict-text");
    let path = dir.write("migemo-dict", b"\xE3\x81\x82\t\xFF\n"); // "あ\t" + an invalid byte
    let lenient = Dictionary::open(&path, Encoding::Utf8).unwrap();
    assert_eq!(lenient.lookup("あ").collect::<Vec<_>>(), ["\u{FFFD}"]);

    let strict = LoadOptions::new().encoding(Encoding::Utf8).strict(true);
    let err = Dictionary::open(&path, strict).unwrap_err();
    assert!(
        matches!(err, Error::Decode { offset: 4, path: Some(ref p) } if *p == path),
        "{err:?}"
    );
    let builder = Migemo::builder().encoding(Encoding::Utf8).strict(true);
    assert!(builder.dictionary_file(&path).is_err());
}

#[test]
fn nul_in_text_dictionary() {
    let dir = TempDir::new("strict-nul");
    let path = dir.write("migemo-dict", "あか\t赤\nあお\tx\0y\t青\n");
    // Lenient: the word with the NUL is dropped, the others are kept.
    let lenient = Dictionary::open(&path, Encoding::Utf8).unwrap();
    assert_eq!(lenient.lookup("あお").collect::<Vec<_>>(), ["青"]);

    let strict = LoadOptions::new().encoding(Encoding::Utf8).strict(true);
    let err = Dictionary::open(&path, strict).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 2,
                kind: ParseErrorKind::NulCharacter,
                path: Some(ref p),
            } if *p == path
        ),
        "{err:?}"
    );
}

#[test]
fn in_memory_text() {
    let dict = "あか\t赤\nあお\tx\0y\t青\n";
    let lenient = Dictionary::parse(dict).unwrap();
    assert_eq!(lenient.lookup("あお").collect::<Vec<_>>(), ["青"]);
    let err = Dictionary::parse_strict(dict).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 2,
                kind: ParseErrorKind::NulCharacter,
                path: None
            }
        ),
        "{err:?}"
    );

    let table = "k\tっ\nka\tか\n";
    assert!(ConversionTable::parse(table).is_ok());
    let err = ConversionTable::parse_strict(table).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 2,
                kind: ParseErrorKind::UnreachableEntry,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn unreachable_table_entry() {
    let dir = TempDir::new("strict-unreachable");
    // `k` is defined, so `ka` can never apply.
    let path = dir.write("roma2hira.dat", "k\tっ\nka\tか\n");
    let lenient = ConversionTable::from_file(&path, Encoding::Utf8).unwrap();
    assert_eq!(lenient.convert_all("ka"), ["っa"]);

    let strict = LoadOptions::new().encoding(Encoding::Utf8).strict(true);
    let err = ConversionTable::from_file(&path, strict).unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 2,
                kind: ParseErrorKind::UnreachableEntry,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn malformed_table() {
    let dir = TempDir::new("strict-tables");
    let dict = dir.write("migemo-dict", "あか\t赤\n");
    let table = dir.write("roma2hira.dat", "a\tあ\nka\tか\nbroken\n");

    // Lenient: the entries before the bad line are kept.
    let migemo = Migemo::open(&dict).unwrap();
    let roma2hira = migemo.table(TableKind::Roma2Hira);
    assert_eq!(roma2hira.convert_all("aka"), ["あか"]);

    let err = Migemo::builder()
        .strict(true)
        .dictionary_file(&dict)
        .unwrap()
        .sibling_tables(&dict)
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::Parse {
                line: 3,
                kind: ParseErrorKind::MissingValue,
                ..
            }
        ),
        "{err:?}"
    );

    // Invalid bytes in a table.
    dir.write("roma2hira.dat", b"a\t\xFF\n");
    assert!(ConversionTable::from_file(&table, Encoding::Utf8).is_ok());
    let strict = LoadOptions::new().encoding(Encoding::Utf8).strict(true);
    let err = ConversionTable::from_file(&table, strict).unwrap_err();
    assert!(matches!(err, Error::Decode { offset: 2, .. }), "{err:?}");
}

#[test]
fn merged_dictionary_file() {
    // Strictness also applies to a file merged into an earlier one.
    let dir = TempDir::new("strict-merge");
    let good = dir.write("migemo-dict", "あか\t赤\n");
    let bad = dir.write("user-dict", b"\xE3\x81\x82\t\xFF\n");
    let builder = || Migemo::builder().encoding(Encoding::Utf8);
    assert!(
        builder()
            .dictionary_file(&good)
            .unwrap()
            .dictionary_file(&bad)
            .is_ok()
    );
    let err = builder()
        .strict(true)
        .dictionary_file(&good)
        .unwrap()
        .dictionary_file(&bad)
        .unwrap_err();
    assert!(
        matches!(err, Error::Decode { offset: 4, path: Some(ref p) } if *p == bad),
        "{err:?}"
    );
}

#[test]
fn static_dictionary() {
    // A trailing byte after the words: ignored leniently, an error strictly.
    let mut bytes = Vec::new();
    Dictionary::parse("あか\t赤\n")
        .unwrap()
        .write_sdict(&mut bytes)
        .unwrap();
    bytes.push(0);
    assert!(Dictionary::from_sdict(&bytes).is_ok());
    assert!(Dictionary::from_sdict_strict(&bytes).is_err());

    let dir = TempDir::new("strict-sdict");
    let path = dir.write("migemo-sdict", &bytes);
    assert!(Dictionary::open_sdict(&path, LoadOptions::new()).is_ok());
    let err = Dictionary::open_sdict(&path, LoadOptions::new().strict(true)).unwrap_err();
    assert!(
        matches!(err, Error::InvalidSdict { path: Some(ref p), .. } if *p == path),
        "{err:?}"
    );
}
