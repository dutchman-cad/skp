# Checking the reader

## The test files

The `.skp` files in [tests/fixtures/](../tests/fixtures/README.md) are made in code, so that anybody
can see what is in them:

| Files | Written by | Format |
|---|---|---|
| all but `packed-*` | `tests/make_fixtures.rs`, with OpenSKP's writer | before SketchUp 2021 |
| `packed-*` | `tests/make_packed_fixtures.rs`, record by record, with `tests/common/mod.rs` | since SketchUp 2021 |

These tests check them:

- `tests/make_fixtures.rs` and `tests/make_packed_fixtures.rs` check that each saved file is, byte
  for byte, what the code writes.
- `tests/fixtures.rs` reads every `.skp` in the folder and checks it against the `.expected.json`
  beside it, as read and with rigid placements.

What the records of the newer format mean is taken from OpenSKP's reader. So the `packed-*` files
show that we read what OpenSKP reads, and not that SketchUp writes it so. The files listed in
[tests/public-files/](../tests/public-files/README.md) were made by others, and are for that.

## Add a test file

1. Write a function that returns the bytes, in one of the two `make_*` files. Give lengths in
   millimeters and turn them into inches with `mm`, as the others do. In `make_fixtures.rs`, start
   with `new_file()`, which makes the IDs the same each time.
2. Add its name and the function to `FIXTURES` in that file.
3. Work out by hand what the reader should give, and write it to `your-file.expected.json`. Do not
   copy what the reader prints: then the test would only show that nothing changed.
4. Write the file:

   ```sh
   UPDATE_FIXTURES=1 cargo test --test make_fixtures           # or make_packed_fixtures
   ```

   This writes all files of that program again. `git status` should show only yours. If it shows
   others, the code that they share has changed, or OpenSKP's writer has.
5. Run `cargo test --test fixtures`.
6. Add a row to the table in `tests/fixtures/README.md`, with the source and the license, and show
   the arithmetic there.

An expected file needs `parts`, `instances`, `faces`, `bbox`, and `closed`. The README there
explains the other fields, which are checked only when they are given. One it does not explain is
`volume`: the volume of every placed closed body together, in cubic millimeters, with cavities and
holes taken off. It is checked to a millionth. A field with a wrong name fails the test.

A shape that needs no file is easier to test in the module it is about: see `shape`, `corners`, and
`box_faces` in the tests of `src/map.rs`. A damaged file belongs in `tests/damaged.rs`, which makes
the damage in code.

Never add a file that somebody sent you, or one whose license you can't state. When a private file
reads wrongly, find what it is about it, and make a small file with the same thing in it.

## Look at one file

```sh
cargo run -q --release --example describe -- file.skp    # counts and sizes, no names
cargo run -q --release --example why_open -- file.skp    # why each open body is open
cargo run -q --release --example using -- file.skp       # triangles, colors, and solids
cargo run -q --release --example options -- file.skp     # true shapes, outlines, lines, and scenes
```

`why_open` prints the names of files and parts. The others do not, unless you give `describe` the
`--names` flag.

## Compare two versions

Do this when you change what the reader makes of a file, or move to another OpenSKP. You need a
folder of `.skp` files outside the repository. `tests/public-files/fetch.py` fills one with public
files.

1. Check out the old version beside yours:

   ```sh
   git worktree add ../skp-before main
   ```

2. Make a table with each. `FOLDER` is the full path to the files:

   ```sh
   (cd ../skp-before && DUTCHMAN_SKP_FILES=FOLDER cargo test --release --test table table -- \
       --ignored --nocapture) | grep '^| ' | sed 's/ [0-9]* |$//' > before.txt
   DUTCHMAN_SKP_FILES=FOLDER cargo test --release --test table table -- \
       --ignored --nocapture | grep '^| ' | sed 's/ [0-9]* |$//' > after.txt
   ```

   The `sed` takes out the last column, which is the time in milliseconds and differs each time.
3. Compare them:

   ```sh
   diff before.txt after.txt
   ```

4. For each file that differs, compare what `describe` says in both. It has more counts than the
   table: open bodies by reason, faults, colors, tags, and hidden things.
5. Take the old one away with `git worktree remove ../skp-before`.

A row has the numbers of parts, of placements, and of placed faces and bodies, closed and open, and
the size of the model. The test also fails when rigid placements change the size or the number of
open and closed bodies.

Things to look for:

- **More faces, the same size:** faces that were joined are not, or bent ones are split now.
- **Fewer faces, the same size:** more is joined, or something is lost. Compare what
  `describe` says is not read.
- **Closed bodies that became open:** `why_open` gives the reasons.
- **Another size:** nearly always a mistake, in the one or the other.
- **Files that are refused now, or no longer:** read the error. A file that was read in part before
  should be refused.

The tables have the names of the files in them. Do not post one of private files, and keep both out
of the repository.

To check the public files against what the list says of them, run `listed_files` as
[tests/public-files/README.md](../tests/public-files/README.md) explains. A change that
changes a listed size has to change the list too.

## When OpenSKP changes

Some code repeats what OpenSKP does, and has to be held against the new version by hand:

- `src/header.rs`: which files are read as older ones.
- `src/records.rs`: which records hold other records.
- `src/face_count.rs`: what the record of a face starts with in older files.
- `src/dimensions.rs`: which of two fields has the frame of a dimension, in each format.
- `src/notes.rs`: how a text that is fixed to the screen is told from one that is not.
- `src/scene_folders.rs`: how scenes are found, and in which order.
- `src/packed.rs`: how a material's picture is looked for, which entries are read, and which sizes
  are refused.

Change the commit in `Cargo.toml`, `Cargo.lock`, and `ATTRIBUTION.md` together. Then compare the two
versions as above.

## Look for crashes

`tests/changed_bytes.rs` changes bytes at random, from a seed, and checks that what is read holds
together. A failure names the file, the seed, and the step, so that it can be run again:

```sh
CHANGED_BYTES_STEPS=100000 cargo test --release --test changed_bytes      # longer
CHANGED_BYTES_SEED=2 cargo test --release --test changed_bytes            # other changes
CHANGED_BYTES_ONLY=name:step cargo test --release --test changed_bytes    # one case
```

Four more tests make their files at random:

- `tests/random_models.rs` makes models, writes them in both formats, reads them, and compares the
  result with what went in.
- `tests/random_options.rs` does the same for `slabs`, `cells`, and `sew`: rings pulled straight up,
  towers with walls inside, and solids written in many pieces.
- `tests/random_rounds.rs` does it for `cylinders`, and for the arcs of `slabs`: rods with steps,
  tapers, bores, and countersinks.
- `tests/random_damage.rs` damages such files, and checks that reading ends in time, within bounds
  of memory, and without a panic, both without any option and with all of them.

A usual run takes seconds. These run longer, and a failure names its seed:

```sh
RANDOM_MODELS_SECONDS=60 cargo test --release --test random_models -- --ignored --nocapture
RANDOM_MODELS_SECONDS=60 cargo test --release --test random_options -- --ignored --nocapture
RANDOM_MODELS_SECONDS=60 cargo test --release --test random_rounds -- --ignored --nocapture
RANDOM_DAMAGE_SECONDS=60 cargo test --release --test random_damage -- --ignored --nocapture
RANDOM_MODELS_SEED=2 RANDOM_MODELS_SECONDS=0 \
    cargo test --release --test random_models -- --ignored --nocapture    # one model
```

## Keep this guide true

`tests/guide.rs` compares these pages with the code. It fails when a page shows code that its
example doesn't have, names a constant that is gone, or leaves out a constant, a limit, an option, a
reason, or a count. It can't tell whether a sentence is right. So whoever changes a number or a rule
in `src/` looks for it here, too.
