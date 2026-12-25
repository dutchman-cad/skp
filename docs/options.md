# Asking for more

`read` gives flat faces and bodies. `read_with` also takes `Options`, and each of them adds
something or changes how bodies are made. This page follows
[examples/options.rs](../examples/options.rs), which holds all the code shown here. Run it on a file
of your own:

```sh
cargo run -q --release --example options -- file.skp
```

Start with [using.md](using.md) if you have not read a file yet.

## Ask

```rust
let options = Options {
    cylinders: true,
    slabs: true,
    wires: true,
    attributes: attribute.is_some(),
    ..Options::default()
};
```

```rust
let doc = read_with(&std::fs::read(file)?, &limits, &options)?;
// No placement scales any more, so what is round in a part is round in the model.
let doc = doc.with_rigid_placements(&limits)?;
```

A placement scaled by different amounts in different directions can make a circle an ellipse.
`with_rigid_placements` works the scale of each placement into its part, and leaves out what is then
no longer round, or no longer a slab. The faces are still there.

A mirrored placement turns every angle the other way.

## Which one to use for a body

One body can have slabs and round surfaces at the same time. They describe the same shape, so use
one of them. The example takes the first that fits:

1. `Body::slabs`, for a program with sketches: outlines to push.
2. `Body::cylinders`, `Body::cones`, and `Body::turned`, for a CAD kernel: true surfaces in place of
   some of the faces.
3. `Body::faces` as they are.

## Outlines to push: `slabs`

A closed body that is made of outlines pushed one way has `Body::slabs`. Its levels lie on one
another along `Slabs::axis`. Push each `Outline` of a level by `to - from` along the axis, and join
them all. The corners are already at the bottom of their level.

An outline has only corners. `Outline::arcs` says which of them lie on an arc: `ring` is 0 for the
outer ring and 1 for the first hole, `first` is the first corner on the arc, and `count` is how many
there are. An arc can go on past the end of its ring. The example makes one piece of each arc:

```rust
rings.get_mut(arc.ring)?.1.push(Bend {
    first: arc.first,
    // A full circle has a side back to its first corner.
    sides: arc.count - usize::from(arc.sweep.abs() < TAU),
```

Use all arcs of a body or none of them. With only some, outlines could touch, or a wall could be
round in one level and flat in the next, with a thin ledge between them. We leave out the arcs that
would do that when all are used.

Outlines have no paint. The colors are on `Body::faces`, so a body whose faces differ in color loses
that when only its outlines are pushed.

`Document::unchecked_slabs` counts the closed bodies that were too much work to look at to the end.
They have no slabs, though they may be plain extrusions.

With its arcs, the body is a little larger or smaller than the one with flat sides. `slabs_volume`
in the example works out its volume.

## True round surfaces: `cylinders`

A `Cylinder`, a `Cone`, or a `Turned` (part of a ball or a ring) names the faces it stands for, by
their place in `Body::all_faces`. To use one:

1. Leave out its `faces`, and put the true surface there.
2. In every other face, put an arc in place of each straight side that joins two neighboring points
   of its `rims`.

A `Turned` that does not go all the way around has arcs along its two ends as well: from each rim to
the next, between their first points, and between their last points.

The body then stays watertight. `flat_faces` in the example does the second step for all of them at
once. It keeps the arc for each pair of neighboring corners, and looks up the sides of the faces
that are left:

```rust
let pieces = ring.iter().zip(next).map(|(&from, &to)| Piece {
    to,
    arc: self.0.get(&[place(from), place(to)]).copied(),
});
```

That works because neighboring faces have exactly the same corners. Each arc turns by at most 30
degrees, so a round end comes as a row of arcs, with the same corners as the rim. Where a kernel
wants one arc or circle there, use `start` and `sweep`, and do so for the surface as well.

### When surfaces share a rim

A countersink meets its hole in a rim with no flat face beside it. Both have `shared` set there. Use
both, and they meet in the arc. One of them can be missing, as it had to stay faceted, and then the
other can't be used so simply. The example leaves it faceted, too:

```rust
let met = |rims: &[Vec<Point>; 2], shared: [bool; 2]| {
    let mut ends = rims.iter().zip(shared);
    ends.all(|(rim, shared)| !shared || found[&corners(rim)] > 1)
};
```

`Cylinder` says in its own documentation how to close the gap at such a rim instead.

Parts of balls and rings with the same `Turned::set` go together, with the cylinders in
`Turned::beside` and the cones in `Turned::beside_cones`. Those are not in `Body::cylinders` and
`Body::cones`, and `shared` is never set on them. The example uses every set, so it needs no check. To
use only what the file states, leave out each set in which `Turned::profile_from_file` is false for
one.

`Turned::ring_radius` is 0 for a ball, and below 0 for a barrel, whose arc has its center beyond the
axis. A kernel that has no such surface can turn the arc of the profile about the axis instead.

`volume_change` of a `Cylinder`, a `Cone`, or a `Turned` says how much the volume of the body grows.
For a hole, that is below zero. For a set, add up those of all its surfaces.

## Drawn lines: `wires`

A `Wire` is a line of edges that no face uses, such as a path for a laser. `points` has every
corner, so a program without arcs can use them alone. `arcs` says which segments are round, and
`segments.start` is the point where an arc starts:

```rust
let bends = wire.arcs.iter().map(|arc| Bend {
    first: arc.segments.start,
    sides: arc.segments.len(),
```

A closed wire goes on from its last point to its first. Wires are in the coordinates of their part,
as bodies are, so place them the same way. With this option, a file that has only lines is read, and
not refused.

## One solid from many pieces: `sew`

Some programs write each face of a solid as a group of its own. Each is then an open body. If a file
has very many small open bodies, read it again with `Options { sew: true, ..Options::default() }`.
`Document::sewn` says how many pieces were joined, and into how many bodies.

A hollow in pieces becomes a cavity of the solid around it, if both close and the file has every face
of the hollow looking into it, and every face around it looking out. Otherwise, it is a solid of its
own inside the other one, as nothing says that it is empty.

No hole is filled, so look at `Body::closed` afterwards, too. Names, descriptions, and attributes of
the pieces are lost, and counted: see [what-is-read.md](what-is-read.md#what-an-option-loses).

## A solid for each room: `cells`

A body with a wall inside is open, with the reason
[`ManyFaces`](why-open.md#manyfaces-an-edge-has-three-or-more-faces). With
`Options { cells: true, ..Options::default() }`, it comes as closed bodies, one for each room.
`Document::cells` says what was done.

Each room has its own copy of the walls between them. To get the whole thing as one solid, join the
rooms in the CAD kernel.

## What programs have stored: `attributes`

`Document`, `Material`, `Part`, and `Instance` each have `attributes`: named sets of named values.

```rust
pub fn find<'a>(sets: &'a [AttributeSet], set: &str, name: &str) -> Option<&'a Value> {
    let set = sets.iter().find(|found| found.name == set)?;
    let mut values = set.values.iter();
    values.find(|(own, _)| own == name).map(|(_, value)| value)
}
```

A `Value::Length` is in millimeters. Many programs store a length as a `Value::Number` or a
`Value::Text`, and then only that program knows the unit. Attributes can hold private data that
nothing on the screen shows, so do not print or send all of them.

## Scenes

Scenes need no option: they are in `Document::scenes`. A scene has a `view`, and says what it hides.
`hidden_instances` are the placements it hides by themselves, and `hidden_tags` the tags. The code
below puts the two together, for the placements:

```rust
let above = instance.parent.is_some_and(|parent| out[parent]);
let itself = own.binary_search(&index).is_ok();
let by_tag = hides_tag(&tags, instance.layer.as_deref());
out.push(above || itself || by_tag);
```

- Use this in place of `Instance::hidden`, which is how the file was saved.
- Bodies and wires have a `layer` as well, so ask `hides_tag` about them, too.
- A list that is `None` is not saved with the scene, which then leaves things as they are.
- `hidden_elsewhere` counts what the scene hides that we can't name, such as single faces. If it is
  not 0, or `unread_tag_folders` is set, tell the user that more may show than in SketchUp.
- `section` says whether a section plane cuts in the scene. If it is `SceneSection::Plane`, the
  plane is the one in `Part::section_planes` whose `scenes` has the place of the scene. Use that in
  place of `SectionPlane::active`, which is how the file was saved. If it is `Unknown`, tell the
  user.
