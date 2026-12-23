# dutchman-skp

A SketchUp (`.skp`) reader for [Dutchman](https://github.com/dutchman-cad/dutchman), written in Rust.
It turns a `.skp` file into planar faces with their holes, grouped into bodies, parts (component
definitions, each kept once), and placed instances, in millimeters. Dutchman maps that into its own
model behind an optional `import-skp` feature, so SketchUp files open in Dutchman and, through the
Dutchman plugin, in SolidCraft.

It builds on the native Rust reader of [OpenSKP](https://github.com/iamahsanmehmood/openskp) (MIT).

## Status

Early. `dutchman_skp::read` returns planar faces with their holes, bodies marked closed or open,
each component once, and every placement with its transform, in millimeters. A file that is seen to be damaged,
or could only be read in part, is refused with a clear error. So is a file without any faces, and
one that is too large, packed or unpacked. Not all damage can be seen: some leaves a file that reads
as complete with less in it. `tests/damaged.rs` lists the known cases.

Tags (layers) come with their names, and what is hidden, directly or through its tag, is marked. In
files from before SketchUp 2021 the name of a face's tag is known only when an edge has the same
tag. The reader counts the faces where it isn't.

Paint comes as a color with its opacity, on the side of a face that shows, or on a whole placement.
Textures are left out, and only their base color is kept.

Neighboring faces that lie in one plane and look the same come as one face.
Round shapes come as flat faces. `read_with` with `Options { cylinders: true }` also reports right
circular cylinders, full and partial, in `Body::cylinders`, with the faces each one stands for and
the points of its two rims, so that the faces beside it can take the same arcs. A cylinder is
reported only where the file states two arcs of one radius on one axis, joined by faces with soft
or smooth edges that turn at most 30 degrees each, with every corner on its arc, flat ends, and no
edge of the same body between the facets and the true surface. Of two cylinders of one body with
parallel axes, neither is reported when their true circles cross, or one enters the space between
the other's facets and surface. With other axes, both are left out unless their boxes are apart or
one is inside the other. A face that reaches into that space with no edge there, and other bodies,
are not checked. The facets lie inside the true surface, by at most
3.4% of the radius, and 0.86% at SketchUp's usual 24 sides to a circle;
`Cylinder::volume_change` gives the difference in volume. Cones and spheres are not reported.
SketchUp 3 files have no soft edges to go by, so none are found in them.

Imported pictures are left out. The plan is in the
[spec issue](https://github.com/dutchman-cad/skp/issues/1). Help is welcome.

## Running the tests

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`tests/fixtures.rs` runs every `.skp` in `tests/fixtures/` against its expected file. See
[tests/fixtures/README.md](tests/fixtures/README.md) for the format and which files may go there.

## License

Apache-2.0, like Dutchman's own crates. OpenSKP is MIT; see [ATTRIBUTION.md](ATTRIBUTION.md).
Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
