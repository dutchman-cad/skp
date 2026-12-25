# Tolerances

Every number in `src/` that says how near is near enough, with the reason the code gives for it. No
corner is ever moved to meet one, except that `Options::sew` gives two matched corners one place.
Corners can only be merged, and faces only be joined, split, or left out.

"Beside" means divided by. Where the last column says so, the code gives no reason for the exact
size.

The bounds on work are in [limits.md](limits.md).

## Is a face flat?

These are in `flat.rs`. The size of a face is the greatest distance from its first corner to
another, its holes included. How far off it is, is the distance between the two planes, across its
normal, that hold all its corners between them.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `OFF_PLANE` | 1e-6 of the size of the face | Past it, a face is bent, within the two bounds of the next line | For large faces. No reason for the exact size |
| `OFF_PLANE_MM` | at least 0.001 mm, at most 0.0254 mm | The bounds of the line above | CAD files commonly state their accuracy as 0.001 mm or finer. The code takes 0.0254 mm (0.001 inch) for the distance below which SketchUp takes two points for one |
| `MOST_SPLIT_OFF` | 0.254 mm, at the largest size the part is placed at | A bent face that is off by no more is split into triangles | Ten times 0.0254 mm. Which diagonals we choose changes the shape, which hardly matters while the face is nearly flat |
| `CALLER_THIN` | 1e-12 | A face of a scaled copy is thin when twice its area, beside the square of the size of its outline, is no more | Where the caller can no longer make a plane of it |
| `THIN` | 1e-11 | The same for a face read from a file | Ten times that, so that the order of its corners can't matter |
| `SAME` | 1e-6 mm, or 1e-12 of the size if that is more | In splitting, a corner this near to a line is on it | No reason given |
| in `triangles` | 1e-9 of the outline's area | The triangles of a split must add up to the face | No reason given |
| in `adds_no_flaw` | 1e-6 of the distance | Joining may leave a bent face no more bent than it was, with this much for rounding | No reason given |

So the limit for a bent face is:

| Size of the face | Limit |
|---|---|
| up to 1 m | 0.001 mm |
| 1 m to 25.4 m | a millionth of the size |
| over 25.4 m | 0.0254 mm |

A face of a scaled copy that had a plane before may also be off by as much, beside its size, as it
was allowed to be before, and at most 0.0254 mm. So scaling a model to another unit changes nothing.

**Shapes it affects:** faces with four or more corners, as three are always in one plane. Large
panels that were turned or drawn by hand, and models drawn very large and placed small. Thin faces
are slivers along an edge.

## Are two corners one?

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `SHORT` in `loops.rs` | 0.0001 mm as placed | Corners nearer than this count as one place | CAD kernels refuse a face with the same corner twice in a row. No reason for the exact size |

It is used for three things: a shorter edge is merged into one corner or opens the body; a loop that
comes nearer than this to itself or to another touches it, and the face is invalid; and splitting a
bent face makes no shorter edge, nor a triangle with a corner nearer to its other side.

Each part has its own limit in its own millimeters: 0.0001 divided by the largest scale it is placed
at, when that is over 1. So a part placed at ten times its size has a limit of 0.00001 mm. For a
part that is only placed smaller, it stays 0.0001 mm, and its scaled copy is checked again.

**Shapes it affects:** very small details, and parts drawn at full size and placed much smaller.

## Are two faces in one plane?

Neighbors that look the same are joined into one face when both of these hold. They are in
`merge.rs`.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `TILT` | 1e-8, the squared sine of the angle, so about 0.0001 radians | The most two faces may turn | The facets of a round shape stay apart unless they turn less than that |
| `OFF_PLANE` | 0.0001 mm | How far each corner may be from the plane of the largest face | A wide bend with a tiny angle is seen by its height |

This is stricter than the test for a bent face, and the code does not say why. It is measured
in the part's own millimeters, whatever scale it is placed at.

**Shapes it affects:** flat areas cut into slivers, which become one face, and very large round
shapes with very many sides.

## Does a shell enclose something?

These are in `map.rs`.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `FLAT` | 1e-9 | A shell is flat when its volume is no more than this, beside its area times its size. Also, a triangle seen edge on covers nothing | So that rounding does not turn a tilted flat shell into a solid. No reason for the exact size |
| `CLEAR` in `holds` | 1e-6, of a solid angle where all around is 4 pi | Whether a corner is inside a body, outside, or on it | No reason given |

**Shapes it affects:** `FLAT` opens bodies that are closed but have next to no thickness. `CLEAR`
affects hollows that touch the outside of their body.

## Is a placement scaled?

These are in `rigid.rs`, for `with_rigid_placements`.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `TOLERANCE` | 1e-6 | A placement this near to a rotation is not scaled. Scales are rounded to steps of this, and those with the same steps share a part | The code states that the rounding in stored rotations is far below it |
| in `uniform` | 1e-12 of the scale | Whether the scale is the same in every direction, so that a sound face needs no second check | No reason given. It only saves time |
| in `unit` | 1e-9 of the largest direction | Below it, a component is scaled to nothing | No reason given |

**Shapes it affects:** a component scaled by less than one part in a million is placed at its own
size, which moves a corner 1 m away by up to about 0.001 mm.

## Is it round?

These are in `cylinders.rs`. Cylinders, cones, and parts of balls and rings are held to them, and so
are the arcs of wires (`Options::wires`) and of slab outlines (`Options::slabs`). In doubt, a
surface stays faceted, and nothing is lost.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `NEAR` | 1e-6 of the radius | How far a corner may be from its arc, two radii from each other, and the like. Across the rims of a barrel, 1e-6 of the widest rim if that is less | No reason given for the size. The arc of a barrel can be far larger than the barrel |
| `ANGLE` | 1e-6 radians | How far angles may be off: axes that are parallel, and arcs that cover what the faces do | No reason given |
| `AT_END` | 1e-5 radians | Arcs that meet this near to where both end do not cross | No reason given |
| `MOST_TURN` | 30 degrees | The most one facet may turn, so 12 sides to a full turn at least | So that a hexagon stays a hexagon |
| `LEAST_TURN` | 0.001 radians | The least one facet may turn. Also, how far a cone may be from the direction in which a ball or ring ends, over a soft edge | Flatter ones are joined into one face elsewhere |
| `OFF_END` | 0.0001 mm | How far a face at the end may be from the plane of its arc | No reason given |
| `LEAST_HEIGHT` in `cones.rs` | 0.001 of the larger radius | The least height of a cone | The corners of a flatter one are too near one plane to say which way its sides lean |
| in `apart` in `turned.rs` | 0.0001 of the smaller radius, or a quarter of the gaps to the facets if that is more | Two round surfaces that can't be told apart in pieces of this size count as touching | No reason given |

The gap between the facets and the true surface follows from the number of sides: at most 3.4% of
the radius with 12 sides, and 0.86% with 24.

**Shapes it affects:** rods, round holes, countersinks, balls, and rounded corners and rims.

## Is it a pushed outline?

These are in `slabs.rs`, and count only with `Options::slabs`. In doubt, a body has no slabs.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `ONE_HEIGHT` | 0.001 mm | Faces across the direction this near in height are at one height | No reason given |
| `STRAIGHT` | 0.00001 mm | A corner this near to the line between its neighbors is left out of an outline | No reason given |
| `AT_HEIGHT` | 0.000001 mm | A corner this near to the height of its outline stays as the file has it | No reason given |
| `OFF` | 0.0001 mm on average, and 0.0001 of the whole | How far the levels may be from the faces of the body | No reason given |
| in `axes` | 0.01, the sine of the angle | The largest face this near to a direction gives the exact one. Every face is then checked against it | The largest face gives the steadiest direction |
| `SNAP` | 1e-9 radians | An axis of the part this near is taken as the direction | No reason given |

## Do two pieces belong together?

These count only with `Options::sew`, in `sew.rs`, and `Options::cells`, in `cells.rs`.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| half of `SHORT` | 0.00005 mm in the model | Corners of two pieces this near are one | So that no two corners that are kept apart are both that near to a third |
| `FAR` | 2e13 times that, usually a thousand kilometers | Pieces with a corner farther out are left alone | Up to there, rounding is far below the tolerance |
| `NEAR` in `cells.rs` | 0.0001 radians | Faces that turn less than this around an edge have no certain order, and the body stays whole | Faces that near to one plane are joined into one elsewhere |
| `ROUNDING` in `flat.rs` | 1e-14 of the distance from the origin | How far rounding may have moved a corner. Around an edge, faces must be apart by that much more | No reason given |
| `SAME_AREA` | 1e-6 of the area | Whether two faces on the same edges lie on each other | No reason given |

## Which way does an open body look?

These are in `map.rs`. When the fronts of an open body clearly look out, as on a box without a lid,
only their paint counts.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `MOST_TURNED` | 1 in 100 | How many edges may have neighbors that look to different sides | No reason given |
| `CLEARLY` | 1.1 | How many times the bound the volume must be | Three sides of a box that meet in a corner come out at 1, and have no clear outside |

## Is it a view?

These are in `scenes.rs`. Past either, a scene has no view.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `NEAR` | 1e-12 of the larger coordinate | How near the eye may be to the target | Nearer, the direction between them is only rounding |
| `ALONG` | 1e-6, the sine of the angle | How far the up direction must be from the line of sight | No reason given |

## Is it a face?

These are in `face_count.rs`, which counts the faces of a file from before SketchUp 2021 apart from
the reading. They decide `OlderFaces::in_file`, and through it whether a file in which we found no
body is refused as `Incomplete`.

| Constant | Value | What it decides | Why this size |
|---|---|---|---|
| `OFF_UNIT` | 1e-6 | How far the square of the length of a normal may be from 1 | No reason given |
| `FARTHEST` | 1e9 inches | How far the plane of a face may be from the origin | No reason given |

## Only for speed

`small.rs` tells at once that most faces with three or four corners are sound. In any doubt it
leaves the face to the full check, so its numbers change no result.

| Constant | Value | Meaning |
|---|---|---|
| `CLEAR` | 4 times `SHORT`, as it is for the part | How far a corner must be from the sides it is not on |
| `LONGEST` | 1e10 times that limit | The longest side it takes on, so that rounding can't matter |
| `LIMITS` | 1e-12 to 1e12 | The limits it takes on, so that every product is a usable number |
| `TILT` | 1e-8, a squared sine | How far from flat a face with four corners may be |
| `APART` | 1e-5 of the longest side | How far two sides must be from meeting to say that they don't |

## Exact by design

Some things have no tolerance. Faces are neighbors only when they use the same edge of the file, and
not when two edges lie in one place, unless `Options::sew` asks for that. An outline runs back over
itself only where its corners are in exactly one place. In a scaled copy, corners in exactly one
place are one.

One more number is a conversion: SketchUp's inches become millimeters times 25.4 (`MM_PER_INCH` in
`map.rs`).
