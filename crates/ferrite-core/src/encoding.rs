//! Character encoding detection, decoding and streaming encoding helpers.
//!
//! Ferrite edits text as UTF-8 internally. UTF-8 files are memory-mapped and
//! never copied; other encodings are decoded once on open (with lossy
//! replacement for malformed sequences) and encoded back on save.

use std::borrow::Cow;

use encoding_rs::{Encoding as RsEncoding, GB18030};

/// Text encodings supported by Ferrite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoding {
    /// UTF-8 without a byte-order mark.
    Utf8,
    /// UTF-8 with a leading `EF BB BF` byte-order mark.
    Utf8Bom,
    /// UTF-16 little-endian with BOM when saved.
    Utf16Le,
    /// UTF-16 big-endian with BOM when saved.
    Utf16Be,
    /// GB18030 (superset of GBK and GB2312).
    Gb18030,
    /// Big5 traditional Chinese.
    Big5,
    /// Shift_JIS Japanese.
    ShiftJis,
    /// EUC-KR Korean.
    EucKr,
    /// Windows code page 1252.
    Windows1252,
}

impl Encoding {
    /// Returns the display label of the encoding.
    ///
    /// # Examples
    ///
    /// ```
    /// use ferrite_core::Encoding;
    ///
    /// assert_eq!(Encoding::Utf8Bom.label(), "UTF-8 BOM");
    /// ```
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8 BOM",
            Self::Utf16Le => "UTF-16 LE",
            Self::Utf16Be => "UTF-16 BE",
            Self::Gb18030 => "GB18030",
            Self::Big5 => "Big5",
            Self::ShiftJis => "Shift_JIS",
            Self::EucKr => "EUC-KR",
            Self::Windows1252 => "Windows-1252",
        }
    }

    /// Returns `true` for UTF-8 variants whose bytes can be mapped directly.
    #[must_use]
    pub const fn is_utf8(self) -> bool {
        matches!(self, Self::Utf8 | Self::Utf8Bom)
    }

    /// Returns the byte-order mark that must be written before encoded data.
    #[must_use]
    pub const fn bom(self) -> &'static [u8] {
        match self {
            Self::Utf8Bom => &[0xEF, 0xBB, 0xBF],
            Self::Utf16Le => &[0xFF, 0xFE],
            Self::Utf16Be => &[0xFE, 0xFF],
            _ => &[],
        }
    }

    /// Maps this encoding to the corresponding `encoding_rs` encoding, if any.
    fn to_encoding_rs(self) -> Option<&'static RsEncoding> {
        match self {
            Self::Gb18030 => Some(GB18030),
            Self::Big5 => Some(encoding_rs::BIG5),
            Self::ShiftJis => Some(encoding_rs::SHIFT_JIS),
            Self::EucKr => Some(encoding_rs::EUC_KR),
            Self::Windows1252 => Some(encoding_rs::WINDOWS_1252),
            _ => None,
        }
    }

    /// Maps an `encoding_rs` encoding to one of Ferrite's supported encodings.
    fn from_encoding_rs(encoding: &'static RsEncoding) -> Self {
        if encoding == encoding_rs::BIG5 {
            Self::Big5
        } else if encoding == encoding_rs::SHIFT_JIS {
            Self::ShiftJis
        } else if encoding == encoding_rs::EUC_KR {
            Self::EucKr
        } else if encoding == encoding_rs::WINDOWS_1252 {
            Self::Windows1252
        } else {
            // GB18030 is the superset targeted by legacy Chinese detection.
            Self::Gb18030
        }
    }
}

/// Result of decoding a byte slice into UTF-8 text.
#[derive(Debug, Clone)]
pub struct DecodedText {
    /// Decoded UTF-8 text, without a byte-order mark.
    pub text: String,
    /// Encoding that was detected.
    pub encoding: Encoding,
    /// Whether malformed input sequences were replaced with U+FFFD.
    pub had_errors: bool,
}

/// Returns `true` if `bytes` is valid UTF-8.
///
/// # Examples
///
/// ```
/// use ferrite_core::is_valid_utf8;
///
/// assert!(is_valid_utf8("ferrite".as_bytes()));
/// assert!(!is_valid_utf8(&[0xFF, 0xFE]));
/// ```
#[must_use]
pub fn is_valid_utf8(bytes: &[u8]) -> bool {
    simdutf8::basic::from_utf8(bytes).is_ok()
}

/// Returns the BOM length and encoding for well-known byte-order marks.
fn detect_bom(bytes: &[u8]) -> Option<(Encoding, usize)> {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        Some((Encoding::Utf8Bom, 3))
    } else if bytes.starts_with(&[0xFF, 0xFE]) {
        Some((Encoding::Utf16Le, 2))
    } else if bytes.starts_with(&[0xFE, 0xFF]) {
        Some((Encoding::Utf16Be, 2))
    } else {
        None
    }
}

/// Guesses the legacy encoding of bytes that are not valid UTF-8.
fn detect_legacy(bytes: &[u8]) -> Encoding {
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(bytes, true);
    let guessed = detector.guess(None, true);
    Encoding::from_encoding_rs(guessed)
}

/// Decodes UTF-16 bytes (with or without a leading BOM) into a string.
fn decode_utf16(bytes: &[u8], little_endian: bool) -> (String, bool) {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut chunks = bytes.chunks_exact(2);
    for pair in &mut chunks {
        let unit = match (pair.first(), pair.get(1)) {
            (Some(first), Some(second)) => {
                if little_endian {
                    u16::from_le_bytes([*first, *second])
                } else {
                    u16::from_be_bytes([*first, *second])
                }
            }
            _ => 0,
        };
        units.push(unit);
    }
    let mut had_errors = !chunks.remainder().is_empty();
    let mut out = String::with_capacity(units.len());
    for decoded in char::decode_utf16(units) {
        match decoded {
            Ok(ch) => out.push(ch),
            Err(_) => {
                had_errors = true;
                out.push('\u{FFFD}');
            }
        }
    }
    // Strip a leading BOM character that survived explicit UTF-16 decoding.
    if out.starts_with('\u{FEFF}') {
        out.remove(0);
    }
    (out, had_errors)
}

/// Decodes `bytes` according to `encoding`.
///
/// The returned text never includes a leading BOM.
///
/// # Examples
///
/// ```
/// use ferrite_core::{decode, Encoding};
///
/// let decoded = decode(&[0xFF, 0xFE, b'h', 0, b'i', 0], Encoding::Utf16Le);
/// assert_eq!(decoded.text, "hi");
/// assert!(!decoded.had_errors);
/// ```
#[must_use]
pub fn decode(bytes: &[u8], encoding: Encoding) -> DecodedText {
    match encoding {
        Encoding::Utf8 => match std::str::from_utf8(bytes) {
            Ok(text) => DecodedText {
                text: text.to_owned(),
                encoding,
                had_errors: false,
            },
            Err(_) => DecodedText {
                text: String::from_utf8_lossy(bytes).into_owned(),
                encoding,
                had_errors: true,
            },
        },
        Encoding::Utf8Bom => {
            let body = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
            let decoded = decode(body, Encoding::Utf8);
            DecodedText {
                encoding,
                ..decoded
            }
        }
        Encoding::Utf16Le => {
            let body = bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(bytes);
            let (text, had_errors) = decode_utf16(body, true);
            DecodedText {
                text,
                encoding,
                had_errors,
            }
        }
        Encoding::Utf16Be => {
            let body = bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(bytes);
            let (text, had_errors) = decode_utf16(body, false);
            DecodedText {
                text,
                encoding,
                had_errors,
            }
        }
        other => {
            if let Some(rs) = other.to_encoding_rs() {
                let (cow, had_errors) = rs.decode_without_bom_handling(bytes);
                DecodedText {
                    text: cow.into_owned(),
                    encoding: other,
                    had_errors,
                }
            } else {
                DecodedText {
                    text: String::from_utf8_lossy(bytes).into_owned(),
                    encoding: other,
                    had_errors: true,
                }
            }
        }
    }
}

/// Detects the encoding of raw file bytes.
///
/// UTF-8 is preferred whenever the data is valid UTF-8. UTF-16/UTF-8 BOMs are
/// honoured, and legacy encodings are guessed with `chardetng`.
///
/// # Examples
///
/// ```
/// use ferrite_core::{detect_encoding, Encoding};
///
/// assert_eq!(detect_encoding("hello".as_bytes()), Encoding::Utf8);
/// assert_eq!(detect_encoding(&[0xEF, 0xBB, 0xBF, b'h', b'i']), Encoding::Utf8Bom);
/// ```
#[must_use]
pub fn detect_encoding(bytes: &[u8]) -> Encoding {
    if let Some((encoding, _)) = detect_bom(bytes) {
        return encoding;
    }
    if is_valid_utf8(bytes) {
        Encoding::Utf8
    } else {
        detect_legacy(bytes)
    }
}

/// Appends `text` encoded in `encoding` to `out`.
///
/// For encodings with a byte-order mark, the BOM is **not** written by this
/// function; write [`Encoding::bom`] once before the first chunk. Characters
/// that cannot be represented in the target legacy encoding are reported as
/// [`FerriteError::Unencodable`] instead of being silently replaced with HTML
/// numeric character references.
///
/// # Errors
///
/// Returns [`FerriteError::Unencodable`] when `encoding` cannot represent all
/// characters in `text`.
///
/// # Examples
///
/// ```
/// use ferrite_core::{encode_chunk, Encoding};
///
/// let mut out = Vec::new();
/// encode_chunk(&mut out, "ab", Encoding::Utf8)?;
/// assert_eq!(out, b"ab");
/// # Ok::<(), ferrite_core::FerriteError>(())
/// ```
pub fn encode_chunk(out: &mut Vec<u8>, text: &str, encoding: Encoding) -> crate::Result<()> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => out.extend_from_slice(text.as_bytes()),
        Encoding::Utf16Le => {
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
        }
        Encoding::Utf16Be => {
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
        }
        other => {
            if let Some(rs) = other.to_encoding_rs() {
                let (cow, _, had_unmappable) = rs.encode(text);
                if had_unmappable {
                    return Err(crate::FerriteError::Unencodable {
                        encoding: other.label(),
                    });
                }
                out.extend_from_slice(&cow);
            } else {
                out.extend_from_slice(text.as_bytes());
            }
        }
    }
    Ok(())
}

/// Encodes a whole string, including any BOM, into a new byte vector.
///
/// # Errors
///
/// Returns [`FerriteError::Unencodable`] when `encoding` cannot represent all
/// characters in `text`.
///
/// # Examples
///
/// ```
/// use ferrite_core::{encode_text, Encoding};
///
/// assert_eq!(encode_text("hi", Encoding::Utf8Bom)?, b"\xEF\xBB\xBFhi");
/// # Ok::<(), ferrite_core::FerriteError>(())
/// ```
pub fn encode_text(text: &str, encoding: Encoding) -> crate::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() + encoding.bom().len());
    out.extend_from_slice(encoding.bom());
    encode_chunk(&mut out, text, encoding)?;
    Ok(out)
}

/// Encodes one chunk of text, borrowed for UTF-8 and owned otherwise.
///
/// This helper is used by the save path when a single contiguous slice is
/// already available and no chunking is necessary.
///
/// # Errors
///
/// Returns [`FerriteError::Unencodable`] when `encoding` cannot represent all
/// characters in `text`.
pub fn encode_cow<'a>(text: &'a str, encoding: Encoding) -> crate::Result<Cow<'a, [u8]>> {
    match encoding {
        Encoding::Utf8 | Encoding::Utf8Bom => Ok(Cow::Borrowed(text.as_bytes())),
        other => {
            let mut out = Vec::with_capacity(text.len());
            encode_chunk(&mut out, text, other)?;
            Ok(Cow::Owned(out))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_utf8_bom_without_keeping_the_mark() {
        let decoded = decode(b"\xEF\xBB\xBFhello", Encoding::Utf8Bom);
        assert_eq!(decoded.text, "hello");
        assert!(!decoded.had_errors);
        assert_eq!(decoded.encoding, Encoding::Utf8Bom);
    }

    #[test]
    fn utf16_roundtrip_both_endians() {
        for encoding in [Encoding::Utf16Le, Encoding::Utf16Be] {
            let bytes = encode_text("Ferrite 编辑器", encoding).expect("encode");
            let decoded = decode(&bytes, encoding);
            assert_eq!(decoded.text, "Ferrite 编辑器");
            assert!(!decoded.had_errors);
        }
    }

    #[test]
    fn malformed_utf16_sets_error_flag() {
        let decoded = decode(&[0xFF, 0xFE, b'a', 0, 0x00], Encoding::Utf16Le);
        assert!(decoded.had_errors);
        assert_eq!(decoded.text, "a");
    }

    #[test]
    fn legacy_encodings_roundtrip() {
        for encoding in [
            Encoding::Gb18030,
            Encoding::Big5,
            Encoding::ShiftJis,
            Encoding::EucKr,
            Encoding::Windows1252,
        ] {
            let bytes = encode_text("abc 123", encoding).expect("encode");
            let decoded = decode(&bytes, encoding);
            assert_eq!(decoded.text, "abc 123", "encoding {encoding:?}");
        }
        let gb = encode_text("中文测试", Encoding::Gb18030).expect("encode gb");
        let decoded = decode(&gb, Encoding::Gb18030);
        assert_eq!(decoded.text, "中文测试");
        assert!(!decoded.had_errors);
    }

    #[test]
    fn unencodable_characters_are_rejected_instead_of_entity_encoded() {
        let err = encode_text("emoji 😀", Encoding::Windows1252).expect_err("must reject");
        assert_eq!(err.code(), "unencodable");
        assert_eq!(
            encode_text("café", Encoding::Windows1252).expect("é fits"),
            b"caf\xE9"
        );
    }

    #[test]
    fn invalid_utf8_is_replaced_not_panicking() {
        let decoded = decode(&[b'o', b'k', 0xFF, b'!'], Encoding::Utf8);
        assert!(decoded.had_errors);
        assert_eq!(decoded.text, "ok\u{FFFD}!");
    }

    #[test]
    fn detect_prefers_utf8_and_honours_boms() {
        assert_eq!(detect_encoding(b"plain"), Encoding::Utf8);
        assert_eq!(detect_encoding(b"\xEF\xBB\xBFplain"), Encoding::Utf8Bom);
        assert!(is_valid_utf8("中文".as_bytes()));
    }

    #[test]
    fn encode_chunk_matches_encode_text() {
        let mut out = Vec::new();
        out.extend_from_slice(Encoding::Utf16Le.bom());
        encode_chunk(&mut out, "hi", Encoding::Utf16Le).expect("encode");
        assert_eq!(
            out,
            encode_text("hi", Encoding::Utf16Le).expect("encode text")
        );
        assert_eq!(
            encode_cow("hi", Encoding::Utf8).expect("cow").as_ref(),
            b"hi"
        );
    }
}
