//! How files are loaded.

use crate::encoding::Encoding;

/// How to read dictionary and conversion-table files.
///
/// Functions that take `impl Into<LoadOptions>` also take an [`Encoding`]
/// or an `Option<Encoding>` (`None`: detect it), which mean lenient loading.
///
/// ```no_run
/// use migemo::{Dictionary, Encoding, LoadOptions};
///
/// let detected = Dictionary::open("migemo-dict", None)?;
/// let utf8 = Dictionary::open("migemo-dict", Encoding::Utf8)?;
/// let strict = Dictionary::open("migemo-dict", LoadOptions::new().strict(true))?;
/// # Ok::<(), migemo::Error>(())
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LoadOptions {
    // Private, so that a third strictness level, should one be needed, can
    // be added without breaking anyone. There are no getters: nothing outside
    // the crate has needed to read the options back.
    pub(crate) encoding: Option<Encoding>,
    pub(crate) strictness: Strictness,
}

impl LoadOptions {
    /// Lenient loading, detecting the encoding.
    pub fn new() -> Self {
        Self::default()
    }

    /// The encoding of text dictionaries and conversion tables. Without one
    /// (the default), each function detects it from the file it reads.
    /// Static dictionaries record their own.
    ///
    /// [`MigemoBuilder`](crate::MigemoBuilder) differs: unless given an
    /// encoding, it detects one from its first dictionary file and reads every
    /// later file, conversion tables included, in that encoding.
    pub fn encoding(mut self, encoding: Encoding) -> Self {
        self.encoding = Some(encoding);
        self
    }

    /// Reject input that lenient loading would repair. Defaults to `false`,
    /// which accepts whatever cmigemo accepts. Each function that takes
    /// `LoadOptions` lists under **Errors** what strict loading rejects.
    pub fn strict(mut self, strict: bool) -> Self {
        self.strictness = Strictness::from_flag(strict);
        self
    }
}

/// How to treat input that cmigemo accepts but that is malformed. Internal
/// for now: the public API takes a `bool` (`strict(true)`), and this keeps
/// bare `true`/`false` out of the loaders' arguments.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) enum Strictness {
    /// Accept what cmigemo accepts, repairing it where needed.
    #[default]
    Lenient,
    /// Reject input that lenient loading would repair.
    Strict,
}

impl Strictness {
    pub(crate) fn from_flag(strict: bool) -> Self {
        if strict {
            Strictness::Strict
        } else {
            Strictness::Lenient
        }
    }

    pub(crate) fn is_strict(self) -> bool {
        self == Strictness::Strict
    }
}

impl From<Encoding> for LoadOptions {
    fn from(encoding: Encoding) -> Self {
        LoadOptions::new().encoding(encoding)
    }
}

impl From<Option<Encoding>> for LoadOptions {
    fn from(encoding: Option<Encoding>) -> Self {
        LoadOptions {
            encoding,
            ..LoadOptions::new()
        }
    }
}
