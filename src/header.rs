//! Which of its two readers OpenSKP takes for a file.
//!
//! This repeats `valid_header` and `is_legacy` in OpenSKP's `internal/vff.rs`, which it keeps to
//! itself. Check it again when the pinned version changes.

const START: &[u8] = &[0xff, 0xfe, 0xff, 0x0e];
const TEXT: &[u8] = &[0xff, 0xfe, 0xff];
/// How far into a file OpenSKP looks for the version.
const HEAD: usize = 512;
/// SketchUp 2020, the last whose files are not packed.
const LAST_OLDER: i32 = 20;

/// Whether OpenSKP reads the file as a packed one: a SketchUp file, and not one that says it is
/// from before SketchUp 2021.
pub(crate) fn is_packed(bytes: &[u8]) -> bool {
    bytes.starts_with(START) && major(bytes).is_none_or(|major| major > LAST_OLDER)
}

/// Whether OpenSKP read a file as one from before SketchUp 2021, from the version it gives with the
/// model, such as `{25.0.575}`.
pub(crate) fn says_older(version: &str) -> bool {
    let number = version.find('.').and_then(|dot| version.get(1..dot));
    let major = number.and_then(|number| whole_number(number.as_bytes()));
    major.is_some_and(|major| major <= LAST_OLDER)
}

/// The number before the first dot of the version, as in `{25.0.575}`. `None` if there is none.
fn major(bytes: &[u8]) -> Option<i32> {
    // A text starts within the head, and its mark can end after it.
    let marks = bytes.get(..bytes.len().min(HEAD + TEXT.len() - 1))?;
    let mut marks = marks.windows(TEXT.len()).enumerate().skip(START.len());
    let (mark, _) = marks.find(|(_, window)| *window == TEXT)?;
    // The mark and a length, and then UTF-16, of which OpenSKP takes the low bytes.
    let head = bytes.get(..bytes.len().checked_sub(1)?.min(HEAD))?;
    let low = head.iter().skip(mark + TEXT.len() + 1).step_by(2);
    let text: Vec<u8> = low.copied().filter(|&byte| byte != 0).collect();

    let open = text.iter().position(|&byte| byte == b'{')?;
    let inside = text.get(open + 1..)?;
    let version = inside.get(..inside.iter().position(|&byte| byte == b'}')?)?;
    whole_number(version.get(..version.iter().position(|&byte| byte == b'.')?)?)
}

/// The number a text starts with, after white space and a sign. What follows it doesn't matter.
fn whole_number(text: &[u8]) -> Option<i32> {
    let space = |byte: &u8| matches!(byte, b' ' | b'\t'..=b'\r');
    let text = text.get(text.iter().take_while(|byte| space(byte)).count()..)?;
    let (sign, digits) = match text.split_first()? {
        (b'-', rest) => (-1, rest),
        (b'+', rest) => (1, rest),
        _ => (1, text),
    };
    if !digits.first()?.is_ascii_digit() {
        return None;
    }
    let digits = digits.iter().take_while(|byte| byte.is_ascii_digit());
    let number = digits.fold(0i64, |number, digit| {
        number
            .saturating_mul(10)
            .saturating_add(i64::from(digit - b'0'))
    });
    i32::try_from(sign * number).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::packed;

    /// A packed file with nothing in its model, and this text as its version after `gap` bytes.
    fn file(version: &str, gap: usize) -> Vec<u8> {
        let mut bytes = START.to_vec();
        bytes.extend(vec![0; gap]);
        bytes.extend(TEXT);
        bytes.push(version.len() as u8);
        bytes.extend(version.encode_utf16().flat_map(u16::to_le_bytes));
        bytes.extend(&packed(&[("model.dat", b"", 0)])[START.len()..]);
        bytes
    }

    #[test]
    fn the_version_of_a_model_tells_the_same() {
        for (version, older) in [
            ("{17.0.1}", true),
            ("{20.9.9}", true),
            ("{21.0.0}", false),
            ("{25.0.575}", false),
            ("unknown", false),
            (".", false),
            ("", false),
        ] {
            assert_eq!(says_older(version), older, "{version:?}");
        }
    }

    fn agrees(bytes: &[u8]) -> bool {
        // The reader of older files finds nothing to read in these, and says which it is.
        let parsed = openskp::parse_skp(bytes, &openskp::ParseOptions::default());
        let older = parsed.is_err_and(|error| error.to_string().contains("legacy"));
        is_packed(bytes) != older
    }

    #[test]
    fn a_file_is_taken_for_a_packed_one_as_openskp_does() {
        for (version, expected) in [
            ("{17.0.1}", false),
            ("{20.9.9}", false),
            ("{21.0.1}", true),
            ("{25.0.575}", true),
            ("{ \t+17.0}", false),
            ("{-30.0}", false),
            ("{17x.0}", false),
            ("a{17.0}", false),
            ("{{17.0}", true),
            ("{17}", true),
            ("{17}.0", true),
            ("{17.0", true),
            ("{.17}", true),
            ("{+.17}", true),
            ("{99999999999999999999999.0}", true),
            ("{-99999999999999999999999.0}", true),
            ("", true),
        ] {
            let bytes = file(version, 0);
            assert_eq!(is_packed(&bytes), expected, "{version}");
            assert!(agrees(&bytes), "{version}");
        }
        // Around where OpenSKP stops looking.
        for gap in 480..520 {
            assert!(agrees(&file("{17.0}", gap)), "{gap}");
        }
    }

    #[test]
    fn a_file_cut_off_anywhere_or_with_another_start_is_no_older_one() {
        let bytes = file("{17.0}", 0);
        for end in 0..START.len() + TEXT.len() + 13 {
            assert_eq!(is_packed(&bytes[..end]), end >= START.len(), "{end}");
        }
        assert!(!is_packed(b"PK\x03\x04"));
    }
}
