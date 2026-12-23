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
- `unnamed_tags`: optional; faces whose tag has no known name, 0 if left out.

The fields below are optional and checked only when given. A box is a min and a max corner in
millimeters, in the part's own coordinates. Lists per body follow the order of `closed`, and lists
per instance the order of the instances.

- `cavities`: the number of cavities in each body.
- `body_bboxes`, `cavity_bboxes`, `hole_bboxes`: a box around each body's outer shell, each cavity,
  and each hole in a face.
- `body_hidden`, `body_tags`, `instance_hidden`, `instance_tags`: hidden or not, and the tag or
  `null`.
- `parents`: the instance each instance is nested in, or `null`.
- `transforms`: for each instance, relative to its parent, where the x, y, and z axes point, and
  then the origin in millimeters.
- `instance_colors`: the paint on each instance as RGBA, or `null`.
- `face_colors`: every painted face, as its `rgba` and `bbox`, in any order.
- `rigid_parts`: parts once every placement is a rotation and a move.
- `unit`: the unit the file shows lengths in, such as `Millimeter`.

The bounding box is checked a second time with every placement made rigid.

Write the expected values by hand from what SketchUp shows (Entity Info, Model Info > Statistics),
not from this reader's output. For a file made in code, work them out from its dimensions.

Files we make ourselves are written by `tests/make_fixtures.rs` with OpenSKP's writer, and a test
checks that each saved file is what that code writes. To add or change one, edit that file and run
`UPDATE_FIXTURES=1 cargo test --test make_fixtures`.

OpenSKP's writer writes the format from before SketchUp 2021 only. The files named `packed-*` are
in the later one, a ZIP container. `tests/make_packed_fixtures.rs` writes them record by record,
with the writer in `tests/common/`, and checks them the same way. To add or change one, edit that
file and run `UPDATE_FIXTURES=1 cargo test --test make_packed_fixtures`. What the records mean is
taken from OpenSKP's reader, so these files show that we read what it reads, not that SketchUp
writes it so.

## Which files may go here

Only files you made yourself and release as CC0, or public files under CC0 or another permissive
license. Add a row below for each one with its source and license. Never add a file someone sent
privately, a client's or employer's model, or anything whose license you can't state.

| File | Source | License |
|---|---|---|
| `box-group.skp` | Ours, written by `tests/make_fixtures.rs`: a 100 x 60 x 40 mm box in a group moved by 10, 20, 30 mm | CC0-1.0 |
| `holed-plate.skp` | Ours, written by `tests/make_fixtures.rs`: a 90 x 50 x 8 mm plate with a 24-sided hole through it | CC0-1.0 |
| `three-blocks.skp` | Ours, written by `tests/make_fixtures.rs`: one 30 x 20 x 10 mm component placed three times | CC0-1.0 |
| `nested-turns.skp` | Ours, written by `tests/make_fixtures.rs`: a 10 x 4 x 2 mm box nested three deep, turned at each level | CC0-1.0 |
| `mirrored-and-scaled.skp` | Ours, written by `tests/make_fixtures.rs`: a wedge placed as it is, mirrored, and at two other scales | CC0-1.0 |
| `open-box.skp` | Ours, written by `tests/make_fixtures.rs`: a 60 x 35 x 20 mm box without its top | CC0-1.0 |
| `hollow-box.skp` | Ours, written by `tests/make_fixtures.rs`: an 80 x 60 x 40 mm box with a sealed hollow | CC0-1.0 |
| `hidden-and-tagged.skp` | Ours, written by `tests/make_fixtures.rs`: boxes hidden by their group or a tag, and tagged bodies | CC0-1.0 |
| `painted.skp` | Ours, written by `tests/make_fixtures.rs`: a box with painted faces and a box in a painted group | CC0-1.0 |
| `two-boxes.skp` | Ours, written by `tests/make_fixtures.rs`: two separate boxes in one group | CC0-1.0 |
| `packed-box-group.skp` | Ours, written by `tests/make_packed_fixtures.rs`: a 100 x 60 x 40 mm box in a group moved by 10, 20, 30 mm, in a file that shows millimeters | CC0-1.0 |
| `packed-mirrored-and-scaled.skp` | Ours, written by `tests/make_packed_fixtures.rs`: a 30 x 20 x 10 mm component placed as it is, and mirrored and scaled | CC0-1.0 |
| `packed-nested-turns.skp` | Ours, written by `tests/make_packed_fixtures.rs`: the box of `nested-turns.skp`, nested three deep in the same way | CC0-1.0 |
| `packed-tagged-plate.skp` | Ours, written by `tests/make_packed_fixtures.rs`: a 90 x 50 x 8 mm plate with a 24-sided hole, a tag, and a painted top | CC0-1.0 |

## The arithmetic

All lengths are in millimeters.

### `holed-plate.skp`

- Faces: 6 for the plate, of which the bottom and the top have the hole, and 24 walls: 30. All
  hang together, so there is one closed body with no cavity.
- Hole: center (25, 20), radius 12. With 24 sides from angle 0 there is a corner every 15 degrees,
  so there are corners at 0, 90, 180, and 270. It spans x 25 - 12 = 13 to 25 + 12 = 37, and y
  20 - 12 = 8 to 20 + 12 = 32, at z 0 and again at z 8.

### `three-blocks.skp`

A 30 x 20 x 10 block at (0, 0, 0), (100, 0, 0), and (0, 70, 5). One part with 6 faces, three
instances. x ends at 100 + 30 = 130, y at 70 + 20 = 90, and z at 5 + 10 = 15.

### `nested-turns.skp`

Three parts (the assembly, the arm, and the tip), of which only the tip has faces. A quarter turn
counterclockwise takes (x, y, z) to (z, y, -x) about y, to (x, -z, y) about x, and to (-y, x, z)
about z. The box starts as x 0..10, y 0..4, z 0..2.

| Step | x | y | z |
|---|---|---|---|
| Turn about y | 0..2 | 0..4 | -10..0 |
| Move by (5, 7, 9) | 5..7 | 7..11 | -1..9 |
| Turn about x | 5..7 | -9..1 | 7..11 |
| Move by (40, 50, 60) | 45..47 | 41..51 | 67..71 |
| Turn about z | -51..-41 | 45..47 | 67..71 |
| Move by (100, 200, 300) | 49..59 | 245..247 | 367..371 |

### `mirrored-and-scaled.skp`

The wedge spans 30 x 20 x 10 and has 5 faces: two triangles and three rectangles. A scale applies
to the wedge, not to the move.

| Scale | Move | x | y | z |
|---|---|---|---|---|
| none | (0, 0, 0) | 0..30 | 0..20 | 0..10 |
| (-1, 1, 1) | (-50, 5, 0) | -80..-50 | 5..25 | 0..10 |
| (2, 2, 2) | (100, 0, 0) | 100..160 | 0..40 | 0..20 |
| (1.5, 3, 0.5) | (0, 100, 40) | 0..45 | 100..160 | 40..45 |

Together: x -80..160, y 0..160, z 0..45. With rigid placements, the plain and the mirrored wedge
share a part, and each of the other two scales has its own: 3 parts.

### `open-box.skp`

6 faces less the top: 5. The four edges of the top have one face each, so the body is open. The
walls still reach z 20.

### `hollow-box.skp`

The hollow starts at (10, 5, 8) and ends at (10 + 50, 5 + 40, 8 + 20) = (60, 45, 28), inside
80 x 60 x 40. 6 faces outside and 6 inside: one closed body with one cavity, 12 faces.

### `hidden-and-tagged.skp`

`Frame` is on and `Notes` is switched off. A group that is hidden, or on a hidden tag, is a hidden
instance. Its faces are not hidden themselves. Faces on `Notes` make their body hidden.

| Box | From | To | Instance hidden | Instance tag | Body hidden | Body tag |
|---|---|---|---|---|---|---|
| Hidden group | (0, 0, 0) | (10, 20, 30) | yes | none | no | none |
| Group on `Notes` | (50, 0, 0) | (65, 10, 5) | yes | `Notes` | no | none |
| Faces on `Frame` | (0, 60, 0) | (25, 72, 8) | no | none | no | `Frame` |
| Faces on `Notes` | (90, 40, 0) | (96, 47, 9) | no | none | yes | `Notes` |

Four boxes of 6 faces: 24. Hidden ones still count in the bounding box: x 0..96, y 0..72, z 0..30.

### `painted.skp`

- The top of the 40 x 25 x 15 box is at z 15, and its far x end at x 40. Those two are painted.
  The paint on the back of the bottom is inside a closed body, so the bottom has no color.
- Opacity 1 is 255. Opacity 0.25 is 0.25 x 255 = 63.75, which rounds to 64.
- The green group moves a 20 x 10 x 5 box by 60 along x, so x ends at 80. The paint is on the
  instance, and its faces have none.

### `two-boxes.skp`

One group, two closed bodies of 6 faces each. The second box starts at (50, 5, 2) and ends at
(50 + 15, 5 + 25, 2 + 35) = (65, 30, 37).

### `packed-mirrored-and-scaled.skp`

The box spans 30 x 20 x 10. The second placement scales it by (-2, 1.5, 1) and moves it by
(-10, 40, 5): x from -10 - 60 = -70 to -10, y from 40 to 40 + 30 = 70, and z from 5 to 15.
Together with the first: x -70..30, y 0..70, z 0..15. With rigid placements the second one needs a
part of its own, at twice the length and 1.5 times the width: 2 parts.

### `packed-nested-turns.skp`

The same boxes and placements as in `nested-turns.skp`, so the same values.

### `packed-tagged-plate.skp`

The plate and its hole are those of `holed-plate.skp`. It is loose geometry at the model root, so
there is one part and no instance. Every face has the tag `Cover`, so the body has it, and only the
top, at z 8, is painted: (200, 10, 20), opaque.

### Volumes

In cubic millimeters, every placed closed body together. A mirrored one counts as positive.

| File | Volume |
|---|---|
| `box-group.skp`, `packed-box-group.skp` | 100 x 60 x 40 = 240,000 |
| `holed-plate.skp`, `packed-tagged-plate.skp` | 90 x 50 x 8 = 36,000, less 8 times the hole, 24 triangles of 12 x 12 x sin(15 degrees) / 2 = 447.2393: 32,422.0855 |
| `three-blocks.skp` | 30 x 20 x 10 = 6,000, times 3: 18,000 |
| `nested-turns.skp`, `packed-nested-turns.skp` | 10 x 4 x 2 = 80 |
| `hollow-box.skp` | 80 x 60 x 40 = 192,000, less 50 x 40 x 20 = 40,000: 152,000 |
| `two-boxes.skp` | 30 x 20 x 10 = 6,000 and 15 x 25 x 35 = 13,125: 19,125 |
| `hidden-and-tagged.skp` | 10 x 20 x 30 = 6,000, 15 x 10 x 5 = 750, 25 x 12 x 8 = 2,400, and 6 x 7 x 9 = 378: 9,528 |
| `painted.skp` | 40 x 25 x 15 = 15,000 and 20 x 10 x 5 = 1,000: 16,000 |
| `mirrored-and-scaled.skp` | The wedge is 30 x 20 x 10 / 2 = 3,000, times 1 + 1 + 8 + 2.25: 36,750 |
| `packed-mirrored-and-scaled.skp` | 30 x 20 x 10 = 6,000, times 1 + 3: 24,000 |
