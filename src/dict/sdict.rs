//! The static dictionary (sdict) binary format, shared with cmigemo.
//!
//! ```text
//! header  16 B : "MGS1" | u32 node_count | u32 word_buf_size | u8 encoding | 3 B padding
//! nodes   16 B × node_count : u32 code | u32 start | u32 end | u32 word_idx
//! words   word_buf_size B   : per node with words: word\0 … word\0 \0
//! ```
//!
//! Integers are little-endian. cmigemo writes native-endian, which is
//! little-endian on every platform it ships on. Node 0 is the root, node `i`'s
//! children are `start..end`, and `0xFFFFFFFF` marks "no words". The encoding
//! byte is 0 (none: raw bytes), 1 (CP932), 2 (EUC-JP) or 3 (UTF-8).

use std::io;

use nonmax::NonMaxU32;

use super::{Dictionary, DictionaryBuilder, Node, Span, index};
use crate::encoding::Encoding;
use crate::error::{Error, Result};
use crate::options::Strictness;

const MAGIC: &[u8; 4] = b"MGS1";
const HEADER_LEN: usize = 16;
const NODE_LEN: usize = 16;
const ENCODING_UTF8: u8 = 3;
/// The stored `word_idx` of a node with no words.
const NO_WORDS: u32 = u32::MAX;

pub(super) fn is_sdict(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

fn invalid(reason: &'static str) -> Error {
    Error::InvalidSdict { path: None, reason }
}

/// A node as stored.
#[derive(Debug, Clone, Copy)]
struct RawNode {
    /// The character: a Unicode scalar, or a legacy code (see
    /// [`Encoding::decode_code`]).
    code: u32,
    start: u32,
    end: u32,
    /// Offset of the node's words in the word buffer, if it has any.
    word_idx: Option<NonMaxU32>,
}

impl RawNode {
    /// Indices of the children, as [`Node::children`].
    fn children(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// Read an sdict, with the extra checks of `LoadOptions::strict` when strict.
///
/// A file laid out the way cmigemo and this crate write it, with UTF-8
/// words, is searched as is ([`RawFile::direct`]). Anything else is read
/// entry by entry and laid out afresh ([`RawFile::rebuild`]): leniently that
/// repairs the file, while strictly the only reason allowed is a legacy
/// encoding, which is valid cmigemo output.
pub(super) fn read(bytes: &[u8], strictness: Strictness) -> Result<(Dictionary, Encoding)> {
    let file = RawFile::parse(bytes)?;
    let encoding = file.encoding;
    let dict = match strictness {
        Strictness::Strict => file.read_strict()?,
        Strictness::Lenient => file.read_lenient()?,
    };
    Ok((dict, encoding))
}

/// An sdict checked to be safe to walk: every offset is in bounds, children
/// come after their parent and no node has two parents. Both modes require
/// this; anything less could panic or make a traversal loop or explode.
struct RawFile<'a> {
    encoding: Encoding,
    raw: Vec<RawNode>,
    /// The word buffer.
    buf: &'a [u8],
    /// Where `buf` starts in the file, so errors can give file offsets.
    buf_offset: usize,
    /// Whether the file has bytes after `buf`.
    trailing: bool,
    /// Whether every node is reachable from the root.
    all_reachable: bool,
}

impl<'a> RawFile<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(invalid("truncated header"));
        }
        if !is_sdict(bytes) {
            return Err(invalid("missing MGS1 signature"));
        }
        let u32_at = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let node_count = u32_at(4) as usize;
        let word_len = u32_at(8) as usize;
        let encoding = Encoding::from_sdict_id(bytes[12]).ok_or(invalid("unknown encoding"))?;
        if node_count == 0 {
            return Err(invalid("no root node"));
        }
        let nodes_end = node_count
            .checked_mul(NODE_LEN)
            .and_then(|n| n.checked_add(HEADER_LEN))
            .ok_or(invalid("truncated data"))?;
        let total = nodes_end
            .checked_add(word_len)
            .ok_or(invalid("truncated data"))?;
        if bytes.len() < total {
            return Err(invalid("truncated data"));
        }

        let raw: Vec<RawNode> = (0..node_count)
            .map(|i| {
                let off = HEADER_LEN + i * NODE_LEN;
                RawNode {
                    code: u32_at(off),
                    start: u32_at(off + 4),
                    end: u32_at(off + 8),
                    // `NO_WORDS` is `u32::MAX`, so `NonMaxU32::new` turns it
                    // into `None`.
                    word_idx: NonMaxU32::new(u32_at(off + 12)),
                }
            })
            .collect();

        // Children always come after their parent, which rules out cycles,
        // and no node has two parents, which rules out exponential
        // traversals.
        let mut has_parent = vec![false; node_count];
        for (
            i,
            &RawNode {
                start,
                end,
                word_idx,
                ..
            },
        ) in raw.iter().enumerate()
        {
            let (start, end) = (start as usize, end as usize);
            if start > end || end > node_count || (start < end && start <= i) {
                return Err(invalid("child range out of bounds"));
            }
            if let Some(w) = word_idx
                && w.get() as usize >= word_len
            {
                return Err(invalid("word offset out of bounds"));
            }
            for parent in &mut has_parent[start..end] {
                if std::mem::replace(parent, true) {
                    return Err(invalid("node shared by several parents"));
                }
            }
        }

        Ok(RawFile {
            encoding,
            raw,
            buf: &bytes[nodes_end..total],
            buf_offset: nodes_end,
            trailing: bytes.len() > total,
            // A parent has a smaller index than its children, so following
            // parents from any node that has one ends at the root.
            all_reachable: has_parent.iter().skip(1).all(|&p| p),
        })
    }

    /// Strictly: the file must be laid out as a writer lays it out. Words
    /// are converted only from a legacy encoding, which is valid cmigemo
    /// output.
    fn read_strict(self) -> Result<Dictionary> {
        let words = match self.encoding {
            Encoding::Utf8 => Some(
                std::str::from_utf8(self.buf).map_err(|e| self.decode_error(e.valid_up_to()))?,
            ),
            Encoding::Cp932 | Encoding::EucJp => None,
        };
        let spans = self.subtree_spans(words)?;
        self.check_canonical(&spans)?;
        match words {
            Some(words) => Ok(self.direct(words, spans)),
            // Rebuilding only converts the words, decoding each strictly.
            None => self.rebuild(Strictness::Strict),
        }
    }

    /// Leniently: search the file in place if it can be, and otherwise
    /// repair it by laying it out afresh.
    fn read_lenient(self) -> Result<Dictionary> {
        if let Some(words) = self.utf8_words()
            && let Ok(spans) = self.subtree_spans(Some(words))
        {
            return Ok(self.direct(words, spans));
        }
        self.rebuild(Strictness::Lenient)
    }

    /// For strict loading, beyond a searchable layout: reject what neither
    /// cmigemo nor this crate would write, which lenient loading reads
    /// anyway.
    fn check_canonical(&self, spans: &[Span]) -> Result<()> {
        // Ignored leniently.
        if self.trailing {
            return Err(invalid("trailing data after the words"));
        }
        // Kept by `direct`, dropped by `rebuild`.
        if !self.all_reachable {
            return Err(invalid("node not reachable from the root"));
        }
        // Every byte must belong to a word list, or lenient loading skips
        // it. Each list then starts at 0 or right after a NUL, which is never
        // part of a multi-byte character in any supported encoding, so once
        // the words decode, no list starts inside a character.
        if spans[0].range() != (0..self.buf.len()) {
            return Err(invalid("bytes outside every word list"));
        }
        Ok(())
    }

    /// The words, if they are valid UTF-8 and can be searched in place.
    fn utf8_words(&self) -> Option<&'a str> {
        match self.encoding {
            Encoding::Utf8 => std::str::from_utf8(self.buf).ok(),
            Encoding::Cp932 | Encoding::EucJp => None,
        }
    }

    /// An [`Error::Decode`] at `offset` in `buf`.
    fn decode_error(&self, offset: usize) -> Error {
        Error::Decode {
            path: None,
            offset: self.buf_offset + offset,
        }
    }

    /// Each subtree's words as one contiguous range of `buf` (own words, then
    /// each child's range in order), which is what [`Dictionary`] searches. The
    /// error if the file is not laid out that way, as cmigemo's writer and ours
    /// always lay it out. For UTF-8, `words` is `buf` as text.
    fn subtree_spans(&self, words: Option<&str>) -> Result<Vec<Span>> {
        let (raw, buf, encoding) = (self.raw.as_slice(), self.buf, self.encoding);
        if raw[1..]
            .iter()
            .any(|n| encoding.decode_code(n.code).is_none())
        {
            return Err(invalid("invalid character code"));
        }
        let sorted = raw
            .iter()
            .all(|n| raw[n.children()].windows(2).all(|w| w[0].code < w[1].code));
        if !sorted {
            return Err(invalid("children not sorted"));
        }
        let not_depth_first = "word lists not in depth-first order";
        // Children have larger indices, so go backwards.
        let mut spans = vec![Span::default(); raw.len()];
        for i in (0..raw.len()).rev() {
            let node = raw[i];
            let mut span: Option<Span> = None;
            let mut extend = |next: Span| {
                if next.is_empty() {
                    return Ok(());
                }
                span = match span {
                    None => Some(next),
                    Some(s) if s.end == next.start => Some(Span::new(s.start, next.end)),
                    Some(_) => return Err(invalid(not_depth_first)),
                };
                Ok(())
            };
            if let Some(word_idx) = node.word_idx {
                let w = word_idx.get() as usize;
                if let Some(words) = words
                    && !words.is_char_boundary(w)
                {
                    return Err(invalid("word offset inside a character"));
                }
                let own_end = if buf[w] == 0 {
                    w + 1
                } else {
                    let end = buf[w..].windows(2).position(|p| p == [0, 0]);
                    w + end.ok_or(invalid("word list not terminated"))? + 2
                };
                extend(Span::new(index(w), index(own_end)))?;
            }
            for child in node.children() {
                extend(spans[child])?;
            }
            spans[i] = span.unwrap_or_default();
        }
        Ok(spans)
    }

    /// Search the file's layout as is: UTF-8 `words`, laid out as `spans` says.
    fn direct(self, words: &str, spans: Vec<Span>) -> Dictionary {
        let nodes = self
            .raw
            .into_iter()
            .enumerate()
            .map(|(i, n)| Node {
                // Checked by `subtree_spans`.
                ch: if i == 0 {
                    '\0'
                } else {
                    char::from_u32(n.code).unwrap_or('\u{FFFD}')
                },
                start: n.start,
                end: n.end,
                word_idx: n.word_idx,
            })
            .collect();
        Dictionary {
            nodes,
            spans,
            words: words.to_owned(),
        }
    }

    /// Read every entry and lay the dictionary out afresh. Used for legacy
    /// encodings and for files whose layout is not contiguous.
    fn rebuild(self, strictness: Strictness) -> Result<Dictionary> {
        let (raw, buf, encoding) = (self.raw.as_slice(), self.buf, self.encoding);
        let mut builder = DictionaryBuilder::new();
        let mut visited = vec![false; raw.len()];
        // One reading shared by the whole walk: each entry holds a node and the
        // length of its parent's reading, which the stack order makes current
        // again by the time the node is popped.
        let mut reading = String::new();
        let mut stack = vec![(0usize, 0usize)];
        while let Some((i, parent_len)) = stack.pop() {
            if std::mem::replace(&mut visited[i], true) {
                return Err(invalid("node shared by several parents"));
            }
            let node = raw[i];
            reading.truncate(parent_len);
            if i != 0 {
                reading.push(encoding.decode_code(node.code).unwrap_or('\u{FFFD}'));
            }
            if let Some(word_idx) = node.word_idx {
                let mut at = word_idx.get() as usize;
                let list = buf[at..].split(|&b| b == 0).take_while(|w| !w.is_empty());
                for word in list {
                    let word_text =
                        encoding
                            .decode_with(word, strictness)
                            .map_err(|e| match e {
                                Error::Decode { offset, .. } => self.decode_error(at + offset),
                                e => e,
                            })?;
                    builder.insert(&reading, &word_text);
                    at += word.len() + 1;
                }
            }
            for child in node.children().rev() {
                stack.push((child, reading.len()));
            }
        }
        Ok(builder.build())
    }
}

/// Write `dict` to `writer` and flush it. The words go out as they are, so
/// no second copy of the dictionary is made.
pub(super) fn write<W: io::Write>(dict: &Dictionary, mut writer: W) -> io::Result<()> {
    let mut header = [0u8; HEADER_LEN];
    header[..4].copy_from_slice(MAGIC);
    header[4..8].copy_from_slice(&index(dict.nodes.len()).to_le_bytes());
    header[8..12].copy_from_slice(&index(dict.words.len()).to_le_bytes());
    header[12] = ENCODING_UTF8;
    writer.write_all(&header)?;
    // Nodes in chunks, so an unbuffered writer is not called per node.
    let mut chunk = Vec::with_capacity(256 * NODE_LEN);
    for nodes in dict.nodes.chunks(256) {
        chunk.clear();
        for node in nodes {
            let word_idx = node.word_idx.map_or(NO_WORDS, u32::from);
            for v in [node.ch as u32, node.start, node.end, word_idx] {
                chunk.extend_from_slice(&v.to_le_bytes());
            }
        }
        writer.write_all(&chunk)?;
    }
    writer.write_all(dict.words.as_bytes())?;
    // A `BufWriter` passed by value would otherwise drop its tail's error.
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Dictionary {
        Dictionary::parse("あか\t赤\t紅\nあき\t秋\nあかい\t赤い\nいか\t烏賊\n").unwrap()
    }

    fn sorted(d: &Dictionary, prefix: &str) -> Vec<String> {
        let mut v: Vec<String> = d.lookup(prefix).map(str::to_owned).collect();
        v.sort();
        v
    }

    #[test]
    fn round_trip() {
        let d = sample();
        let mut bytes = Vec::new();
        d.write_sdict(&mut bytes).unwrap();
        let (back, enc) = read(&bytes, Strictness::Lenient).unwrap();
        assert_eq!(enc, Encoding::Utf8);
        let mut again = Vec::new();
        back.write_sdict(&mut again).unwrap();
        assert_eq!(bytes, again);
        for p in ["あ", "あか", "い", "う"] {
            assert_eq!(sorted(&d, p), sorted(&back, p));
        }
    }

    #[test]
    fn rejects_malformed() {
        let mut bytes = Vec::new();
        sample().write_sdict(&mut bytes).unwrap();
        let reason = |bytes: &[u8]| match read(bytes, Strictness::Lenient) {
            Err(Error::InvalidSdict { reason, .. }) => reason,
            other => panic!("{other:?}"),
        };
        assert_eq!(reason(&bytes[..HEADER_LEN - 1]), "truncated header");
        assert_eq!(reason(&bytes[..20]), "truncated data");
        assert_eq!(reason(b"XXXX............"), "missing MGS1 signature");

        let mut bad = bytes.clone();
        bad[HEADER_LEN + 4..HEADER_LEN + 8].copy_from_slice(&0u32.to_le_bytes()); // root.start = 0
        assert_eq!(reason(&bad), "child range out of bounds");

        let no_nodes = sdict_bytes(&[], b"", ENCODING_UTF8);
        assert_eq!(reason(&no_nodes), "no root node");

        // The word offset points past the 3-byte word buffer.
        let raw = [node('\0', 1, 2, None), node('a', 2, 2, Some(3))];
        let past_end = sdict_bytes(&raw, b"x\0\0", ENCODING_UTF8);
        assert_eq!(reason(&past_end), "word offset out of bounds");
    }

    /// Serialize raw nodes and a word buffer as an sdict.
    fn sdict_bytes(raw: &[RawNode], words: &[u8], encoding: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&index(raw.len()).to_le_bytes());
        bytes.extend_from_slice(&index(words.len()).to_le_bytes());
        bytes.extend_from_slice(&[encoding, 0, 0, 0]);
        for n in raw {
            let word_idx = n.word_idx.map_or(NO_WORDS, u32::from);
            for v in [n.code, n.start, n.end, word_idx] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        bytes.extend_from_slice(words);
        bytes
    }

    fn node(code: char, start: u32, end: u32, word_idx: Option<u32>) -> RawNode {
        RawNode {
            code: u32::from(code),
            start,
            end,
            word_idx: word_idx.map(|w| NonMaxU32::new(w).unwrap()),
        }
    }

    #[test]
    fn rejects_shared_nodes() {
        // あ and い both claim か as their child.
        let raw = [
            node('\0', 1, 3, None),
            node('あ', 3, 4, None),
            node('い', 3, 4, None),
            node('か', 4, 4, Some(0)),
        ];
        let err = read(
            &sdict_bytes(&raw, b"x\0\0", ENCODING_UTF8),
            Strictness::Lenient,
        )
        .unwrap_err();
        assert!(err.to_string().contains("shared"), "{err}");
    }

    #[test]
    fn rejects_unknown_encoding() {
        let raw = [node('\0', 1, 1, None)];
        let err = read(&sdict_bytes(&raw, b"", 4), Strictness::Lenient).unwrap_err();
        assert!(err.to_string().contains("encoding"), "{err}");
    }

    #[test]
    fn word_offset_inside_a_character_is_rebuilt() {
        // `word_idx` 1 points into the middle of あ. Searching the buffer
        // directly would panic when slicing, so it is rebuilt instead.
        let raw = [node('\0', 1, 2, None), node('a', 2, 2, Some(1))];
        let (d, _) = read(
            &sdict_bytes(&raw, "あ\0\0".as_bytes(), ENCODING_UTF8),
            Strictness::Lenient,
        )
        .unwrap();
        assert!(d.lookup("a").all(|w| !w.is_empty()));
    }

    #[test]
    fn strict_accepts_canonical_files() {
        let golden: &[u8] = include_bytes!("../../tests/data/migemo-sdict");
        read(golden, Strictness::Strict).unwrap();
        let mut bytes = Vec::new();
        sample().write_sdict(&mut bytes).unwrap();
        read(&bytes, Strictness::Strict).unwrap();
    }

    #[test]
    fn strict_rejects_what_lenient_repairs() {
        // Each file loads leniently but fails strictly.
        let cases: [(&str, Vec<RawNode>, &[u8]); 10] = [
            (
                "children not sorted",
                vec![
                    node('\0', 1, 3, None),
                    node('い', 3, 3, Some(0)),
                    node('あ', 3, 3, Some(2)),
                ],
                b"x\0\0y\0\0",
            ),
            (
                "depth-first",
                vec![
                    node('\0', 1, 3, None),
                    node('あ', 3, 3, Some(3)),
                    node('い', 3, 3, Some(0)),
                ],
                b"y\0\0x\0\0",
            ),
            (
                "reachable",
                vec![
                    node('\0', 1, 2, None),
                    node('あ', 3, 3, Some(0)),
                    node('い', 3, 3, None),
                ],
                b"x\0\0",
            ),
            (
                "character code",
                vec![
                    node('\0', 1, 2, None),
                    RawNode {
                        code: 0xD800,
                        start: 2,
                        end: 2,
                        word_idx: Some(NonMaxU32::ZERO),
                    },
                ],
                b"x\0\0",
            ),
            (
                "inside a character",
                vec![node('\0', 1, 2, None), node('a', 2, 2, Some(1))],
                "あ\0\0".as_bytes(),
            ),
            (
                "not terminated",
                vec![node('\0', 1, 2, None), node('a', 2, 2, Some(0))],
                b"x",
            ),
            (
                "malformed text at byte",
                vec![node('\0', 1, 2, None), node('あ', 2, 2, Some(0))],
                b"\xFF\0\0",
            ),
            (
                "outside every word list",
                vec![node('\0', 1, 2, None), node('a', 2, 2, Some(2))],
                b"XXx\0\0",
            ),
            (
                "outside every word list",
                vec![node('\0', 1, 2, None), node('a', 2, 2, Some(0))],
                b"x\0\0XX",
            ),
            (
                "outside every word list",
                vec![node('\0', 1, 1, None)],
                b"x",
            ),
        ];
        for (want, raw, words) in cases {
            let bytes = sdict_bytes(&raw, words, ENCODING_UTF8);
            assert!(read(&bytes, Strictness::Lenient).is_ok(), "{want}: lenient");
            let err = read(&bytes, Strictness::Strict).unwrap_err();
            assert!(err.to_string().contains(want), "{want}: {err}");
        }
        // The offset of malformed text counts from the start of the file.
        let raw = [node('\0', 1, 2, None), node('あ', 2, 2, Some(0))];
        let bytes = sdict_bytes(&raw, b"a\xFF\0\0", ENCODING_UTF8);
        match read(&bytes, Strictness::Strict) {
            Err(Error::Decode { offset, .. }) => assert_eq!(offset, HEADER_LEN + 2 * NODE_LEN + 1),
            other => panic!("{other:?}"),
        }
        // Legacy encodings are checked too: 0x82 starts a CP932 character
        // that the NUL cuts short. The node is あ, 0x82A0 in CP932.
        let cp932 = [
            node('\0', 1, 2, None),
            RawNode {
                code: 0x82A0,
                ..node('\0', 2, 2, Some(0))
            },
        ];
        let bytes = sdict_bytes(&cp932, b"\x82\0\0", 1);
        assert!(read(&bytes, Strictness::Lenient).is_ok());
        let err = read(&bytes, Strictness::Strict).unwrap_err();
        assert!(err.to_string().contains("malformed text at byte"), "{err}");
        // A legacy word list that starts inside a character: the buffer
        // decodes as a whole, but the list on its own would not. The node is
        // あ, and so is the word.
        for (code, id, words) in [(0x82A0, 1, b"\x82\xA0\0\0"), (0xA4A2, 2, b"\xA4\xA2\0\0")] {
            let raw = [
                node('\0', 1, 2, None),
                RawNode {
                    code,
                    ..node('\0', 2, 2, Some(1))
                },
            ];
            let bytes = sdict_bytes(&raw, words, id);
            assert!(read(&bytes, Strictness::Lenient).is_ok(), "{id}");
            let err = read(&bytes, Strictness::Strict).unwrap_err();
            assert!(
                err.to_string().contains("outside every word list"),
                "{id}: {err}"
            );
        }
        // Bytes after the words are ignored, except in strict mode.
        let mut bytes = sdict_bytes(&raw, b"x\0\0", ENCODING_UTF8);
        bytes.push(0);
        assert!(read(&bytes, Strictness::Lenient).is_ok());
        let err = read(&bytes, Strictness::Strict).unwrap_err();
        assert!(err.to_string().contains("trailing"), "{err}");
    }

    #[test]
    fn legacy_encoding_is_converted() {
        // Re-encode a UTF-8 sdict in each legacy encoding, the way cmigemo
        // would write it.
        for (legacy, id, encoding) in [
            (encoding_rs::SHIFT_JIS, 1, Encoding::Cp932),
            (encoding_rs::EUC_JP, 2, Encoding::EucJp),
        ] {
            legacy_round_trip(legacy, id, encoding);
        }
    }

    fn legacy_round_trip(legacy: &'static encoding_rs::Encoding, id: u8, encoding: Encoding) {
        let d = sample();
        let mut raw: Vec<RawNode> = d
            .nodes
            .iter()
            .map(|n| RawNode {
                code: 0,
                start: n.start,
                end: n.end,
                word_idx: None,
            })
            .collect();
        let mut words = Vec::new();
        for (i, n) in d.nodes.iter().enumerate() {
            if i > 0 {
                let ch = n.ch.to_string();
                let (b, _, _) = legacy.encode(&ch);
                raw[i].code = b.iter().fold(0, |acc, &x| acc << 8 | u32::from(x));
            }
            if let Some(word_idx) = n.word_idx {
                raw[i].word_idx = NonMaxU32::new(index(words.len()));
                for w in d.own_words(word_idx) {
                    words.extend_from_slice(&legacy.encode(w).0);
                    words.push(0);
                }
                words.push(0);
            }
        }
        let (back, enc) = read(&sdict_bytes(&raw, &words, id), Strictness::Lenient).unwrap();
        assert_eq!(enc, encoding);
        for p in ["あ", "あか", "い"] {
            assert_eq!(sorted(&d, p), sorted(&back, p), "{encoding:?}");
        }
    }

    /// `tests/data/migemo-sdict` was written by cmigemo 1.8.0 from
    /// `tests/data/migemo-dict` (`cmigemo -d migemo-dict --save migemo-sdict`).
    /// Matching it byte for byte pins the on-disk layout, byte order
    /// included, on every host.
    #[test]
    fn matches_cmigemo_output() {
        let golden: &[u8] = include_bytes!("../../tests/data/migemo-sdict");
        let text = include_str!("../../tests/data/migemo-dict");
        let mut written = Vec::new();
        Dictionary::parse(text)
            .unwrap()
            .write_sdict(&mut written)
            .unwrap();
        assert_eq!(written, golden);
        let (back, enc) = read(golden, Strictness::Lenient).unwrap();
        assert_eq!(enc, Encoding::Utf8);
        assert_eq!(sorted(&back, "あ"), ["悪", "明", "朱", "秋", "紅", "赤"]);
        assert_eq!(sorted(&back, "あか"), ["朱", "紅", "赤"]);
        assert_eq!(sorted(&back, "い"), ["犬"]);
        assert_eq!(sorted(&back, "か"), ["感じ", "柿", "漢字", "牡蠣"]);
        assert_eq!(sorted(&back, "かん"), ["感じ", "漢字"]);
    }
}
