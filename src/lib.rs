//! SketchUp (`.skp`) reader for Dutchman.
//!
//! [`read`] turns the bytes of a `.skp` file into a [`Document`]: planar faces with their holes,
//! grouped into bodies, parts (component definitions, each kept once), and placed instances.
//! Dutchman maps a [`Document`] into its own model behind its optional `import-skp` feature; this
//! crate knows nothing about Dutchman or SolidCraft.
//!
//! A file that is seen to be damaged, or could only be read in part, is refused with a clear error,
//! and so is a file without any faces. Not all damage can be seen. See the README for that, and
//! for what is not mapped yet.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::indexing_slicing
    )
)]

mod map;
mod merge;
mod records;
mod rigid;
mod tags;

use std::fmt;

/// A point or vector in millimeters.
pub type Point = [f64; 3];

/// A planar face: its outer boundary and any holes, each a closed loop of points in order
/// (the last point is not repeated). Holes run the other way around from the outer boundary.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub outer: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
    /// Base color as RGBA, if the face itself is painted on the side that shows: the outside of a
    /// closed body, or the front of an open one. An open face painted only on its back has that
    /// color, as faces are often drawn the wrong way around. An unpainted face takes the
    /// [`Instance::color`] it is placed with.
    pub color: Option<[u8; 4]>,
}

/// Faces that hang together through shared edges. Separate pieces of one group or component
/// definition are separate bodies.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    /// Neighboring faces in one plane are joined when they look the same.
    pub faces: Vec<Face>,
    /// Sealed hollows inside a closed body, each a closed shell whose faces look into the hollow.
    pub cavities: Vec<Vec<Face>>,
    /// True when the faces close into a watertight shell. An open body stays a surface body;
    /// holes are never patched to force a solid. The outer loops of a closed body run
    /// counterclockwise seen from outside.
    pub closed: bool,
    /// The SketchUp tag (layer) all faces around the outside have. `None` when they are untagged
    /// or differ.
    pub layer: Option<String>,
    /// Every face around the outside is hidden in SketchUp, directly or through its tag.
    pub hidden: bool,
}

impl Body {
    /// Every face, those of the cavities included.
    pub fn all_faces(&self) -> impl Iterator<Item = &Face> {
        self.faces.iter().chain(self.cavities.iter().flatten())
    }
}

/// A component definition (or a group's own geometry). Every instance of it shares this one copy.
/// It has no bodies when it only holds other components. A definition placed nowhere is left out.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub bodies: Vec<Body>,
}

/// A placement of a [`Part`]. `parent` is the instance it is nested in (`None` at the model
/// root); `transform` is relative to that parent, as a column-major 4x4 matrix in millimeters.
#[derive(Debug, Clone, PartialEq)]
pub struct Instance {
    pub part: usize,
    pub parent: Option<usize>,
    pub name: Option<String>,
    pub transform: [f64; 16],
    /// The SketchUp tag (layer) of this placement, if any.
    pub layer: Option<String>,
    /// This placement is hidden in SketchUp, directly or through its tag. What is nested in it is
    /// then out of sight too, but is marked only if it is hidden itself.
    pub hidden: bool,
    /// The paint on this placement, as RGBA. It colors the unpainted faces of its part and of
    /// everything nested in it, unless a placement nearer to the face is painted too.
    pub color: Option<[u8; 4]>,
}

/// What a `.skp` file holds, in millimeters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    pub parts: Vec<Part>,
    pub instances: Vec<Instance>,
    /// The part whose bodies sit at the model root, outside any instance, if there is loose
    /// geometry there.
    pub root: Option<usize>,
    /// Faces with a tag that could not be named, counted once per part. Files from before
    /// SketchUp 2021 give a face only the number of its tag, and the name is known when an edge
    /// has the same tag. Such a face has no [`Body::layer`], and shows even if its tag is hidden.
    pub unnamed_tags: usize,
}

/// Why a file was not read.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The file is not a readable SketchUp file (damaged, truncated, or another format).
    Unreadable(String),
    /// The file is larger than the caller allows.
    TooLarge { bytes: u64, limit: u64 },
    /// The file is packed, and unpacks to more than the caller allows.
    TooLargeUnpacked { bytes: u64, limit: u64 },
    /// Only part of the file could be read, so opening it would lose geometry. `unread` counts
    /// what is known to be missing: top-level objects that couldn't be read, or else groups that
    /// the file holds but places nowhere.
    Incomplete { unread: usize },
    /// The file describes more than the caller allows.
    TooComplex { what: &'static str, limit: u64 },
    /// The file has no body: it is empty, holds only things that are left out, or is damaged in a
    /// way that hides its contents.
    Empty,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreadable(why) => write!(f, "not a readable SketchUp file: {why}"),
            Error::TooLarge { bytes, limit } => {
                write!(f, "the file is {bytes} bytes, over the {limit}-byte limit")
            }
            Error::TooLargeUnpacked { bytes, limit } => write!(
                f,
                "the file unpacks to {bytes} bytes, over the {limit}-byte limit"
            ),
            Error::Incomplete { unread } => write!(
                f,
                "only part of the file could be read: {unread} objects are missing"
            ),
            Error::TooComplex { what, limit } => {
                write!(f, "the file has more than {limit} {what}")
            }
            Error::Empty => write!(
                f,
                "there is nothing to convert: no faces were found in the file"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// Limits the caller sets on a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: u64,
    /// The sizes of everything packed in the file, added up, each entry once. This limits what is
    /// packed, not what reading takes in memory. Files since SketchUp 2021 are ZIP containers, and
    /// older files are not packed.
    pub max_unpacked_bytes: u64,
    /// Placed components, counting each one inside every copy of what holds it.
    pub max_instances: usize,
    /// Bytes of names over all placed components.
    pub max_name_bytes: usize,
    /// Memory for the copies [`Document::with_rigid_placements`] makes of parts at other scales.
    pub max_copied_bytes: usize,
    /// How deep components may nest.
    pub max_depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            max_bytes: 1 << 30,
            max_unpacked_bytes: 1 << 30,
            max_instances: 1_000_000,
            max_name_bytes: 64 << 20,
            max_copied_bytes: 1 << 30,
            max_depth: 100,
        }
    }
}

/// Read a `.skp` file. Never panics on bad input.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Document, Error> {
    let size = bytes.len() as u64;
    if size > limits.max_bytes {
        return Err(Error::TooLarge {
            bytes: size,
            limit: limits.max_bytes,
        });
    }
    let stopped = |_| Error::Unreadable("the reader stopped on this file".into());
    let unpacked = std::panic::catch_unwind(|| unpacked_bytes(bytes)).map_err(stopped)?;
    if unpacked > limits.max_unpacked_bytes {
        return Err(Error::TooLargeUnpacked {
            bytes: unpacked,
            limit: limits.max_unpacked_bytes,
        });
    }
    let parsed =
        std::panic::catch_unwind(|| openskp::parse_skp(bytes, &openskp::ParseOptions::default()))
            .map_err(stopped)?;
    let model = parsed.map_err(|e| Error::Unreadable(e.to_string()))?;
    let document = map::document(&model, limits)?;
    drop(model);
    // OpenSKP can read a damaged file as a model with nothing in it, and says nothing that tells
    // it apart from an empty one.
    if document.parts.iter().all(|part| part.bodies.is_empty()) {
        return Err(Error::Empty);
    }
    // OpenSKP drops a record that runs past the one that holds it, with everything after it
    // there, and says nothing.
    if !std::panic::catch_unwind(|| records_fit(bytes)).map_err(stopped)? {
        return Err(Error::Unreadable(
            "a record in the model runs past the one that holds it".into(),
        ));
    }
    Ok(document)
}

/// The ZIP container of a packed file, found and read as OpenSKP does, with its own ZIP reader.
fn container(bytes: &[u8]) -> Option<openskp::zip::ZipArchive<'_>> {
    let start = bytes
        .windows(4)
        .take(4096)
        .position(|window| window == b"PK\x03\x04")?;
    openskp::zip::ZipArchive::new(bytes.get(start..)?).ok()
}

/// Whether the records of a packed file's model fill one another exactly. True for a file that
/// has no such model.
fn records_fit(bytes: &[u8]) -> bool {
    let Some(zip) = container(bytes) else {
        return true;
    };
    let model = zip.locate(b"model.dat");
    let Some(model) = model.and_then(|index| zip.extract(index).ok()) else {
        return true;
    };
    // Past 4 GiB the lengths wrap around, which this does not follow.
    u32::try_from(model.len()).is_err() || records::fit(&model)
}

/// The sizes the ZIP container states for its entries, added up, or 0 without a container. OpenSKP
/// never unpacks an entry past its stated size.
fn unpacked_bytes(bytes: &[u8]) -> u64 {
    let Some(zip) = container(bytes) else {
        return 0;
    };
    let mut total = 0u64;
    for index in 0..zip.len() as u32 {
        let Ok(entry) = zip.stat(index) else {
            continue;
        };
        if entry.is_directory {
            continue;
        }
        // Entries are unpacked by name, so entries that share a name all unpack the same one.
        let named = zip.locate(&entry.filename);
        let named = named.and_then(|index| zip.stat(index).ok());
        total = total.saturating_add(named.unwrap_or(entry).uncomp_size);
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn random_bytes_are_refused_cleanly() {
        let bytes: Vec<u8> = (0..4096u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 24) as u8)
            .collect();
        assert!(matches!(
            read(&bytes, &Limits::default()),
            Err(Error::Unreadable(_))
        ));
    }

    #[test]
    fn empty_and_truncated_input_is_refused_cleanly() {
        assert!(matches!(
            read(&[], &Limits::default()),
            Err(Error::Unreadable(_))
        ));
        assert!(matches!(
            read(b"PK\x03\x04", &Limits::default()),
            Err(Error::Unreadable(_))
        ));
    }

    /// A SketchUp header and a ZIP container. Each entry has a name, its packed bytes, and the
    /// size it states. It is stored as is when that is the number of bytes, and deflated if not.
    fn packed(entries: &[(&str, &[u8], u32)]) -> Vec<u8> {
        let (mut zip, mut directory) = (Vec::new(), Vec::new());
        let short = |out: &mut Vec<u8>, value: usize| out.extend((value as u16).to_le_bytes());
        let long = |out: &mut Vec<u8>, value: usize| out.extend((value as u32).to_le_bytes());
        for &(name, data, size) in entries {
            let method = if size as usize == data.len() { 0 } else { 8 };
            let at = zip.len();
            zip.extend(b"PK\x03\x04");
            zip.extend([0u8; 22]);
            short(&mut zip, name.len());
            short(&mut zip, 0);
            zip.extend(name.as_bytes());
            zip.extend(data);

            directory.extend(b"PK\x01\x02");
            // Versions, flags, method, time, and date.
            for value in [20, 20, 0, method, 0, 0] {
                short(&mut directory, value);
            }
            long(&mut directory, openskp::zip::crc32(data) as usize);
            long(&mut directory, data.len());
            long(&mut directory, size as usize);
            short(&mut directory, name.len());
            // Extra field, comment, disk, and attributes.
            directory.extend([0u8; 12]);
            long(&mut directory, at);
            directory.extend(name.as_bytes());
        }
        let at = zip.len();
        zip.extend(&directory);
        zip.extend(b"PK\x05\x06");
        for value in [0, 0, entries.len(), entries.len()] {
            short(&mut zip, value);
        }
        long(&mut zip, directory.len());
        long(&mut zip, at);
        short(&mut zip, 0);
        [&[0xff, 0xfe, 0xff, 0x0e][..], &zip].concat()
    }

    fn unpacked_to(limit: u64) -> Limits {
        Limits {
            max_unpacked_bytes: limit,
            ..Limits::default()
        }
    }

    #[test]
    fn a_small_file_that_unpacks_past_the_limit_is_refused_before_parsing() {
        let bytes = packed(&[("model.dat", &[0], 100_000), ("other", &[0], 100_000)]);
        assert_eq!(
            read(&bytes, &unpacked_to(150_000)),
            Err(Error::TooLargeUnpacked {
                bytes: 200_000,
                limit: 150_000
            })
        );
    }

    #[test]
    fn entries_that_share_a_name_count_as_what_is_unpacked_for_it() {
        // The name finds the second entry, so that one is unpacked twice.
        let bytes = packed(&[("a", &[0], 10), ("A", &[0], 3000)]);
        assert_eq!(
            read(&bytes, &unpacked_to(4096)),
            Err(Error::TooLargeUnpacked {
                bytes: 6000,
                limit: 4096
            })
        );
    }

    #[test]
    fn a_damaged_file_that_reads_as_empty_is_refused() {
        // The first record claims more bytes than there are, so OpenSKP reads none.
        let bytes = packed(&[("model.dat", &[0xff; 16], 16)]);
        assert_eq!(read(&bytes, &unpacked_to(16)), Err(Error::Empty));
    }

    #[test]
    fn a_file_over_the_limit_is_refused_before_parsing() {
        let limits = Limits {
            max_bytes: 4,
            ..Limits::default()
        };
        assert_eq!(
            read(&[0; 8], &limits),
            Err(Error::TooLarge { bytes: 8, limit: 4 })
        );
    }
}
