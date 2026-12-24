# From a file to triangles and solids

This page follows [examples/using.rs](../examples/using.rs), which holds all the code shown here and
the small helpers it calls. Run it on a file of your own:

```sh
cargo run -q --release --example using -- file.skp
```

It prints how many triangles show, in which colors, and how many solids are placed. The other pages:
[what is read](what-is-read.md), [why a body is open](why-open.md), [limits](limits.md),
[tolerances](tolerances.md), and [checking](checking.md). How to use cylinders, slabs, wires,
scenes, and the rest that you can ask for is in [options](options.md).

## Open a file

```rust
let limits = Limits::default();
let doc = read(&std::fs::read(file)?, &limits)?;
```

`read` takes the bytes of the file and gives a `Document`, or an `Error`:

| Error | What it means |
|---|---|
| `Unreadable` | Not a SketchUp file, or seen to be damaged |
| `Incomplete` | Only a part could be read, so opening it would lose something |
| `TooLarge`, `TooLargeUnpacked`, `TooComplex` | Over a limit: see [limits.md](limits.md) |
| `NoFaces` | No faces, but other things, which it counts. With `Options::wires`, a file with only lines is read |
| `Empty` | Nothing at all. A damaged file can look like that too |

A file that opens can still have things in it that are not read. Show `doc.left_out` to the user: it
prints as, for example, `42 edges, 2 texts, and 1 scene`.

## Parts, bodies, and faces

- A `Part` is a component definition or a group's own geometry. It is there once, however often it
  is placed.
- A part has `bodies`: faces that hang together through shared edges. It has none when it only
  holds other components, or only wires, texts, dimensions, guides, or section planes, which are in
  fields of their own.
- A body has `faces`, and `cavities` for the sealed hollows in it. `Body::all_faces` gives both.
- A `Face` is flat, within a [tolerance](tolerances.md), except where its body is open because the
  face is thin or bent. It has an `outer` loop and `holes`. The last point of a loop is
  not repeated, and holes run the other way around from the outer loop.

Points are in the part's own coordinates, in millimeters.

## Placements and nesting

`doc.instances` has every placement. `part` says what is placed, `parent` in which other placement
it is nested, and `transform` where it is, relative to that parent. The matrix is column-major, so
the move is in elements 12, 13, and 14. The parent comes before what is nested in it, so one pass
is enough:

```rust
pub fn places(doc: &Document) -> Vec<Place> {
    let mut places: Vec<Place> = Vec::with_capacity(doc.instances.len());
    for instance in &doc.instances {
        let above = instance.parent.map_or(MODEL_ROOT, |parent| places[parent]);
        places.push(Place {
            matrix: multiply(&above.matrix, &instance.transform),
            hidden: above.hidden || instance.hidden,
            // The paint nearest to the face counts.
            color: instance.color.or(above.color),
        });
    }
    places
}
```

Geometry that is in no group or component is a part too. `doc.root` names it, and no instance
places it, so it is easy to forget:

```rust
let loose = doc.root.map(|part| (part, MODEL_ROOT));
let placed = doc.instances.iter().map(|i| i.part).zip(places(doc));
```

A placement can scale its part, by a different amount in each direction, and can mirror it. A
mirrored placement turns every loop the other way around. The example finds that by the sign of the
matrix's determinant, and swaps two corners of each triangle.

## Colors

Colors are RGBA, and the fourth value is the opacity. For each face, take the first that is there:

1. `Face::color`.
2. `Instance::color` of the placement of its part.
3. That of the placement around it, and so on outward.

`Face::material` and `Instance::material` say which of `doc.materials` it is, for its name. Carry
them the same way.

If there is none, the face is not painted, and the color is yours to choose. The code above carries
steps 2 and 3 down in `Place::color`, so what is left is `triangle.color.or(place.color)`.

## Hidden things

Hidden things are read like all others and marked, so that a caller can choose. Three things carry a
mark:

- `Instance::hidden`. All that is nested in it is out of sight too, but is not marked, so
  carry it down as `Place::hidden` does.
- `Body::hidden`, for the faces around the outside.
- `Cavity::hidden`, for the faces of one hollow.

Hidden tags, and since SketchUp 2021 hidden tag folders, are already worked into these marks. A
mark is for a whole shell. When only some of its faces are hidden, all of them show, and
`doc.shown_hidden_faces` counts those.

## Triangles

Faces come as polygons with holes. `triangulate` in the example cuts one into triangles on its own
corners. It adds no point and drops none, so triangles of neighboring faces meet along whole sides,
and a closed body gives a watertight mesh.

It is short, to be read. It takes too long for faces with thousands of corners, and returns `None`
for some faces that cross themselves, which `doc.invalid_faces` counts. A program that needs more
takes a triangulation library in its place.

Cut each part once and place the result, as `print_triangles` does.

In a closed body, the outer loops run counterclockwise seen from outside, so the normals of the
triangles point outward. In an open body, the faces run as the file has them, except that
`Options::sew` may turn over a whole piece to join it.

## Solids

A body with `closed` set is watertight, and each of its faces has a plane. A CAD kernel can make a
solid of it. Its cavities are the inner shells.
Two counts are worth a look first, as a kernel may refuse such faces even in a closed body:
`doc.invalid_faces` and `doc.unchecked_faces`.

Most kernels place a solid with a rotation and a move, and nothing else. `with_rigid_placements`
gives the same model in that shape. A part that is placed at another scale becomes a part of its
own, with the scale in its points:

```rust
let rigid = doc.with_rigid_placements(limits)?;
```

Placements can still be mirrored. This call has a limit of its own, for the memory the copies take,
and it fails on a placement that is scaled to nothing in one direction. It does not change `doc`.

A body with `closed` not set is a surface, never a solid with a patch. `Body::open` says why it is
open, and where to look: see [why-open.md](why-open.md).

## What to ask for

`read_with` takes `Options`, and all of them are off in `read`. [options.md](options.md) shows how
to use what they give:

| Field | For a program that wants |
|---|---|
| `cylinders` | True round surfaces in place of flat facets: `Cylinder`, `Cone`, and `Turned` |
| `slabs` | Outlines to push, in place of a body made of faces: `Slabs` |
| `wires` | Drawn lines, such as a path for a laser: `Wire` |
| `sew` | One solid where the file has its faces in many small groups |
| `cells` | A solid for each room of a body with walls inside |
| `attributes` | What programs have stored with the model. It can be private, so ask only if you need it |

`sew` and `cells` change the bodies. The others only add to them.

## Units

Every length is in millimeters. `doc.unit` is only the unit in which the file shows lengths, for a
program that wants to show the same. It is `None` when the file doesn't say it in a way we read,
and always for files from before SketchUp 2021:

```rust
let (shown, unit) = shown(edge, doc.unit);
```

Do not scale the model by it.
