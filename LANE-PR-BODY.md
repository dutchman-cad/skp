## What changes for you

Reading a SketchUp file should take less time, mostly for files with many bent faces, faces drawn in small pieces, or many round surfaces. The document you get is meant to be exactly the same, and so are all limits.

## How

- Bent faces are split into the same triangles, in the same order, with fewer repeated calculations.
- Corners and edges are looked up in a table when their numbers are close together. The table has at most eight places for each entry, so a file can't make it large.
- Edges that no face uses are found in one pass over two sorted lists.
- Joining faces in one plane and turning faces outward use flat lists in place of hash maps.
- Only edges between the ends of a cylinder or cone are held against its facets.

## Tests

New tests on random made-up shapes compare the splitting of bent faces, the loose edges, the turning of faces, and the check of round surfaces with the plain way of doing each. The table is tested with chosen numbers, including the smallest and largest there are. The test of which face is across each side now also covers which way both walk that side.

## Not checked yet

This was written without building it or running any test. Before merging, the tests have to pass, and the public sample files have to give the same document as before. No time was measured, so we can't say how much faster it is.
