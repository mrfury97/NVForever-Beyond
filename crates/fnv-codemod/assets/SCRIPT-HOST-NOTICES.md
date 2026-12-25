# Bundled Script Host Notices

NVForever ships one unified `wasm32-wasip2` script-host component serving API versions
0.1, 0.2, 0.3, 0.3.1 and 0.4:

- `luau_host.wasm`: corresponding source: [the Luau Script Host guest](../luau-host/) (`mlua 0.12.3`, `luau0-src 0.24.1+luau748`, `wit-bindgen 0.64.0`)

Each guest package's `Cargo.lock` pins its exact dependency tree. This file
records third-party notices for components in the locked host dependency
graphs and candidate toolchain runtime inputs. It separates three scopes
that must not be conflated:

- **Build-host preparation:** packages compiled for the build machine
  (for example `unicode-ident`, `wit-bindgen-rust-macro`, `cc`,
  `autocfg` and `find-msvc-tools`; `luau0-src` is also a host crate,
  while its vendored Luau C++ sources are compiled separately for
  Wasm, and `mlua-sys` contributes a build-host build script and a
  target Rust binding library). Their licences are enumerated under
  "Locked Luau host graph" below and covered by the texts linked or
  printed here.
- **Target inputs:** packages whose target compilation the verified guest
  build logs show for `wasm32-wasip2` (see "Target-input packages").
- **Runtime/linked contents:** what survives in the stripped shipped
  binary. Cargo lockfiles and target metadata do not establish this;
  see the linked-coverage scope below.

The Luau C++ sources were compiled for the target by the target compiler
and archive commands in the verified build logs, against the SDK sysroot.

The bundled Linux CI host is the unified API 0.4 `luau_host.wasm` (serving
API versions 0.1, 0.2, 0.3, 0.3.1 and 0.4), built on Linux (`codemod-wasm` CI,
Ubuntu 24.04.5 LTS, runner image `ubuntu24` `20261129.29.1`, Rust 1.100.1
`20ddd0171`, WASI SDK 34.0, `wasi-libc` `2e6fb9d8ee0c`, LLVM/Clang
`23.1.0-wasi-sdk` `895aa2c896ad`, `--locked`, `incremental=0`, remapped
`/nvf-src` and `/cargo-registry`) in run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/50822322015>
(2,803,095 bytes, SHA-256
`71f989f51379a9235a430764d4cf19987eb61d3636962c59d225dbd9c5b931ea`,
superseding run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/50262685289>
of 2,803,079 bytes, SHA-256
`38a70dc58fdf679a41e9d8e2988554e70a6e18d9de60b55c117a24db94b9e977`, and
the `9fa5f24230d` bytes of 2,748,324 bytes, SHA-256
`cc01b88845aa978bede199319957e0393f0b66d0e84ac9cef63b9d75ec7b75f1`).
The linked-content audit below is historical.

The previous Windows build of `luau_host.wasm` uses Rust 1.100.1, WASI SDK 34.0
and the locked release build for `wasm32-wasip2`. It contains 2747172 bytes
(SHA-256 `f7189f70879d902391a3e511209838bcc063ebb9ce6fcbf4c537c0671ac3a782`).

The previous API 0.4 `luau_host.wasm` was built on Linux (`codemod-wasm` CI,
Ubuntu 24.04.5 LTS, runner image `ubuntu24` `20261129.29.1`) for
`wasm32-wasip2` with Rust 1.100.1 (`20ddd0171`) and WASI SDK 34.0 (`wasi-libc`
`2e6fb9d8ee0c`, LLVM/Clang `23.1.0-wasi-sdk` `895aa2c896ad`) from the unchanged
locked dependency graph (`--locked`, `incremental=0`, remapped repository
`/nvf-src` and registry `/cargo-registry`), from `codemod-wasm` CI run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/50769357292>. It
contains 2,748,340 bytes (SHA-256
`092e9f95bd67cec1ec8946addad84ea08a2f098c8563c203b61ed87d3ee55323`).

The prior API 0.4 `luau_host.wasm` baseline (synced in commit `9fa5f24230d`) was
built on Linux (`codemod-wasm` CI, Ubuntu 24.04) for `wasm32-wasip2` with
Rust 1.100.1 and WASI SDK 34.0 from the unchanged locked dependency graph
(`--locked`, `incremental=0`, remapped repository `/nvf-src` and registry
`/cargo-registry`), verified green by `codemod-wasm` in run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/50262433468>. It
contains 2,748,324 bytes (SHA-256
`cc01b88845aa978bede199319957e0393f0b66d0e84ac9cef63b9d75ec7b75f1`).

The prior `main` API 0.3.1 `luau_host.wasm` baseline was built on Linux
(`codemod-wasm` CI, Ubuntu 24.04) for `wasm32-wasip2` with Rust 1.100.1 and
WASI SDK 34.0 in run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/49536126511>
(combining the API 0.3.1 world, acoustics, and rig extensions from #7509–#7511,
the `pad-input` import from #8005, and the `coop-net` Luau bindings from
#7620). It contains 2,556,895 bytes (SHA-256
`a38ada8a3a16a4ca8be101a356cdb81c62cb019145da55d32a84413debcccd59`). The
earlier pre-#7620 `main` baseline (`3a89aa1b509`, #7511, 2,510,188 bytes,
SHA-256 `c6e047c2b9484389eb00cfc949561a4c57e6793e7f070bb3bff07e69139fe2f4`) was
built on Linux (`codemod-wasm` CI, Ubuntu 24.04) for `wasm32-wasip2` with Rust
1.100.1 and WASI SDK 34.0 in run
<https://github.com/LootJunkieAzza/NVForever/actions/runs/49506311024>,
incorporating the 0.3 world's `pad-input` import (#8005, earlier Linux CI bytes
from <https://github.com/LootJunkieAzza/NVForever/actions/runs/49241295619/attempts/1>
and <https://github.com/LootJunkieAzza/NVForever/actions/runs/49241295619/attempts/2>)
and the API 0.3.1 world, acoustics, and rig extensions (prior #7620 Linux CI
runs before the 0.3.1 merge:
<https://github.com/LootJunkieAzza/NVForever/actions/runs/49516622418> and
<https://github.com/LootJunkieAzza/NVForever/actions/runs/49187198097>; prior
pre-#7620 API 0.4 Linux CI run:
<https://github.com/LootJunkieAzza/NVForever/actions/runs/49557999270>,
2,700,556 bytes, SHA-256
`b8e865de89913f5ad3cf8717b927b708ca0826473ef1f1c12bafe32bfdbe6a75`).
The locked dependency graph is unchanged. The earlier link-map observations
below apply to the earlier API 0.3 baseline.

The [Apache-2.0 text](../../nvforever-codemod/LICENSE-APACHE) and the
[MIT text](../../nvforever-codemod/LICENSE-MIT) accompany the SDK and are
the standard texts referenced for the MIT OR Apache-2.0 alternatives below
where a package is not given its own exact linked text. Both are carried
into release archives by the release notice generator (see
`tools/release/third_party_licenses.py`), which appends this index and
every text it links — resolved and labelled by repository path — to
`THIRD-PARTY-LICENSES.txt`, alongside the root and engine workspace notices.

## Luau (`luau0-src 0.24.1+luau748`)

[Exact licence text](script-host-licenses/luau0-src-0.24.1+luau748-LICENSE).
That text names Roblox Corporation and Lua.org, PUC-Rio for Luau itself,
and Aleksandr Orlenko for the `luau0-src` wrapper.

Leaf text for the Lua-derived sources: retained sources such as
`VM/src/lapi.cpp` state "This code is based on Lua 5.x implementation
licensed under MIT License; see lua_LICENSE.txt for details". The exact
pinned leaf text is carried as
[luau-0.748-lua_LICENSE.txt](script-host-licenses/luau-0.748-lua_LICENSE.txt)
(1,068 bytes, SHA-256
`8fc3b1ad94d6ca69763e5553eed4551dfacfd49785a76680fd4e5f1c1518c656`),
from `lua_LICENSE.txt` at luau-lang/luau tag `0.748` (commit
`3d91c9d5c280c95bfc4be63aac46012cf861d394`), the upstream release the
vendored `luau748` sources correspond to. It is distinct from, and does
not replace, the `luau0-src` wrapper text above. Link-map evidence for
the byte-identical shipped guest (see "Link-map verified associations"
below) positively retains 62 of the 63 extracted `mlua-sys` native
members in the shipped Luau output.

## mlua 0.12.3, mlua-sys 0.14.0

[Exact licence text](script-host-licenses/mlua-0.12.3-LICENSE) (MIT) is
the `mlua` package text. It is also the pinned workspace attribution
for `mlua-sys 0.14.0` (lock checksum
`8db86de232224cf3909104dd1a2b46eaf94f0f31e137dd15f1ff185a1e54a31f`):
`mlua-sys` declares MIT in its locked manifest, but its locked archive
contains no licence file and the `mlua-sys/` subcrate carries no
separate licence file. Provenance is the registry archive's
`.cargo_vcs_info.json`, which pins git `cbd45a79ffdcf424314eaf43b51dcb6807ef5297`
with `path_in_vcs` `mlua-sys`; at that revision `mlua-sys/Cargo.toml`
declares `license = "MIT"` for version 0.14.0, and the workspace-root
MIT `LICENSE` at that revision is byte-identical to the text linked
here (SHA-256
`63b61a30d3e3abcfcb1bda4b99f4eea9fdb7d6ab05fbc513461fef6cf89baf29`).
The shared text is therefore explicitly associated with `mlua-sys` as
a generic/shared pinned workspace text, not as a licence file from
its locked archive. `mlua-sys` contributes a build script compiled
for the build host and a target Rust binding library compiled for
`wasm32-wasip2`; the vendored Luau C++ sources are attributed to
`luau0-src` (see Luau above), not to `mlua-sys`.

## foldhash 0.2.0

The locked Luau host dependency graph includes `foldhash 0.2.0` (Zlib).
The earlier Luau `cargo build -vv` log shows it compiled only on the
build host (proc-macro/build chain), not for the Wasm target. Its
source notice is printed in full here, as the existing Wasm verifier
requires; the same exact text is also carried in the release bundle as
[foldhash-0.2.0-LICENSE](script-host-licenses/foldhash-0.2.0-LICENSE).

```text
Copyright (c) 2024 Orson Peters

This software is provided 'as-is', without any express or implied warranty. In
no event will the authors be held liable for any damages arising from the use of
this software.

Permission is granted to anyone to use this software for any purpose, including
commercial applications, and to alter it and redistribute it freely, subject to
the following restrictions:

1. The origin of this software must not be misrepresented; you must not claim
    that you wrote the original software. If you use this software in a product,
    an acknowledgment in the product documentation would be appreciated but is
    not required.

2. Altered source versions must be plainly marked as such, and must not be
    misrepresented as being the original software.

3. This notice may not be removed or altered from any source distribution.
```

## Target-input and build-host packages (observed roles)

The complete observed Luau Rust target compile set from the earlier
`cargo build -vv` log is `bitflags`, `bstr`, `cfg-if`, `either`, `libc`,
`lock_api`, `maybe-dangling`, `memchr`, `mlua`, `mlua-sys`, `num-traits`,
`nvforever-codemod`, `nvforever-luau-host`, `parking_lot`,
`parking_lot_core`, `rustc-hash`, `scopeguard`, `smallvec`, and
`wit-bindgen` (19 including the two local crates). Exact texts are
kept for these plausible target inputs; final retention in the
stripped link is not asserted (see limitation below). Packages
compiled only on the build host are labelled as such and are not
target inputs.

Target-compiled (exact package MIT texts carried where the package
MIT file differs from the SDK substitute; Apache-2.0 alternative is
the standard text linked at the top unless a package-exact Apache
text is linked):

- `bitflags 2.13.2` (MIT OR Apache-2.0):
  [MIT](script-host-licenses/bitflags-2.13.2-LICENSE-MIT).
- `bstr 1.14.0` (MIT OR Apache-2.0; MIT names Andrew Gallant):
  [MIT](script-host-licenses/bstr-1.14.0-LICENSE-MIT).
- `cfg-if 1.0.5` (MIT OR Apache-2.0; MIT names Alex Crichton):
  [MIT](script-host-licenses/cfg-if-1.0.5-LICENSE-MIT).
- `either 1.19.0` (MIT OR Apache-2.0; MIT file names only
  "Copyright (c) 2015"):
  [MIT](script-host-licenses/either-1.19.0-LICENSE-MIT).
- `libc 0.2.191` (MIT OR Apache-2.0; both sides — target and build host):
  [MIT](script-host-licenses/libc-0.2.191-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/libc-0.2.191-LICENSE-APACHE).
- `maybe-dangling 0.1.2` (Zlib OR MIT OR Apache-2.0, all three kept):
  [Zlib](script-host-licenses/maybe-dangling-0.1.2-LICENSE-ZLIB),
  [MIT](script-host-licenses/maybe-dangling-0.1.2-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/maybe-dangling-0.1.2-LICENSE-APACHE).
- `lock_api 0.4.14` (MIT OR Apache-2.0):
  [MIT](script-host-licenses/lock_api-0.4.14-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/lock_api-0.4.14-LICENSE-APACHE).
  `parking_lot 0.12.5` and `parking_lot_core 0.9.12` (MIT OR Apache-2.0)
  carry the same exact MIT and Apache-2.0 texts (identical file hashes in
  the locked packages), so the same two links serve all three packages.
- `memchr 2.8.3` is Unlicense OR MIT (not MIT OR Apache-2.0; both sides):
  [Unlicense](script-host-licenses/memchr-2.8.3-COPYING) and
  [MIT](script-host-licenses/memchr-2.8.3-LICENSE-MIT).
- `num-traits 0.2.19` (MIT OR Apache-2.0):
  [MIT](script-host-licenses/num-traits-0.2.19-LICENSE-MIT).
- `rustc-hash 2.1.4` (Apache-2.0 OR MIT; its own exact texts, MIT file
  carries no copyright line):
  [MIT](script-host-licenses/rustc-hash-2.1.4-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/rustc-hash-2.1.4-LICENSE-APACHE).
- `scopeguard 1.2.0` (MIT OR Apache-2.0):
  [MIT](script-host-licenses/scopeguard-1.2.0-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/scopeguard-1.2.0-LICENSE-APACHE).
- `smallvec 1.16.6` (MIT OR Apache-2.0; MIT names The Servo Project
  Developers): [MIT](script-host-licenses/smallvec-1.16.6-LICENSE-MIT).
- `wit-bindgen 0.64.0` (target) is Apache-2.0 WITH LLVM-exception OR Apache-2.0
  OR MIT. The LLVM-exception text is the shared byte-identical file
  [wasi-LICENSE-APACHE-LLVM](script-host-licenses/wasi-LICENSE-APACHE-LLVM),
  serving both the wit-bindgen and pinned WASI labels; the Apache-2.0
  and MIT alternatives are the SDK texts linked at the top of this file.
  The same three alternatives apply to the locked `wit-bindgen-core`,
  `wit-bindgen-rust`, `wit-bindgen-rust-macro`, `wasm-encoder`,
  `wasm-metadata`, `wasmparser`, `wit-component` and `wit-parser`
  packages (build-host/proc-macro roles except where the target CABI
  archive was requested). The verified build logs show the target
  wit-bindgen CABI archive requested; its retained membership is a
  linking question, not asserted here.
- `mlua 0.12.3` (target Rust library; MIT text above) and
  `mlua-sys 0.14.0` (build-host build script, target Rust binding
  library; MIT declared, no licence file in its locked archive):
  [shared pinned workspace MIT](script-host-licenses/mlua-0.12.3-LICENSE)
  (generic/shared — see mlua section for the `.cargo_vcs_info.json`
  provenance). `luau0-src` is a build-host crate whose vendored Luau
  C++ sources were compiled separately for Wasm and are attributed
  there (see Luau section), not via `mlua-sys`.

Build-host only (exact texts kept, not target inputs):

- `equivalent 1.0.3` (Apache-2.0 OR MIT):
  [Apache-2.0](script-host-licenses/equivalent-1.0.3-LICENSE-APACHE) and
  [MIT](script-host-licenses/equivalent-1.0.3-LICENSE-MIT).
- `log 0.4.35` (MIT OR Apache-2.0):
  [MIT](script-host-licenses/log-0.4.35-LICENSE-MIT) and
  [Apache-2.0](script-host-licenses/log-0.4.35-LICENSE-APACHE).
- `unicode-ident 1.0.27` is (MIT OR Apache-2.0) AND Unicode-3.0:
  [MIT](script-host-licenses/unicode-ident-1.0.27-LICENSE-MIT) and
  [Unicode-3.0](script-host-licenses/unicode-ident-1.0.27-LICENSE-UNICODE);
  its Apache-2.0 alternative is the standard text linked at the top of
  this file. Proc-macro chain inputs (`proc-macro2`, `quote`, `syn`,
  `serde_derive`, `wit-bindgen-rust-macro`) are build-host preparation.
- `foldhash 0.2.0` (Zlib): see its section above (inline + file).
- `lua-src 551.1.1` and `luajit-src 210.7.5+63c8f1a`: Rust build
  helpers compiled for the build host; the recorded native compilation
  selected Luau, so they are not the compiled guest backend.

The remaining locked packages are MIT OR Apache-2.0 (or MIT only, for
`which 8.0.7`, `zmij 1.0.23`, `lua-src`, and `luajit-src`), covered by
the standard MIT and Apache-2.0 texts linked at the top of this file
and carried, labelled by their `crates/nvforever-codemod/` paths, in
the release bundle. They are enumerated, with roles, below; none adds
a licence expression beyond MIT, Apache-2.0, Zlib, Unlicense,
Unicode-3.0 and the LLVM exception already printed or linked above,
except the four platform-only lockfile entries named at the end of
the enumeration. Carrying exact texts for plausible target inputs
above does not assert final retention or completeness.

## Locked Luau host graph

All 63 packages in `crates/fnv-codemod/luau-host/Cargo.lock`, sorted.
Roles follow the hosted build's resolved graph: build-host preparation
packages (compiled for the build machine, including proc-macro inputs
such as `unicode-ident`, `proc-macro2`, `quote`, `syn`, `serde_derive`
and `wit-bindgen-rust-macro`, and build scripts such as `cc`, `autocfg`,
`find-msvc-tools`, `shlex` and `jobserver`) are distinguished in the
scope note at the top; `luau0-src` is a host crate whose vendored
Luau C++ sources are compiled separately for Wasm, while `mlua-sys`
contributes a build-host build script and a target Rust binding
library. The optional
Lua/LuaJIT backends (`lua-src`, `luajit-src`) are in the lock graph as
build inputs but are not the compiled Luau backend. Four lockfile
entries (`getrandom 0.4.3`, `r-efi 6.0.0`, `redox_syscall 0.5.18`,
`windows-link 0.2.1`) are platform-specific dependencies absent from the
hosted `wasm32-wasip2` resolve graph; their locked licence expressions
are MIT OR Apache-2.0 (MIT for `redox_syscall`), except
`r-efi 6.0.0`, which also offers LGPL-2.1-or-later. No LGPL text is
printed here because that package is not a target input of the shipped
host; if it ever becomes one, its full LGPL-2.1 text must be added to
this bundle before shipping. `allocator-api2` does not appear in this
graph (it was a dependency of the removed JavaScript host).

```text
anyhow 1.0.105
autocfg 1.5.1
bitflags 2.13.2
bstr 1.14.0
cc 1.13.0
cfg-if 1.0.5
either 1.19.0
equivalent 1.0.3
find-msvc-tools 0.1.17
foldhash 0.2.0
getrandom 0.4.3
hashbrown 0.17.2
heck 0.5.0
id-arena 2.3.0
indexmap 2.14.2
itoa 1.0.19
jobserver 0.1.35
leb128fmt 0.1.0
libc 0.2.191
lock_api 0.4.14
log 0.4.35
lua-src 551.1.1
luajit-src 210.7.5+63c8f1a
luau0-src 0.24.1+luau748
macro-string 0.3.0
maybe-dangling 0.1.2
memchr 2.8.3
mlua 0.12.3
mlua-sys 0.14.0
num-traits 0.2.19
nvforever-codemod 0.1.0
nvforever-luau-host 0.2.0
parking_lot 0.12.5
parking_lot_core 0.9.12
pkg-config 0.3.34
prettyplease 0.3.0
proc-macro2 1.0.107
quote 1.0.47
r-efi 6.0.0
redox_syscall 0.5.18
rustc-hash 2.1.4
scopeguard 1.2.0
semver 1.0.28
serde 1.0.229
serde_core 1.0.229
serde_derive 1.0.229
serde_json 1.0.154
shlex 2.0.1
smallvec 1.16.6
syn 3.0.10
unicode-ident 1.0.27
wasm-encoder 0.264.0
wasm-metadata 0.264.0
wasmparser 0.264.0
which 8.0.7
windows-link 0.2.1
wit-bindgen 0.64.0
wit-bindgen-core 0.64.0
wit-bindgen-rust 0.64.0
wit-bindgen-rust-macro 0.64.0
wit-component 0.264.0
wit-parser 0.264.0
zmij 1.0.23
```

## Rust standard library and toolchain runtime (guest builds)

The verified guest builds used Rust 1.100.1. Its standard-library and
toolchain runtime attribution is the official
[COPYRIGHT](script-host-licenses/rust-COPYRIGHT),
[LICENSE-MIT](script-host-licenses/rust-LICENSE-MIT) and
[LICENSE-APACHE](script-host-licenses/rust-LICENSE-APACHE) of the Rust
1.100.1 release. Those top-level texts are distinct from the installed
distribution's `COPYRIGHT-library.html` (Rust 1.100.1, 1,512,086 bytes,
SHA-256 `626556344c12679d7cab2c1aa2ce80de01937b62c2c88c62f0650a469be18799`),
which was reconciled against the pinned Rust 1.100.1 library lock
(`library/Cargo.lock`). Plausible sysroot inputs for `wasm32-wasip2`
from that lock include `compiler_builtins 0.1.160`,
`rustc-demangle 0.1.28`, `wasip2 2.0.1+wasi-0.2.12`, sysroot
`libc 0.2.189` (and `0.2.184` also listed in the HTML), and sysroot
`wit-bindgen 0.62.0` — distinct from the guest lock's `wit-bindgen
0.64.0` and `libc 0.2.191`. Source-level disposition of those sysroot
inputs (positively retained ones are marked as such below):

- `compiler_builtins 0.1.160`: no separate crate entry in that HTML
  inventory; its exact pinned notice is carried here:
  [rust-compiler-builtins-0.1.160-LICENSE.txt](script-host-licenses/rust-compiler-builtins-0.1.160-LICENSE.txt),
  `library/compiler-builtins/LICENSE.txt` of Rust 1.100.1 (15,078
  bytes, SHA-256
  `ab6eec6caf0fa5775e411c7a8bc6a45c4ef2956b0980b157ab74fc5cd62a928b`).
  Its in-tree manifest (`library/compiler-builtins/compiler-builtins/Cargo.toml`)
  declares `MIT AND Apache-2.0 WITH LLVM-exception AND (MIT OR
  Apache-2.0)`; the notice text itself states MIT AND Apache-2.0 WITH
  LLVM-exception, with a libm MIT note. Positively retained in the
  shipped Luau guest: the single retained member of
  `libcompiler_builtins-2d1e55458d4db21e.rlib` defines `__multi3`.
  No standalone SDK `libclang_rt.*`/compiler-rt input or retained row
  was identified; the `llvm-compiler-rt-LICENSE` text below is
  preserved conservatively.
- `rustc-demangle 0.1.28`: positively retained in both the shipped
  Luau guest and the test fixture — the pinned sysroot symbol
  comparison confirms the v0 code-suffix `CsjLBEaTCAnoJ_14rustc_demangle`
  instantiations in both link maps. It is explicitly associated with
  the already carried exact texts: its MIT text (Alex Crichton) is
  byte-identical to [cfg-if-1.0.5-LICENSE-MIT](script-host-licenses/cfg-if-1.0.5-LICENSE-MIT)
  and its Apache-2.0 text is byte-identical (after CRLF/LF
  normalization) to [wasi-LICENSE-APACHE](script-host-licenses/wasi-LICENSE-APACHE).
  The library-lock crate `dlmalloc 0.2.14` is separate: no positive
  Rust `dlmalloc` attribution in either output (see scope note below).
- `wasip2 2.0.1+wasi-0.2.12` and sysroot `wit-bindgen 0.62.0`:
  positively retained in both outputs — both maps define
  `wasip2::proxy::___link_custom_section_describing_imports` (identical
  to the pinned `libwasip2-76618f872c1be10c.rlib` symbol) and carry
  custom sections naming `wasip2 2.0.1+wasi-0.2.12` and wit-bindgen
  0.62.0. The guest lock's `wit-bindgen 0.64.0` is a distinct version,
  likewise target-compiled (see above). All are Apache-2.0 WITH
  LLVM-exception OR Apache-2.0 OR MIT; the exact LLVM-exception text
  is the shared file linked above, with the standard Apache-2.0/MIT
  texts at the top of this file. The exported `cabi_realloc` in both
  outputs is Rust standard-library code
  (`library/std/src/sys/pal/wasi/cabi_realloc.rs` at Rust 1.100.1,
  weak definition with its force-codegen static in the merged
  objects). The requested native `libwit_bindgen_cabi_wasip3_0_64_0.a`
  build input has no proven extraction here and is not claimed as
  retained.
- sysroot `libc 0.2.189` (and `0.2.184` also listed in the HTML):
  distinct from the guest lock's `libc 0.2.191`, whose exact texts are
  carried under "Target-input packages"; the sysroot versions fall
  under the standard MIT/Apache-2.0 texts linked at the top, with
  the version distinction retained here. Neither inventory identifies
  which `libc` Rust code fat LTO inlined into the merged objects.

Positively retained for the byte-identical outputs above: the
`__multi3` member, the `rustc-demangle` instantiations, both
wit-bindgen bindings versions (guest 0.64.0 distinct from sysroot
0.62.0), the `wasip2` bindings, and Rust std `cabi_realloc`. The
precise allocation of other inlined third-party Rust code remains
beyond the post-fat-LTO map; conservative texts for plausible inputs
are preserved regardless.

Scope boundary: the retained core function names of the test fixture
(`tests/fixtures/rust-sdk-v02/scope_fixture.wasm`, consumed only by tests)
include Rust standard-library functions, `__wasilibc_write`,
`__wasilibc_init_stdio`, `dlmalloc`, `malloc` and `free`. Doug Lea's
dlmalloc attribution (CC0) is therefore a confirmed fixture
attribution, and — per the production link maps for the
byte-identical shipped Luau guest — a positively shipped attribution
as well: the retained `dlmalloc.c.obj` supplies `malloc`, `dlmalloc`,
`free`, `dlfree` and `realloc` in the shipped output. The pinned
wasi-libc `libc.a` contains `dlmalloc.c.obj` whose source header
attributes dlmalloc to Doug Lea, released to the public domain under
CC0; see
[wasi-dlmalloc-NOTICE](script-host-licenses/wasi-dlmalloc-NOTICE)
(that file's earlier "plausible shipped input" annotation is
superseded by this link-map association; its quoted attribution is
unchanged). The hash-matched Rust 1.100.1 self-contained WASI
`libc.a`
(SHA-256 `1087f58858769919ab507f8e20dd811dad6d9baf34f0bcec287ab3d7853d82a3`,
878 members) contains `dlmalloc.c.obj` and no emmalloc member.
The Rust crate named `dlmalloc 0.2.14` in Rust's library lock is a
separate crate with no positive attribution in either output.

Retained WASI CRT: both outputs positively retain the Rust target
`self-contained/crt1-reactor.o` (`_initialize`). Its pinned source at
wasi-libc `2e6fb9d8ee0cdf9e431fbcabe8af3115de000a13`
(`libc-bottom-half/crt/crt1-reactor.c`, 589 bytes, SHA-256
`3e0aa2ca736544ac386861b85f01b53aa3cacffa7325fe578419cc838a93c28f`)
carries no copyright/license header; its terms are the pinned
`wasi-LICENSE` set above, which is the existing association.

Retained SDK C++/EH libraries in the shipped Luau guest: members of
`libc++.a`, `libc++abi.a` and `libunwind.a` under
`wasm32-wasip2/eh/` are positively retained (7, 13 and 2 members;
including `chrono.cpp.o`, `cxa_exception*.cpp.o`,
`Unwind-wasm.c.o`/`libunwind.cpp.o`). Keep their component-specific
texts alongside the LLVM exception in the WASI SDK section below.
The test fixture links no Luau or SDK C++/EH members.

## WASI SDK runtime source notices (candidate inputs)

The documented SDK 34 rebuild environment identifies wasi-libc revision
`2e6fb9d8ee0cdf9e431fbcabe8af3115de000a13` and LLVM revision
`895aa2c896ada719451be2e3673c83da8ddf1141`. The historical `5c8d3446`
hosted run reproduced the checked-in bytes with pinned Rust 1.100.1
and SDK 34.0 (see surviving hashes above); its evidence applies to
those identical bytes. There is no observed run of the revised
Luau-only recipe on this candidate or the eventual integrated head —
prospective exact-head verification is still required and must be
linked when that head exists. The pinned source texts are included
here to preserve the applicable copyright, license and exception
language; inclusion alone does not assert that any particular component
was linked or retained — retained components are marked above and in
the link-map verified associations section below.

- wasi-libc: [license overview](script-host-licenses/wasi-LICENSE),
  [Apache-2.0 with LLVM exceptions](script-host-licenses/wasi-LICENSE-APACHE-LLVM),
  [Apache-2.0](script-host-licenses/wasi-LICENSE-APACHE), and
  [MIT](script-host-licenses/wasi-LICENSE-MIT).
- wasi-libc third-party components: [cloudlibc BSD-2-Clause](script-host-licenses/wasi-cloudlibc-LICENSE),
  [musl MIT copyright and notice](script-host-licenses/wasi-musl-COPYRIGHT),
  [musl per-file math notices](script-host-licenses/wasi-musl-math-NOTICE),
  [musl-fts BSD-3-Clause](script-host-licenses/wasi-musl-fts-COPYING),
  [its wasi-libc notice](script-host-licenses/wasi-musl-fts-NOTICE), and
  [dlmalloc CC0 source attribution](script-host-licenses/wasi-dlmalloc-NOTICE)
  (confirmed fixture attribution and positively shipped input, above).
  Emmalloc is absent from the hash-matched libc input above (no
  emmalloc member); if evidence identifies a different input carrying
  it, preserve the pinned emmalloc source-file attribution (Emscripten
  authors, MIT and NCSA alternatives) from that source.
- Retained musl math units: of the 37 retained vendored-musl
  `src/math/` units in the shipped guest, 22 carry a per-file copyright
  block (Sun Microsystems 1993 variants incl. the `__rem_pio2.c` Bruce
  D. Evans line, Sun Microsystems 2004 for `__tan.c`, and Arm Limited
  2018 MIT/SPDX for the exp/log/pow families); the verbatim blocks are
  carried in [wasi-musl-math-NOTICE](script-host-licenses/wasi-musl-math-NOTICE).
  The other 15 carry no per-file header and fall under the musl MIT
  terms in `wasi-musl-COPYRIGHT`, as that file states.
- Generated WASI C and WIT producer terms: the retained `wasip2.c` at
  the pinned wasi-libc revision
  (`libc-bottom-half/sources/wasip2.c`, SHA-256
  `9e4e1e8fd749e344aebb5ce67eb733514d8992b93dc09d279f4b71bd8b65d087`)
  begins "Generated by `wit-bindgen` 0.60.0" and carries no embedded
  license header. Its generator terms are those of the pinned
  `wit-bindgen-c 0.60.0` crate (Apache-2.0 WITH LLVM-exception OR
  Apache-2.0 OR MIT; crate SHA-256
  `0bb1b730c85c0431daa330b597be6c0b226c31054ceea6c4fea50531827d2a88`).
  Producer labels in the final components record `wit-component
  0.254.0` (inner cores, alongside `wit-bindgen-c 0.60.0` and
  `wit-bindgen-rust 0.62.0`) and `wit-component 0.257.1` (the two
  small outer generated modules). Both `wit-component` versions are
  Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT (crate SHA-256
  `b0e65bb94c369b3c4741ce3d1d2704b1fec93db7c540df0e521a097e7ceeb5be`
  for 0.254.0 and
  `2e8b7d04a4c9491ffea354923ed70c8826d52c699fe20a52e8ceca95017dddb8`
  for 0.257.1; their three license texts are byte-identical between
  versions and, across all three producer crates above, normalized-
  equal (CRLF/LF) to the carried `wasi-LICENSE-*` set, which therefore
  serves as their exact carried notice texts). The guest lock's
  `wit-component 0.264.0` (build-host/componentization input) keeps
  the same three alternatives via the same carried set. Producer
  fields are provenance for generated output; they do not establish
  that any generator executable was included as runtime code.
- LLVM: [project license, including LLVM exception](script-host-licenses/llvm-LICENSE),
  [libc++](script-host-licenses/llvm-libcxx-LICENSE),
  [libc++abi](script-host-licenses/llvm-libcxxabi-LICENSE),
  [libunwind](script-host-licenses/llvm-libunwind-LICENSE), and
  [compiler-rt](script-host-licenses/llvm-compiler-rt-LICENSE).

## Link-map verified associations

Production link maps bound to the byte-identical checked-in outputs
(hashes at the top of this file) positively verify, for the shipped
Luau guest: retained `mlua-sys` native Luau members (62 of 63 extracted;
`lgcdebug.o` extracted with no positive row); retained SDK C++/EH
members (above); retained `libc.a` members including the Doug Lea
allocator, musl/cloudlibc/wasip2 bottom-half sources and the retained
`wasip2.c.obj`; the retained `crt1-reactor.o`; the retained
`compiler_builtins` `__multi3` member; and, in the merged Rust object,
`rustc-demangle` instantiations, both wit-bindgen bindings versions,
the `wasip2` bindings symbol/custom sections, and Rust std
`cabi_realloc`. The test-only fixture independently confirms the
allocator, CRT, demangle instantiations and bindings for its own
bytes, and links no Luau or C++/EH members. These associations are
recorded in the sections above; all previously carried texts are
preserved, including conservative build-host and compiler-rt terms
with no positive retention evidence.

Bounds: map rows attribute archive members to the repacked inputs;
they do not apportion individual instructions merged by fat LTO
(`-C lto=fat -C codegen-units=1`), and no source association is
claimed for inlined third-party Rust code beyond the positively
named symbols above. Requested-but-unproven inputs (the native
wasip3 CABI archive) are not claimed as retained. Completeness for
every retained byte is not asserted.

## Linked-coverage scope

Cargo lockfiles and target metadata identify resolved packages, including build
and proc-macro dependencies; they do not by themselves establish the contents
of the checked-in Wasm. The shipped host is stripped. The pinned CI byte-match
jobs prove the checked-in `luau_host.wasm` and `scope_fixture.wasm` are
locked-source rebuilds, and the link-map associations above bind the named
retained archive members (including Luau, `dlmalloc`, musl math, `libunwind`,
and `compiler_builtins`) to those exact bytes within the fat-LTO bounds stated
above. Every package in `crates/fnv-codemod/luau-host/Cargo.lock` and every
identified toolchain runtime input is listed in this document and carried into
release archives by `tools/release/third_party_licenses.py`.
