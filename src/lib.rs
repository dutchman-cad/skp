//! SketchUp (`.skp`) reader for Dutchman.
//!
//! [`read`] turns the bytes of a `.skp` file into a [`Document`]: planar faces with their holes,
//! grouped into bodies, parts (component definitions, each kept once) and placed instances.
//! Dutchman maps a [`Document`] into its own model behind its optional `import-skp` feature; this
//! crate knows nothing about Dutchman or SolidCraft.
//!
//! Status: the file is parsed and checked (a damaged file is refused with a clear error), but the
//! mapping to a [`Document`] is not written yet, so a readable file returns
//! [`Error::NotImplemented`]. See the README for how to help.

use std::fmt;

/// A point or vector in millimeters.
pub type Point = [f64; 3];

/// A planar face: its outer boundary and any holes, each a closed loop of points in order
/// (the last point is not repeated).
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub outer: Vec<Point>,
    pub holes: Vec<Vec<Point>>,
    /// Base color as RGBA, if the face or its instance is painted.
    pub color: Option<[u8; 4]>,
}

/// Faces that belong together: the loose geometry of one group or component definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Body {
    pub faces: Vec<Face>,
    /// True when the faces close into a watertight shell. An open body stays a surface body;
    /// holes are never patched to force a solid.
    pub closed: bool,
    /// The SketchUp tag (layer) name, if any.
    pub layer: Option<String>,
    /// Hidden in SketchUp, directly or through its tag.
    pub hidden: bool,
}

/// A component definition (or a group's own geometry). Every instance of it shares this one copy.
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
    pub hidden: bool,
}

/// What a `.skp` file holds, in millimeters.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Document {
    pub parts: Vec<Part>,
    pub instances: Vec<Instance>,
    /// The part whose bodies sit at the model root, outside any instance, if there is loose
    /// geometry there.
    pub root: Option<usize>,
}

/// Why a file was not read.
#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// The file is not a readable SketchUp file (damaged, truncated, or another format).
    Unreadable(String),
    /// The file is larger than the caller allows.
    TooLarge { bytes: u64, limit: u64 },
    /// The file parsed, but this step of the mapping is not written yet.
    NotImplemented(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unreadable(why) => write!(f, "not a readable SketchUp file: {why}"),
            Error::TooLarge { bytes, limit } => {
                write!(f, "the file is {bytes} bytes, over the {limit}-byte limit")
            }
            Error::NotImplemented(what) => write!(f, "not implemented yet: {what}"),
        }
    }
}

impl std::error::Error for Error {}

/// Limits the caller sets on a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits { max_bytes: 1 << 30 }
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
    let parsed =
        std::panic::catch_unwind(|| openskp::parse_skp(bytes, &openskp::ParseOptions::default()))
            .map_err(|_| Error::Unreadable("the reader stopped on this file".into()))?;
    let _model = parsed.map_err(|e| Error::Unreadable(e.to_string()))?;
    Err(Error::NotImplemented(
        "mapping SketchUp faces, groups and components to a Document",
    ))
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

    #[test]
    fn a_file_over_the_limit_is_refused_before_parsing() {
        let limits = Limits { max_bytes: 4 };
        assert_eq!(
            read(&[0; 8], &limits),
            Err(Error::TooLarge { bytes: 8, limit: 4 })
        );
    }
}
