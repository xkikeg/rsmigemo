//! Loading dictionary files, text or static, through the public API.

mod common;

use common::TempDir;
use migemo::{Dictionary, DictionaryBuilder};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/migemo-dict");
const SDICT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/migemo-sdict");

fn sorted(dict: &Dictionary, reading: &str) -> Vec<String> {
    let mut words: Vec<String> = dict.lookup(reading).map(str::to_owned).collect();
    words.sort();
    words
}

#[test]
fn open_detects_the_format() {
    let text = Dictionary::open(FIXTURE, None).unwrap();
    let sdict = Dictionary::open(SDICT, None).unwrap();
    for reading in ["あ", "あか", "か", "かん"] {
        assert_eq!(sorted(&text, reading), sorted(&sdict, reading), "{reading}");
    }
    assert_eq!(sorted(&sdict, "あか"), ["朱", "紅", "赤"]);
}

#[test]
fn builder_merges_files_of_both_formats() {
    let dir = TempDir::new("dictionary-merge");
    let extra = dir.write("extra-dict", "あお\t青\nあか\t銅\n");
    let dict = DictionaryBuilder::new()
        .add_from_file(SDICT, None)
        .unwrap()
        .add_from_file(&extra, None)
        .unwrap()
        .build();
    assert_eq!(sorted(&dict, "あお"), ["青"]);
    assert_eq!(sorted(&dict, "あか"), ["朱", "紅", "赤", "銅"]);
    assert_eq!(sorted(&dict, "いぬ"), ["犬"]);
}

#[test]
fn insert_skips_what_cannot_be_stored() {
    let dict = DictionaryBuilder::new()
        .insert("", "空")
        .insert("から", "")
        .insert("ぬる", "a\0b")
        .insert("あか", "赤")
        .build();
    let mut entries = Vec::new();
    dict.for_each_entry(|reading, words| {
        entries.extend(words.map(|word| format!("{reading}:{word}")));
    });
    assert_eq!(entries, ["あか:赤"], "only the valid entry is kept");
}
