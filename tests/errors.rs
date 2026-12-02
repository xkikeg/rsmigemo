//! Loading errors, end to end: which error a bad file gives, and that its
//! message names the file and the problem.

mod common;

use std::error::Error as _;

use common::TempDir;
use migemo::{ConversionTable, Dictionary, Error, ParseErrorKind};

#[test]
fn missing_file() {
    let dir = TempDir::new("errors-missing");
    let path = dir.path().join("nope");
    let err = Dictionary::open(&path, None).unwrap_err();
    assert!(
        matches!(&err, Error::Io { path: p, .. } if *p == path),
        "{err:?}"
    );
    assert!(
        err.to_string()
            .starts_with(&format!("{}: ", path.display())),
        "{err}"
    );
    assert!(err.source().is_some(), "the I/O error is the source");
}

#[test]
fn malformed_text_dictionary() {
    let dir = TempDir::new("errors-text");
    let path = dir.write("migemo-dict", "あか\t赤\nあお\n");
    let err = Dictionary::open(&path, None).unwrap_err();
    assert!(
        matches!(
            &err,
            Error::Parse { path: Some(p), line: 2, kind: ParseErrorKind::MissingTab } if *p == path
        ),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        format!("{}:2: key has no tab-separated words", path.display())
    );
    assert!(err.source().is_none());

    // From memory, the line number stands alone.
    let err = Dictionary::parse("あお\n").unwrap_err();
    assert_eq!(err.to_string(), "line 1: key has no tab-separated words");
}

#[test]
fn malformed_static_dictionary() {
    let mut sdict = Vec::new();
    Dictionary::parse("あか\t赤\n")
        .unwrap()
        .write_sdict(&mut sdict)
        .unwrap();
    let truncated = &sdict[..sdict.len() - 1];

    let dir = TempDir::new("errors-sdict");
    let path = dir.write("migemo-sdict", truncated);
    let err = Dictionary::open(&path, None).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidSdict { path: Some(p), .. } if *p == path),
        "{err:?}"
    );
    assert_eq!(
        err.to_string(),
        format!(
            "{}: invalid static dictionary: truncated data",
            path.display()
        )
    );

    let err = Dictionary::from_sdict(truncated).unwrap_err();
    assert_eq!(err.to_string(), "invalid static dictionary: truncated data");
}

#[test]
fn malformed_conversion_table() {
    let dir = TempDir::new("errors-table");
    let path = dir.write("roma2hira.dat", "ka\tか\nkya\n");
    let err = ConversionTable::from_file(&path, None).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!("{}:2: key has no value", path.display())
    );

    let err = ConversionTable::parse("a\tx\ta\n").unwrap_err();
    assert_eq!(
        err.to_string(),
        "line 1: remain is not shorter than the key"
    );
}
