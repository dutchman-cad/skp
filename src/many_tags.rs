//! How many tags a packed file can have, counted before OpenSKP reads it.

use crate::folders::{TAG, TAG_NAME};
use crate::{records, Error};

/// The most tags in a file, and the most bytes their names may take in it together.
const MOST: usize = 20_000;
const MOST_BYTES: usize = 4_000_000;

#[derive(Default)]
struct Tags {
    number: usize,
    bytes: usize,
}

impl Tags {
    fn check(&self) -> Result<(), Error> {
        let (what, limit) = if self.number > MOST {
            ("tags", MOST)
        } else if self.bytes > MOST_BYTES {
            ("bytes in the names of its tags", MOST_BYTES)
        } else {
            return Ok(());
        };
        Err(Error::TooComplex {
            what,
            limit: limit as u64,
        })
    }
}

/// Checks the tags in a packed file's model, and whether its records fit in one another. A damaged
/// one is counted as far as its records can be followed.
pub(crate) fn check(model: &[u8]) -> Result<bool, Error> {
    let mut tags = Tags::default();
    let fit = records::walk(model, |tag, inside| match tag {
        TAG => tags.number = tags.number.saturating_add(1),
        TAG_NAME => tags.bytes = tags.bytes.saturating_add(inside.len()),
        _ => (),
    });
    tags.check().map(|()| fit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(tag: u16, inside: &[u8]) -> Vec<u8> {
        let mut record = tag.to_be_bytes().to_vec();
        record.extend((inside.len() as u32).to_le_bytes());
        record.extend(inside);
        record
    }

    fn refused(model: &[u8]) -> Option<(&'static str, u64)> {
        match check(model) {
            Err(Error::TooComplex { what, limit }) => Some((what, limit)),
            _ => None,
        }
    }

    #[test]
    fn a_file_may_have_so_many_tags_and_no_more() {
        let one = record(TAG, &[]);
        assert!(check(&record(0x993A, &one.repeat(MOST))).unwrap());
        let more = record(0x993A, &one.repeat(MOST + 1));
        assert_eq!(refused(&more), Some(("tags", MOST as u64)));
    }

    #[test]
    fn tags_before_and_beside_a_damaged_record_count() {
        let mut model = record(0x993A, &record(TAG, &[]).repeat(MOST + 1));
        model.extend(record(0xF401, &[1, 2, 3]));
        model.extend([1, 2, 3]);
        assert!(refused(&model).is_some());
    }

    #[test]
    fn tags_inside_a_name_count_as_openskp_reads_them_there_too() {
        let tags = record(0x993A, &record(TAG, &[]).repeat(MOST + 1));
        assert!(refused(&record(TAG_NAME, &tags)).is_some());
        assert!(refused(&record(TAG, &record(TAG_NAME, &tags))).is_some());
    }

    #[test]
    fn a_name_that_holds_no_records_is_no_damage() {
        for name in [&b"Roof"[..], b"A name longer than a record's head"] {
            assert!(check(&record(TAG, &record(TAG_NAME, name))).unwrap());
        }
    }

    #[test]
    fn names_count_by_their_bytes_and_attributes_do_not() {
        let long = record(TAG, &record(TAG_NAME, &[b'a'; 100_000])).repeat(50);
        let what = refused(&long).unwrap().0;
        assert_eq!(what, "bytes in the names of its tags");
        let other = record(TAG, &record(0x1234, &[b'a'; 100_000])).repeat(50);
        assert!(check(&other).unwrap());
    }
}
