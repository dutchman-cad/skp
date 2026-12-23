# Public test files

`files.tsv` lists freely licensed SketchUp files that we try the reader on, so that anybody can
repeat it. The files are not in this repository, and must never be added to it: `fetch.py` gets
them from the places their authors or depositors published them.

## Fetching and checking

From the top of the repository, with `FOLDER` outside any git repository (about 450 MB):

```sh
python3 -I tests/public-files/fetch.py FOLDER
DUTCHMAN_SKP_PUBLIC_FILES=FOLDER cargo test --release --test table listed_files -- --ignored --nocapture
```

The script needs Python 3 and nothing else. It only uses https, keeps a file only if its size and
SHA-256 are the listed ones, and never overwrites a file that is already there. If a source changes
or disappears, it says so. Do not update a hash without finding out what changed, and checking the
license and the contents again.

For a table of what the reader makes of each file, run
`DUTCHMAN_SKP_FILES=FOLDER cargo test --release --test table table -- --ignored --nocapture`.

## Columns

The columns are separated by tabs.

| Column | Meaning |
|---|---|
| `name` | The name of the file in the folder |
| `url` | Where it is. Git repositories are pinned to a commit. The others are pinned by the hash |
| `member` | If `url` is a zip archive, the entry in it. Otherwise empty |
| `license` | The license the source states, as an SPDX-style name |
| `credit` | Whom to credit, and where the source is |
| `sha256`, `bytes` | Of the file itself |
| `expect` | `opens` or `refused` |
| `detail` | For `opens`, the size of the whole model in mm (x, y, z). For `refused`, why |
| `note` | What is known to be off about a file's size. Usually empty |

The sizes are what the reader gives, which is what each file stores. A few files store a size that
is not the size of the real object, or may not be; `note` says so. We keep the stored size, because
correcting it would be a guess. The sizes are not all checked against a second source, so a size
that matches shows that nothing changed, not that it is right. A change to the reader that changes
a result has to change the list too.

## Which files may be listed

The source must state a license that clearly allows copying and use: CC0, CC BY, CC BY-SA, MIT, or
TAPR OHL. Nothing that is noncommercial or no-derivatives, nothing without a stated license, and
nothing that is only free to download. Nothing private, and nothing from a members-only download.

The 3D Warehouse is never a source. A file from elsewhere is left out too if it contains a
component marked as coming from 3D Warehouse, because the license of the file around it does not
cover that component.

Where a source states more than one license:

- The CubeSpawn repository has an MIT license file, and its `Readme.txt` puts the system design
  under the TAPR Open Hardware License, version 1.0 or later. We list the latter for its models.

## Left out, 3D Warehouse component

Do not add these.

- `bluebracket__gen1-dbbq.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbb.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbc.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbgl.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbq.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbsl.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbtq.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dbt.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-de.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dff.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dfq.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-df.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dfs.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dk-pi.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-dk.skp`: left out, 3D Warehouse component
- `bluebracket__gen1-d.skp`: left out, 3D Warehouse component
- `bluebracket__gen3-sjbx.skp`: left out, 3D Warehouse component
- `bubblemath__FOV_visualizer.skp`: left out, 3D Warehouse component
- `CubeSpawnParts__625_Cubespawn-2017__Models__1_CubeFrame__Components__4_SkinPanels__SkinPanels_10132015.skp`: left out, 3D Warehouse component
- `CubeSpawnParts__625_Cubespawn-2017__Models__1_CubeFrame__CubeFrame_10222015.skp`: left out, 3D Warehouse component
- `geisel__Room_Summer_2017.skp`: left out, 3D Warehouse component
- `geisel__Space.skp`: left out, 3D Warehouse component
- `pffdtd__CTK_Church.skp`: left out, 3D Warehouse component
- `tv10724__WasherKnobv5.skp`: left out, 3D Warehouse component
- `tv11147__assembly_2_110905g_labeled.skp`: left out, 3D Warehouse component
- `tv14303__Dreidel_12_panelized.skp`: left out, 3D Warehouse component
- `tv17046__printrbot-assembly.skp`: left out, 3D Warehouse component
- `tv19499__cam_holder_13mm_tube.skp`: left out, 3D Warehouse component
- `tv2259793__MPCNC_Assembly.skp`: left out, 3D Warehouse component
- `tv25621__BikeLight.skp`: left out, 3D Warehouse component
- `tv2964502__HO_Scale_Ranch_House.skp`: left out, 3D Warehouse component
- `tv30760__ArduinoEthernet_with_DB9_sockets.skp`: left out, 3D Warehouse component
- `tv3884960__mst_rmx_full_chassis_tube.skp`: left out, 3D Warehouse component
- `tv56395__adafruit_cnc_8mm_sm_linear_bearing.skp`: left out, 3D Warehouse component
- `tv6539__house_110219c.skp`: left out, 3D Warehouse component
- `tv7013__castle_110313g.skp`: left out, 3D Warehouse component
- `zenodo19365965__Brazil_Model.skp`: left out, 3D Warehouse component
