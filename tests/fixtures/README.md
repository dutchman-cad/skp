# Test files

Every `.skp` here is read by `tests/fixtures.rs` and checked against the `.expected.json` beside
it:

```json
{
  "faces": 6,
  "bbox": [[0, 0, 0], [100, 100, 100]],
  "closed": [true],
  "tolerance_mm": 0.01
}
```

- `faces`: faces over every body of every part, counted once per part, not once per instance.
- `bbox`: the bounding box of every placed face, in millimeters, as min and max corners.
- `closed`: closed (`true`) or open (`false`) for each body, in the order the reader returns them.
- `tolerance_mm`: optional; 0.01 if left out.

Write the expected values by hand from what SketchUp shows (Entity Info, Model Info > Statistics),
not from this reader's output.

## Which files may go here

Only files you made yourself and release as CC0, or public files under CC0 or another permissive
licence. Add a row below for each one with its source and licence. Never add a file someone sent
privately, a client's or employer's model, or anything whose licence you can't state.

There are no fixtures yet. The first PR that maps a file should add one: a small box group saved
from SketchUp, with its expected file.

| File | Source | Licence |
|---|---|---|
