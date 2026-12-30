//! Line-ending detection and representation.

/// Line terminator style used when inserting new lines into a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LineEnding {
    /// Unix style `\n`.
    #[default]
    Lf,
    /// Windows style `\r\n`.
    CrLf,
    /// Classic Mac style `\r`.
    Cr,
}

impl LineEnding {
    /// Returns the byte sequence for this line ending.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::LineEnding;
    ///
    /// assert_eq!(LineEnding::CrLf.as_str(), "\r\n");
    /// ```
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lf => "\n",
            Self::CrLf => "\r\n",
            Self::Cr => "\r",
        }
    }

    /// Returns the short display label (`LF`, `CRLF` or `CR`).
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Lf => "LF",
            Self::CrLf => "CRLF",
            Self::Cr => "CR",
        }
    }

    /// Returns the platform's conventional line ending.
    #[must_use]
    pub const fn native() -> Self {
        if cfg!(windows) {
            Self::CrLf
        } else {
            Self::Lf
        }
    }

    /// Detects the dominant line ending in `bytes`.
    ///
    /// Ties are resolved in favour of the first style encountered. Data with
    /// no line breaks yields the native platform style.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::LineEnding;
    ///
    /// assert_eq!(LineEnding::detect(b"a\r\nb\r\nc\n"), LineEnding::CrLf);
    /// assert_eq!(LineEnding::detect(b"a\nb\n"), LineEnding::Lf);
    /// ```
    #[must_use]
    pub fn detect(bytes: &[u8]) -> Self {
        let mut lf = 0usize;
        let mut crlf = 0usize;
        let mut cr = 0usize;
        let mut first: Option<Self> = None;
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes.get(i) {
                Some(b'\r') => {
                    if bytes.get(i + 1) == Some(&b'\n') {
                        crlf += 1;
                        first.get_or_insert(Self::CrLf);
                        i += 2;
                        continue;
                    }
                    cr += 1;
                    first.get_or_insert(Self::Cr);
                }
                Some(b'\n') => {
                    lf += 1;
                    first.get_or_insert(Self::Lf);
                }
                _ => {}
            }
            i += 1;
        }
        match first {
            None => Self::native(),
            Some(style) => {
                let mut best = style;
                let mut best_count = match style {
                    Self::Lf => lf,
                    Self::CrLf => crlf,
                    Self::Cr => cr,
                };
                for (candidate, count) in [(Self::Lf, lf), (Self::CrLf, crlf), (Self::Cr, cr)] {
                    if count > best_count {
                        best = candidate;
                        best_count = count;
                    }
                }
                best
            }
        }
    }
}
