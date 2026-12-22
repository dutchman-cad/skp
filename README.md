# dutchman-skp

A SketchUp (`.skp`) reader for [Dutchman](https://github.com/dutchman-cad/dutchman), written in Rust.
It turns a `.skp` file into planar faces with their holes, grouped into bodies, parts (component
definitions, each kept once) and placed instances, in millimeters. Dutchman maps that into its own
model behind an optional `import-skp` feature, so SketchUp files open in Dutchman and, through the
Dutchman plugin, in SolidCraft.

It builds on the native Rust reader of [OpenSKP](https://github.com/iamahsanmehmood/openskp) (MIT).

## Status

Early. `dutchman_skp::read` returns planar faces with their holes, bodies marked closed or open,
each component once, and every placement with its transform, in millimeters. A damaged file, or one
that could only be read in part, is refused with a clear error.

Not done yet: tags (layers), hidden objects other than hidden placements, colors, and merging
coplanar faces. A sealed cavity inside a body is returned as a body of its own. Until then a hidden face is returned like any other.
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
