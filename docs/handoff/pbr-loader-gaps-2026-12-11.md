# PBR pack loader gaps (2026-12-11)

Where a texture pack's file can be refused or quietly ignored, read from the code on
branch `pbr-loader-gaps` (off main `ce696e5a98`). For each place: file:line, the exact
text the log or the survey shows, and whether it is a deliberate rule (with its citation)
or a gap. Then the gaps ranked, then what this branch fixed. No pack and no game file was
opened for this note: every likelihood below cites a figure already in the docs, or says
there is none.

Line numbers are those of this branch's head (checked again after the test edits of the
review round).

## 1. DDS pixel formats (crates/fnv-dds/src/lib.rs)

`PixelFormat::format` (lib.rs:227) names the format; anything else is
`unsupported pixel format unknown(flags=0x..,fourcc=..,bits=..,masks=..)` (lib.rs:278,
`DdsError::Unsupported`, text at lib.rs:17). A legacy row matches on the **whole** flags
value, except that a FourCC file may also carry `DDPF_ALPHAPIXELS` (lib.rs:235, 252, 267)
[design, dds.md §5 and §2.1, #4488].

| Layout | Legacy header | DX10 header | Status |
|---|---|---|---|
| DXT1 / DXT3 / DXT5 (BC1-3) | `DXT1` `DXT3` `DXT5`, flags 0x4 or 0x5 | 71-72, 74-75, 77-78 | read; GPU blocks when the top level is on the 4-texel grid and BC is sampled, else decoded on the CPU (texture.rs:476-498) |
| DXT2 / DXT4 | refused (unknown) | n/a | gap, no figure; MS lists them in the common formats table |
| BC4 unsigned / signed | `BC4U`, `ATI1` / `BC4S` (lib.rs:247-248) | 80 / 81 | read; linear role only (`loader_refusal`, lib.rs:665: `BC4 has one channel and no {sRGB color|normal-map} layout; request linear data`) [design, #3151] |
| BC5 unsigned / signed | `ATI2` / `BC5S` | 83 / 84 | read; not in the colour role (lib.rs:667: `BC5 has no sRGB color layout; request linear data or a normal map`) [design, dds-bc5.md] |
| BC5 as `BC5U` | refused | n/a | recorded choice: "no file with it has been seen" (dds.md §6.2); see gap G11 |
| BC6H | n/a | 95 / 96 refused, `unknown(dxgi=95)` | [design, #3151]: no CPU decoder, no HDR texture use |
| BC7 | none exists (MS table) | 98 / 99 | read when on the grid and BC is sampled; else lib.rs:662 `BC7 needs sides that are multiples of 4 ({w}x{h}); it is not decoded on the CPU` or lib.rs:663 `GPU lacks BC texture support (BC7 is not decoded on the CPU)` [design, dds.md §6.3]; see G10 |
| 32-bit A8R8G8B8, X8R8G8B8, A8B8G8R8, X8B8G8R8 | masks of dds.md §2 / §2.1 | 28-29, 87, 91; **88, 93 since this branch** | read, converted to RGBA8 |
| 24-bit R8G8B8 (masks 0xFF0000/0xFF00/0xFF) | flags 0x40, read (lib.rs:256) | no DXGI code exists (MS legacy map: "Not available") | **read, in every role, any size** (pinned by this branch, fix A) |
| 24-bit "BGR" (masks 0xFF/0xFF00/0xFF0000) | refused (unknown) | n/a | gap G6; not a Direct3D 9 format either |
| 24-bit or 32-bit with `DDPF_ALPHAPIXELS` but a zero alpha mask, or other mask oddities | refused | n/a | gap G6 (no figure) |
| 16-bit R5G6B5, A1R5G5B5, X1R5G5B5, A4R4G4B4 | read (dds.md §2, §2.1) | **85, 86, 115 since this branch** | read |
| 16-bit X4R4G4B4, A8R3G3B2, L16; 8-bit A4L4; 32-bit G16R16 (two 16-bit channels), A2B10G10R10 / A2R10G10B10 | refused | 24 (R10G10B10A2, 32-bit), 35 (R16G16, 32-bit), 56 (R16, 16-bit) refused | gap G6; all in MS's common formats table |
| L8, A8L8 (luminance) | read; grey copied to R, G, B (lib.rs:604-613) | 61 (R8), 49 (R8G8) refused | read; meaning as grey: see G9 |
| A8 (alpha only) | refused | 65 refused | [design, dds.md §2.1]: what it looks like in the game is not known |
| V8U8 / signed uncompressed | refused | 31, 37, 51, 58, 63 refused | gap, no figure |
| `_TYPELESS` DXGI codes (27, 70, 73, 76, 79, 82, 90, 92, 97...) | n/a | refused `unknown(dxgi=N)` | gap G8; MS: a typeless resource's type is the application's to resolve |
| Float formats (10, 2, 41, 54...) | FourCC numbers 111-116 refused | refused | not a gap for this engine (no HDR texture use) |
| PNG bytes saved as `.dds` | decoded to RGBA8 (lib.rs:719, `normalize_dds`), indexed PNGs included: the decoder is set to `png::Transformations::EXPAND` (lib.rs:756), which turns a palette into RGB or RGBA (with tRNS) before the colour types are matched, so the `unsupported indexed PNG-encoded DDS` arm (lib.rs:801) is a fallback that expansion leaves unreachable; the test at lib.rs:1821-1833 decodes an indexed PNG with tRNS | | [design] |

Layout rules, every format:

- Mips: the stored count, 1 when 0 (dds.md §3). More than a chain down to 1x1 is refused
  by the flat loader (lib.rs:647 `{mips} mip levels for a {w}x{h} texture (at most
  {most})`); more than 32, or less data than the layout needs, by the parse
  (`pixel data is {actual} bytes, the layout needs {expected}`); more data is taken
  [design, #2164]. Full chains are not required by the engine (only `pbr check` warns).
- Sides of 0 or above 16384: lib.rs:643 `size {w}x{h} out of range (1 to 16384)`
  [design, #1995].
- Non-power-of-two: read. Block formats off the 4-texel grid: DXT1/3/5 and BC4/BC5
  decoded on the CPU; BC7 refused (above).
- Rows of uncompressed formats: packed tight, `(w * bpp + 7) / 8` [documented: MS
  "Programming Guide for DDS"; dds.md §3 since this branch].
- Cube maps: refused in a flat slot (lib.rs:639 `cube map (not used by the viewer)`);
  read only by the slot-4 cube loader (texture.rs `dds_cube_image`). DX10 cubes, arrays
  other than 1 (0 included), 1D and 3D: refused (`dx10_refusal`, lib.rs:391); legacy
  volumes of more than one slice refused (lib.rs:484) [design, #2981, #5132].
- Every refusal of a texture is one warning `texture not loaded: <path>: <reason>`
  (texture.rs:635, `guard::failed`); a flat file in the cube slot is an info line.

## 2. Per map role (engine/nvf-assets/src/authored.rs, crates/fnv-pbr/src/lib.rs)

The publishing rule `fnv_pbr::allowed_formats` (fnv-pbr lib.rs:50): `_orm` BC7, BC1, BC3;
`_n` BC5 (either sign), BC7, BC1, BC3; `_p` BC4 unsigned, BC1, BC3 [design, #5132,
pbr-materials.md "Compression and sizes"]. `fnvtool pbr check` applies it to every member
as `format-not-allowed` (error), plus `not-block-aligned` (error), `incomplete-mips`
(warning), `extra-mips` (error), `srgb-linear-member` (warning), `trailing-bytes`
(warning), `truncated` (error) (crates/fnvtool/src/pbr_check.rs).

What the engine does:

- `_orm` (`find`, authored.rs:497): refused only by `fnv_pbr::orm_refusal`
  (fnv-pbr lib.rs:69): BC4, BC5, L8, A8L8. Warning (authored.rs:512):
  `authored materials: <path> is in <FMT>, which has no red, green and blue of its own for
  an ORM map (use BC7, BC1 or BC3), so surfaces drawn with <key> keep the game's material
  (`fnvtool pbr check` refuses it too)`. DXT3 and every uncompressed colour layout (24-bit
  included) are drawn, at any size [design, #5132]. Not loadable: authored.rs:520
  `... could not be loaded; surfaces drawn with <key> keep the game's material`.
- `_n` (authored.rs:527): loaded in the two-channel role. Unsigned BC5 on the grid goes up
  as `Bc5RgUnorm` (Bevy rebuilds Z); BC5 off the grid, without BC, or signed goes up as
  `Rg8Unorm`; **every other format loads as a three-channel map** (X, Y, Z in R, G, B;
  texture.rs:568-574), BC4 is refused by `loader_refusal`. No format warning exists for
  `_n`. Not loadable: authored.rs:529 `... could not be loaded; the game's normal map is
  used`. Without tangents on the drawn mesh: authored.rs:1534 (info, once per set).
  See G4 and G9.
- `_p` (`height_map`, authored.rs:571): refused unless its own format is in the list
  (BC4U, DXT1, DXT5) and both sides are multiples of 4 (authored.rs:603, 661); a loose
  file by its header before the load. Warnings (authored.rs:579): `authored materials:
  <path> is in <FMT>, not in a height map's format (BC4_UNORM, DXT1 or DXT5), so it is not
  drawn (export it as BC4_UNORM)`, `... is signed (<FMT>); a height map is unsigned (0
  low, 1 high), so it is not drawn ...`, `... is <w>x<h>, a side not a multiple of 4, so it
  is not drawn (`fnvtool pbr check` refuses it too)` [design, review of 2026-11-20,
  #5132]. A depth of 0 loads nothing. See G7.
- `_albedo`: found, counted, never read [design, owner 2026-11-20, #3104].
- Plain `<stem>.dds` under `textures\pbr\`: unmatched, ignored [design, #3104]; see G2.

## 3. Set index rules (crates/fnv-pbr/src/lib.rs)

- One suffix peeled, once, from the file name (`classify`, lib.rs:165); anything else
  under `textures\pbr\` is unmatched (counted in the log line and `pbr list`) [design].
- A set needs `_orm` (authored) or `_p` (height only); `_n`, `.toml` or `_albedo` alone
  is incomplete and does nothing [design]. `pbr check`: `incomplete-set` warning.
- ASCII case and slash direction ignored (`fnv_vfs::normalize`); non-ASCII letters must
  match exactly [design].
- The key is the diffuse as resolved: record swaps, first-person twin, `\xbox\` to
  `\pc\` only where the PC diffuse exists (texture.rs:366, 778) [design].
- `1stperson` texture without an active set falls back to the plain name's set
  (lib.rs:352) [design].
- Each member resolves through the VFS on its own, so packs can mix [design]. An archive
  is mounted only when owned by an active plugin, listed in `SArchiveList` or MO2's list,
  or `Update.bsa` (fnv-vfs lib.rs:251, 267) [design].

## 4. Scalars `<stem>.toml` (crates/fnv-pbr/src/scalars.rs)

Keys `parallax_depth` 0..0.08, `roughness_scale` 0..2, `reflectance` 0..1, `metal_gain`
1..40. Lenient [design]: unknown key `unknown key \`<k>\`: ignored` (scalars.rs:118);
non-number `\`<k>\` is a <type>, not a number: ignored` (126); NaN/inf (131); out of
range `\`<k>\` = <n> is outside <lo> to <hi>: clamped to <c>` (140); not UTF-8 / not TOML
ignored whole (94, 103). Logged as `authored materials: <path>: <warning>`
(authored.rs:452); unreadable: authored.rs:457. Keys are matched case-sensitively
(`Parallax_Depth` is an unknown key): G13.

## 5. Shapes that never take a set or a height map

- No set [design, pbr-materials.md "Where a set does not apply"]: unlit, additive,
  multiplied, refracting, particles (particles.rs:1350), hair, skin and FaceGen
  (authored.rs:810), object and landscape LOD models (`is_lod_model`, model.rs:2101,
  nif_spawn.rs:2453), `textures\pipboy3000\`, `textures\interface\` (authored.rs:816);
  unlit copies drop the set. Not counted per file in any warning; the exit summary
  counts builds "not eligible" and "on excluded textures".
- No height map, game or authored [design, pbr-materials.md "Height maps"; gate in
  `fnv_pbr::height::height_gate`]: alpha-tested (unless `NVF_PBR_PARALLAX_MASK=1`),
  blended, double-sided, decal, no tangents on the drawn mesh, unlit/refracting/holed;
  never skin, eye or hair (`game_height_part`). The exit summary counts each reason.
- Landscape layers take only a set's `_p` (no `_orm`, no `_n`) [design, stage 1 of
  #3322]; loose `textures\landscape\<name>_p.dds` is not read [design, #3486].
- An object's loose `_p` that no NIF slot 3 names is not read [design, #3486 item 4].

## 6. Ground packs: height in the diffuse's DXT5 alpha (crates/fnv-pbr/src/ground.rs)

`ground_alpha` (ground.rs:65) [design, #3486 part B, #3829]: an active set always wins;
read only from DXT5 (any header), not a cube, sides multiples of 4, not stated opaque, alpha
varying by at least 16 (ground.rs:15) on the largest level of at most 256 texels
(ground.rs:18). DXT3, BC7, A8R8G8B8, A8B8G8R8, A4R4G4B4, A8L8 with a real alpha are
refused (ground.rs:73), logged once for the first such file (texture.rs:1098 (info, once) `landscape
heights: <path> is <Format>, whose alpha is not read as a height (DXT5 is); such textures
stay flat (the only one said)`). Only with Terrain parallax on and anti-tiling not
applying. Depth fixed at 0.03. The file is parsed without `normalize_dds` (a PNG saved as
`.dds` gives no height; it still loads as a picture). A1R5G5B5 is missing from the list at
ground.rs:73, so a ground diffuse in that layout with a real alpha comes back `NoAlpha`
(quietly flat) instead of `Refused` (logged) or `Opaque`; DX10 code 86 reaches that path
too since fix B. An old gap, not this branch's: G16.

## 7. Gaps ranked by how likely a real pack hits them

Likelihood is from the docs' own counts where they exist: the loose files of two mod
lists (dds.md §6.2: 60,826 files; masks 23,257, DXT1 19,980, DXT5 14,806, DXT3 2,737, DX10
BC3_SRGB 41, `ATI2` 3, `BC5S` 1, DX10 BC7 1; no `BC4U`/`BC4S`/`ATI1`/`BC5U`/BC6H) and
jojokengly's pack audit in #3486. "No figure" means nobody has counted it.

| # | Gap | Likelihood (evidence) | Size | Risk | Decision? |
|---|---|---|---|---|---|
| G1 | Road strips and other blended, alpha-tested, double-sided or decal shapes draw no height map | high: Sandy Roads 2K, 32-36 road builds flat [observed, #3486] | large (cut-out alpha is read unshifted in every depth pass) | high | yes, and recorded as a known limit (pbr-materials.md stage 4) |
| G2 | Other packs' PBR layouts are not read: a plain-name `textures\pbr\<path>.dds` base colour and `_rmaos` (roughness, metallic, AO, specular) maps are unmatched; the survey counts `_rmaos` among unread files | high for anyone porting such a pack [hypothesis: no FNV pack counted]; the survey already names the suffix | medium to large (a second reader, channel remap, an albedo slot) | medium | yes: the format is the maintainer's (#3104) |
| G3 | Object `_p` beside a diffuse but not wired in a NIF slot 3 | low: Physically Based Texturing - Everything, 5 of 84 `_p` unwired [observed, #3486] | small | medium (would misread rock/rubble maps) | decided: not read (#3486) |
| G4 | An `_n` holding two channels in a three-channel file (blue left 0, or DXT5 with X in alpha, "DXT5nm") is read as X, Y, Z: flat-looking or wrong shading, no warning | no figure; plausible where a tool lacks BC5 | small to medium (detect an empty blue, rebuild Z; a swizzle needs a rule) | medium (a heuristic can misjudge a real map) | yes |
| G5 | Legacy pixel formats whose flags carry bits beyond the FourCC/RGB/luminance/alpha-pixels ones are refused as unknown, though MS documents each flag as a bit ("DDPF_FOURCC: dwFourCC contains valid data") | no figure [hypothesis: some writers set private high bits on normal maps; not checked] | small (test bits, not the whole value) | low for the engine; the listing's `format` names and the parity oracle must change in step (dds.md §5) | yes: dds.md §5 records whole-value matching |
| G6 | Uncompressed legacy layouts outside the table: 24-bit with B in the high byte, X4R4G4B4, A8R3G3B2, A4L4, L16, G16R16, A2B10G10R10, odd alpha-mask combinations | unknown share of the 23,257 mask files (their layouts were not broken down) | small per row (new `Format` variants touch ~8 exhaustive matches) or medium (a generic reader by masks) | low | yes: table rows vs. a generic reader, and the listing names |
| G7 | A `_p` in L8, A8L8, R8G8B8, BC5 or BC7 is refused (also a slot-3 game map is not, so the rules differ by source) | no figure; hand-made height maps are often uncompressed grey | small (extend the list) | low | yes: #5132 made the engine follow the publishing rule |
| G8 | DX10 one- and two-channel uncompressed codes (R8 61, R8G8 49, R16 56, A8 65) and the `_TYPELESS` codes are refused | low: DX10 files in the mod lists were BC3_SRGB 41 and BC7 1 | small to medium (role semantics: R8 vs L8 grey, R8G8 as a two-channel `_n`) | low | yes |
| G9 | Legacy A8L8 / L8 are read with their Direct3D 9 meaning (grey in R, G, B): an `_n` saved as two-channel A8L8 [hypothesis: some writers store R8G8 data so] or L8 loads as a grey three-channel normal, no warning | no figure | small (refuse luminance as a normal map, or read A8L8 as R8G8 in the `_n` role) | low | yes |
| G10 | BC7 off the 4-texel grid, or on a GPU without BC sampling, is refused (no CPU decoder) | low: one DX10 BC7 file in 60,826; `pbr check` refuses off-grid members anyway | large (a BC7 decoder, well over 300 lines) | medium | no decision; size |
| G11 | Legacy FourCC `BC5U` refused | none seen in the mod lists | trivial (one match arm, as `ATI1` was taken on the DirectXTex wiki's word, #3151) | low | a nod: dds.md and a test pin the refusal |
| G12 | Ground packs whose height alpha is in DXT3, BC7 or uncompressed RGBA stay flat | low: Sandstone Desert 64 of 67, Tale of Two Landscapes 70 of 72 LTEX diffuses are DXT5 [observed, #3486] | small for uncompressed and DXT3 (an R8 image), large for BC7 | low | yes: #3486 part B chose DXT5 for the first version |
| G13 | Scalar keys are case-sensitive; `normal_strength` is not a key | no figure | trivial | low | a nod |
| G14 | DXT2/DXT4 FourCCs refused | no figure, none in the mod-list counts | small (premultiplied alpha) | low | yes (alpha meaning) |
| G15 | A layout without alpha (R8G8B8, X8R8G8B8, R5G6B5, L8 ...) used as a game normal map with a top-level side under 4 texels keeps its made-up alpha of 255 as a full specular mask: `lacks_alpha` (texture.rs:585) knows such layouts only through the mean-alpha rule `alpha_unpainted` (texture.rs:440), which looks at levels of 4x4 and up only (the tiny-map case of #6232) | low: needs a tiny normal map in an uncompressed layout; no figure | small (count those layouts as lacking alpha) | low, but it changes how such maps look, so a change of its own | no; pinned as is by `uncompressed_24_bit_files_load_in_every_role_at_any_size` (5x3) |
| G16 | Ground diffuse in A1R5G5B5 (legacy or DX10 86) with a real alpha: `ground_alpha` says `NoAlpha`, not `Refused` or `Opaque` (ground.rs:73), so the survey and the log say nothing | very low | trivial (add it to the list) | low | no |
| — | Uncompressed 24-bit R8G8B8 | the roadmap's "accept 24-bit DDS" | — | — | **not a gap**: read already; pinned by fix A |
| — | DX10 B8G8R8X8, B5G6R5, B5G5R5A1, B4G4R4A4 | none in the mod-list counts | — | — | **fixed**: fix B |

Deliberate and documented, not counted as gaps: BC6H; DX10 cubes/arrays/volumes; A8;
cube maps in flat slots; `_orm` in BC4/BC5/L8/A8L8; signed `_p`; `_p` off the grid;
`_albedo`; incomplete sets; LOD, skin, hair, FaceGen, effects, Pip-Boy and interface
textures; landscape `_orm`/`_n`; loose landscape `_p`; archives not owned by an active
plugin; packs' extra bytes after the counted levels.

## 8. What this branch fixed

- **Fix A, commit c08bb73c3f** (no behaviour change): uncompressed 24-bit R8G8B8 was
  already read. Pinned with tests in fnv-dds (tight rows on a 5x3 three-level file, odd
  width), nvf-assets texture.rs (loads in the colour, linear, normal and two-channel
  roles, with and without BC, exact data; as a normal map a 5x3 file keeps a full
  specular mask, G15, and an 8x4 one holds none, by the mean-alpha rule; follow-up
  commit), nvf-assets authored tests
  (a 24-bit `_orm` at 6x5 and `_n` make a set with no warning; a 24-bit `_p` is refused
  with one warning) and fnvtool's survey `load_check`. dds.md §3 now states the row
  pitch [documented: MS "Programming Guide for DDS", DDS File Layout]; pbr-materials.md
  says what the engine does with uncompressed members.
- **Fix B, commit dd2b0a3d9b**: DX10 codes 85 (B5G6R5_UNORM), 86 (B5G5R5A1_UNORM),
  88 and 93 (B8G8R8X8_UNORM, _SRGB) and 115 (B4G4R4A4_UNORM) are read as R5G6B5,
  A1R5G5B5, X8R8G8B8 and A4R4G4B4 [documented: MS "Legacy Formats: Map Direct3D 9
  Formats to Direct3D 10"; MS "DXGI_FORMAT enumeration" for the numbers and the byte
  order; both read on 2026-12-11]. A B8G8R8X8 normal map holds no specular mask only
  where the mean-alpha rule applies (levels of 4x4 and up), as for its legacy form. Shared by
  the engine and `fnvtool pbr survey` (fnv-dds parse), so their verdicts move together;
  the check's member lists are unchanged. dds.md §6.2 lists them; the BC6H code numbers
  there are now cited. The tests give the channels of every texel distinct non-zero values
  (B5G5R5A1 also a texel with its alpha bit clear) and check, per code and in every role, the exact RGBA8 and that the same bytes under the
  legacy masks decode the same (texture.rs
  `dx10_codes_of_the_legacy_uncompressed_layouts_load_as_those_layouts`; fnv-dds
  `every_accepted_dxgi_code_names_its_format_hint_and_offset`).

## 9. What the main session should run

- `cargo test --workspace --release` (fnv-dds, fnvtool tests above) and the engine's
  `cargo test -p nvf-assets --lib` (the new texture.rs and authored tests); both clippies.
- `fnvtool pbr survey <pack>` and `fnvtool dds list` on the packs at hand, before and
  after this branch: count the files whose verdict changes (expected: only DX10 files with
  codes 85, 86, 88, 93, 115, none of which the mod-list count found). Fix A changes no
  verdict.
- A still with a pack loaded is owed only if the survey finds such files.
- G2, G4, G5 and G7 are the decisions worth putting to the maintainer first.
