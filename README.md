# dutchman-skp

A SketchUp (`.skp`) reader for [Dutchman](https://github.com/dutchman-cad/dutchman), written in Rust.
It turns a `.skp` file into planar faces with their holes, grouped into bodies, parts (component
definitions, each kept once), and placed instances, in millimeters. Dutchman maps that into its own
model behind an optional `import-skp` feature, so SketchUp files open in Dutchman and, through the
Dutchman plugin, in SolidCraft.

It builds on the native Rust reader of [OpenSKP](https://github.com/iamahsanmehmood/openskp) (MIT).

## Status

Early. `dutchman_skp::read` returns planar faces with their holes, bodies marked closed or open,
each component once, and every placement with its transform, in millimeters. `read_with` also
returns drawn lines when asked, as below. An open body says why: how many edges have one face or
three or more, or that it is one-sided or flat, or has a face without a plane, and one place to
look. A file that is seen to be damaged, or could only be read in part, is refused with a clear
error. So is a file without any faces, unless it has lines and those are asked for, one that is too
large, packed or unpacked, and one since SketchUp 2021 with more than 20,000 tags or 4 MB of their
names. Not all damage can be seen: some leaves a file that reads as complete with less in it.
`tests/damaged.rs` lists the known cases. In files from before SketchUp 2021, the faces in the file
are also counted apart from the reading, and `Document::older_faces` gives both numbers.

Tags (layers) come with their names, and what is hidden, directly, through its tag, or through a
folder its tag is in, is marked: on placements, and on the outside of a body or a cavity as a whole.
The folders themselves are not returned. Ones that can't be read hide nothing, and
`Document::unread_tag_folders` says so. A body or cavity counts as hidden
only when all its faces are, and has a tag only when they all have the same one. Where they differ,
hidden faces show and the names of tags are lost. `Document::shown_hidden_faces` and
`Document::untagged_faces` count those faces, once per part.
`Document::unnamed_tags` counts the faces whose tag the file doesn't list, and
`Document::unnamed_drawn_tags` the texts, dimensions, guides, and section planes.
`Document::unnamed_placement_tags` counts the placements.

Paint comes as a color with its opacity, on the side of a face that shows, or on a whole placement.
In an open body, that is the front, or the back when only that is painted and the fronts don't
clearly look out.
`Document::materials` lists every material with its name, color, opacity, and whether it has a
picture, and faces and placements say which one they have. The pictures themselves are left out.

Texts and labels are in `Part::notes`, with their words, the point they are about, and where the
words are. Which corner or face that point is on is left out.

Scenes come as named views, in `Document::scenes`: the camera, the names of the tags the scene
hides, themselves or through a folder, and the placements it hides itself, with a count of the faces,
edges, and other things it hides beside them. What a scene does not save is `None`.
`Scene::unread_tag_folders` says when it hides folders that can't be read. `Scene::section` says
whether a section plane cuts in the scene, and `SectionPlane::scenes` in which scenes a plane does.
That is known only for files since SketchUp 2021. The first 10,000 scenes are returned, and
`LeftOut::scenes` counts the rest, with those that can't be read in older files. The style, shadows,
and axes of a scene are not read, and files from before SketchUp 2017 don't say which placements it
hides.
`Document::view` is the view the file was saved with. The angle of a perspective view is given in
degrees, but not whether it is measured across or upright, as OpenSKP does not return that.

`read_with` with `Options { wires: true, ..Options::default() }` returns the edges that no face uses,
in `Part::wires`, and then a drawing without any faces is read too, such as outlines for a laser
cutter. A wire is a chain of such edges, open or closed, with its points in order. It ends where
three or more of them meet, where the tag changes, and where hidden edges begin. Hidden edges come in
wires of their own, marked as hidden. Soft and smooth edges are in wires like any others, and are not
marked. Edges of faces are in no wire. `Document::unnamed_wires` counts the wires whose tag has no
known name, and `LeftOut::edges` then counts only edges with both ends in one place or without a
usable end.

Arcs and circles that the file states come in `Wire::arcs`, each with its center, radius, axis,
start, and sweep, and the segments of the wire it stands for. The points stay as they are. Nothing is
fitted: a corner off the circle by more than a millionth of the radius, an edge that turns more than
30 degrees, or an angle other than the stated one leaves straight edges. Where only some edges of an
arc are in a wire, it has that part of the arc. `Document::with_rigid_placements` scales wires as it
does faces, and an arc that an uneven scale makes no part of a circle becomes its straight edges.

Linear dimensions are in `Part::dimensions`, with both ends, how far the line is from them, and the
text someone typed in place of the length, if they did. The length is computed from the ends, as the
file doesn't state it. OpenSKP doesn't read typed texts in files since SketchUp 2021, so
`DimensionText::Unknown` stands there, and it doesn't read dimensions of radius and diameter. Texts
and dimensions have their paint like faces do.

Guides are in `Part::guides`, as points and as lines with or without ends, and section planes are in
`Part::section_planes`, with a point, a normal, and a name. Which plane is active is known only for
files since SketchUp 2021.

Also left out are imported pictures, edges that no face uses (unless asked for), components that are
placed nowhere, texts about a point that can't be found, and dimensions with an end that can't be found or a
line held to a direction we don't know.
`Document::left_out` counts each kind, and textured materials, so that a caller can tell the user. A
file without any faces that has some of all this is refused with `Error::NoFaces`, which says what it
holds, scenes included.

Attributes, the names and values that programs and people attach to the model, materials, components,
and placements, come only when `read_with` is asked for them with
`Options { attributes: true, ..Options::default() }`, as they can hold private data that SketchUp
doesn't show. They are then in the `attributes` of `Document`, `Material`, `Part`, and `Instance`, and
`Limits::max_attributes` bounds their number. Lists in them may nest 16 deep, and a file with deeper
ones is refused when they are asked for. Those of faces, edges, and tags are not returned. OpenSKP
doesn't read those of materials, nor colors in any, in files since SketchUp 2021.

The model also comes with its name, its description, and the SketchUp version in its header, and each
part has the GUID and the description of its definition. We don't find who made the model. Files
since SketchUp 2021 name the unit they show lengths in. Every length we return is in millimeters all
the same. The unit of older files is left out.

Every face of a closed body has a plane. A face whose corners are spread across its plane by more
than 0.001 mm, or a millionth of its size if that is more, and at most 0.0254 mm (SketchUp's own
tolerance), is bent. A bent face spread by no more than 0.254 mm (ten times that tolerance), at the
largest size the part is placed at, is split
into triangles on its own corners, when its loops don't touch or cross, seen along its normal, its
holes are inside its outline and apart, and no new edge would double one. A face bent further stays
as it is. A face too thin to have a plane is left out when its outline runs back over itself,
between corners in exactly one place, and the shell is closed without it; one in the plane of a
neighbor may also be joined into it. In every other case the face stays and its body is not closed,
and the cavities of such a body are bodies of their own. No corner is moved to flatten a face. A scaled copy from
`Document::with_rigid_placements` is checked again: a face that had a plane is bent there only when
it is off by more, beside its size, than it was allowed, or by more than 0.0254 mm, so scaling to
another unit changes nothing. Such a face is split in the same way, and where that is not certain its body
is not closed. An edge that is too short, as below, counts like a face without a plane: the cavities
of its body are bodies of their own. `Document::thin_faces` and
`Document::bent_faces` count both kinds, once per part.

Neighboring faces that lie in one plane, look the same, and have the same material come as one face.

Some programs write one solid as hundreds of placed groups with a face or a few each, and then each
of them is an open body. `read_with` with `Options { sew: true, ..Options::default() }` joins such
pieces into one body where their border edges coincide: the corners are at most 0.00005 mm apart, no
third border edge lies there, not even one along a part of it that meets no other, and the pieces
agree on which side is out, some of them turned over as a whole if need be. A long edge that faces a
row of short ones gets the corners between them. Nothing is filled, so a body with a hole or a crack
stays open and says so. A hollow whose faces all look into it becomes a cavity of the solid around
it, if all faces of that one look out. Only placements under one parent, with the same tag and
hidden state, are joined, and only if their parts are placed once and hold nothing closed, nothing
nested, nothing drawn beside faces such as texts and guides, and no wires that were asked for. Their
names, descriptions, and attributes are lost, and counted. A placement that a scene hides by itself
is not joined either. The new part takes the parent's name, and `Document::sewn` counts what was
joined. In what was joined, a corner moves by the distance to the one it is matched with, at most
0.0001 mm.

CAD kernels refuse some loops that SketchUp allows. Corners less than 0.0001 mm apart on one edge,
at the largest size the part is placed at,
are merged when every face around the edge can drop one, and otherwise the body is not closed. Splitting
a bent face makes no new edge that short. Faces
are not joined into one whose loops would newly touch. A face whose outer loop touches itself at a corner
is split there when that is exact. Nothing else is repaired: `Document::invalid_faces` counts the
faces whose loops cross or touch, or have a hole outside, and `Document::unchecked_faces` those with
too many corners to check, or wrong in very many places. Reading a file has a bound on the
comparing, and so has each call of `with_rigid_placements`; faces past it count as unchecked too.

A body with walls inside stays open, as an edge of each wall has three faces or more. `read_with`
with `Options { cells: true, ..Options::default() }` divides it into closed bodies, one for each
room, which each have their own copy of the walls between them. The outside does not change, and the
volumes add up to what it holds. Solids drawn as one that touch along edges only come apart in the
same way. A wall that ends inside a room, with a free edge, divides nothing: the body closes without
it, and the wall is a surface body of its own. So is a face with the outside on both sides and no free
edge, such as one that covers an end of a hole through a solid. Of faces drawn twice over the same edges
one stays, when the body closes with it, and the tag and paint of the other are lost.
`Document::cells` counts all of these. The body stays as it is when two faces around an edge are less than 0.0001 radians
apart, or so close that their order is not certain, when a solid would touch itself along an edge,
when the outside has a gap or a fin, and when a face around a room is too thin or bent.

A closed solid or hollow in a room that only a loose wall ties to the sides is a body or cavity of
its own. A cavity with walls inside becomes one cavity, and its walls are surface bodies, counted as
loose. Cavities that touch along edges only stay an open body, which is then not cut out of the solid
around it. Walls that cross without an edge there are not looked for. With `cylinders`, too, each
room is looked at alone, so a cylinder can be reported on one side of a round wall only.

Round shapes come as flat faces. `read_with` with `Options { cylinders: true, ..Options::default() }`
also reports right circular cylinders, full and partial, in `Body::cylinders`, with the faces each
one stands for and the points of its two rims, so that the faces beside it can take the same arcs. A
cylinder is reported only where the file states two arcs of one radius on one axis, joined by faces with soft
or smooth edges that turn at most 30 degrees each, with every corner on its arc, ends that
are flat or shared as below, and no edge of the same body between the facets and the true surface. Of two cylinders of one body with
parallel axes, neither is reported when their true circles cross, or one enters the space between
the other's facets and surface. So a tube with a wall thinner than that space stays faceted, as its
true inner surface would be wrong without the outer one. With other axes, both are left out unless
they are surely apart or one is inside the other. A face that reaches into that space with no edge
there, and other bodies, are not checked. The facets lie inside the true surface, by at most
3.4% of the radius, and 0.86% at SketchUp's usual 24 sides to a circle;
`Cylinder::volume_change` gives the difference in volume.

The same option reports right circular cones, such as countersinks, chamfered rims, and tapered pins,
in `Body::cones`. They come from two arcs of different radii on one axis, or from an arc and a point,
under the same conditions. A cone may share a rim with a cylinder or another cone, as a countersink
does with its hole, and `shared` marks such rims on both. When the true surfaces on both sides are
used, they meet in the arc. When only one is, the caller must close the gap at the rim with flat faces
in its plane, between each straight side and its arc, as the slanted facets beside it can't take the
arc. A caller that doesn't do that must leave faceted what has a shared rim. Only a hard edge is such
a rim. Where it is soft or smooth, one surface goes on over it, as on a ball or a rounded rim made of
rings, and both sides stay faceted, unless they are part of a ball or a ring or go with one, as below.
A cylinder without a shared rim is never left out for the sake of a cone: where the two could cross,
only the cone stays faceted. Cones are held against other round surfaces by a coarser test than two
cylinders, so some that are close but apart stay faceted too. SketchUp 3 files have no soft edges to
go by, so neither cylinders nor cones are found in them.

The same option reports balls, domes, O-rings, barrels, and rounded rims, whole or in part, in
`Body::turned`: parts of spheres and tori, which SketchUp makes by turning an arc about an axis.
Every rim has to be an arc of the file about that one axis, one step of at most 30 degrees along the
profile from the next, with soft or smooth edges between, every corner on the surface, and no facet
missing or cut into. The profile across the rims has to be an arc as well. Where the file states it
on every line across the rims, `Turned::profile_from_file` is true. Where it does not, the profile
is worked out from the exact corners: those of at least four rims have to lie on one circle, to a
millionth of its radius, and with only four the steps have to be equal, as four rims of an egg can
be on one circle too. `profile_from_file` is then false, for a caller that wants only what the file
states.

A rounded rim often runs into a cylinder, a cone, or another rounded part with no flat face between.
Those have the same `Turned::set`, and are used together or not at all. The cylinders among them are
in `Turned::beside`, and not in `Body::cylinders`, where each can be used alone. The cones are in
`Turned::beside_cones` in the same way. A cone is there only where it goes on from the ball or ring
without a crease, to 0.001 radians, or where the rim between them is a hard edge. When a rim runs into
anything else that is not flat in its plane, or into a cone over a soft crease, none of them is part
of a set. Also left out are surfaces that other edges or round surfaces of the body come close to, as
the true surface could cross them.

On a barrel or a lemon, the center of the profile is beyond the axis, and `Turned::ring_radius` is
below 0. Such a flat arc is easily taken for another curve. So where the file does not state it, the
rims must also be evenly spaced along it, and their corners on it to a millionth of the widest rim.
`Turned::volume_change` gives the difference in volume, as for cylinders and cones.

With `Options { slabs: true, ..Default::default() }`, `Body::slabs` says which closed bodies are
outlines pushed along one direction, as most parts drawn in SketchUp are. The file does not keep how
a body was made, so this comes from its faces alone. Every face must be parallel or perpendicular to
the direction, as nearly as a face must be to its plane. The body is cut into levels at the heights
of the faces across it, 50 at most, and each level has its outlines with their holes, with the
file's own corners. A plain extrusion has one level, and a pocket, a step, or a boss adds more. Of
several directions, the one with the fewest levels is taken, and among those the one with the
longest edge along it. The levels must fill the volume of the body and cover its sides, to 0.0001 mm
on average over its faces and 0.01% of the whole, and the outlines of a level must not touch. Where
corners lie on an arc the file states, with soft or smooth edges between the sides, the outline
names the arc; all arcs of a body can be used together, and not each alone. A wall that goes on
through several levels is on an arc in all of them or in none, so a round bar with a notch in its
upper half can stay straight-sided all the way down. Bodies that are open, have cavities, or have a
face slanted to every such direction have no slabs, and neither has a scaled copy whose outlines are
no longer across the direction. There is a bound on the work for one file, and
`Document::unchecked_slabs` counts the closed bodies that have none only because of it.

## Guides

- [From a file to triangles and solids](docs/using.md), with a runnable example
- [Asking for more](docs/options.md): slabs, true round surfaces, drawn lines, scenes, and the rest,
  with a runnable example
- [What is read, counted, or not seen](docs/what-is-read.md), before SketchUp 2021 and since
- [Why a body is open](docs/why-open.md), and how to repair it
- [Limits](docs/limits.md), and how to choose them for a server
- [Tolerances](docs/tolerances.md), with the reason for each and the shapes it affects
- [Checking the reader](docs/checking.md): the test files, and how to compare two versions

The plan is in the [spec issue](https://github.com/dutchman-cad/skp/issues/1). Help is welcome.

## When a file reads wrongly

```sh
cargo run -q --release --example describe -- file.skp
```

This prints what the reader found: the overall size, and counts of parts, placements, bodies, faces,
cylinders, cones, parts of balls and rings, wires with their arcs, colors, materials, attributes,
tags, scenes, and hidden things. A file with only lines is read too. It leaves out all names and
descriptions, so you can put the text in a bug report in place of a private file. `--names` adds the
names, but never those of attributes, nor their values. `--sew` joins pieces stored in separate
groups first, and `--cells` divides bodies with walls inside, as above. Without `-q`, cargo prints
the name of the file too. If a line still names it, as after a crash, take it out. Never
attach a private file or one from 3D Warehouse.

## Running the tests

```sh
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

`tests/changed_bytes.rs` reads files with bytes changed at random, from a seed, and checks that what
is read holds together. `CHANGED_BYTES_STEPS=100000 cargo test --release --test changed_bytes` runs
it longer.

`tests/fixtures.rs` runs every `.skp` in `tests/fixtures/` against its expected file. See
[tests/fixtures/README.md](tests/fixtures/README.md) for the format and which files may go there.

## License

Apache-2.0, like Dutchman's own crates. OpenSKP is MIT; see [ATTRIBUTION.md](ATTRIBUTION.md).
Read [CONTRIBUTING.md](CONTRIBUTING.md) before opening a pull request.
