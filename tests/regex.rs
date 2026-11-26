// Queries go through the built-in tables.
#![cfg(all(feature = "regex", feature = "embedded-tables"))]

use migemo::{Dictionary, Migemo};

#[test]
fn rust_regex_syntax_always_compiles() {
    // Words full of metacharacters, under readings reachable from "a".
    let mut text = String::new();
    for (i, c) in (b'!'..=b'~').filter(u8::is_ascii_punctuation).enumerate() {
        let c = c as char;
        text += &format!("あ{i}\t{c}\tx{c}y\t[{c}]\t{c}{c}\n");
    }
    let migemo = Migemo::builder()
        .dictionary(Dictionary::parse(&text).unwrap())
        .build();
    for q in [
        "a", "A", "aA", "a+b?c.d", "[x]", "(", r"\", "^$", "a|b", "#", "-", "&&", "~~",
    ] {
        let re = migemo.regex(q);
        assert!(re.is_match(q), "{q:?} → {re}");
    }
}

#[test]
fn matches_japanese_text() {
    let dict = Dictionary::parse("けんさく\t検索\n").unwrap();
    let migemo = Migemo::builder().dictionary(dict).build();
    let re = migemo.regex("kensaku");
    for text in [
        "全文検索",
        "けんさくする",
        "ケンサク",
        "ｹﾝｻｸ",
        "kensaku",
        "ｋｅｎｓａｋｕ",
    ] {
        assert!(re.is_match(text), "{text}");
    }
    assert!(!re.is_match("検査"));
}
