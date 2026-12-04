//! The migemo dictionary: reading (yomigana, the kana spelling of a word)
//! → words.

mod sdict;
mod text;

use std::collections::BTreeMap;
use std::path::Path;

use nonmax::NonMaxU32;

use crate::encoding::{self, Encoding};
use crate::error::Result;
// Only for links in the docs.
#[cfg(doc)]
use crate::error::{Error, ParseErrorKind};
use crate::options::{LoadOptions, Strictness};

/// A read-only dictionary mapping readings (such as `けんさく`) to words
/// (such as `検索`), searchable by prefix.
///
/// It is stored as a flat trie with the same layout as cmigemo's static
/// dictionary (sdict). Each node's children are one sorted, contiguous block,
/// and the blocks are laid out depth first, so every subtree's words form one
/// contiguous slice. [`lookup`](Self::lookup) is a binary search per character
/// followed by a scan of one slice.
///
/// Build one from text with [`DictionaryBuilder`], or load either format
/// with [`Dictionary::open`].
//
// Offsets are `u32`, not `usize`, because the sdict format stores them that
// way and it halves the size of `Node`. That limits a dictionary to 4 GiB of
// words; `DictionaryBuilder::build` checks it. The full SKK dictionary is
// about 8 MB.
#[derive(Debug, Clone)]
pub struct Dictionary {
    /// `nodes[0]` is a virtual root with no character.
    nodes: Vec<Node>,
    /// Per node, the byte range in `words` covering its whole subtree.
    /// Indexed like `nodes`, but kept out of `Node`: `Node` holds exactly
    /// what an sdict stores, while spans are derived when building or
    /// loading. It also keeps `Node` at 16 bytes for the binary search over
    /// each child block, which reads only `ch`; a lookup reads one span.
    spans: Vec<Span>,
    /// Each node's own words, in node order: every word ends in NUL, and an
    /// extra NUL (an empty word) ends the node's list. For `あか` → 赤, 紅
    /// followed by `あかい` → 赤い:
    ///
    /// ```text
    /// 赤\0紅\0\0赤い\0\0
    /// └ あか ──┘└あかい┘
    /// ```
    ///
    /// `Node::word_idx` gives only where a list starts, so
    /// [`own_words`](Self::own_words) finds its end by searching for `\0\0`
    /// (an sdict may store an empty list as a single NUL, which it checks
    /// first). [`lookup`](Self::lookup) doesn't need to: it slices a whole
    /// subtree with `spans` and skips the empty words between lists.
    ///
    /// The NULs cost 1 byte a word, where an offset table would cost 4, and
    /// this is byte for byte the sdict word buffer.
    words: String,
}

/// A byte range in [`Dictionary::words`], stored as `u32` like the other
/// offsets.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Span {
    start: u32,
    end: u32,
}

impl Span {
    fn new(start: u32, end: u32) -> Self {
        Span { start, end }
    }

    fn is_empty(self) -> bool {
        self.start == self.end
    }

    /// The range for slicing `words`.
    fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

/// One trie node, exactly as an sdict stores it.
#[derive(Debug, Clone, Copy)]
struct Node {
    ch: char,
    /// Children are `nodes[start..end]`.
    start: u32,
    end: u32,
    /// Offset of this node's own words in `words`, if it has any.
    word_idx: Option<NonMaxU32>,
}

// The same 16 bytes as an sdict node, which keeps the binary search over a
// children block compact; `Option<NonMaxU32>` must not add to it.
const _: () = assert!(size_of::<Node>() == 16);

impl Node {
    /// Indices of the children in `nodes`.
    fn children(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

impl Dictionary {
    /// A dictionary with no entries, which matches nothing. Build a real one
    /// with [`DictionaryBuilder`] or load one with [`open`](Self::open).
    pub fn empty() -> Self {
        DictionaryBuilder::new().build()
    }

    /// Parse a dictionary in migemo-dict text format.
    ///
    /// # Errors
    ///
    /// As for [`DictionaryBuilder::add_from_text`].
    pub fn parse(text: &str) -> Result<Self> {
        let mut builder = DictionaryBuilder::new();
        builder.add_from_text(text)?;
        Ok(builder.build())
    }

    /// Like [`parse`](Self::parse), with the checks of
    /// [`LoadOptions::strict`].
    ///
    /// # Errors
    ///
    /// As for [`DictionaryBuilder::add_from_text_strict`].
    pub fn parse_strict(text: &str) -> Result<Self> {
        let mut builder = DictionaryBuilder::new();
        builder.add_from_text_strict(text)?;
        Ok(builder.build())
    }

    /// Load a dictionary file, either migemo-dict text or a static dictionary
    /// (detected by its `MGS1` header). The encoding in `options` applies to
    /// text files and is detected if unset; static dictionaries record their
    /// own.
    ///
    /// # Errors
    ///
    /// - [`Error::Io`] if the file can't be read, and
    ///   [`Error::UnsupportedCompression`] for a `.zst` file without the
    ///   `zstd` feature.
    /// - For a text dictionary, [`Error::Parse`] at the first line with no
    ///   tab ([`ParseErrorKind::MissingTab`]). When strict, also:
    ///   - [`Error::Decode`] for bytes not valid in the encoding, which
    ///     lenient loading replaces with U+FFFD;
    ///   - [`Error::Parse`] with [`ParseErrorKind::NulCharacter`] for a line
    ///     containing NUL, whose words lenient loading drops.
    /// - For a static dictionary, the errors of
    ///   [`open_sdict`](Self::open_sdict).
    pub fn open(path: impl AsRef<Path>, options: impl Into<LoadOptions>) -> Result<Self> {
        Ok(Self::open_detect(path.as_ref(), options.into())?.0)
    }

    /// Like [`open`](Self::open), also returning the encoding the file was
    /// read in.
    pub(crate) fn open_detect(path: &Path, options: LoadOptions) -> Result<(Self, Encoding)> {
        let (file, encoding) = read_dict_file(path, options)?;
        let dict = match file {
            DictFile::Static(dict) => dict,
            DictFile::Text(text) => {
                let mut builder = DictionaryBuilder::new();
                builder
                    .add_from_text_with(&text, options.strictness)
                    .map_err(|e| e.with_path(path))?;
                builder.build()
            }
        };
        Ok((dict, encoding))
    }

    /// Read a static dictionary (sdict) from memory.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSdict`] for data that is not a well-formed sdict; see
    /// [`open_sdict`](Self::open_sdict).
    pub fn from_sdict(bytes: &[u8]) -> Result<Self> {
        Ok(sdict::read(bytes, Strictness::Lenient)?.0)
    }

    /// Like [`from_sdict`](Self::from_sdict), with the checks of
    /// [`LoadOptions::strict`].
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSdict`] or [`Error::Decode`], as for a strict
    /// [`open_sdict`](Self::open_sdict).
    pub fn from_sdict_strict(bytes: &[u8]) -> Result<Self> {
        Ok(sdict::read(bytes, Strictness::Strict)?.0)
    }

    /// Load a static dictionary (sdict) file, which may be `.zst`
    /// compressed. Unlike [`open`](Self::open), a text dictionary is an
    /// error. Only [`LoadOptions::strict`] applies: an sdict records its own
    /// encoding.
    ///
    /// # Errors
    ///
    /// - [`Error::Io`] if the file can't be read, and
    ///   [`Error::UnsupportedCompression`] for a `.zst` file without the
    ///   `zstd` feature.
    /// - [`Error::InvalidSdict`] if the file is not an sdict (a text
    ///   dictionary included), is truncated, has an unknown charset, or has
    ///   nodes or words out of bounds or shared by several parents.
    ///
    /// When strict, also these, which lenient loading reads or rebuilds:
    /// - [`Error::InvalidSdict`] for a file that neither cmigemo nor this
    ///   crate would write: a character code invalid in its charset,
    ///   unsorted children, word lists out of depth-first order, a node
    ///   unreachable from the root, or bytes outside every word list or
    ///   after the words;
    /// - [`Error::Decode`] for words not valid in the charset, which lenient
    ///   loading replaces with U+FFFD.
    pub fn open_sdict(path: impl AsRef<Path>, options: impl Into<LoadOptions>) -> Result<Self> {
        let path = path.as_ref();
        let bytes = crate::io::read_file(path)?;
        let (dict, _) =
            sdict::read(&bytes, options.into().strictness).map_err(|e| e.with_path(path))?;
        Ok(dict)
    }

    /// Write this dictionary in cmigemo's static dictionary (sdict) format,
    /// with UTF-8 text.
    pub fn write_sdict<W: std::io::Write>(&self, writer: W) -> std::io::Result<()> {
        sdict::write(self, writer)
    }

    /// Whether the dictionary has no entries.
    pub fn is_empty(&self) -> bool {
        self.nodes[0].children().is_empty()
    }

    /// All words whose reading starts with `prefix`, including `prefix`
    /// itself. An empty prefix matches nothing.
    pub fn lookup(&self, prefix: &str) -> Words<'_> {
        if prefix.is_empty() {
            return Words { rest: "" };
        }
        let mut cur = 0;
        for ch in prefix.chars() {
            let node = self.nodes[cur];
            let children = node.children();
            let first = children.start;
            match self.nodes[children].binary_search_by_key(&ch, |n| n.ch) {
                Ok(i) => cur = first + i,
                Err(_) => return Words { rest: "" },
            }
        }
        Words {
            rest: &self.words[self.spans[cur].range()],
        }
    }

    /// Call `f(reading, words)` for every entry, in reading order.
    pub fn for_each_entry(&self, mut f: impl FnMut(&str, Words<'_>)) {
        let mut key = String::new();
        self.visit(0, &mut key, &mut f);
    }

    fn visit(&self, id: usize, key: &mut String, f: &mut impl FnMut(&str, Words<'_>)) {
        let node = self.nodes[id];
        if let Some(word_idx) = node.word_idx {
            f(key, self.own_words(word_idx));
        }
        for child in node.children() {
            key.push(self.nodes[child].ch);
            self.visit(child, key, f);
            key.pop();
        }
    }

    /// The words starting at `word_idx`, up to the empty word that ends them.
    fn own_words(&self, word_idx: NonMaxU32) -> Words<'_> {
        let rest = &self.words[word_idx.get() as usize..];
        if rest.starts_with('\0') {
            // An empty list, as an sdict may store: searching for `\0\0`
            // would run into the next node's words.
            return Words { rest: "" };
        }
        let end = rest.find("\0\0").map_or(rest.len(), |i| i + 1);
        Words { rest: &rest[..end] }
    }
}

/// Iterator over words from a [`Dictionary`].
#[derive(Debug, Clone)]
pub struct Words<'a> {
    /// Words separated (and possibly ended) by NULs, with empty words as
    /// list terminators.
    rest: &'a str,
}

impl<'a> Iterator for Words<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            let (word, rest) = self.rest.split_once('\0').unwrap_or((self.rest, ""));
            self.rest = rest;
            if !word.is_empty() {
                return Some(word);
            }
        }
    }
}

impl std::iter::FusedIterator for Words<'_> {}

/// Accumulates dictionary entries from any number of sources, then builds a
/// [`Dictionary`].
///
/// Words for the same reading from different sources are merged.
#[derive(Debug, Clone, Default)]
pub struct DictionaryBuilder {
    entries: BTreeMap<String, Vec<String>>,
}

impl DictionaryBuilder {
    /// An empty builder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Add `word` under `reading`. Empty readings, empty words and words
    /// containing NUL (which ends a word in the stored format) are ignored.
    pub fn insert(&mut self, reading: &str, word: &str) -> &mut Self {
        if reading.is_empty() || word.is_empty() || word.contains('\0') {
            return self;
        }
        // Not `entry()`: it takes an owned key, which would allocate a
        // `String` for every word even when the reading already exists.
        match self.entries.get_mut(reading) {
            Some(words) => words.push(word.to_owned()),
            None => {
                self.entries
                    .insert(reading.to_owned(), vec![word.to_owned()]);
            }
        }
        self
    }

    /// Add every entry of a migemo-dict text. A word containing NUL is
    /// dropped.
    ///
    /// # Errors
    ///
    /// [`Error::Parse`] at the first line with no tab
    /// ([`ParseErrorKind::MissingTab`]). The entries before it are kept.
    pub fn add_from_text(&mut self, text: &str) -> Result<&mut Self> {
        self.add_from_text_with(text, Strictness::Lenient)
    }

    /// Like [`add_from_text`](Self::add_from_text), with the checks of
    /// [`LoadOptions::strict`].
    ///
    /// # Errors
    ///
    /// Those of [`add_from_text`](Self::add_from_text), and
    /// [`Error::Parse`] with [`ParseErrorKind::NulCharacter`] for a line
    /// containing NUL.
    pub fn add_from_text_strict(&mut self, text: &str) -> Result<&mut Self> {
        self.add_from_text_with(text, Strictness::Strict)
    }

    /// [`add_from_text`](Self::add_from_text), and when strict a line
    /// containing NUL is an error.
    pub(crate) fn add_from_text_with(
        &mut self,
        text: &str,
        strictness: Strictness,
    ) -> Result<&mut Self> {
        text::parse(text, strictness, |reading, word| {
            self.insert(reading, word);
        })?;
        Ok(self)
    }

    /// Add every entry of a dictionary file (text or static). The encoding
    /// of a text file is detected if `options` doesn't set one.
    ///
    /// # Errors
    ///
    /// As for [`Dictionary::open`].
    pub fn add_from_file(
        &mut self,
        path: impl AsRef<Path>,
        options: impl Into<LoadOptions>,
    ) -> Result<&mut Self> {
        self.add_file_detect(path.as_ref(), options.into())?;
        Ok(self)
    }

    /// Like [`add_from_file`](Self::add_from_file), returning the encoding
    /// the file was read in.
    pub(crate) fn add_file_detect(
        &mut self,
        path: &Path,
        options: LoadOptions,
    ) -> Result<Encoding> {
        let (file, encoding) = read_dict_file(path, options)?;
        match file {
            DictFile::Static(dict) => self.add_dictionary(&dict),
            DictFile::Text(text) => self
                .add_from_text_with(&text, options.strictness)
                .map_err(|e| e.with_path(path))?,
        };
        Ok(encoding)
    }

    /// Add every entry of an existing dictionary.
    pub fn add_dictionary(&mut self, dict: &Dictionary) -> &mut Self {
        dict.for_each_entry(|reading, words| {
            for word in words {
                self.insert(reading, word);
            }
        });
        self
    }

    /// Lay the entries out as a flat trie.
    pub fn build(&self) -> Dictionary {
        let entries: Vec<(&str, &[String])> = self
            .entries
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_slice()))
            .collect();
        // Each word and each list ends in a NUL.
        let words_len = entries
            .iter()
            .map(|(_, words)| words.iter().map(|w| w.len() + 1).sum::<usize>() + 1)
            .sum();
        // Offsets into the words must fit in a `NonMaxU32`.
        assert!(words_len < u32::MAX as usize, "dictionary exceeds 4 GiB");
        let mut layout = Layout::new(words_len);
        layout.fill(0, &entries, 0);
        assert!(
            layout.nodes.len() <= u32::MAX as usize,
            "dictionary has too many nodes"
        );
        Dictionary {
            nodes: layout.nodes,
            spans: layout.spans,
            words: layout.words,
        }
    }
}

impl From<&Dictionary> for DictionaryBuilder {
    fn from(dict: &Dictionary) -> Self {
        let mut builder = DictionaryBuilder::new();
        builder.add_dictionary(dict);
        builder
    }
}

/// A dictionary file, read and decoded but not yet parsed.
enum DictFile {
    /// A static dictionary, used with its own layout: loading it through
    /// [`DictionaryBuilder`] would lay it out again for nothing.
    Static(Dictionary),
    /// migemo-dict text.
    Text(String),
}

/// Read a dictionary file, text or static (detected by its `MGS1` header),
/// and the encoding it was read in. The encoding in `options` applies to text
/// files and is detected if unset; static dictionaries record their own.
/// Shared by [`Dictionary::open`] and [`DictionaryBuilder::add_from_file`],
/// which differ only in what they do with the result.
fn read_dict_file(path: &Path, options: LoadOptions) -> Result<(DictFile, Encoding)> {
    let bytes = crate::io::read_file(path)?;
    if sdict::is_sdict(&bytes) {
        let (dict, encoding) =
            sdict::read(&bytes, options.strictness).map_err(|e| e.with_path(path))?;
        return Ok((DictFile::Static(dict), encoding));
    }
    let encoding = encoding::resolve(options.encoding, &bytes);
    let text = encoding
        .decode_owned(bytes, options.strictness)
        .map_err(|e| e.with_path(path))?;
    Ok((DictFile::Text(text), encoding))
}

/// The parts of a [`Dictionary`] while [`DictionaryBuilder::build`] lays the
/// sorted entries out in sdict order.
///
/// The fields are the same as `Dictionary`'s, but a separate type, so that a
/// `Dictionary` is always complete and read-only. While [`fill`](Self::fill)
/// runs, nodes exist whose children and spans are still zero; that state,
/// and the code that mutates it, stays here until `build` moves the fields
/// into a `Dictionary`.
struct Layout {
    nodes: Vec<Node>,
    spans: Vec<Span>,
    words: String,
}

/// A node or word-buffer offset as stored: the sdict format holds them in 32
/// bits.
///
/// # Panics
///
/// Past `u32::MAX`, that is a dictionary of more than 4 GiB of words.
pub(super) fn index(n: usize) -> u32 {
    u32::try_from(n).expect("dictionary too large: offsets must fit in 32 bits")
}

impl Layout {
    /// Just the root, with room for `words_len` bytes of words.
    fn new(words_len: usize) -> Self {
        Layout {
            nodes: vec![Node {
                ch: '\0',
                start: 1,
                end: 1,
                word_idx: None,
            }],
            spans: vec![Span::default()],
            words: String::with_capacity(words_len),
        }
    }

    /// Fill node `id`, whose reading is the first `depth` bytes shared by all
    /// of `group` (sorted), in the sdict layout order: own
    /// words, then the children block, then each child's subtree.
    fn fill(&mut self, id: usize, group: &[(&str, &[String])], depth: usize) {
        let begin = index(self.words.len());
        let rest = match group.first() {
            Some((key, words)) if key.len() == depth => {
                let word_idx = NonMaxU32::new(begin);
                debug_assert!(word_idx.is_some(), "build checks the words' size");
                self.nodes[id].word_idx = word_idx;
                for word in *words {
                    self.words.push_str(word);
                    self.words.push('\0');
                }
                self.words.push('\0');
                &group[1..]
            }
            _ => group,
        };

        // Keys sharing the next char are adjacent, because UTF-8 byte order
        // is code point order.
        let mut children = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            let ch = rest[i].0[depth..]
                .chars()
                .next()
                .expect("longer than depth");
            let j = i + rest[i..]
                .iter()
                .take_while(|(k, _)| k[depth..].starts_with(ch))
                .count();
            children.push((ch, i, j));
            i = j;
        }

        let start = self.nodes.len();
        for &(ch, _, _) in &children {
            self.nodes.push(Node {
                ch,
                start: 0,
                end: 0,
                word_idx: None,
            });
            self.spans.push(Span::default());
        }
        self.nodes[id].start = index(start);
        self.nodes[id].end = index(self.nodes.len());
        for (k, &(ch, i, j)) in children.iter().enumerate() {
            self.fill(start + k, &rest[i..j], depth + ch.len_utf8());
        }
        self.spans[id] = Span::new(begin, index(self.words.len()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Dictionary {
        Dictionary::parse(concat!(
            "あか\t赤\t紅\t朱\n",
            "あけ\t明\n",
            "あき\t秋\n",
            "あく\t悪\n",
            "あかい\t赤い\n",
            "いか\t烏賊\n",
        ))
        .unwrap()
    }

    fn sorted(words: Words<'_>) -> Vec<&str> {
        let mut v: Vec<_> = words.collect();
        v.sort();
        v
    }

    #[test]
    fn lookup_prefix() {
        let d = sample();
        assert_eq!(sorted(d.lookup("あか")), ["朱", "紅", "赤", "赤い"]);
        assert_eq!(sorted(d.lookup("あ")).len(), 7);
        assert_eq!(sorted(d.lookup("あかい")), ["赤い"]);
        assert!(d.lookup("あかいろ").next().is_none());
        assert!(d.lookup("").next().is_none());
        assert!(d.lookup("う").next().is_none());
    }

    #[test]
    fn merge_and_entries() {
        let mut b = DictionaryBuilder::from(&sample());
        b.add_from_text("あか\t垢\n").unwrap();
        let d = b.build();
        assert_eq!(sorted(d.lookup("あか")), ["垢", "朱", "紅", "赤", "赤い"]);
        let mut keys = Vec::new();
        d.for_each_entry(|k, _| keys.push(k.to_owned()));
        assert_eq!(keys, ["あか", "あかい", "あき", "あく", "あけ", "いか"]);
    }

    #[test]
    fn empty_word_list_stays_empty() {
        // An sdict may give a node an empty list; its words must not run
        // into the next node's.
        let d = Dictionary {
            nodes: vec![
                Node {
                    ch: '\0',
                    start: 1,
                    end: 3,
                    word_idx: None,
                },
                Node {
                    ch: 'a',
                    start: 3,
                    end: 3,
                    word_idx: Some(NonMaxU32::ZERO),
                },
                Node {
                    ch: 'b',
                    start: 3,
                    end: 3,
                    word_idx: Some(NonMaxU32::ONE),
                },
            ],
            spans: vec![Span::new(0, 6), Span::new(0, 1), Span::new(1, 6)],
            words: "\0foo\0\0".to_owned(),
        };
        assert!(d.own_words(NonMaxU32::ZERO).next().is_none());
        assert_eq!(d.lookup("b").collect::<Vec<_>>(), ["foo"]);
    }

    #[test]
    fn empty() {
        let d = Dictionary::empty();
        assert!(d.is_empty());
        assert!(d.lookup("a").next().is_none());
    }
}
