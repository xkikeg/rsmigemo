//! migemo-dict text format.
//!
//! ```text
//! ; comment (only at the start of a line)
//! あか<TAB>赤<TAB>紅<TAB>朱
//! ```
//!
//! The reading is everything up to the first tab, and words are separated by
//! tabs. ASCII whitespace at both ends of the reading and of each word is
//! dropped, and empty words are skipped. A reading with no words is ignored.
//!
//! cmigemo drops only the leading whitespace: it skips whitespace before each
//! field and then reads up to the next tab, so a word written `烏賊 ` keeps
//! its space and matches only before a space. The standard dictionary has no trailing whitespace.

use crate::ctype::is_space;
use crate::error::{Error, ParseErrorKind, Result};
use crate::options::Strictness;

/// Parse `text`, calling `add` for each reading and word. When strict, a
/// line containing NUL is an error.
pub(super) fn parse(
    text: &str,
    strictness: Strictness,
    mut add: impl FnMut(&str, &str),
) -> Result<()> {
    for (i, line) in text.lines().enumerate() {
        if line.starts_with(';') {
            continue;
        }
        if strictness.is_strict() && line.contains('\0') {
            return Err(Error::parse(i + 1, ParseErrorKind::NulCharacter));
        }
        let line = line.trim_start_matches(is_space);
        if line.is_empty() {
            continue;
        }
        let Some((reading, words)) = line.split_once('\t') else {
            return Err(Error::parse(i + 1, ParseErrorKind::MissingTab));
        };
        let reading = reading.trim_end_matches(is_space);
        for word in words.split('\t') {
            let word = word.trim_matches(is_space);
            if !word.is_empty() {
                add(reading, word);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(text: &str) -> Result<Vec<(String, String)>> {
        let mut v = Vec::new();
        parse(text, Strictness::Lenient, |k, w| {
            v.push((k.to_owned(), w.to_owned()))
        })?;
        Ok(v)
    }

    #[test]
    fn format() {
        let got = entries(concat!(
            ";comment\n",
            "\n",
            "  \t\n",
            "あか\t赤\t\t 紅\r\n",
            "  いか \t烏賊 \t 蛸\u{3000}\n",
            "うに\t\n",
        ))
        .unwrap();
        let want = [
            ("あか", "赤"),
            ("あか", "紅"),
            ("いか", "烏賊"),
            ("いか", "蛸\u{3000}"),
        ];
        assert_eq!(got, want.map(|(k, w)| (k.to_owned(), w.to_owned())));
    }

    #[test]
    fn missing_tab() {
        let err = entries("あか\t赤\nいか 烏賊\n").unwrap_err();
        assert!(
            matches!(
                err,
                Error::Parse {
                    line: 2,
                    kind: ParseErrorKind::MissingTab,
                    ..
                }
            ),
            "{err:?}"
        );
    }

    #[test]
    fn nul_is_an_error_only_when_strict() {
        let text = "あか\t赤\nいか\t烏\0賊\t蛸\n";
        // Lenient: parsed as is; `DictionaryBuilder::insert` drops the word.
        assert_eq!(entries(text).unwrap().len(), 3);
        let err = parse(text, Strictness::Strict, |_, _| {}).unwrap_err();
        assert!(
            matches!(
                err,
                Error::Parse {
                    line: 2,
                    kind: ParseErrorKind::NulCharacter,
                    ..
                }
            ),
            "{err:?}"
        );
    }
}
