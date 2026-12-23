//! What a file says about itself and its definitions. Nothing here is filled in when the file
//! doesn't say it.

/// A unit of length that a file shows its lengths in. It is for display only: every length in a
/// [`Document`](crate::Document) is in millimeters, whatever this says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Inch,
    Foot,
    Millimeter,
    Centimeter,
    Meter,
    Yard,
}

const UNITS: [(Unit, &str, &str); 6] = [
    (Unit::Inch, "Inch", "Inches"),
    (Unit::Foot, "Foot", "Feet"),
    (Unit::Millimeter, "Millimeter", "Millimeters"),
    (Unit::Centimeter, "Centimeter", "Centimeters"),
    (Unit::Meter, "Meter", "Meters"),
    (Unit::Yard, "Yard", "Yards"),
];

/// The unit that OpenSKP found named in a file.
pub(crate) fn unit(stated: Option<&str>) -> Option<Unit> {
    let stated = stated?;
    let named = |name: &str| stated.eq_ignore_ascii_case(name);
    let found = UNITS
        .iter()
        .find(|(_, one, many)| named(one) || named(many));
    found.map(|&(unit, ..)| unit)
}

/// The version in a file's header, such as `25.0.575`, from OpenSKP's `{25.0.575}`. OpenSKP says
/// `unknown` when it finds none.
pub(crate) fn version(header: &str) -> Option<String> {
    let numbers = header.strip_prefix('{')?.strip_suffix('}')?;
    let number = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    // No version is near this long.
    let sound = numbers.len() <= 32 && numbers.split('.').all(number);
    sound.then(|| numbers.to_owned())
}

/// The GUID of a definition, as OpenSKP gives it: 32 hex digits, or nothing for a definition
/// without one.
pub(crate) fn guid(stated: &str) -> Option<String> {
    let sound = stated.len() == 32
        && stated.bytes().all(|byte| byte.is_ascii_hexdigit())
        && stated.bytes().any(|byte| byte != b'0');
    sound.then(|| stated.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::packed;

    #[test]
    fn only_a_known_unit_is_taken() {
        assert_eq!(unit(Some("Millimeter")), Some(Unit::Millimeter));
        assert_eq!(unit(Some("Inches")), Some(Unit::Inch));
        assert_eq!(unit(Some("feet")), Some(Unit::Foot));
        for stated in [None, Some(""), Some("Furlong"), Some("Millimeter ")] {
            assert_eq!(unit(stated), None, "{stated:?}");
        }
    }

    #[test]
    fn only_a_version_made_of_numbers_is_taken() {
        assert_eq!(version("{25.0.575}").as_deref(), Some("25.0.575"));
        for header in ["unknown", "", "{}", "{25..1}", "{C:\\Users}", "25.0.575"] {
            assert_eq!(version(header), None, "{header:?}");
        }
        assert_eq!(version(&format!("{{{}}}", "1".repeat(33))), None);
    }

    #[test]
    fn only_a_whole_guid_is_taken() {
        let stated = "0123456789ABCDEF0123456789ABCDEF";
        assert_eq!(guid(stated).as_deref(), Some(stated));
        for stated in [
            "",
            "ROOT",
            &"0".repeat(32),
            &"A".repeat(33),
            &"G".repeat(32),
        ] {
            assert_eq!(guid(stated), None, "{stated:?}");
        }
    }

    /// The unit is in an entry of its own, which has to get through to OpenSKP.
    #[test]
    fn the_unit_of_a_packed_file_is_read_from_the_entries_that_are_kept() {
        let record = |tag: [u8; 2], data: &[u8]| {
            [&tag[..], &(data.len() as u32).to_le_bytes(), data].concat()
        };
        let meta = record([0x64, 0], &record([0x6d, 0], b"Millimeter"));
        let bytes = packed(&[
            ("model.dat", &[0xff; 16], 16),
            ("meta/meta.dat", &meta, meta.len() as u32),
        ]);
        let copy = crate::packed::used_entries(&bytes, 1000).unwrap().unwrap();
        let model = openskp::parse_skp(&copy, &openskp::ParseOptions::default()).unwrap();
        assert_eq!(unit(model.units.as_deref()), Some(Unit::Millimeter));
        assert_eq!(version(&model.version), None);
    }
}
