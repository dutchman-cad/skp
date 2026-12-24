//! How many faces a file from before SketchUp 2021 holds, counted without reading its structure.
//!
//! OpenSKP can stop early in such a file and take it for complete. The records of faces can be
//! recognized one by one: a unit normal and a distance, how many loops follow, and the first loop.

use std::collections::HashMap;

/// Bytes of the plane before the number of loops: four numbers of eight.
const PLANE: usize = 32;

/// The most loops of a face OpenSKP reads.
const MOST_LOOPS: u32 = 10_000;

/// How far the length of a normal may be from 1, squared, and the greatest distance in inches.
const OFF_UNIT: f64 = 1e-6;
const FARTHEST: f64 = 1e9;

/// What the record of a loop starts with: its class by name, for the first of the file, or by
/// number, for all others.
#[derive(PartialEq, Eq, Hash)]
enum Class {
    Named,
    Number(u32),
}

/// The number of face records. By chance other bytes can look like one, but hardly ever with the
/// number that most have.
pub(crate) fn in_older(bytes: &[u8]) -> usize {
    let mut found: HashMap<Class, usize> = HashMap::new();
    // Most places fail at the first test, as few numbers of loops have two zero bytes after them.
    for (at, window) in bytes.windows(PLANE + 6).enumerate() {
        let (plane, after) = window.split_at(PLANE);
        let Some((&loops, _)) = after.split_first_chunk::<4>() else {
            continue;
        };
        if !(1..=MOST_LOOPS).contains(&u32::from_le_bytes(loops)) || !is_plane(plane) {
            continue;
        }
        let first = bytes.get(at + PLANE + 4..).and_then(class);
        if let Some(first) = first {
            *found.entry(first).or_default() += 1;
        }
    }
    let named = found.remove(&Class::Named).unwrap_or(0);
    named + found.into_values().max().unwrap_or(0)
}

/// Whether these bytes are a unit normal and a distance.
fn is_plane(bytes: &[u8]) -> bool {
    let (numbers, _) = bytes.as_chunks::<8>();
    let &[x, y, z, distance] = numbers else {
        return false;
    };
    let [x, y, z, distance] = [x, y, z, distance].map(f64::from_le_bytes);
    (x * x + y * y + z * z - 1.0).abs() < OFF_UNIT && distance.abs() < FARTHEST
}

/// The class an object starts with, if it can be that of a loop. Numbers start at 1, and those from
/// 32,767 take four bytes more.
fn class(bytes: &[u8]) -> Option<Class> {
    let (&short, rest) = bytes.split_first_chunk::<2>()?;
    match u16::from_le_bytes(short) {
        0xffff => {
            // Two bytes of version and two of length come before the name.
            let name = rest.get(2..)?.strip_prefix(&[5, 0])?;
            name.starts_with(b"CLoop").then_some(Class::Named)
        }
        0x7fff => {
            let number = u32::from_le_bytes(*rest.first_chunk::<4>()?);
            (number > 0x8000_0000).then_some(Class::Number(number & 0x7fff_ffff))
        }
        short if short > 0x8000 => Some(Class::Number(u32::from(short & 0x7fff))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(normal: [f64; 3], loops: u32, first: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0x18, 0x80, 0, 0, 1, 0, 0];
        for number in normal.into_iter().chain([-12.5]) {
            bytes.extend(number.to_le_bytes());
        }
        bytes.extend(loops.to_le_bytes());
        bytes.extend(first);
        bytes.extend([7; 40]);
        bytes
    }

    const FIRST: &[u8] = b"\xff\xff\x01\x00\x05\x00CLoop";
    const UP: [f64; 3] = [0.0, 0.0, 1.0];

    #[test]
    fn faces_are_counted_by_the_class_of_their_loops() {
        let mut bytes = face(UP, 1, FIRST);
        bytes.extend(face([0.6, 0.0, -0.8], 3, &[0x1a, 0x80]));
        bytes.extend(face([-1.0, 0.0, 0.0], 1, &[0x1a, 0x80]));
        assert_eq!(in_older(&bytes), 3);
        // Another class, as by chance.
        bytes.extend(face(UP, 1, &[0x1b, 0x80]));
        assert_eq!(in_older(&bytes), 3);
    }

    #[test]
    fn a_class_with_a_long_number_counts() {
        let long = [0xff, 0x7f, 0, 0, 1, 0x80];
        let bytes = [face(UP, 1, FIRST), face(UP, 1, &long), face(UP, 2, &long)].concat();
        assert_eq!(in_older(&bytes), 3);
    }

    #[test]
    fn what_is_no_face_does_not_count() {
        let loops = &[0x1a, 0x80];
        for bytes in [
            face([0.0, 0.0, 1.1], 1, loops),
            face([f64::NAN, 0.0, 1.0], 1, loops),
            face(UP, 0, loops),
            face(UP, MOST_LOOPS + 1, loops),
            face(UP, 1, &[0x1a, 0]),
            face(UP, 1, &[0, 0x80]),
            face(UP, 1, &[0xff, 0x7f, 0, 0, 0, 0x80]),
            face(UP, 1, b"\xff\xff\x01\x00\x05\x00CEdge"),
            Vec::new(),
            vec![0; 37],
        ] {
            assert_eq!(in_older(&bytes), 0);
        }
    }
}
