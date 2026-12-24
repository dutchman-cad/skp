//! Whether the records of a packed file's model fit in one another.
//!
//! A record is a two-byte tag, a four-byte length, and that many bytes, which for some tags are
//! records again. OpenSKP stops at the first record that runs past the one holding it, and keeps
//! what it read, so a damaged length hides every record after it.

/// The tags of the records that hold records: OpenSKP's list (`is_container` in its
/// `internal/bytes.rs`, see ATTRIBUTION.md) without 8D3C, which holds a name.
const HOLDERS: [u16; 42] = [
    0xF401, 0xF701, 0xD430, 0xD530, 0xC832, 0x7C15, 0x8813, 0x8913, 0x8A13, 0x8B13, 0x8C13, 0x8D13,
    0x4C1D, 0x6419, 0xF901, 0x7017, 0x7117, 0xD007, 0xC409, 0x9411, 0x9511, 0x0F01, 0x384A, 0xB80B,
    0x9713, 0x2C4C, 0xAC0D, 0xAE0D, 0xF601, 0xF801, 0x983A, 0x993A, 0x8C3C, 0x9013, 0x401F, 0x9113,
    0x9213, 0x6942, 0x6C42, 0x6842, 0x9313, 0x5C44,
];

/// The first record's tag, what it holds, and what follows it. `None` if it runs past the end.
pub(crate) fn split(records: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let (&[a, b, c, d, e, f], after) = records.split_first_chunk::<6>()?;
    let length = u32::from_le_bytes([c, d, e, f]) as usize;
    let (inside, next) = after.split_at_checked(length)?;
    Some((u16::from_be_bytes([a, b]), inside, next))
}

/// The record that holds a name. OpenSKP also looks for records in it.
const NAME: u16 = 0x8D3C;

/// Shows every record's tag and what it holds. Returns whether each ends where the next one starts,
/// or where the one holding it ends. Of records that hold one that doesn't, those before it are
/// shown. What looks like records in a name is shown too, and never counts as damage.
pub(crate) fn walk(model: &[u8], mut show: impl FnMut(u16, &[u8])) -> bool {
    let (mut open, mut fit) = (vec![(model, false)], true);
    while let Some((mut rest, in_name)) = open.pop() {
        while !rest.is_empty() {
            let Some((tag, inside, next)) = split(rest) else {
                fit &= in_name;
                break;
            };
            show(tag, inside);
            if tag == NAME || HOLDERS.contains(&tag) {
                open.push((inside, in_name || tag == NAME));
            }
            rest = next;
        }
    }
    fit
}
