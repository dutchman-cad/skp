# Test files

Every `.skp` here is read by `tests/fixtures.rs` and checked against the `.expected.json` beside
it:

```json
{
  "parts": 1,
  "instances": 1,
  "faces": 6,
  "bbox": [[0, 0, 0], [100, 100, 100]],
  "closed": [true],
  "tolerance_mm": 0.01
}
```

- `parts`: component definitions and groups, each counted once, plus one for loose geometry at the
  model root.
- `instances`: every placement, nested ones included.
- `faces`: faces over every body of every part, counted once per part, not once per instance.
- `bbox`: the bounding box of every placed face, in millimeters, as min and max corners.
- `closed`: closed (`true`) or open (`false`) for each body, in the order the reader returns them.
- `tolerance_mm`: optional; 0.01 if left out.

Write the expected values by hand from what SketchUp shows (Entity Info, Model Info > Statistics),
not from this reader's output. For a file made in code, work them out from its dimensions.

Files we make ourselves are written by `tests/make_fixtures.rs` with OpenSKP's writer, and a test
checks that each saved file is what that code writes. To add or change one, edit that file and run
`UPDATE_FIXTURES=1 cargo test --test make_fixtures`.

## Which files may go here

Only files you made yourself and release as CC0, or public files under CC0 or another permissive
license. Add a row below for each one with its source and license. Never add a file someone sent
privately, a client's or employer's model, or anything whose license you can't state.

| File | Source | License |
|---|---|---|
| `box-group.skp` | Ours, written by `tests/make_fixtures.rs`: a 100 x 60 x 40 mm box in a group moved by 10, 20, 30 mm | CC0-1.0 |
