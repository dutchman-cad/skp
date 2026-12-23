//! Files since SketchUp 2021 are ZIP containers. OpenSKP is given a copy of the container with
//! only the entries this crate uses, so pictures and styles are never unpacked, and what reading
//! unpacks has a limit that is known beforehand.
//!
//! This follows how OpenSKP 1.7.0 looks for entries. Later versions look in another order, so check
//! it again when the pinned version changes.

use std::collections::{BTreeMap, BTreeSet};

use openskp::zip::{ZipArchive, ZipFileStat};

use crate::Error;

const LOCAL_HEADER: usize = 30;

/// OpenSKP goes through the names of all entries for each material with a picture.
const MOST_MATERIALS: usize = 10_000;

/// Where the ZIP container of a packed file starts, and the container, found and read as OpenSKP
/// does, with its own ZIP reader.
fn container(bytes: &[u8]) -> Option<(usize, ZipArchive<'_>)> {
    let start = bytes
        .windows(4)
        .take(4096)
        .position(|window| window == b"PK\x03\x04")?;
    Some((start, ZipArchive::new(bytes.get(start..)?).ok()?))
}

/// The model of a packed file, or `None` if there is none that can be unpacked.
pub fn model(bytes: &[u8]) -> Option<Vec<u8>> {
    let (_, zip) = container(bytes)?;
    zip.extract(zip.locate(b"model.dat")?).ok()
}

/// Whether OpenSKP refuses to unpack the model because of the sizes stated for it: the rule of
/// `validate_entry_size` in its `internal/core.rs`.
pub fn refused(bytes: &[u8]) -> bool {
    const MOST_BYTES: u64 = 16 << 30;
    const MOST_TIMES_LARGER: u64 = 1000;
    const RATIO_COUNTS_FROM: u64 = 1 << 20;
    let Some((start, zip)) = container(bytes) else {
        return false;
    };
    let Some(Ok(entry)) = zip.locate(b"model.dat").map(|index| zip.stat(index)) else {
        return false;
    };
    let packed = entry.comp_size.min((bytes.len() - start) as u64);
    let size = entry.uncomp_size;
    let times_larger = size.checked_div(packed);
    size > MOST_BYTES
        || size >= RATIO_COUNTS_FROM && times_larger.is_none_or(|times| times > MOST_TIMES_LARGER)
}

/// The part of a name up to its last slash.
fn folder(name: &[u8]) -> &[u8] {
    let mut parts = name.rsplitn(2, |&byte| byte == b'/');
    let last = parts.next().map_or(0, <[u8]>::len);
    name.get(..name.len() - last).unwrap_or(name)
}

fn is_material(name: &[u8]) -> bool {
    name.starts_with(b"materials/") && name.ends_with(b"material.xml")
}

/// The file with only the entries that are used, still packed, or `None` if it isn't packed.
/// An error if reading the copy could unpack more than `limit` bytes.
pub fn used_entries(bytes: &[u8], limit: u64) -> Result<Option<Vec<u8>>, Error> {
    let Some((start, zip)) = container(bytes) else {
        return Ok(None);
    };
    let (before, archive) = bytes.split_at(start);
    let (mut used, mut folders) = (Vec::new(), BTreeSet::new());
    let (mut total, mut materials) = (0u64, BTreeMap::new());
    for index in 0..zip.len() as u32 {
        let Ok(entry) = zip.stat(index) else {
            continue;
        };
        let name = entry.filename.as_slice();
        // Of entries that share a name, only the one that the name finds.
        if entry.is_directory || zip.locate(name) != Some(index) {
            continue;
        }
        if is_material(name) {
            if materials.len() == MOST_MATERIALS {
                return Err(Error::TooComplex {
                    what: "materials",
                    limit: MOST_MATERIALS as u64,
                });
            }
            materials.insert(name.to_ascii_lowercase(), entry.uncomp_size);
            folders.insert(folder(name).to_vec());
        } else if !name.eq_ignore_ascii_case(b"model.dat")
            && !name.eq_ignore_ascii_case(b"meta/meta.dat")
        {
            continue;
        }
        total = total.saturating_add(entry.uncomp_size);
        used.push(entry);
    }
    // A material can name one in its own folder, or below it, as its picture, in letters of any
    // case. That one is then unpacked again.
    let mut largest = BTreeMap::new();
    for name in materials.keys() {
        let own = folder(name);
        let again = *largest.entry(own).or_insert_with(|| {
            let below = materials.range(own.to_vec()..);
            let below = below.take_while(|(name, _)| name.starts_with(own));
            below.map(|(_, &size)| size).max().unwrap_or(0)
        });
        total = total.saturating_add(again);
    }
    if total > limit {
        return Err(Error::TooLargeUnpacked {
            bytes: total,
            limit,
        });
    }
    // Entries of a sound container don't overlap.
    let packed = used
        .iter()
        .fold(0u64, |sum, entry| sum.saturating_add(entry.comp_size));
    if packed > archive.len() as u64 {
        return Err(Error::Unreadable(
            "the packed entries are larger than the file".into(),
        ));
    }

    let mut copy = Writer::default();
    for entry in &used {
        let data = packed_data(archive, entry)
            .ok_or_else(|| Error::Unreadable("a packed entry is damaged".into()))?;
        copy.add(entry, data)?;
    }
    // OpenSKP looks for a picture until it has found one. An empty one ends the search in the
    // material's own folder.
    for mut name in folders {
        name.extend(b"none");
        let picture = ZipFileStat {
            index: 0,
            filename: name,
            comp_size: 0,
            uncomp_size: 0,
            crc32: 0,
            method: 0,
            bit_flag: 0,
            local_header_ofs: 0,
            external_attr: 0,
            is_directory: false,
        };
        copy.add(&picture, &[])?;
    }
    Ok(Some(copy.finish(before)))
}

/// The bytes of an entry as they are packed, or `None` if its headers contradict each other or lie
/// outside the file.
fn packed_data<'a>(archive: &'a [u8], entry: &ZipFileStat) -> Option<&'a [u8]> {
    if entry.method == 0 && entry.comp_size != entry.uncomp_size {
        return None;
    }
    let header = archive.get(usize::try_from(entry.local_header_ofs).ok()?..)?;
    if !header.starts_with(b"PK\x03\x04") {
        return None;
    }
    let short = |at: usize| {
        Some(usize::from(u16::from_le_bytes([
            *header.get(at)?,
            *header.get(at + 1)?,
        ])))
    };
    let data = header.get(LOCAL_HEADER + short(26)? + short(28)?..)?;
    data.get(..usize::try_from(entry.comp_size).ok()?)
}

#[derive(Default)]
struct Writer {
    entries: Vec<u8>,
    directory: Vec<u8>,
    count: u16,
}

impl Writer {
    fn add(&mut self, entry: &ZipFileStat, data: &[u8]) -> Result<(), Error> {
        let at = self.entries.len() as u64;
        // What both headers of an entry say: version, flags, method, time, date, checksum, sizes,
        // and the lengths of the name and the extra field.
        let mut header = Vec::with_capacity(26);
        for value in [20, entry.bit_flag, entry.method, 0, 0] {
            header.extend(value.to_le_bytes());
        }
        header.extend(entry.crc32.to_le_bytes());
        header.extend(four_bytes(entry.comp_size)?);
        header.extend(four_bytes(entry.uncomp_size)?);
        // OpenSKP gives names of at most 511 bytes.
        header.extend((entry.filename.len() as u16).to_le_bytes());
        header.extend([0; 2]);

        self.entries.extend(b"PK\x03\x04");
        self.entries.extend(&header);
        self.entries.extend(&entry.filename);
        self.entries.extend(data);

        self.directory.extend(b"PK\x01\x02\x14\x00");
        self.directory.extend(&header);
        // Comment, disk, and attributes.
        self.directory.extend([0; 10]);
        self.directory.extend(four_bytes(at)?);
        self.directory.extend(&entry.filename);
        self.count += 1;
        Ok(())
    }

    fn finish(self, before: &[u8]) -> Vec<u8> {
        // Both fit in four bytes: the entries as each start does, and the directory by its count.
        let (size, at) = (self.directory.len() as u32, self.entries.len() as u32);
        let mut out =
            Vec::with_capacity(before.len() + self.entries.len() + self.directory.len() + 22);
        out.extend(before);
        out.extend(self.entries);
        out.extend(self.directory);
        out.extend(b"PK\x05\x06\x00\x00\x00\x00");
        out.extend(self.count.to_le_bytes());
        out.extend(self.count.to_le_bytes());
        out.extend(size.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0; 2]);
        out
    }
}

fn four_bytes(value: u64) -> Result<[u8; 4], Error> {
    let value = u32::try_from(value);
    let value = value.map_err(|_| Error::Unreadable("an entry is over 4 GB".into()))?;
    Ok(value.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::packed;

    fn names(bytes: &[u8]) -> Vec<String> {
        let (_, zip) = container(bytes).unwrap();
        let entries = (0..zip.len() as u32).map(|index| zip.stat(index).unwrap());
        entries.map(|entry| entry.filename_str()).collect()
    }

    #[test]
    fn only_the_entries_that_are_used_are_kept_and_their_bytes_stay_the_same() {
        let bytes = packed(&[
            ("materials/Oak/material.xml", b"<oak/>", 6),
            ("materials/Oak/oak.jpg", b"picture", 7),
            ("styles/One/style.xml", b"<style/>", 8),
            ("model.dat", b"the model", 9),
            ("meta/meta.dat", b"meta", 4),
            ("document_thumbnail.png", b"picture", 7),
        ]);
        let copy = used_entries(&bytes, 1000).unwrap().unwrap();
        assert_eq!(
            names(&copy),
            [
                "materials/Oak/material.xml",
                "model.dat",
                "meta/meta.dat",
                "materials/Oak/none"
            ]
        );
        assert_eq!(copy[..4], bytes[..4]);
        assert_eq!(model(&copy).unwrap(), b"the model");
        let (_, zip) = container(&copy).unwrap();
        for (name, data) in [
            ("materials/Oak/material.xml", &b"<oak/>"[..]),
            ("meta/meta.dat", b"meta"),
            ("materials/Oak/none", b""),
        ] {
            let index = zip.locate(name.as_bytes()).unwrap();
            assert_eq!(zip.extract(index).unwrap(), data, "{name}");
        }
    }

    #[test]
    fn of_entries_that_share_a_name_one_is_kept() {
        let bytes = packed(&[("model.dat", b"a", 1), ("MODEL.DAT", b"b", 1)]);
        let found = model(&bytes).unwrap();
        let copy = used_entries(&bytes, 1000).unwrap().unwrap();
        assert_eq!(names(&copy).len(), 1);
        assert_eq!(model(&copy).unwrap(), found);
    }

    #[test]
    fn a_damaged_entry_stays_damaged() {
        let mut bytes = packed(&[("model.dat", b"the model", 9)]);
        let at = bytes
            .windows(9)
            .position(|part| part == b"the model")
            .unwrap();
        bytes[at] ^= 1;
        let copy = used_entries(&bytes, 1000).unwrap().unwrap();
        assert_eq!(names(&copy), ["model.dat"]);
        assert_eq!(model(&copy), None);
    }

    #[test]
    fn entries_that_overlap_past_the_size_of_the_file_are_refused() {
        let names: Vec<_> = (0..20)
            .map(|i| format!("materials/{i}/material.xml"))
            .collect();
        let data = [0; 4000];
        let mut bytes = packed(
            &names
                .iter()
                .map(|name| (name.as_str(), &data[..200], 200))
                .collect::<Vec<_>>(),
        );
        assert!(used_entries(&bytes, 1 << 20).is_ok());
        // Every entry now claims the same 4,000 bytes at the start.
        let mut at = 0;
        while let Some(next) = bytes[at..]
            .windows(4)
            .position(|part| part == b"PK\x01\x02")
        {
            at += next + 4;
            bytes[at + 16..at + 20].copy_from_slice(&4000u32.to_le_bytes());
            bytes[at + 20..at + 24].copy_from_slice(&4000u32.to_le_bytes());
            bytes[at + 38..at + 42].fill(0);
        }
        assert_eq!(
            used_entries(&bytes, 1 << 20),
            Err(Error::Unreadable(
                "the packed entries are larger than the file".into()
            ))
        );
    }

    #[test]
    fn a_material_counts_again_only_for_what_its_own_folder_holds() {
        let bytes = packed(&[
            ("materials/A/material.xml", &[0; 10], 10),
            ("materials/a/b/material.xml", &[0; 300], 300),
            ("materials/c/material.xml", &[0; 20], 20),
        ]);
        let most = (10 + 300) + (300 + 300) + (20 + 20);
        assert!(used_entries(&bytes, most).is_ok());
        assert_eq!(
            used_entries(&bytes, most - 1),
            Err(Error::TooLargeUnpacked {
                bytes: most,
                limit: most - 1
            })
        );
    }

    #[test]
    fn too_many_materials_are_refused() {
        let names: Vec<_> = (0..=MOST_MATERIALS)
            .map(|i| format!("materials/{i}/material.xml"))
            .collect();
        let entries: Vec<_> = names
            .iter()
            .map(|name| (name.as_str(), &b""[..], 0))
            .collect();
        assert!(used_entries(&packed(&entries[1..]), 0).is_ok());
        assert!(matches!(
            used_entries(&packed(&entries), 0),
            Err(Error::TooComplex { .. })
        ));
    }

    #[test]
    fn a_material_reads_the_same_without_its_picture() {
        let oak = br#"<material name="Oak" colorRed="10" colorGreen="20" colorBlue="30"
            ><texture textureFilename="oak.jpg" avgColor="1"/></material>"#;
        let bytes = packed(&[
            ("materials/Oak/oak.jpg", b"picture", 7),
            ("materials/Oak/material.xml", oak, oak.len() as u32),
            ("model.dat", &[0xff; 16], 16),
        ]);
        let copy = used_entries(&bytes, 1000).unwrap().unwrap();
        let parse = |bytes: &[u8]| {
            let model = openskp::parse_skp(bytes, &openskp::ParseOptions::default()).unwrap();
            assert_eq!(model.materials.len(), 1);
            let oak = &model.materials[0];
            let texture = oak.texture.clone().unwrap();
            (oak.name.clone(), oak.color, texture.filename, texture.data)
        };
        let (before, after) = (parse(&bytes), parse(&copy));
        assert_eq!(before.3.as_deref(), Some(&b"picture"[..]));
        assert_eq!(after.3.as_deref(), Some(&b""[..]));
        assert_eq!((before.0, before.1, before.2), (after.0, after.1, after.2));
    }

    #[test]
    fn a_file_that_is_not_packed_is_left_alone() {
        assert_eq!(used_entries(b"\xff\xfe\xff\x0eold", 0), Ok(None));
    }
}
