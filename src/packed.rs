//! Files since SketchUp 2021 are ZIP containers. OpenSKP is given a copy of the container with
//! only the entries this crate uses, so pictures and styles are never unpacked, and what reading
//! unpacks has a limit that is known beforehand.
//!
//! This follows how OpenSKP looks for a material's picture, in `material_xml` of its
//! `internal/core.rs`, at the commit in `Cargo.toml`. Check it again when that changes.

use openskp::zip::{ZipArchive, ZipFileStat};

use crate::Error;

const LOCAL_HEADER: usize = 30;

/// OpenSKP goes through the names of all entries for each material without a picture.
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

/// Whether OpenSKP refuses to unpack the model because of the sizes stated for it.
pub fn refused(bytes: &[u8]) -> bool {
    let Some((start, zip)) = container(bytes) else {
        return false;
    };
    let Some(Ok(entry)) = zip.locate(b"model.dat").map(|index| zip.stat(index)) else {
        return false;
    };
    sizes_refused(&entry, bytes.len() - start)
}

/// Whether OpenSKP refuses to unpack an entry because of the sizes stated for it: the rule of
/// `validate_entry_size` in its `internal/core.rs`.
fn sizes_refused(entry: &ZipFileStat, container: usize) -> bool {
    const MOST_BYTES: u64 = 16 << 30;
    const MOST_TIMES_LARGER: u64 = 1000;
    const RATIO_COUNTS_FROM: u64 = 1 << 20;
    let packed = entry.comp_size.min(container as u64);
    let size = entry.uncomp_size;
    let times_larger = size.checked_div(packed);
    size > MOST_BYTES
        || size >= RATIO_COUNTS_FROM && times_larger.is_none_or(|times| times > MOST_TIMES_LARGER)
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
    let mut used = Vec::new();
    let (mut total, mut materials) = (0u64, 0);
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
            if materials == MOST_MATERIALS {
                return Err(Error::TooComplex {
                    what: "materials",
                    limit: MOST_MATERIALS as u64,
                });
            }
            materials += 1;
            // Unpacked here to take out its picture, and again by OpenSKP.
            total = total.saturating_add(entry.uncomp_size);
        } else if !name.eq_ignore_ascii_case(b"model.dat")
            && !name.eq_ignore_ascii_case(b"meta/meta.dat")
        {
            continue;
        }
        total = total.saturating_add(entry.uncomp_size);
        used.push(entry);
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
        match without_pictures(&zip, entry, archive.len()) {
            Some((plain, text)) => copy.add(&plain, &text)?,
            None => copy.add(entry, data)?,
        }
    }
    Ok(Some(copy.finish(before)?))
}

/// A material with the names of its pictures taken out, stored as it is. OpenSKP then looks for
/// a picture only in the material's own folder, which holds none in the copy. `None` to keep the
/// entry as it is: it is no material, names no picture, or can't be unpacked.
fn without_pictures(
    zip: &ZipArchive,
    entry: &ZipFileStat,
    container: usize,
) -> Option<(ZipFileStat, Vec<u8>)> {
    // An entry that OpenSKP refuses is left to it.
    if !is_material(&entry.filename) || sizes_refused(entry, container) {
        return None;
    }
    let mut text = zip.extract(entry.index).ok()?;
    if !take_out_pictures(&mut text) {
        return None;
    }
    let size = text.len() as u64;
    let plain = ZipFileStat {
        filename: entry.filename.clone(),
        comp_size: size,
        uncomp_size: size,
        crc32: openskp::zip::crc32(&text),
        method: 0,
        ..*entry
    };
    Some((plain, text))
}

/// Spoils both ways a material names a picture: a `textureFilename` attribute, and an `image`
/// element, with or without a prefix. Whether there was one.
fn take_out_pictures(text: &mut [u8]) -> bool {
    let mut found = false;
    for at in 0..text.len() {
        if starts_with(text, at, b"textureFilename") {
            let mut rest = text.iter().skip(at + b"textureFilename".len());
            // The white space of OpenSKP's XML reading, which has the vertical tab.
            let next = rest.find(|&&byte| !matches!(byte, b' ' | b'\t'..=b'\r'));
            if next == Some(&b'=') {
                found |= spoil(text, at + b"textureFilename".len() - 1);
            }
        }
        if text.get(at) != Some(&b'<') {
            continue;
        }
        let name = at + 1;
        let bare = starts_with(text, name, b"image");
        let prefixed = after_prefix(text, name).filter(|&local| starts_with(text, local, b"image"));
        if bare {
            found |= spoil(text, name + b"image".len() - 1);
        }
        if let Some(local) = prefixed {
            found |= spoil(text, local + b"image".len() - 1);
        }
    }
    found
}

fn starts_with(text: &[u8], at: usize, word: &[u8]) -> bool {
    text.get(at..)
        .and_then(|rest| rest.get(..word.len()))
        .is_some_and(|start| start.eq_ignore_ascii_case(word))
}

/// Where the local name starts, if a namespace prefix begins at `at`.
fn after_prefix(text: &[u8], at: usize) -> Option<usize> {
    let rest = text.get(at..)?;
    let first = rest.first()?;
    if !(first.is_ascii_alphabetic() || *first == b'_') {
        return None;
    }
    let length = rest
        .iter()
        .position(|&byte| !(byte.is_ascii_alphanumeric() || b"_.-".contains(&byte)))?;
    (rest.get(length) == Some(&b':')).then_some(at + length + 1)
}

fn spoil(text: &mut [u8], at: usize) -> bool {
    text.get_mut(at).map(|byte| *byte = b'_').is_some()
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

    fn finish(self, before: &[u8]) -> Result<Vec<u8>, Error> {
        let size = four_bytes(self.directory.len() as u64)?;
        let at = four_bytes(self.entries.len() as u64)?;
        let mut out =
            Vec::with_capacity(before.len() + self.entries.len() + self.directory.len() + 22);
        out.extend(before);
        out.extend(self.entries);
        out.extend(self.directory);
        out.extend(b"PK\x05\x06\x00\x00\x00\x00");
        out.extend(self.count.to_le_bytes());
        out.extend(self.count.to_le_bytes());
        out.extend(size);
        out.extend(at);
        out.extend([0; 2]);
        Ok(out)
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
            ["materials/Oak/material.xml", "model.dat", "meta/meta.dat"]
        );
        assert_eq!(copy[..4], bytes[..4]);
        assert_eq!(model(&copy).unwrap(), b"the model");
        let (_, zip) = container(&copy).unwrap();
        for (name, data) in [
            ("materials/Oak/material.xml", &b"<oak/>"[..]),
            ("meta/meta.dat", b"meta"),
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
    fn a_material_counts_twice() {
        let bytes = packed(&[
            ("materials/A/material.xml", &[0; 10], 10),
            ("materials/a/b/material.xml", &[0; 300], 300),
            ("model.dat", &[0; 20], 20),
        ]);
        let most = 2 * 10 + 2 * 300 + 20;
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
    fn an_entry_is_refused_only_past_a_thousand_times_its_packed_size() {
        let refused = |comp_size, uncomp_size| {
            let entry = ZipFileStat {
                index: 0,
                filename: b"materials/Oak/material.xml".to_vec(),
                comp_size,
                uncomp_size,
                crc32: 0,
                method: 8,
                bit_flag: 0,
                local_header_ofs: 0,
                external_attr: 0,
                is_directory: false,
            };
            sizes_refused(&entry, 1 << 20)
        };
        assert!(!refused(2000, 2_001_999));
        assert!(refused(2000, 2_002_000));
        assert!(refused(0, 1 << 20));
        assert!(!refused(1, (1 << 20) - 1));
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

    /// The one material of a file, and the picture OpenSKP finds for it.
    fn material(bytes: &[u8]) -> (openskp::Material, Option<Vec<u8>>) {
        let model = openskp::parse_skp(bytes, &openskp::ParseOptions::default()).unwrap();
        assert_eq!(model.materials.len(), 1);
        let material = model.materials[0].clone();
        let picture = material.texture.clone().and_then(|texture| texture.data);
        (material, picture)
    }

    #[test]
    fn a_material_reads_the_same_without_its_picture() {
        let oak = br#"<material name="Oak image" colorRed="10" colorGreen="20" colorBlue="30"
            ><texture textureFilename="oak.jpg" avgColor="1"/></material>"#;
        let bytes = packed(&[
            ("materials/Oak/oak.jpg", b"picture", 7),
            ("materials/Oak/material.xml", oak, oak.len() as u32),
            ("model.dat", &[0xff; 16], 16),
        ]);
        let copy = used_entries(&bytes, 1000).unwrap().unwrap();
        let (before, after) = (material(&bytes), material(&copy));
        assert_eq!(before.1.as_deref(), Some(&b"picture"[..]));
        assert_eq!(after.1, None);
        assert_eq!(
            (before.0.name, before.0.color),
            (after.0.name, after.0.color)
        );
    }

    #[test]
    fn a_picture_is_not_looked_for_outside_the_material() {
        for named in [
            r#"<texture textureFilename="../model.dat"/>"#,
            r#"<texture textureFilename = "model.dat"/>"#,
            r#"<TEXTURE TextureFileName='/model.dat'/>"#,
            r#"<texture/><images><image path="model.dat"/></images>"#,
            r#"<texture/><mat:images><mat:image path="./model.dat"/></mat:images>"#,
            r#"<texture/><IMAGE path="model.dat">"#,
        ] {
            let text = format!(r#"<material name="Oak" colorRed="10">{named}</material>"#);
            let bytes = packed(&[
                (
                    "materials/Oak/material.xml",
                    text.as_bytes(),
                    text.len() as u32,
                ),
                ("model.dat", &[0xff; 16], 16),
            ]);
            let copy = used_entries(&bytes, 1000).unwrap().unwrap();
            assert_eq!(material(&copy).1, None, "{named}");
        }
    }

    #[test]
    fn a_file_that_is_not_packed_is_left_alone() {
        assert_eq!(used_entries(b"\xff\xfe\xff\x0eold", 0), Ok(None));
    }
}
