# Why a body is open

A body is closed when every edge joins exactly two faces, the faces enclose a volume, and each face
has a plane. Otherwise `Body::closed` is false, and `Body::open` says why. We never patch a body to
close it. It has to be repaired in the model, by whoever can say what was meant.

`Open` has:

- `reason`: the first that holds, in the order of this page.
- `many_faces`, `one_face`, `face_twice`: how many edges have each of the first three faults. All
  three are counted, whichever is the reason.
- `at`: one place to look, in millimeters in the part's own coordinates. For the first three it is
  the middle of an edge with that fault. Divide by 25.4 for inches.
  In the model it is moved by the placement of the part, and by those around it.

To see the reasons of a whole file:

```sh
cargo run -q --release --example describe -- file.skp       # how many bodies have each reason
cargo run -q --release --example why_open -- file.skp       # each open body, with places
```

Both take `--sew` and `--cells`, for the bodies that are open with those options.

The second one prints the names of files and parts, so do not post its text for a private file.

The repairs below say what has to change in the shape, not which SketchUp tool does it. For a group
or component, make the change inside it, where its own faces and edges are. After a repair, read the
file again: only the first reason is named, and another can be behind it.

## `ManyFaces`: an edge has three or more faces

```text
        +-----------+
       /|    |     /|
      +-----------+ |      seen from the front:   +-----+-----+
      | |    |    | |                             |     |     |
      | +----|----|-+                             |     | <---+-- a wall inside
      |/     |    |/                              |     |     |
      +-----------+                               +-----+-----+
```

**What it looks like:** a wall inside a shell, a fin that stands on it, or two boxes that share one
edge. From outside, such a shape can look sound.

**Repair:** decide which two faces belong to the solid at that edge. Delete the wall or the fin. If
the parts on both sides are meant to be solids of their own, put each in its own group, with its own
copy of the wall. `Options { cells: true, ..Default::default() }` does that for you where it is
certain which rooms there are. `at` is the middle of such an edge.

## `OneFace`: an edge has only one face

```text
      +-----------+
     /           /|        no face on top:
    + - - - - - + |        each of the four edges
    |           | +        around it has one face
    |           |/
    +-----------+
```

**What it looks like:** a missing face, a gap between two faces that nearly meet, or a surface that
was never meant to enclose anything.

**Repair:** for a missing face, draw it on the edges around the opening. For a gap, move the corners
together so that both faces use the same edge: two edges in one place do not count as one here.
Delete a face that hangs loose. A surface that is meant to be one needs no repair.

Some programs write each face of a solid as a group of its own. Then nothing has to be repaired:
`Options { sew: true, ..Default::default() }` joins them where their edges are in one place.

## `FaceTwice`: a face walks an edge more than once

```text
    +-------------------+
    |                   |
    |         +---------+      The outline goes in along
    |                   |      this edge and back out.
    +-------------------+
```

**What it looks like:** an edge that runs from the outline into the face, with the same face on both
sides of it. The reason holds when at most one other face has that edge.

**Repair:** delete the edge, if it divides nothing. If a wall was meant to stand on it, the shape
needs other faces there.

## `OneSided`: the surface has only one side

```text
      ____________
     /            \        A band with half a twist,
    (   __    __   )       closed to a ring: going around
     \____\  /____/        it once ends on the other side.
           \/
```

**What it looks like:** each edge joins two faces, but front and back can't be told apart. A Moebius
band with its rim closed by another face is one. Such a surface has to pass through itself.

**Repair:** find where the surface passes through itself, and build that region again. Turning faces
over does not help: a shell that only has faces the wrong way around is already turned right when
the file is read. `at` is only a corner of the body.

## `NoVolume`: the shell is flat

```text
    +-----------+
    |           |     Two faces on the same four edges,
    |           |     one looking up and one looking down.
    +-----------+
    seen from the side:   =============
```

**What it looks like:** a single sheet made of two or more faces that lie on one another.

**Repair:** give it a thickness, or delete one of the layers if a surface was meant. `at` is a
corner of the body.

## `ThinFace`: a face is too thin to have a plane

```text
    +-------------------------+
    |                         |
    +============+============+  <- a sliver whose corners are all
    |                         |     on one line
    +-------------------------+
```

**What it looks like:** nothing, or one line, as the face has a length and almost no width. It often
has an extra corner on an edge that the neighbor walks past.

We leave such a face out where the shell surely closes without it, and join another into a neighbor
in its plane. The reason is given only when neither works.

**Repair:** delete the sliver, and make the faces on both sides share the same corners, so
that the same edges run between them. `at` is the first corner of the sliver.

## `BentFace`: the corners of a face are not in one plane

```text
         +-----------+
        /           /  \
       /           /     +  <- this corner is lower than
      +-----------+----/        the plane of the others
```

**What it looks like:** a face that seems flat, with a corner a little off.

A face bent by no more than 0.254 mm, at the largest size it is placed at, is split into triangles
when it is certain how. The reason is given for one that is bent further, or that can't be
split for certain. [tolerances.md](tolerances.md) has the numbers.

**Repair:** move the corner back into the plane, or put flat faces in place of the bent one, such as
two triangles in place of a face with four corners. `at` is the corner farthest off, seen from the
first corner of the face.

## `ShortEdge`: an edge is too short

```text
    +------------------+.     The two corners at the right end
    |                   +     are less than 0.0001 mm apart.
    |                   |
    +-------------------+
```

**What it looks like:** one corner that is two.

The two corners are merged when every face around the edge can drop one. The reason is given when
they can't, such as when a triangle has the short edge, as it would have only two corners left.
The distance counts at the largest size the part is placed at.

**Repair:** delete the small face at that edge and make the faces around it meet in one corner. Or
draw the corners farther apart, if the edge is meant to be there. `at` is the middle of the edge.

## Bodies that only turn open when scaled

`Document::with_rigid_placements` applies the scale of a placement to the points, and checks the
faces of such a copy again. A body can be closed in the document as read and open in a copy, with
`ThinFace`, `BentFace`, or `ShortEdge` as the reason. `at` is then in the coordinates of the copy.
A cavity that becomes a closed body of its own there has no paint on its faces, as the side that was
painted is inside it by then.

## Cavities

When a thin face, a bent face, or a short edge keeps a body open, each of its cavities becomes a
body of its own. It is closed if its own faces are sound. So the repair of one face can turn
several bodies back into one.

When a cavity is at fault and the outside is not, both are open with a reason. The one of the
outside is then the same as that of the cavity, and so is its `at`.
