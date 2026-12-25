# Limits

A `.skp` file can come from anybody, and a small one can describe a very large model. So reading has
limits that the caller sets, and fixed bounds in the code. Past a limit, the file is refused. Past
most fixed bounds, the file opens and some of the finer work is left out.

## The limits you set

These are the fields of `Limits`.

| Field | Default | What counts | Past it |
|---|---|---|---|
| `max_bytes` | 1 GiB | The file as given | `TooLarge`, before anything is read |
| `max_unpacked_bytes` | 1 GiB | What parsing may unpack: the model, `meta/meta.dat`, and each material twice. The sizes are those the file states | `TooLargeUnpacked`, before the model is unpacked. Older files are not packed, so it does nothing for them |
| `max_instances` | 1,000,000 | Placements, each inside every copy of what holds it. Imported pictures count too | `TooComplex`: "placed components" |
| `max_name_bytes` | 64 MiB | Names, descriptions, texts, and tags, those of materials and scenes included, and all of them again for each placement that has them. The names and texts of attributes too, when those are asked for | `TooComplex`: "bytes of names and texts" |
| `max_attributes` | 1,000,000 | With `Options::attributes`, each set of them and each value, those in lists included, over the model, its materials, all parts, and all placements | `TooComplex`: "attributes" |
| `max_copied_bytes` | 1 GiB | About the memory of the parts that `with_rigid_placements` makes. The part of the loose geometry is not counted | `TooComplex`: "bytes of parts copied for their scale", from that call |
| `max_depth` | 100 | Placements inside one another. One at the model root is at depth 1 | `TooComplex`: "levels of nested components" |

A value equal to the limit is allowed.

`max_copied_bytes` counts every part that is made, also one placed at its own size only. So
it has to have room for the model itself, and not only for its scaled copies.

## Fixed bounds that refuse the file

| Bound | Constant | Error |
|---|---|---|
| 20,000 tags in a packed file | `MOST` in `many_tags.rs` | `TooComplex`: "tags" |
| 4,000,000 bytes of tag names in a packed file | `MOST_BYTES` in `many_tags.rs` | `TooComplex`: "bytes in the names of its tags" |
| 10,000 materials in a packed file, those that stand for tags included | `MOST_MATERIALS` in `packed.rs` | `TooComplex`: "materials" |
| 200,000,000 steps to match cavities to bodies, for the whole file | `MOST_CAVITY_WORK` in `map.rs` | `TooComplex`: "steps to match cavities to bodies". With `Options::cells`, where only dividing would pass it, no more bodies are divided instead |
| 4 GiB for the unpacked model, less one byte | `check_model` in `lib.rs` | `TooLargeUnpacked` |
| Lists 16 deep in an attribute, with `Options::attributes` | `MOST_NESTED` in `attributes.rs` | `TooComplex`: "levels of lists in an attribute" |
| 4 GiB for one packed entry that is kept, or for all of them together | `four_bytes` in `packed.rs` | `Unreadable` |
| 16 GiB for the unpacked model, or 1,000 times its packed size from 1 MiB on | `sizes_refused` in `packed.rs`, which repeats OpenSKP's rule | `Unreadable`, in OpenSKP's words |

The kept entries may not be larger, as packed, than the container that holds them. A file where they
overlap is `Unreadable`.

`with_rigid_placements` refuses a scale of about 9,007,000,000 or more as "too large to be real"
(`MOST` in `key`, in `rigid.rs`), and one that is flat in some direction: below a billionth of the
largest (`unit` in `rigid.rs`). Both are `Unreadable`.

## Fixed bounds that leave something out

| Bound | Constant | Past it |
|---|---|---|
| 2^30 comparisons to check loops, for reading, and again for each call of `with_rigid_placements` | `MOST_COMPARED` in `loops.rs` | The faces left count in `unchecked_faces` |
| Comparisons for one check of one face: 512 for each corner, but at least 4,000,000 and at most 50,000,000 | `LEAST_PAIRS`, `MOST_PAIRS` in `loops.rs` | The face counts in `unchecked_faces` |
| 1,024 places where one face is wrong | `MOST_PLACES` in `loops.rs` | From that number on, the face counts in `unchecked_faces`, not in `invalid_faces` |
| 16 corners merged into one | `MOST_MERGED` in `loops.rs` | The edge stays, and its body is open: `ShortEdge` |
| 100,000 steps to merge corners, and 16 more for each corner, in one part. In a scaled copy, it is for one body | `collapse` in `loops.rs` | The short edges left stay, likewise |
| 500 corners in a bent face, its holes included | `MOST_CORNERS` in `flat.rs` | The face is not split, and its body is open: `BentFace` |
| 200,000,000 steps to split bent faces, for reading, and again for each call of `with_rigid_placements` | `MOST_SPLIT_WORK` in `flat.rs` | Likewise |
| 8 planes that a face is compared with, to be joined to neighbors | `MOST_TRIES` in `merge.rs` | The face stays apart |
| 200,000,000 steps to check cylinders and cones, for the whole file, and as many for parts of balls and rings | `MOST_WORK` in `cylinders.rs` | The rest stay faceted |
| 200,000,000 steps to find slabs, for the whole file | `MOST_WORK` in `slabs.rs` | The rest of the bodies have none, and count in `unchecked_slabs` |
| 2^30 comparisons to check the outlines of slabs, for reading, and again for each call of `with_rigid_placements` | `MOST_COMPARED` in `loops.rs`, counted apart from that above | The rest of the bodies have none, and count in `unchecked_slabs` |
| 4 arcs of the file looked at for one side of an outline | `MOST_ARCS` in `slabs.rs` | The others are not looked at, so the side may stay straight |
| 50 levels in a body made of slabs | `MOST_LEVELS` in `slabs.rs` | The body has no slabs |
| 200,000,000 steps to divide bodies, for the whole file | `MOST_WORK` in `cells.rs` | The rest stay as they are |
| 8 rounds to settle which divided shells are cavities, in one part | `MOST_ROUNDS` in `map.rs` | The bodies of that part stay whole |
| 1,024 steps for each lone edge to find corners on it, and 1,000,000 more for all | `STEPS`, `MORE_STEPS` in `sew.rs` | The edges past it are not split, so fewer pieces join |
| As many for each border edge, to find lone edges that lie along a part of others | The same | Those past it are not found, so they keep nothing from joining |
| What reading leaves of the 200,000,000 steps to match cavities to bodies, to find hollows in pieces | `MOST_CAVITY_WORK` in `map.rs` | The hollows past it stay bodies of their own |
| 10,000 scenes | `MOST_SCENES` in `scenes.rs` | The rest count in `LeftOut::scenes` |
| 1,000,000 different things, and 10,000,000 placements, hidden by all scenes together | `MOST_IDS`, `MOST_HIDDEN` in `scenes.rs` | The scene counts the rest in `hidden_elsewhere` |
| 4,000,000 folders, and tags in them, looked at for all scenes together | `MOST_WORK` in `scene_folders.rs` | The scene has `unread_tag_folders` set |
| 1,000 numbers of tags that are not the first of their tag, or of none | `MOST_OTHER_NUMBERS` in `tags.rs` | Faces with any other count in `unnamed_tags` |
| 10,000 loops in a face of a file from before SketchUp 2021, as in OpenSKP | `MOST_LOOPS` in `face_count.rs` | The face is not counted in `OlderFaces::in_file` |
| Tag folders 100 deep | `DEEPEST` in `folders.rs` | No folder hides anything, and `unread_tag_folders` is set in the `Document` and in the scenes that hide folders |
| 1,000,000 folders and tags in them | `MOST` in `folders.rs` | Likewise |
| 32 characters in the version | `version` in `info.rs` | `Document::version` is `None` |

Some more numbers bound how far we look. The container must start within the first 4,096 bytes
(`container` in `packed.rs`), and the version within the first 512 (`HEAD` in `header.rs`), both as
in OpenSKP. A file is read as an older one up to version 20 (`LAST_OLDER` in `header.rs`). A cavity
has about 16 of its corners checked for sticking out of its body (`CHECKED` in `map.rs`), so one
that sticks out only between them is still taken for a cavity.

Some constants are no bounds, and change no result. `FEW_CORNERS`, `MANY_PAIRS`, and `FEW_TIMES` in
`loops.rs`, and `WIDE` and `STRIP` in `strips.rs`, say from when on a faster way to compare the
sides of a face pays. `CORNER` in `slabs.rs` is what a corner of an outline costs in steps. `MOST_PLACES` in
`by_id.rs` says how far apart the numbers of corners and edges may be for a table to be used.

## Choosing limits for a server

The defaults are for a program on a person's own computer, who chose the file. A server that opens
files for others needs smaller ones. As a start for a service with a few GB of memory:

```rust
let limits = Limits {
    max_bytes: 64 << 20,
    max_unpacked_bytes: 256 << 20,
    max_instances: 100_000,
    max_name_bytes: 16 << 20,
    max_attributes: 100_000,
    max_copied_bytes: 256 << 20,
    max_depth: 100,
};
```

These numbers are a judgment, not a measurement. To choose your own:

1. Set `max_bytes` to the largest upload you accept, and refuse larger ones before they are in
   memory. For files from before 2021, this is the only limit on what parsing takes in.
2. Set `max_unpacked_bytes` to a few times that. It limits what is unpacked, not the memory
   that reading takes: the parsed model and the document come on top of it. Measure that on your own
   large files.
3. Set `max_instances` by what your program does with each placement.
4. Set `max_copied_bytes` if you call `with_rigid_placements`. That call holds the old and the
   new document at once.
5. Leave `max_depth` as it is.

No limit is on time. The bounds on work above are counted in steps, and OpenSKP's own work is not
under them. So run each read in a process or a container of its own, with a limit on its memory and
its time, and treat its end as a refusal.

We catch a panic of the parser and return `Unreadable`. That works only where panics unwind. In a
program built with `panic = "abort"` it ends the process. The usual panic hook also prints its
message, which can quote the file. If your logs must not have that, set a hook of your own, as
`examples/describe.rs` does.

Pass `TooLarge`, `TooLargeUnpacked`, and `TooComplex` on to the user as they are: they name the
limit. An `Unreadable` can quote the name of an entry in the file, so it may not belong in a log.
