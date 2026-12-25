//! The tile tree: menus read from their files into tiles with traits, found by path,
//! read and changed by the engine and by scripts, and worked out again when what a
//! trait reads from changes (docs/design/ui-tile-tree.md §2–§4,
//! docs/spec-notes/menu-xml.md).

use crate::expr::{self, Arg, Op, OpKind, Src};
use crate::value::Value;
use crate::xml::{self, Element, Node};
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::num::NonZeroU64;
use std::panic::Location;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

/// Monotonic per-`Ui` instance counter so renderer caches never alias across save loads
/// or recreated `Ui` trees that start back at `shape == 0, value_gen == 0` [design].
static NEXT_UI_INSTANCE: AtomicU64 = AtomicU64::new(1);

/// The tile kinds, the tags that make a tile [observed: the tags with a `name`
/// attribute in the vanilla files; `window` is in no vanilla file but in older Gamebryo
/// menu files, kept as a tile in case a mod uses it (hypothesis)].
pub const TILE_KINDS: &[&str] = &["menu", "rect", "image", "text", "nif", "radial", "hotrect", "window"];

/// Includes nested deeper than this are not followed [design: a guard against a file
/// including itself].
const MAX_INCLUDE_DEPTH: usize = 16;

/// Passes of [`Ui::update`] before it gives up on traits that keep changing (a loop of
/// traits reading each other) [design].
const MAX_PASSES: usize = 32;

/// Where the menu files come from: the game's archives and loose files under `Data`
/// (the engine passes its VFS), or files in memory for tests.
pub trait Source {
    /// [design] Files recursively below a Data-relative directory, as full Data-relative
    /// paths; comparisons ignore case and slash style. Sources may omit discovery.
    fn list(&self, _dir: &str) -> Vec<String> {
        Vec::new()
    }
    /// A file by its path under `Data`, e.g. `menus\prefabs\meter.xml`; any case, `\`
    /// or `/`.
    fn read(&self, path: &str) -> Option<Vec<u8>>;
    /// [design] A prepared document before any per-load UIO edits.
    fn parsed_doc(&self, _path: &str) -> Option<std::sync::Arc<xml::Doc>> {
        None
    }
    /// [design] A document with no per-load UIO edits, ready for the loader to mutate.
    fn read_doc(&self, path: &str) -> Option<xml::Doc> {
        Some(match self.parsed_doc(path) {
            Some(prepared) => (*prepared).clone(),
            None => xml::parse(&xml::decode(&self.read(path)?)),
        })
    }
    /// [design] Whether UIO prefab rules may add includes to this document.
    fn allows_uio_prefab_edits(&self, _path: &str) -> bool {
        true
    }
    /// [design] Whether the winning file is loose; sources without provenance return false.
    fn is_loose(&self, _path: &str) -> bool {
        false
    }
    /// [design] The archived copy of a file, also when a loose file replaces it (the
    /// file a loose replacement is compared against, [`Ui::archived_name_paths`]); `None`
    /// when no archive has it. By default a path that is not loose reads as it wins.
    fn read_archived(&self, path: &str) -> Option<Vec<u8>> {
        if self.is_loose(path) {
            None
        } else {
            self.read(path)
        }
    }
    /// A game setting's string, for `&-sName;` (the GMST `sName`): the engine answers
    /// from a [`crate::GameStrings`] (the load order's GMSTs, then the built-in table).
    fn game_string(&self, _name: &str) -> Option<String> {
        None
    }
    /// [design] Whether [`Source::game_string`] answers `name` from the built-in table, no
    /// plugin defining it. A source that cannot tell says no: its text then counts as chosen.
    fn game_string_is_built_in(&self, _name: &str) -> bool {
        false
    }
}

/// Files in memory, by path in lower case with `\`.
#[derive(Default)]
pub struct MemSource {
    pub files: HashMap<String, Vec<u8>>,
    pub strings: HashMap<String, String>,
    /// [design] The names in `strings` answering as the built-in table does, in lower case.
    pub built_in_strings: HashSet<String>,
    /// [design] Loose-file provenance for synthetic sources, using normalized paths.
    pub loose_files: HashSet<String>,
    /// [design] The archived copies under synthetic loose files, by normalized path.
    pub archived: HashMap<String, Vec<u8>>,
}

impl MemSource {
    pub fn with(mut self, path: &str, text: &str) -> MemSource {
        self.files.insert(norm(path), text.as_bytes().to_vec());
        self
    }

    /// [design] Add a synthetic loose file.
    pub fn with_loose(mut self, path: &str, text: &str) -> MemSource {
        self.loose_files.insert(norm(path));
        self.files.insert(norm(path), text.as_bytes().to_vec());
        self
    }

    /// [design] Add a synthetic loose file over an archived copy of the same path.
    pub fn with_loose_over(mut self, path: &str, loose: &str, archived: &str) -> MemSource {
        self.archived.insert(norm(path), archived.as_bytes().to_vec());
        self.with_loose(path, loose)
    }
}

impl Source for MemSource {
    fn list(&self, dir: &str) -> Vec<String> {
        let prefix = format!("{}\\", norm(dir).trim_end_matches('\\'));
        let mut paths: Vec<_> = self.files.keys().filter(|p| p.starts_with(&prefix)).cloned().collect();
        paths.sort();
        paths
    }
    fn is_loose(&self, path: &str) -> bool {
        self.loose_files.contains(&norm(path))
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(&norm(path)).cloned()
    }

    fn read_archived(&self, path: &str) -> Option<Vec<u8>> {
        let path = norm(path);
        if self.loose_files.contains(&path) {
            self.archived.get(&path).cloned()
        } else {
            self.files.get(&path).cloned()
        }
    }

    /// Without case, as the original [observed: menu-xml.md §2.4].
    fn game_string(&self, name: &str) -> Option<String> {
        self.strings.get(name).or_else(|| self.strings.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v)).cloned()
    }

    fn game_string_is_built_in(&self, name: &str) -> bool {
        self.built_in_strings.contains(&name.to_ascii_lowercase())
    }
}

/// [design] A source's archived copies alone ([`Source::read_archived`]): the menu files
/// as the archives hold them, under any loose replacement. No discovery, no loose files.
pub struct Archived<'a>(pub &'a dyn Source);

impl Source for Archived<'_> {
    fn read(&self, path: &str) -> Option<Vec<u8>> {
        self.0.read_archived(path)
    }
    fn game_string(&self, name: &str) -> Option<String> {
        self.0.game_string(name)
    }
    fn game_string_is_built_in(&self, name: &str) -> bool {
        self.0.game_string_is_built_in(name)
    }
}

fn norm(path: &str) -> String {
    path.replace('/', "\\").to_ascii_lowercase()
}

/// A tile: its tree, its slot in the tree and the slot's generation when the tile was
/// made. An unloaded tile's slot is used again for a later tile with the next generation,
/// so an id kept past its tile's unloading names no tile ([`Ui::tile`] answers a dead,
/// empty tile) and never the slot's new tile; nor does an id kept from a tree since
/// replaced (a load builds a new one) name a tile of the new tree [design: #1039, #1061].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TileId {
    tree: u32,
    index: u32,
    gen: u32,
}

/// The number the next [`Ui::new`] takes, so each tree's ids are its own.
static NEXT_TREE: AtomicU32 = AtomicU32::new(1);

/// Updates in a row that each followed a change of the tree's shape before
/// [`Ui::take_reshape_warning`] answers [design: #1061, about two seconds of frames;
/// loading a menu takes a few].
const RESHAPED_RUN_WARNING: u32 = 120;

/// Kinds of shape change kept for [`Ui::take_reshape_warning`] [design: a bound, so a
/// run of many kinds costs no more].
const RESHAPE_KINDS: usize = 8;

/// One kind of shape change in a run of reshaped updates ([`Ui::take_reshape_warning`]).
struct ReshapeKind {
    what: &'static str,
    at: &'static Location<'static>,
    count: u32,
    tile: TileId,
}

/// Sentinel id for [`DEAD`] tiles in `const` contexts [design].
const DEAD_ID: TileId = TileId { tree: 0, index: 0, gen: 0 };

/// Fast non-cryptographic integer hasher for tile/index dependency maps [design].
#[derive(Default)]
struct IndexHasher(u64);

impl std::hash::Hasher for IndexHasher {
    #[inline(always)]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    #[inline(always)]
    fn write_u32(&mut self, i: u32) {
        self.0 = (self.0 ^ u64::from(i)).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    #[inline(always)]
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0 ^ i).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    #[inline(always)]
    fn finish(&self) -> u64 {
        self.0 ^ (self.0 >> 32)
    }
}

type IndexMap<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<IndexHasher>>;
type IndexSet<K> = HashSet<K, std::hash::BuildHasherDefault<IndexHasher>>;
type FastPairMap<V> = IndexMap<(u32, u32), V>;

/// Deterministic case-insensitive 64-bit FNV-1a hash of a tile name for scoped
/// structural invalidation [design]. A hash collision can only trigger an extra
/// re-evaluation, never a missed invalidation.
#[inline(always)]
fn name_key(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= u64::from(b.to_ascii_lowercase());
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Hash short trait names a word at a time. Setting the ASCII case bit may
/// merge other byte pairs, so trait lookup still checks the full name.
#[inline]
fn trait_key(name: &str) -> u64 {
    let bytes = name.as_bytes();
    let word = match bytes {
        [] => 0,
        [a] => u64::from(*a),
        [a, b] => u64::from(u16::from_le_bytes([*a, *b])),
        [a, b, c] => u64::from(u32::from_le_bytes([*a, *b, *c, 0])),
        _ if bytes.len() <= 8 => {
            let first = u32::from_le_bytes(*bytes.first_chunk().unwrap());
            let last = u32::from_le_bytes(*bytes.last_chunk().unwrap());
            (u64::from(last) << 32) | u64::from(first)
        }
        _ => return name_key(name),
    };
    let mixed = ((word | 0x2020_2020_2020_2020) ^ bytes.len() as u64)
        .wrapping_mul(0x517c_c1b7_2722_0a95);
    mixed ^ (mixed >> 32)
}

fn bump_name_version(versions: &mut IndexMap<u64, u64>, key: u64) {
    *versions.entry(key).or_insert(0) += 1;
}

/// Structural equality on XML node slices ignoring source line numbers; top-level
/// whitespace-only text nodes in `<template>` bodies are ignored because [`Ui::fill`]
/// skips non-element nodes [design].
fn nodes_same(a: &[Node], b: &[Node], ignore_ws_text: bool) -> bool {
    let keep = |n: &&Node| !(ignore_ws_text && matches!(n, Node::Text(t) if t.trim().is_empty()));
    let mut ia = a.iter().filter(keep);
    let mut ib = b.iter().filter(keep);
    loop {
        match (ia.next(), ib.next()) {
            (None, None) => return true,
            (Some(Node::Text(tx)), Some(Node::Text(ty))) if tx == ty => {}
            (Some(Node::Entity(ex)), Some(Node::Entity(ey))) if ex == ey => {}
            (Some(Node::Element(ex)), Some(Node::Element(ey)))
                if ex.name == ey.name && ex.attrs == ey.attrs && nodes_same(&ex.children, &ey.children, ignore_ws_text && is_tile(ex)) => {}
            _ => return false,
        }
    }
}

/// A structural resolution condition relied on when evaluating an expression [design].
/// While every recorded condition and every recorded trait source still holds, re-running
/// [`Ui::eval_reading`] resolves the same tiles and traits and produces the same value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StructDep {
    /// `Src::Child(_)`, `Src::Sibling(_)` under a parent, or bare `child`/`sibling`
    /// fallback: valid while `tile` is live and `tile.children_changed == seen`.
    Children { tile: TileId, seen: u64 },
    /// Structural `childcount` fallback on `tile` (no explicit `childcount` trait):
    /// valid while `tile` is live, has no explicit `childcount` trait, and
    /// `tile.children_changed <= tr.evaluated`.
    ChildCount { tile: TileId },
    /// Trait lookup on `tile` returned `None`: valid while `tile` is live and
    /// `tile.traits_shape == seen_traits`.
    MissingTrait { tile: TileId, seen_traits: u64 },
    /// `Src::Sibling(Some(name))` on a menu root, or `Src::Named(name)` that reached
    /// `root_named(name)`: valid while `root_name_version(key) == seen`.
    RootName { key: u64, seen: u64 },
    /// `Src::Named(name)` inside `root`: valid while `root` is live and
    /// `descendant_name_version(root, key) == seen`.
    DescendantName { root: TileId, key: u64, seen: u64 },
}

/// Changes outside an expression's own menu that can change its source binding [design].
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum ShapeWatch {
    Root(TileId),
    RootName(u64),
}

impl TileId {
    /// The tile's slot: the same for a later tile made there, so not an identity.
    pub fn index(self) -> u32 {
        self.index
    }
}

/// [design] Creator of a tile; descendants retain that creator across includes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    /// [design] Path passed to Source, and its loose-file status when loaded.
    File {
        path: String,
        loose: bool,
    },
    Injected,
    Template,
    Code,
}

impl Origin {
    fn file(src: &dyn Source, path: &str) -> Self {
        Self::File { path: path.to_string(), loose: src.is_loose(path) }
    }

    fn mod_added(&self) -> bool {
        matches!(self, Self::Injected | Self::Template | Self::File { loose: true, .. })
    }
}

/// An external write's opaque identity within its Ui, not writable authority.
/// Pair with the full TileId and trait name, never a value or vector index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TraitWriteSerial(NonZeroU64);

/// One existing, non-expression trait write, conditional on its current external-write token.
/// A batch publishes all sinks together or leaves every sink unchanged [design].
#[derive(Clone, Debug)]
pub struct ConditionalTraitWrite<'a> {
    pub tile: TileId,
    pub name: &'a str,
    pub expected: TraitWriteSerial,
    pub value: Value,
}

/// One trait of a tile.
#[derive(Clone, Debug)]
pub struct Trait {
    /// As the file writes it.
    pub name: String,
    pub value: Value,
    /// The operators that work the value out, when it is not a plain value.
    pub expr: Option<Vec<Op>>,
    /// The tree's change count when the value last changed.
    pub changed: u64,
    /// Every external setter/XML replacement, even equal values; never expression work.
    write_serial: Option<TraitWriteSerial>,
    /// The change count when the expression was last worked out (0: never).
    evaluated: u64,
    /// [design] The lower-case setting whose built-in label this trait holds, as the file
    /// wrote it (`&-sName;` alone, no plugin defining the name); none once anything writes it.
    /// [`Ui::built_in_label`].
    pub built_in_label: Option<String>,
    /// The traits (tile, index) the expression read when last worked out, together with
    /// the structural conditions relied on: while all of them still hold and none of the
    /// trait sources changed since `evaluated`, [`Ui::update`] skips it without working it
    /// out [design: #1039].
    sources: Vec<(TileId, u32)>,
    struct_deps: Vec<StructDep>,
    seen_valid: bool,
    seen_root_shape: u64,
    seen_roots_shape: u64,
}

impl Trait {
    fn new(name: String, value: Value, expr: Option<Vec<Op>>, changed: u64) -> Trait {
        Trait {
            name,
            value,
            expr,
            changed,
            write_serial: None,
            evaluated: 0,
            built_in_label: None,
            sources: Vec::new(),
            struct_deps: Vec::new(),
            seen_valid: false,
            seen_root_shape: 0,
            seen_roots_shape: 0,
        }
    }
}

/// A `<template>`: content kept to make tiles from later (`AddTileFromTemplate`, the
/// game's code filling lists).
#[derive(Clone, Debug)]
pub struct Template {
    pub name: String,
    pub body: Vec<Node>,
}

/// [design] A template compiled once for repeated instantiation: tile shape and parsed
/// traits are kept here so each copy clones them instead of walking and evaluating the XML
/// again (`list::reconcile` makes a list's row tiles in one pass).
#[derive(Clone, Debug)]
pub struct CompiledTemplate {
    nodes: Vec<CompiledNode>,
}

#[derive(Clone, Debug)]
enum CompiledNode {
    Tile { kind: String, name: String, children: Vec<CompiledNode> },
    Template { name: String, body: Vec<Node> },
    Trait(CompiledTrait),
}

#[derive(Clone, Debug)]
struct CompiledTrait {
    name: String,
    value: Value,
    expr: Option<Vec<Op>>,
    built_in_label: Option<String>,
}

fn nodes_include(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Element(e) if e.is("include") => true,
        Node::Element(e) => nodes_include(&e.children),
        _ => false,
    })
}

#[derive(Clone, Debug)]
pub struct Tile {
    /// [design] Provenance of this tile, independent of later trait writes.
    pub origin: Origin,
    /// The tag in lower case: one of [`TILE_KINDS`].
    pub kind: String,
    pub name: String,
    /// Lower-case `/`-separated path from the menu root, computed once at creation (tiles
    /// are never reparented or renamed), so `mod_tile_drawn` checks in O(1) without
    /// allocating [design].
    path_lower: String,
    pub parent: Option<TileId>,
    /// The root menu (or pseudo-tile) owning this tile, fixed at creation [design].
    root: TileId,
    pub children: Vec<TileId>,
    /// Value-generation dependency for an expression's structural childcount fallback and
    /// `child()`/`sibling()` resolution.
    children_changed: u64,
    /// Bumped when a trait is added to or removed from this tile (not on in-place value
    /// or expression updates) [design].
    traits_shape: u64,
    /// True when this tile carries an explicit `childcount` trait, superseding the
    /// structural `children.len()` fallback [design].
    explicit_childcount: bool,
    /// On a root tile: bumped when any descendant tile is added or unloaded or a trait
    /// is added/removed; used as a fast-path guard before consulting per-name structural
    /// versions [design].
    root_shape: u64,
    /// On a root tile: revision of tile membership, names and order in this menu [design].
    root_topology: u64,
    /// On a root tile: true once at least one expression under this root has recorded
    /// structural dependencies during [`Ui::update`] [design].
    root_evaluated: bool,
    pub traits: Vec<Trait>,
    /// Case-insensitive hashes parallel to `traits` so [`Tile::trait_index`]
    /// scans packed `u64`s instead of chasing `Trait`/`String` pointers [design].
    trait_hashes: Vec<u64>,
    /// Open-addressed power-of-2 index (hash fingerprint above `slot_idx + 1`,
    /// `0` = empty) built once a tile
    /// reaches [`TRAIT_INDEX_HASH_THRESHOLD`] traits so large HUD/mod root tiles resolve
    /// [`Tile::trait_index`] in O(1) without allocating on small tiles [design].
    trait_buckets: Vec<u64>,
    /// Indices into `traits` that carry an expression (`expr.is_some()`), kept sorted
    /// ascending so [`Ui::update`] skips plain value traits [design].
    expr_traits: Vec<u32>,
    pub templates: Vec<Template>,
    /// False once unloaded: [`Ui::tile`] answers such a tile for an id kept past its
    /// tile's unloading.
    pub live: bool,
}

/// Minimum trait count on a [`Tile`] before maintaining an open-addressed lookup table [design].
const TRAIT_INDEX_HASH_THRESHOLD: usize = 12;

/// Fast length-checked ASCII case-insensitive equality that hits a direct byte-slice
/// comparison for the common lowercase-tag case before falling back to ASCII folding [design].
#[inline(always)]
fn fast_eq_ascii_ci(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    ab.len() == bb.len() && (ab == bb || ab.eq_ignore_ascii_case(bb))
}

#[cfg(test)]
#[path = "perf_index_tests.rs"]
mod perf_index_tests;

/// What [`Ui::tile`] answers for an unloaded tile's id.
static DEAD: Tile = Tile::dead();

impl Tile {
    const fn dead() -> Tile {
        Tile {
            origin: Origin::Code,
            kind: String::new(),
            name: String::new(),
            path_lower: String::new(),
            parent: None,
            root: DEAD_ID,
            children: Vec::new(),
            children_changed: 0,
            traits_shape: 0,
            explicit_childcount: false,
            root_shape: 0,
            root_topology: 0,
            root_evaluated: false,
            traits: Vec::new(),
            trait_hashes: Vec::new(),
            trait_buckets: Vec::new(),
            expr_traits: Vec::new(),
            templates: Vec::new(),
            live: false,
        }
    }

    fn rebuild_trait_buckets(&mut self) {
        let n = self.trait_hashes.len();
        if n < TRAIT_INDEX_HASH_THRESHOLD {
            self.trait_buckets.clear();
            return;
        }
        let cap = (n * 2).next_power_of_two();
        let mask = cap - 1;
        self.trait_buckets.clear();
        self.trait_buckets.resize(cap, 0);
        for (i, &h) in self.trait_hashes.iter().enumerate() {
            let mut pos = (h as usize) & mask;
            while self.trait_buckets[pos] != 0 {
                pos = (pos + 1) & mask;
            }
            self.trait_buckets[pos] = (h & 0xffff_ffff_0000_0000) | (i as u64 + 1);
        }
    }

    fn push_trait_hash(&mut self, key: u64) {
        let idx = self.trait_hashes.len();
        self.trait_hashes.push(key);
        let n = idx + 1;
        if n < TRAIT_INDEX_HASH_THRESHOLD {
            return;
        }
        if self.trait_buckets.is_empty() || n * 2 > self.trait_buckets.len() {
            self.rebuild_trait_buckets();
            return;
        }
        let mask = self.trait_buckets.len() - 1;
        let mut pos = (key as usize) & mask;
        while self.trait_buckets[pos] != 0 {
            pos = (pos + 1) & mask;
        }
        self.trait_buckets[pos] = (key & 0xffff_ffff_0000_0000) | (idx as u64 + 1);
    }

    fn remove_trait_hash(&mut self, k: usize) {
        self.trait_hashes.remove(k);
        if !self.trait_buckets.is_empty() || self.trait_hashes.len() >= TRAIT_INDEX_HASH_THRESHOLD {
            self.rebuild_trait_buckets();
        }
    }

    fn mark_expr_trait(&mut self, k: u32) {
        if let Err(pos) = self.expr_traits.binary_search(&k) {
            self.expr_traits.insert(pos, k);
        }
    }

    fn unmark_expr_trait(&mut self, k: u32) {
        if let Ok(pos) = self.expr_traits.binary_search(&k) {
            self.expr_traits.remove(pos);
        }
    }

    #[inline]
    pub fn trait_index(&self, name: &str) -> Option<usize> {
        if self.trait_hashes.is_empty() {
            return None;
        }
        self.trait_index_hashed(name, trait_key(name))
    }

    #[inline]
    fn trait_index_hashed(&self, name: &str, key: u64) -> Option<usize> {
        if !self.trait_buckets.is_empty() {
            let mask = self.trait_buckets.len() - 1;
            let mut pos = (key as usize) & mask;
            loop {
                let slot = self.trait_buckets[pos];
                if slot == 0 {
                    return None;
                }
                if (slot ^ key) >> 32 == 0 {
                    let i = (slot as u32 - 1) as usize;
                    if fast_eq_ascii_ci(&self.traits[i].name, name) {
                        return Some(i);
                    }
                }
                pos = (pos + 1) & mask;
            }
        }
        for (i, &h) in self.trait_hashes.iter().enumerate() {
            if h == key && fast_eq_ascii_ci(&self.traits[i].name, name) {
                return Some(i);
            }
        }
        None
    }

    /// A trait's value by name (any case).
    #[inline]
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.trait_index(name).map(|k| &self.traits[k].value)
    }
}

/// How a path's `name:N` / `*:N` counts the children that match (`Ui::find_trait_counted`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    /// From the last child, from 0: JIP's functions (GetUIFloatAlt and the rest) [observed:
    /// private jobs hud_hardcore hc0, hud_xp_limbs, hud_prompt2 p0-p8; hud.md §14.8].
    FromLast,
    /// From the first child, from 1, with 0 the last and nothing past the one before the
    /// last: the extender's GetUIFloat, SetUIFloat, SetUIString and SetUIStringEx
    /// [observed: GetUIFloat under the pause column, `*:1` its first child, `*:0` its last,
    /// `*:8` of 8 nothing, menu-xml.md §10.1; documented: MCM Guide v6, Introduction and The
    /// Options Panel: `StartMenu/MCM/*:4` is MCM's fourth child, `*:1/*:2` the options
    /// panel's Option2, `*:9` MCM_Info, the ninth; menu-xml.md §10.4].
    FromFirst,
}

type TraitPathSlot = (TileId, usize);

#[derive(Clone, Copy)]
struct TraitPathEntry {
    hit: Option<(TraitPathSlot, u64)>,
    guard: TraitPathGuard,
}

#[derive(Clone, Copy)]
enum TraitPathGuard {
    // A successful first-match walk, or a path with too few segments.
    Fixed,
    MenuTopology(TileId, u64),
    MenuShape(TileId, u64),
    MissingRoot(u64),
}

#[derive(PartialEq, Eq)]
enum TraitWalk {
    FirstMatch,
    Indexed,
    Fallback,
}

/// Bounded FIFO per count mode. Both the lookup and the queue share the path allocation.
#[derive(Default)]
struct TraitPathCache {
    slots: HashMap<Arc<str>, TraitPathEntry>,
    order: VecDeque<Arc<str>>,
}

impl TraitPathCache {
    const CAPACITY: usize = 4096;

    fn insert(&mut self, path: &str, entry: TraitPathEntry) {
        if let Some(old) = self.slots.get_mut(path) {
            *old = entry;
            return;
        }
        if self.slots.len() == Self::CAPACITY {
            let oldest = self.order.pop_front().expect("a full cache has an oldest path");
            self.slots.remove(oldest.as_ref());
        }
        let path: Arc<str> = Arc::from(path);
        self.order.push_back(path.clone());
        self.slots.insert(path, entry);
    }
}

/// The menus' tile tree.
#[derive(Default)]
pub struct Ui {
    /// [design] Evaluated list entries and cumulative outcomes for this tree's lifetime.
    pub uio: crate::uio::Report,
    uio_tiles: IndexSet<TileId>,
    /// While [`Ui::load_menu`] builds a menu: the normalized prefab paths its content
    /// included so far, so a `Target::Menu` UIO entry naming one of them is not
    /// included a second time (#9269).
    menu_includes: Option<HashSet<String>>,
    /// The tiles by slot; an unloaded tile's slot holds a dead tile until it is used again.
    tiles: Vec<Tile>,
    /// Each slot's generation, one up each time its tile is unloaded.
    slot_gens: Vec<u32>,
    /// The slots of unloaded tiles, to use again [design: #1039, so opening and closing a
    /// menu leaves the tree its size], the lowest first: a menu's tiles then take slots in
    /// the order they are made, parents before children, as [`Ui::update`] walks the
    /// slots, so a reopened menu settles in as few passes as when first opened.
    free: BinaryHeap<Reverse<u32>>,
    /// One up whenever tiles are made, unloaded, renamed, or given/stripped of traits or
    /// templates [design].
    shape: u64,
    /// Entries validate their tile or menu revisions on demand [design].
    trait_path_cache_last: TraitPathCache,
    trait_path_cache_first: TraitPathCache,
    #[cfg(test)]
    trait_path_walks: AtomicU64,
    /// Maps a source `(tile_slot, trait_idx)` to the expression `(tile_slot, trait_idx)`
    /// entries that read it [design].
    dependents: FastPairMap<Vec<(u32, u32)>>,
    /// Structural subscriptions for cross-menu source bindings [design].
    shape_watchers: IndexMap<ShapeWatch, IndexSet<(u32, u32)>>,
    expression_watches: FastPairMap<Vec<ShapeWatch>>,
    /// A tile was unloaded since the expression index was last rebuilt: readers in other
    /// tiles may still be listed under the gone tile's traits until they are worked out
    /// again, entries a rebuild ([`Ui::reindex_expressions`]) would drop. While it is clear,
    /// `dependents`, `shape_watchers` and `expression_watches` hold, as sets, exactly what a
    /// rebuild would build, so [`Ui::remove_trait`] may redo only the entries the removal
    /// touches [design]. That holds because every path that changes a trait's expression,
    /// sources or structural reads calls [`Ui::forget_expression`] before and
    /// [`Ui::index_expression`] after (loading over a trait, `drop_expression`,
    /// `set_trait_expr`, working a trait out); a new path must do the same, or set this.
    index_has_stale: bool,
    /// Make [`Ui::remove_trait`] always rebuild the whole index, as before, for the tests
    /// to compare.
    #[cfg(test)]
    pub(crate) always_reindex: bool,
    /// Whole-index rebuilds so far, for the tests.
    #[cfg(test)]
    pub(crate) full_reindexes: usize,
    /// Roots whose shape changed since the last [`Ui::update`] [design].
    dirty_roots: IndexSet<TileId>,
    /// Root names added or unloaded since the last [`Ui::update`] [design].
    dirty_root_names: IndexSet<u64>,
    /// Expression slots queued by writes or structural mutations [design].
    dirty_exprs: Vec<(u32, u32)>,
    /// Bumped whenever a root tile is added, unloaded, or renamed; fast-path guard for
    /// cross-menu [`StructDep::RootName`] checks [design].
    roots_shape: u64,
    /// Per-root-name structural versions (keyed by [`name_key`]) for cross-menu lookups
    /// (`sibling(Menu)` on a root, or `Named(Menu)` falling through to `root_named`) [design].
    root_name_versions: IndexMap<u64, u64>,
    /// Per-root descendant-name structural versions (keyed by [`name_key`]), populated
    /// only after a root has evaluated expressions and removed when the root unloads [design].
    descendant_name_versions: IndexMap<TileId, IndexMap<u64, u64>>,
    /// First descendant of each lower-case name per root in file order, invalidated only
    /// for the root whose tiles changed [design].
    root_names: IndexMap<TileId, OnceLock<HashMap<String, TileId>>>,
    /// This tree's number, in every [`TileId`] it makes ([`Ui::new`]).
    tree: u32,
    /// Monotonic per-instance identity assigned in [`Ui::new`] so external caches keyed by
    /// `(shape, value_gen)` never alias across save loads or recreated trees [design].
    instance_id: u64,
    /// The shape when [`Ui::update`] last ran, the updates in a row that found it changed,
    /// whether that was told ([`Ui::take_reshape_warning`]), and the last change of shape
    /// made from outside the tree: what did it and from where.
    shape_at_update: u64,
    reshaped_run: u32,
    reshape_told: bool,
    reshaped_by: Option<(&'static str, &'static Location<'static>)>,
    /// Each kind of shape change since the run of reshaped updates began: what did it,
    /// from where, how often and the tile it last changed, at most [`RESHAPE_KINDS`] kinds;
    /// named in [`Ui::take_reshape_warning`] [design: a run's last change alone did not
    /// say what kept the tree changing].
    reshape_kinds: Vec<ReshapeKind>,
    /// The public call under way and where it was called from, for `reshaped_by`.
    op: Option<(&'static str, &'static Location<'static>)>,
    /// The loaded menus (and `globals()`, `screen()`, `strings()`), in load order.
    roots: Vec<TileId>,
    globals: Option<TileId>,
    screen: Option<TileId>,
    strings: Option<TileId>,
    /// Counts value changes: a trait whose sources changed after it was last worked out
    /// is worked out again.
    gen: u64,
    /// Monotonic counter bumped only when a trait value actually changes or tree shape
    /// changes (unlike `gen`, unaffected by no-op writes of the same value) [design].
    value_gen: u64,
    /// A tile, a file trait or a value changed since [`Ui::update`] last finished: with
    /// none, it has nothing to work out [design: writes of the same value, as the
    /// engine's every frame, leave the tree clean].
    dirty: bool,
    /// Trait writes from outside so far, and those that changed the value
    /// ([`Ui::trait_write_counts`]). Not behind the test aid: an integer added to in
    /// `set_at`, as `gen` is beside them, with no lock, allocation or output; a gate would
    /// read a flag in the same place.
    trait_writes: u64,
    trait_changes: u64,
    /// Ui-local external-write clock; exhausted writes are unownable, never wrapped.
    last_write_serial: u64,
    /// How many live mod-added tiles (an `Injected`, `Template` or loose file origin, or
    /// a loose UIO include's) each root tile holds, itself included, by root: kept where
    /// tiles are made, unloaded or change origin, so [`Ui::has_mod_added_tiles`] walks
    /// nothing [design: maintainer's review of #902, #938].
    mod_tiles: IndexMap<TileId, usize>,
    /// What loading mended or left out, one line each.
    pub warnings: Vec<String>,
    /// The game strings (`&-sName;`) read into traits so far, by lower-case name, and
    /// whether the source had text for it (menu-xml.md §2.4) [design].
    pub game_strings_read: BTreeMap<String, bool>,
    /// What the game's own code last wrote to a tile's trait, for the writes it makes only
    /// when its value changes, so a script's value in between lasts (`Ui::write_changed`).
    code_written: HashMap<(TileId, String), Value>,
    /// Traits seeded at menu build time before the first [`Ui::write_changed`] runs: maps
    /// `(tile, trait)` to the write serial of the seed so a startup script override written
    /// before the first frame is preserved when `write_changed` runs for the first time [design].
    code_seeded: HashMap<(TileId, String), TraitWriteSerial>,
    /// Expressions [`Ui::update`] worked out (not skipped), for the tests.
    #[cfg(test)]
    pub(crate) evaluations: usize,
    /// Expressions visited (evaluated or checked) by [`Ui::update`], for scoped-work tests.
    #[cfg(test)]
    pub(crate) expression_visits: usize,
    /// Work every expression out at every pass as before #1039, for the tests to compare.
    #[cfg(test)]
    pub(crate) never_skip: bool,
    /// Passes the last [`Ui::update`] made, for the tests.
    #[cfg(test)]
    pub(crate) passes: usize,
    /// Nodes walked to resolve named expression sources, for work-bound controls.
    #[cfg(test)]
    pub(crate) named_source_visits: std::sync::atomic::AtomicUsize,
}

impl Ui {
    /// An empty tree with the three pseudo-tiles `screen()`, `strings()` and (until
    /// [`Ui::load_globals`]) an empty `globals()`.
    pub fn new() -> Ui {
        let mut ui = Ui {
            tree: NEXT_TREE.fetch_add(1, Ordering::Relaxed),
            instance_id: NEXT_UI_INSTANCE.fetch_add(1, Ordering::Relaxed),
            ..Ui::default()
        };
        let screen = ui.new_tile("rect", "screen()", None, Origin::Code);
        let strings = ui.new_tile("rect", "strings()", None, Origin::Code);
        let globals = ui.new_tile("rect", "globals()", None, Origin::Code);
        ui.roots.extend([screen, strings, globals]);
        ui.screen = Some(screen);
        ui.strings = Some(strings);
        ui.globals = Some(globals);
        ui
    }

    /// Monotonic identity unique to this [`Ui`] instance (`0` only for `Ui::default()`) [design].
    pub fn instance_id(&self) -> u64 {
        self.instance_id
    }

    /// Seed an engine-owned trait on `tile` when absent in XML so scripts running before the
    /// first frame (e.g. `SetUIFloatMultiple` in startup `ln_*.txt` scripts) find and write
    /// the trait; the first [`Self::write_changed`] call preserves any intervening script
    /// write while still updating on later computed value changes [design].
    #[track_caller]
    pub fn seed_code_trait(&mut self, tile: TileId, name: &str, v: Value) {
        self.entered("seed_code_trait");
        if !self.is_live(tile) || self.tile(tile).get(name).is_some() {
            return;
        }
        self.set_trait(tile, name, v);
        if let Some(serial) = self.trait_write_serial(tile, name) {
            self.code_seeded.insert((tile, name.to_string()), serial);
        }
    }

    /// Sets a trait as the game's code does for a value it writes only when the value
    /// changes: nothing when `v` is what the code wrote last, whatever a script set since.
    #[track_caller]
    pub fn write_changed(&mut self, tile: TileId, name: &str, v: Value) {
        self.entered("write_changed");
        if !self.is_live(tile) {
            return;
        }
        let key = (tile, name.to_string());
        if self.code_written.get(&key) == Some(&v) {
            return;
        }
        if let Some(seed_serial) = self.code_seeded.remove(&key) {
            if self.trait_write_serial(tile, name) != Some(seed_serial) {
                self.code_written.insert(key, v);
                return;
            }
        }
        self.set_trait(tile, name, v.clone());
        self.code_written.insert(key, v);
    }

    /// The tile; for an id kept past its tile's unloading a dead tile (not `live`, no
    /// name, children or traits).
    pub fn tile(&self, id: TileId) -> &Tile {
        match self.slot(id) {
            Some(i) => &self.tiles[i],
            None => &DEAD,
        }
    }

    /// Whether `id` names a loaded tile of this tree: false for one unloaded (even when
    /// a later tile has its slot), and for an id kept from a tree since replaced (a load
    /// builds a new one) [design].
    pub fn is_live(&self, id: TileId) -> bool {
        self.slot(id).is_some()
    }

    /// The id of the tile in slot `i` now.
    fn id_at(&self, i: usize) -> TileId {
        TileId { tree: self.tree, index: i as u32, gen: self.slot_gens[i] }
    }

    /// The id's slot, when its tile is loaded.
    fn slot(&self, id: TileId) -> Option<usize> {
        let i = id.index as usize;
        (id.tree == self.tree && self.slot_gens.get(i) == Some(&id.gen) && self.tiles[i].live).then_some(i)
    }

    /// How many slots the tree holds: the most tiles loaded at once, the pseudo-tiles
    /// included.
    pub fn tile_slots(&self) -> usize {
        self.tiles.len()
    }

    /// How many tiles are loaded, the pseudo-tiles included.
    pub fn live_tiles(&self) -> usize {
        self.tiles.len() - self.free.len()
    }

    /// A count that goes up whenever tiles are made, unloaded or changed other than in a value:
    /// what follows from the tree's shape alone stands while this does.
    pub fn shape(&self) -> u64 {
        self.shape
    }

    /// A public call that may change the shape starts: what it is and where it was called
    /// from, kept for [`Ui::take_reshape_warning`].
    #[track_caller]
    fn entered(&mut self, what: &'static str) {
        self.op = Some((what, Location::caller()));
    }

    /// Records a real structural shape change (tile/trait/template addition, removal, or
    /// tile rename) without invalidating unrelated menus [design].
    fn bump_shape(&mut self, tile: TileId) {
        self.shape += 1;
        self.value_gen += 1;
        self.reshaped_by = self.op;
        if let Some((what, at)) = self.op {
            if let Some(kind) = self.reshape_kinds.iter_mut().find(|k| k.what == what && k.at == at) {
                kind.count += 1;
                kind.tile = tile;
            } else if self.reshape_kinds.len() < RESHAPE_KINDS {
                self.reshape_kinds.push(ReshapeKind { what, at, count: 1, tile });
            }
        }
        self.dirty = true;
        let root = self.root_of(tile);
        self.dirty_roots.insert(root);
        if let Some(slot) = self.slot(root) {
            self.tiles[slot].root_shape = self.shape;
        }
    }

    /// Records a tile topology change, separate from trait and template changes.
    /// Creation appends and unload preserves survivor order. A future rename,
    /// reparent or reorder must also invalidate first-match trait paths.
    fn bump_topology(&mut self, tile: TileId) {
        self.bump_shape(tile);
        if let Some(slot) = self.slot(self.root_of(tile)) {
            self.tiles[slot].root_topology = self.shape;
        }
    }

    /// Revision of a menu's tile topology. Cache it with the root's full identity.
    pub fn root_topology(&self, root: TileId) -> u64 {
        self.tile(root).root_topology
    }

    /// Revision of a menu's own structure. Cache it with the root's full identity.
    pub fn root_shape(&self, root: TileId) -> u64 {
        self.tile(root).root_shape
    }

    /// Monotonic counter bumped only when a trait value actually changes or tree shape
    /// changes [design].
    pub fn value_gen(&self) -> u64 {
        self.value_gen
    }

    fn root_name_version(&self, key: u64) -> u64 {
        self.root_name_versions.get(&key).copied().unwrap_or(0)
    }

    fn descendant_name_version(&self, root: TileId, key: u64) -> u64 {
        self.descendant_name_versions.get(&root).and_then(|m| m.get(&key)).copied().unwrap_or(0)
    }

    /// Invalidates `root`'s cached name map and bumps structural versions for the mutated
    /// descendant name keys inside `root` [design].
    fn invalidate_root_descendants(&mut self, root: TileId, name_keys: &[u64]) {
        if let Some(cell) = self.root_names.get_mut(&root) {
            cell.take();
        }
        if let Some(r_slot) = self.slot(root) {
            self.tiles[r_slot].root_shape += 1;
            if self.tiles[r_slot].root_evaluated && !name_keys.is_empty() {
                let versions = self.descendant_name_versions.entry(root).or_default();
                for &key in name_keys {
                    bump_name_version(versions, key);
                }
            }
        }
    }

    /// [design: #1061] Once, when the shape changed before each of the last
    /// [`RESHAPED_RUN_WARNING`] updates: a line naming the last call that changed it and
    /// all contributing shape-change kinds, counts, and last-affected tile paths across
    /// the run. The engine asks after each update and logs it.
    pub fn take_reshape_warning(&mut self) -> Option<String> {
        if self.reshape_told || self.reshaped_run < RESHAPED_RUN_WARNING {
            return None;
        }
        self.reshape_told = true;
        let by = match self.reshaped_by {
            Some((what, at)) => format!("{what} called at {}:{}", at.file(), at.line()),
            None => "unknown".into(),
        };
        let mut kinds: Vec<&ReshapeKind> = self.reshape_kinds.iter().collect();
        kinds.sort_by_key(|k| std::cmp::Reverse(k.count));
        let kinds: Vec<String> = kinds
            .iter()
            .map(|k| format!("{} at {}:{} x{} (last on {})", k.what, k.at.file(), k.at.line(), k.count, self.path_of(k.tile)))
            .collect();
        Some(format!(
            "ui tree: its shape changed before each of {} updates in a row; last change: {by}; changes in the run: {}",
            self.reshaped_run,
            kinds.join(", ")
        ))
    }

    pub fn screen(&self) -> TileId {
        self.screen.expect("Ui::new makes screen()")
    }

    pub fn strings(&self) -> TileId {
        self.strings.expect("Ui::new makes strings()")
    }

    pub fn globals(&self) -> TileId {
        self.globals.expect("Ui::new makes globals()")
    }

    /// The live menus' root tiles (not the pseudo-tiles).
    pub fn menus(&self) -> impl Iterator<Item = TileId> + '_ {
        self.roots.iter().copied().filter(|&r| self.tile(r).kind == "menu")
    }

    /// The loaded menu of that name (any case).
    pub fn menu(&self, name: &str) -> Option<TileId> {
        self.menus().find(|&r| self.tile(r).name.eq_ignore_ascii_case(name))
    }

    fn new_tile(&mut self, kind: &str, name: &str, parent: Option<TileId>, origin: Origin) -> TileId {
        let path_lower = match parent {
            Some(p) => {
                let p_path = &self.tile(p).path_lower;
                let mut s = String::with_capacity(p_path.len() + 1 + name.len());
                s.push_str(p_path);
                s.push('/');
                for b in name.bytes() {
                    s.push(b.to_ascii_lowercase() as char);
                }
                if !name.is_ascii() {
                    s.truncate(p_path.len() + 1);
                    s.push_str(&name.to_ascii_lowercase());
                }
                s
            }
            None => name.to_ascii_lowercase(),
        };
        let tile = Tile { origin, kind: kind.to_ascii_lowercase(), name: name.to_string(), path_lower, parent, live: true, ..Tile::dead() };
        let id = match self.free.pop() {
            Some(Reverse(index)) => {
                self.tiles[index as usize] = tile;
                self.id_at(index as usize)
            }
            None => {
                self.tiles.push(tile);
                self.slot_gens.push(0);
                self.id_at(self.tiles.len() - 1)
            }
        };
        if let Some(p) = parent {
            let p_slot = self.slot(p).expect("a loaded parent tile");
            let root = self.tiles[p_slot].root;
            self.tiles[id.index as usize].root = root;
            self.gen += 1;
            let changed = self.gen;
            self.tiles[p_slot].children.push(id);
            self.tiles[p_slot].children_changed = changed;
            self.invalidate_root_descendants(root, &[name_key(name)]);
        } else {
            self.tiles[id.index as usize].root = id;
            self.tiles[id.index as usize].root_shape = 1;
            self.root_names.insert(id, OnceLock::new());
            self.roots_shape += 1;
            let key = name_key(name);
            bump_name_version(&mut self.root_name_versions, key);
            self.dirty_root_names.insert(key);
        }
        self.bump_topology(id);
        if self.tile(id).origin.mod_added() {
            self.count_mod_tile(id, true);
        }
        id
    }

    /// Whether a tile counts in [`Ui::mod_added_tiles`]' walk as the mod's: its origin, or
    /// a loose UIO include's.
    fn is_mod_added(&self, id: TileId) -> bool {
        self.tile(id).origin.mod_added() || self.uio_tiles.contains(&id)
    }

    /// One mod-added tile more (`up`) or less under its root ([`Ui::mod_tiles`]).
    fn count_mod_tile(&mut self, id: TileId, up: bool) {
        let root = self.root_of(id);
        let n = self.mod_tiles.entry(root).or_default();
        if up {
            *n += 1;
        } else {
            *n = n.saturating_sub(1);
            if *n == 0 {
                self.mod_tiles.remove(&root);
            }
        }
    }

    /// Counts the live mod-added tiles again, after the UIO tiles were forgotten.
    fn recount_mod_tiles(&mut self) {
        self.mod_tiles.clear();
        for i in 0..self.tiles.len() {
            let id = self.id_at(i);
            if self.tile(id).live && self.is_mod_added(id) {
                self.count_mod_tile(id, true);
            }
        }
    }

    // ---- loading --------------------------------------------------------------------

    /// [design] Discover and evaluate UIO once before loading menus; the caller supplies
    /// active plugins. Rebuilt menus reuse these entries (menu-xml.md §7 item 3).
    pub fn configure_uio(&mut self, src: &dyn Source, plugin: impl Fn(&str) -> bool) {
        self.uio = crate::uio::Report::read(src, &plugin);
        self.uio_tiles.clear();
        self.recount_mod_tiles();
    }

    /// Reads `menus\globals.xml` into `globals()`.
    #[track_caller]
    pub fn load_globals(&mut self, src: &dyn Source) -> bool {
        self.entered("load_globals");
        let Some(doc) = self.read_doc(src, "menus\\globals.xml") else {
            return false;
        };
        let g = self.globals();
        let origin = Origin::file(src, "menus\\globals.xml");
        let counted = self.tile(g).live && self.is_mod_added(g);
        if let Some(slot) = self.slot(g) {
            if self.tiles[slot].origin != origin {
                self.tiles[slot].origin = origin.clone();
                self.bump_shape(g);
            }
        }
        if counted != (self.tile(g).live && self.is_mod_added(g)) {
            self.count_mod_tile(g, !counted);
        }
        // The file is one `<rect name="Strings">` [observed]; its content is globals()'.
        for n in &doc.nodes {
            if let Node::Element(e) = n {
                if is_tile(e) {
                    self.fill(src, g, &e.children, 0, &origin);
                } else {
                    self.fill(src, g, std::slice::from_ref(n), 0, &origin);
                }
            }
        }
        true
    }

    /// Reads a menu file (`menus\…\x_menu.xml`) and builds its menu; a menu of the same
    /// name already loaded is unloaded first. Returns the menu's tile.
    #[track_caller]
    pub fn load_menu(&mut self, src: &dyn Source, path: &str) -> Result<TileId, String> {
        self.entered("load_menu");
        let doc = self.read_doc(src, path).ok_or_else(|| format!("{path}: not found"))?;
        let menu = doc
            .nodes
            .iter()
            .find_map(|n| match n {
                Node::Element(e) if e.is("menu") => Some(e),
                _ => None,
            })
            .ok_or_else(|| format!("{path}: no <menu> element"))?;
        let name = menu.attr("name").unwrap_or("").to_string();
        if let Some(old) = self.menu(&name) {
            self.unload_tile(old);
        }
        let origin = Origin::file(src, path);
        let id = self.new_tile("menu", &name, None, origin.clone());
        self.roots.push(id);
        self.menu_includes = Some(HashSet::new());
        self.fill(src, id, &menu.children, 0, &origin);
        // Only the menu's own content counts: two entries may add one file to two tiles.
        let menu_includes = self.menu_includes.take().unwrap_or_default();
        let entries: Vec<_> = self
            .uio
            .decisions
            .iter()
            .enumerate()
            .filter(|(_, d)| d.enabled && matches!(&d.entry.target, crate::uio::Target::Menu(n) if n.eq_ignore_ascii_case(&name)))
            .map(|(i, d)| (i, d.entry.clone()))
            .collect();
        for (i, entry) in entries {
            // [hypothesis] UIO adds a file to a menu only when the menu does not include
            // it already: MCM's start_menu.xml includes MCM\MCM.xml itself and UIO's
            // supported.txt lists `mcm\mcm.xml:startmenu` too, and the original builds
            // one MCM (#9269; UIO's code not read).
            let include = norm(&prefab_path(&entry.include));
            if menu_includes.contains(&include) {
                self.uio.decisions[i].reason = "already included by the menu".into();
                continue;
            }
            let target = match entry.tile {
                Some(ref name) => self.descendant_named(id, name),
                None => Some(id),
            };
            if let Some(target) = target {
                // [hypothesis] Append after existing content: preserves file order and
                // lets list traits override earlier traits; UIO's position is unmeasured.
                let node = uio_include(&entry.include);
                self.fill(src, target, &[node], 0, &origin);
                self.uio.decisions[i].applied += 1;
                self.uio.decisions[i].reason = "applied".into();
            } else if let Some(ref tile_name) = entry.tile {
                if let Some((owner, tmpl_idx)) = self.template_containing_tile(id, tile_name) {
                    // [design] Mirror Target::Prefab's template-body patching for
                    // Target::Menu: expand includes and append into the named tile inside
                    // the template body so later instantiations inherit the injection.
                    let node = uio_include(&entry.include);
                    let expanded = self.expand_includes(src, &[node], 0);
                    let slot = self.slot(owner).expect("a loaded tile");
                    if let Some(nodes) = named_nodes(&mut self.tiles[slot].templates[tmpl_idx].body, tile_name) {
                        nodes.extend(expanded);
                        self.bump_shape(owner);
                        self.uio.decisions[i].applied += 1;
                        self.uio.decisions[i].reason = "applied".into();
                    }
                }
            }
        }
        Ok(id)
    }

    fn descendant_named(&self, root: TileId, name: &str) -> Option<TileId> {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if self.tile(id).name.eq_ignore_ascii_case(name) {
                return Some(id);
            }
            stack.extend(self.tile(id).children.iter().rev().copied());
        }
        None
    }

    fn template_containing_tile(&self, root: TileId, name: &str) -> Option<(TileId, usize)> {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let tile = self.tile(id);
            if let Some(idx) = tile.templates.iter().position(|tp| has_named_node(&tp.body, name)) {
                return Some((id, idx));
            }
            stack.extend(tile.children.iter().rev().copied());
        }
        None
    }

    fn read_doc(&mut self, src: &dyn Source, path: &str) -> Option<xml::Doc> {
        let mut doc = src.read_doc(path)?;
        for w in &doc.warnings {
            self.warnings.push(format!("{path}: {w}"));
        }
        if !src.allows_uio_prefab_edits(path) {
            return Some(doc);
        }
        // [design] Patch prefab syntax before fill/expansion, including named tiles in
        // template bodies that have no TileId until a template is instantiated.
        for decision in &mut self.uio.decisions {
            if !decision.enabled || !matches!(&decision.entry.target, crate::uio::Target::Prefab(p) if *p == norm(path)) {
                continue;
            }
            let target = match &decision.entry.tile {
                Some(name) => named_nodes(&mut doc.nodes, name),
                None => untargeted_nodes(&mut doc.nodes),
            };
            if let Some(nodes) = target {
                nodes.push(uio_include(&decision.entry.include));
                decision.applied += 1;
                decision.reason = "applied".into();
            }
        }
        Some(doc)
    }

    /// Puts content into a tile: child tiles, templates, traits, and the content of
    /// included files where they are included.
    fn fill(&mut self, src: &dyn Source, tile: TileId, nodes: &[Node], depth: usize, origin: &Origin) {
        for n in nodes {
            let Node::Element(e) = n else { continue };
            if is_tile(e) {
                let child = self.new_tile(&e.name, e.attr("name").unwrap_or(""), Some(tile), origin.clone());
                self.fill(src, child, &e.children, depth, origin);
            } else if e.is("template") {
                let name = e.attr("name").unwrap_or("").to_string();
                let body = self.expand_includes(src, &e.children, depth);
                let slot = self.slot(tile).expect("a loaded tile");
                // Re-injecting an identical template is a no-op [design].
                if !self.tiles[slot].templates.iter().any(|tp| tp.name.eq_ignore_ascii_case(&name) && nodes_same(&tp.body, &body, true)) {
                    self.tiles[slot].templates.push(Template { name, body });
                    self.bump_shape(tile);
                }
            } else if e.is("include") {
                let file = e.attr("src").unwrap_or("");
                if depth >= MAX_INCLUDE_DEPTH {
                    self.warnings.push(format!("include {file}: nested too deep; left out"));
                    continue;
                }
                let path = prefab_path(file);
                if let Some(seen) = &mut self.menu_includes {
                    seen.insert(norm(&path));
                }
                let included_origin = match origin {
                    Origin::File { .. } => Origin::file(src, &path),
                    other => other.clone(),
                };
                match self.read_doc(src, &path) {
                    Some(doc) => {
                        let start = self.tile(tile).children.len();
                        self.fill(src, tile, &doc.nodes, depth + 1, &included_origin);
                        // [design] Track this inclusion's tiles, rather than all uses of
                        // its filename: the same prefab may also occur in vanilla content.
                        // They are the children it added to `tile` and theirs (slots are
                        // used again, so they are no run of slots).
                        if e.attr("nvf_uio") == Some("true") && src.is_loose(&path) {
                            let mut stack = self.tile(tile).children[start..].to_vec();
                            while let Some(id) = stack.pop() {
                                stack.extend(self.tile(id).children.iter().copied());
                                let counted = self.is_mod_added(id);
                                if self.uio_tiles.insert(id) && !counted && self.tile(id).live {
                                    self.count_mod_tile(id, true);
                                }
                            }
                        }
                    }
                    None => self.warnings.push(format!("include {file}: not found")),
                }
            } else {
                self.put_trait(src, tile, e);
            }
        }
    }

    /// A template's content with its includes spliced in, so that tiles made from it
    /// later need no files.
    fn expand_includes(&mut self, src: &dyn Source, nodes: &[Node], depth: usize) -> Vec<Node> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                Node::Element(e) if e.is("include") && depth < MAX_INCLUDE_DEPTH => {
                    let file = e.attr("src").unwrap_or("");
                    let path = prefab_path(file);
                    if let Some(seen) = &mut self.menu_includes {
                        seen.insert(norm(&path));
                    }
                    match self.read_doc(src, &path) {
                        Some(doc) => out.extend(self.expand_includes(src, &doc.nodes, depth + 1)),
                        None => self.warnings.push(format!("include {file}: not found")),
                    }
                }
                Node::Element(e) => {
                    let mut e = e.clone();
                    e.children = self.expand_includes(src, &e.children, depth);
                    out.push(Node::Element(e));
                }
                other => out.push(other.clone()),
            }
        }
        out
    }

    /// A trait element: a later one of the same name replaces the earlier [hypothesis:
    /// how the original treats a trait written twice is not known; includes that set a
    /// trait the including file set too depend on it].
    fn put_trait(&mut self, src: &dyn Source, tile: TileId, e: &Element) {
        let compiled = self.compile_trait(src, e);
        self.write_compiled_trait(tile, &compiled);
    }

    fn compile_trait(&mut self, src: &dyn Source, e: &Element) -> CompiledTrait {
        let asked = RefCell::new(Vec::new());
        let string = |n: &str, explicit: bool| {
            let text = src.game_string(n);
            if explicit || text.is_some() {
                asked.borrow_mut().push((n.to_ascii_lowercase(), text.is_some()));
            }
            text
        };
        let mut warns = Vec::new();
        let string_trait = e.is("string");
        let (value, expr) = if expr::has_ops(e) {
            (Value::default(), Some(expr::ops_of_with(&e.children, &string, &mut |w| warns.push(w), string_trait)))
        } else {
            match expr::literal_arg(&e.children, &string, string_trait) {
                Arg::Const(value) => (value, None),
                arg => (Value::default(), Some(vec![Op { kind: OpKind::Copy, arg }])),
            }
        };
        let asked = asked.into_inner();
        let built_in_label = match asked.as_slice() {
            [(name, true)] if expr.is_none() && src.game_string_is_built_in(name) && src.game_string(name).is_some_and(|t| t.trim() == value.text().trim()) => Some(name.clone()),
            _ => None,
        };
        for (name, found) in asked {
            *self.game_strings_read.entry(name).or_insert(false) |= found;
        }
        for w in warns {
            self.warnings.push(format!("<{}>: {w}", e.name));
        }
        CompiledTrait { name: e.name.clone(), value, expr, built_in_label }
    }

    fn write_compiled_trait(&mut self, tile: TileId, compiled: &CompiledTrait) {
        let name = &compiled.name;
        let value = compiled.value.clone();
        let expr = compiled.expr.clone();
        let built_in_label = compiled.built_in_label.clone();
        let existing = self.tile(tile).trait_index(name);
        let write_serial = self.next_write_serial();
        let slot = self.slot(tile).expect("a loaded tile");
        if let Some(k) = existing {
            self.forget_expression(tile, k as u32);
        }
        match existing {
            // Updating an existing trait slot in-place does not change tile hierarchy,
            // names, or trait existence/indices, so it avoids reshaping the tree [design].
            Some(k) => match expr {
                Some(ops) => {
                    self.gen += 1;
                    let gen = self.gen;
                    let old = &mut self.tiles[slot].traits[k];
                    old.name = name.clone();
                    old.value = Value::default();
                    old.expr = Some(ops);
                    old.changed = gen;
                    old.write_serial = write_serial;
                    old.evaluated = 0;
                    old.built_in_label = built_in_label;
                    old.sources.clear();
                    old.struct_deps.clear();
                    old.seen_valid = false;
                    self.tiles[slot].mark_expr_trait(k as u32);
                    self.value_gen += 1;
                    self.dirty = true;
                    self.queue_trait_change(tile, k as u32, true);
                }
                None => {
                    let differs = value.differs(&self.tiles[slot].traits[k].value);
                    let old = &mut self.tiles[slot].traits[k];
                    old.name = name.clone();
                    old.value = value;
                    old.expr = None;
                    old.write_serial = write_serial;
                    old.evaluated = 0;
                    old.built_in_label = built_in_label;
                    old.sources.clear();
                    old.struct_deps.clear();
                    old.seen_valid = false;
                    self.tiles[slot].unmark_expr_trait(k as u32);
                    if differs {
                        self.gen += 1;
                        let gen = self.gen;
                        self.tiles[slot].traits[k].changed = gen;
                        self.value_gen += 1;
                        self.dirty = true;
                        self.queue_trait_change(tile, k as u32, false);
                    }
                }
            },
            None => {
                self.gen += 1;
                let gen = self.gen;
                let key = trait_key(name);
                let has_expr = expr.is_some();
                let mut new = Trait::new(name.clone(), value, expr, gen);
                new.write_serial = write_serial;
                new.built_in_label = built_in_label;
                let idx = self.tiles[slot].traits.len() as u32;
                self.tiles[slot].traits.push(new);
                self.tiles[slot].push_trait_hash(key);
                if has_expr {
                    self.tiles[slot].expr_traits.push(idx);
                }
                self.tiles[slot].traits_shape += 1;
                if name.eq_ignore_ascii_case("childcount") {
                    self.tiles[slot].explicit_childcount = true;
                }
                self.dirty = true;
                self.bump_shape(tile);
            }
        }
    }

    /// Unloads a tile and everything in it, and frees their slots for later tiles;
    /// nothing for an id whose tile is already unloaded.
    #[track_caller]
    pub fn unload_tile(&mut self, id: TileId) {
        self.entered("unload_tile");
        if !self.is_live(id) {
            return;
        }
        let root = self.root_of(id);
        let parent = self.tile(id).parent;
        let root_key = name_key(&self.tile(id).name);
        // Counted off while the tiles are all there: a tile's root is found through them.
        let mut stack = vec![id];
        let mut gone = Vec::new();
        let mut gone_name_keys = Vec::new();
        while let Some(t) = stack.pop() {
            if self.is_mod_added(t) {
                self.count_mod_tile(t, false);
            }
            if parent.is_some() {
                gone_name_keys.push(name_key(&self.tile(t).name));
            }
            stack.extend(self.tile(t).children.iter().copied());
            gone.push(t);
        }
        if let Some(p) = parent {
            self.gen += 1;
            let changed = self.gen;
            if let Some(p_slot) = self.slot(p) {
                self.tiles[p_slot].children.retain(|&c| c != id);
                self.tiles[p_slot].children_changed = changed;
            }
            self.invalidate_root_descendants(root, &gone_name_keys);
        } else {
            self.roots.retain(|&r| r != id);
            self.root_names.remove(&id);
            self.descendant_name_versions.remove(&id);
            self.roots_shape += 1;
            bump_name_version(&mut self.root_name_versions, root_key);
            self.dirty_root_names.insert(root_key);
        }
        self.bump_topology(id);
        // Readers elsewhere stay listed under the gone tiles' traits until they are worked
        // out again; a rebuild would drop those entries.
        self.index_has_stale = true;
        for &t in &gone {
            if !self.tile(t).expr_traits.is_empty() {
                for k in self.tile(t).expr_traits.clone() {
                    self.forget_expression(t, k);
                }
            }
            let i = t.index as usize;
            self.tiles[i] = Tile::dead();
            self.slot_gens[i] = self.slot_gens[i].wrapping_add(1);
            self.free.push(Reverse(t.index));
        }
        // Forget what was kept by the tiles' ids, so nothing grows as menus open and close.
        if !self.uio_tiles.is_empty() || !self.code_written.is_empty() || !self.code_seeded.is_empty() {
            let gone: IndexSet<TileId> = gone.into_iter().collect();
            self.uio_tiles.retain(|t| !gone.contains(t));
            self.code_written.retain(|(t, _), _| !gone.contains(t));
            self.code_seeded.retain(|(t, _), _| !gone.contains(t));
        }
        self.gen += 1;
    }

    // ---- paths ----------------------------------------------------------------------

    /// The tile a path names: `Menu/Tile/…/Tile`, with `/` or `\`, names in any case, `*`
    /// for any child and `name:N` (or `*:N`) for the N-th (from 0) of the children that
    /// match, counting from the last child [observed: private jobs hud_hardcore hc0,
    /// hud_xp_limbs all, hud_prompt2 p0-p8; menu-xml.md §5]. Unindexed lookup keeps
    /// file order [hypothesis: menu-xml.md §5].
    pub fn find_tile(&self, path: &str) -> Option<TileId> {
        let mut stack = [""; 16];
        let mut heap = Vec::new();
        let segs = split_slice(path, &mut stack, &mut heap);
        let (first, rest) = segs.split_first()?;
        let root = self.root_named(first)?;
        self.walk(root, rest, Count::FromLast)
    }

    /// Resolve a relative child path under an already-known `parent` tile (zero allocation)
    /// [design].
    pub fn find_child_path(&self, parent: TileId, rel: &str) -> Option<TileId> {
        let mut stack = [""; 16];
        let mut heap = Vec::new();
        let segs = split_slice(rel, &mut stack, &mut heap);
        self.walk(parent, segs, Count::FromLast)
    }

    /// The tile and trait a path names: [`Ui::find_tile`] of all but the last segment,
    /// and the last a trait of it.
    pub fn find_trait(&self, path: &str) -> Option<(TileId, usize)> {
        self.find_trait_counted(path, Count::FromLast)
    }

    /// [`Ui::find_trait`] with `name:N` / `*:N` counted as `count` says (the extender's
    /// GetUIFloat and SetUIFloat count from the first child, [`Count::FromFirst`]).
    pub fn find_trait_counted(&self, path: &str, count: Count) -> Option<(TileId, usize)> {
        if let Some(hit) = self.cached_trait_path(path, count) {
            return hit;
        }
        self.find_trait_counted_uncached(path, count)
    }

    fn find_trait_counted_uncached(&self, path: &str, count: Count) -> Option<(TileId, usize)> {
        self.resolve_trait_path(path, count).0
    }

    fn resolve_trait_path(&self, path: &str, count: Count) -> (Option<TraitPathSlot>, TraitPathGuard) {
        #[cfg(test)]
        self.trait_path_walks.fetch_add(1, Ordering::Relaxed);
        let path = path.trim_end_matches(|c: char| matches!(c, '/' | '\\') || c.is_whitespace());
        let Some((tiles, name)) = path.rsplit_once(['/', '\\']) else {
            return (None, TraitPathGuard::Fixed);
        };
        let Some((menu, rest)) = next_path_segment(tiles) else {
            return (None, TraitPathGuard::Fixed);
        };
        let Some(root) = self.root_named(menu) else {
            return (None, TraitPathGuard::MissingRoot(self.roots_shape));
        };
        let mut walk = TraitWalk::FirstMatch;
        let hit = self.walk_to_trait(root, rest, name.trim(), &mut None, count, &mut walk);
        let guard = match (hit, walk) {
            // New siblings and roots are appended, so they cannot outrank a
            // surviving first-match chain. The leaf's identity and trait revision
            // cover removal and trait-slot changes.
            (Some(_), TraitWalk::FirstMatch) => TraitPathGuard::Fixed,
            (Some(_), TraitWalk::Indexed) => TraitPathGuard::MenuTopology(root, self.root_topology(root)),
            // A miss or a fallback may change when an earlier branch gains a trait.
            _ => TraitPathGuard::MenuShape(root, self.root_shape(root)),
        };
        (hit, guard)
    }

    #[inline]
    fn cached_trait_path(&self, path: &str, count: Count) -> Option<Option<TraitPathSlot>> {
        let cache = match count {
            Count::FromLast => &self.trait_path_cache_last,
            Count::FromFirst => &self.trait_path_cache_first,
        };
        let entry = cache.slots.get(path)?;
        let valid = match entry.guard {
            TraitPathGuard::Fixed => true,
            TraitPathGuard::MenuTopology(root, rev) => self.root_topology(root) == rev,
            TraitPathGuard::MenuShape(root, rev) => self.root_shape(root) == rev,
            TraitPathGuard::MissingRoot(rev) => self.roots_shape == rev,
        };
        if !valid {
            return None;
        }
        match entry.hit {
            Some(((tile, k), rev)) => {
                let slot = self.slot(tile)?;
                (self.tiles[slot].traits_shape == rev).then_some(Some((tile, k)))
            }
            None => Some(None),
        }
    }

    #[inline]
    fn find_trait_counted_cached(&mut self, path: &str, count: Count) -> Option<TraitPathSlot> {
        if let Some(hit) = self.cached_trait_path(path, count) {
            return hit;
        }
        self.cache_trait_path(path, count)
    }

    #[cold]
    fn cache_trait_path(&mut self, path: &str, count: Count) -> Option<TraitPathSlot> {
        let (found, guard) = self.resolve_trait_path(path, count);
        let entry = TraitPathEntry {
            hit: found.map(|hit| (hit, self.tile(hit.0).traits_shape)),
            guard,
        };
        let cache = match count {
            Count::FromLast => &mut self.trait_path_cache_last,
            Count::FromFirst => &mut self.trait_path_cache_first,
        };
        cache.insert(path, entry);
        found
    }

    /// A trait's value by a path counted as `count` says ([`Ui::find_trait_counted`]).
    pub fn get_counted(&self, path: &str, count: Count) -> Option<&Value> {
        let (t, k) = self.find_trait_counted(path, count)?;
        Some(&self.tile(t).traits[k].value)
    }

    /// Read a live trait slot, remembering both successful and failed path walks.
    pub fn get_counted_cached(&mut self, path: &str, count: Count) -> Option<&Value> {
        let (t, k) = self.find_trait_counted_cached(path, count)?;
        // A cached hit has already validated the tile's generation.
        Some(&self.tiles[t.index as usize].traits[k].value)
    }

    /// Sets a trait by a path counted as `count` says, as [`Ui::set`] does.
    pub fn set_counted(&mut self, path: &str, count: Count, v: Value) -> bool {
        let Some((t, k)) = self.find_trait_counted_cached(path, count) else { return false };
        self.set_at(t, k, v);
        true
    }

    /// A trait by a path under a tile: `Tile/…/trait` from `at`'s children, or a trait of
    /// `at` itself when the path is one segment (SortUIListBox's keys, read on each item)
    /// [design].
    pub fn find_trait_in(&self, at: TileId, path: &str) -> Option<(TileId, usize)> {
        let path = path.trim_end_matches(|c: char| matches!(c, '/' | '\\') || c.is_whitespace());
        if path.is_empty() {
            return None;
        }
        let (tiles, name) = path.rsplit_once(['/', '\\']).unwrap_or(("", path));
        self.walk_to_trait(at, tiles, name.trim(), &mut None, Count::FromLast, &mut TraitWalk::FirstMatch)
    }

    fn root_named(&self, seg: &str) -> Option<TileId> {
        self.roots.iter().copied().find(|&r| {
            let root = self.tile(r);
            root.live && root.name.eq_ignore_ascii_case(seg)
        })
    }

    /// The single child of `at` matching an indexed segment (`name:k` or `*:k`), without
    /// allocating an intermediate `Vec`.
    fn find_indexed_child(&self, at: TileId, name: &str, k: usize, count: Count) -> Option<TileId> {
        let children = &self.tile(at).children;
        let matches = |&c: &TileId| name == "*" || self.tile(c).name.eq_ignore_ascii_case(name);
        match (k, count) {
            (k, Count::FromLast) => children.iter().rev().copied().filter(matches).nth(k),
            // 0 the last, 1 the first, N the N-th, none past the one before the last.
            (0, Count::FromFirst) => children.iter().rev().copied().find(matches),
            (k, Count::FromFirst) => {
                let mut it = children.iter().copied().filter(matches);
                let pick = it.nth(k - 1)?;
                it.next().map(|_| pick)
            }
        }
    }

    fn walk(&self, at: TileId, segs: &[&str], count: Count) -> Option<TileId> {
        let Some((seg, rest)) = segs.split_first() else { return Some(at) };
        let (name, index) = parse_seg(seg);
        if let Some(k) = index {
            return self.find_indexed_child(at, name, k, count).and_then(|c| self.walk(c, rest, count));
        }
        self.tile(at)
            .children
            .iter()
            .copied()
            .filter(|&c| name == "*" || self.tile(c).name.eq_ignore_ascii_case(name))
            .find_map(|c| self.walk(c, rest, count))
    }

    fn walk_to_trait(
        &self, at: TileId, path: &str, trait_name: &str, key: &mut Option<u64>, count: Count,
        walk: &mut TraitWalk,
    ) -> Option<(TileId, usize)> {
        let Some((seg, rest)) = next_path_segment(path) else {
            let tile = self.tile(at);
            if tile.trait_hashes.is_empty() {
                return None;
            }
            let key = *key.get_or_insert_with(|| trait_key(trait_name));
            return tile.trait_index_hashed(trait_name, key).map(|k| (at, k));
        };
        let (name, index) = parse_seg(seg);
        if let Some(k) = index {
            if *walk == TraitWalk::FirstMatch {
                *walk = TraitWalk::Indexed;
            }
            return self.find_indexed_child(at, name, k, count)
                .and_then(|c| self.walk_to_trait(c, rest, trait_name, key, count, walk));
        }
        // The live parent's child list owns these IDs. Unload unlinks a child
        // before retiring its slot, so a sibling probe can use the slot directly.
        let mut matches = self.tile(at).children.iter().copied().filter(|&c| {
            name == "*" || self.tiles[c.index as usize].name.eq_ignore_ascii_case(name)
        });
        let first = matches.next()?;
        let hit = self.walk_to_trait(first, rest, trait_name, key, count, walk);
        if hit.is_some() {
            return hit;
        }
        *walk = TraitWalk::Fallback;
        matches.find_map(|c| self.walk_to_trait(c, rest, trait_name, key, count, walk))
    }

    /// The path of a tile, from its menu: `HUDMainMenu/HitPoints`.
    pub fn path_of(&self, id: TileId) -> String {
        let mut names = vec![self.tile(id).name.clone()];
        let mut at = self.tile(id).parent;
        while let Some(p) = at {
            names.push(self.tile(p).name.clone());
            at = self.tile(p).parent;
        }
        names.reverse();
        names.join("/")
    }

    /// The tile's name, with `:<index>` (0-based among same-named siblings in child order)
    /// when its parent holds more than one child of that name (case-insensitively)
    /// [documented: SetOnMenuClickEventHandler, "list items get :<index>"; hypothesis:
    /// 0-based among same-named siblings].
    pub fn indexed_name_of(&self, id: TileId) -> String {
        let name = &self.tile(id).name;
        if let Some(parent) = self.tile(id).parent {
            let mut count = 0usize;
            let mut pos = 0usize;
            for &child in &self.tile(parent).children {
                if self.tile(child).name.eq_ignore_ascii_case(name) {
                    if child == id {
                        pos = count;
                    }
                    count += 1;
                }
            }
            if count > 1 {
                return format!("{name}:{pos}");
            }
        }
        name.clone()
    }

    /// The path of a tile with [`Ui::indexed_name_of`] on each segment:
    /// `BarterMenu/BarterCategories/BC_Category:1`.
    pub fn indexed_path_of(&self, id: TileId) -> String {
        let mut names = vec![self.indexed_name_of(id)];
        let mut at = self.tile(id).parent;
        while let Some(p) = at {
            names.push(self.indexed_name_of(p));
            at = self.tile(p).parent;
        }
        names.reverse();
        names.join("/")
    }

    /// The menu (or pseudo-tile) a tile is in.
    pub fn root_of(&self, id: TileId) -> TileId {
        match self.slot(id) {
            Some(i) => self.tiles[i].root,
            None => id,
        }
    }

    // ---- reading and changing traits (the UI functions' ground) ---------------------

    /// A trait's value by path: `GetUIFloat` / `GetUIString`.
    pub fn get(&self, path: &str) -> Option<&Value> {
        let (t, k) = self.find_trait(path)?;
        Some(&self.tile(t).traits[k].value)
    }

    pub fn get_float(&self, path: &str) -> Option<f64> {
        self.get(path).map(Value::num)
    }

    pub fn get_float_cached(&mut self, path: &str) -> Option<f64> {
        self.get_counted_cached(path, Count::FromLast).map(Value::num)
    }

    pub fn get_string(&self, path: &str) -> Option<String> {
        self.get(path).map(Value::text)
    }

    /// Sets a trait by path (`SetUIFloat`, `SetUIString`); false when the path names no
    /// trait [hypothesis: the setters make no trait that is not there, AddTraitToTile
    /// exists for that]. The value holds until what the trait's expression reads changes.
    pub fn set(&mut self, path: &str, v: Value) -> bool {
        let Some((t, k)) = self.find_trait_counted_cached(path, Count::FromLast) else { return false };
        self.set_at(t, k, v);
        true
    }

    pub fn set_float(&mut self, path: &str, v: f64) -> bool {
        self.set(path, Value::Num(v))
    }

    pub fn set_string(&mut self, path: &str, s: &str) -> bool {
        let Some((t, k)) = self.find_trait_counted_cached(path, Count::FromLast) else { return false };
        if matches!(&self.tiles[t.index as usize].traits[k].value, Value::Str(cur) if cur == s) {
            self.gen += 1;
            self.trait_writes += 1;
            let gen = self.gen;
            let write_serial = self.next_write_serial();
            let tr = &mut self.tiles[t.index as usize].traits[k];
            tr.write_serial = write_serial;
            tr.built_in_label = None;
            tr.evaluated = gen;
            tr.seen_valid = false;
            if tr.expr.is_some() {
                self.dirty_exprs.push((t.index, k as u32));
            }
            return true;
        }
        self.set_at(t, k, Value::Str(s.to_string()));
        true
    }

    /// Sets a tile's trait by name as [`Ui::set`] does by path: false, and nothing made,
    /// when the tile has no such trait (MCM's shorthands, which find their tile by place).
    pub fn set_existing(&mut self, tile: TileId, name: &str, v: Value) -> bool {
        if !self.is_live(tile) {
            return false;
        }
        let Some(k) = self.tile(tile).trait_index(name) else { return false };
        self.set_at(tile, k, v);
        true
    }

    /// Adds to a trait by path (`ModUIFloat`).
    pub fn mod_float(&mut self, path: &str, by: f64) -> bool {
        let Some((t, k)) = self.find_trait_counted_cached(path, Count::FromLast) else { return false };
        let v = self.tile(t).traits[k].value.num() + by;
        self.set_at(t, k, Value::Num(v));
        true
    }

    /// A script's write by path (`SetUIFloat`, `SetUIFloatAlt`, `SetUIString`,
    /// `SetUIStringEx`, `SetUIStringAlt`): the trait gives up its file's expression, so a
    /// later change in what that expression read does not work the script's value out
    /// again. The trait stays a plain value until its menu file is loaded again. The
    /// engine's own writes ([`Ui::set`], [`Ui::set_trait`]) keep the expression. False when
    /// the path names no trait.
    /// [hypothesis, from the original's behaviour with mods made for it: its HUD writes the
    /// pieces' `visible` (0 under a menu, hud.md §14.3; `ReticleCenter` 0 while aiming,
    /// §14.1), yet a mod tile whose `visible` copies those pieces and that its scripts hide
    /// with `SetUIFloat … visible 0` stays hidden there after a menu closes (Forced Entry's
    /// `S6S\ForcedEntry.xml`, shown only on a locked object under the crosshair). Held only
    /// until the sources changed, NVForever showed it again with its file text
    /// ("HP: 0/100") over rocks and open ground. menu-xml.md §6 open question 3.]
    pub fn set_by_script(&mut self, path: &str, count: Count, v: Value) -> bool {
        self.try_set_by_script(path, count, v).is_ok()
    }

    /// Writes an existing script trait, returning the supplied value if no slot matched.
    pub fn try_set_by_script(&mut self, path: &str, count: Count, v: Value) -> Result<(), Value> {
        let Some((tile, index)) = self.find_trait_counted_cached(path, count) else { return Err(v) };
        self.drop_expression(tile, index);
        self.set_at(tile, index, v);
        Ok(())
    }

    /// A uniquely addressed menu tile with omitted visibility. The game checks its
    /// logical menu lifetime before exposing the default or creating a slot.
    pub fn missing_visibility_target(&self, path: &str, count: Count) -> Option<TileId> {
        self.unique_missing_trait_target(path, count, |name| name.eq_ignore_ascii_case("visible"))
            .map(|(tile, _)| tile)
    }

    /// The live tile and missing user trait named by a path with exactly one complete
    /// tile match under a menu root [design: menu-xml.md §5]. This does not check the menu's game lifetime.
    pub fn missing_user_trait_target<'a>(&self, path: &'a str, count: Count) -> Option<(TileId, &'a str)> {
        self.unique_missing_trait_target(path, count, |name| name.starts_with('_') && name.len() > 1)
    }

    /// The live tile and missing standard numeric tile trait named by a path with exactly
    /// one complete tile match under a menu root [design: sourced from
    /// `docs/spec-notes/menu-xml.md` §3 (`user0`..`user23`), §3.1, §3.1.1 (`clipwindow`),
    /// §3.1.3 (`tile`), §3.1.4 (`rotateangle`, `rotateaxisx`, `rotateaxisy`), §3.2
    /// (`clicked`, `mouseover`, `wheelmoved`), and §10.1 (`listindex`)]. Excludes `visible`
    /// and does not check the menu's game lifetime.
    pub fn missing_builtin_numeric_trait_target<'a>(&self, path: &'a str, count: Count) -> Option<(TileId, &'a str)> {
        self.unique_missing_trait_target(path, count, is_builtin_numeric_trait)
    }

    /// The live tile and its direct child count when `path` names a missing `childcount`
    /// trait on a unique menu tile [design: menu-xml.md §6.1]. Leaves `Tile::get` and
    /// `Ui::get_float` absence semantics unchanged and does not check the menu's game lifetime.
    pub fn missing_childcount_target(&self, path: &str, count: Count) -> Option<(TileId, usize)> {
        let (tile, _) = self.unique_missing_trait_target(path, count, |name| name.eq_ignore_ascii_case("childcount"))?;
        Some((tile, self.tile(tile).children.len()))
    }

    /// The live tile and missing standard string tile trait matching the tile's kind
    /// (`string` on `<text>`, `filename` on `<image>`) named by a path with exactly one
    /// complete tile match under a menu root [observed: Fallout: New Vegas 1.4.0.525
    /// (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 + JohnnyGuitarNVSE 528, 2026-12-08,
    /// GSDocMitchellHouse, FalloutNV.esm only, isolated staging copy,
    /// tools/capture/nvse/catalogs/wave4_ui_string_omitted_traits.json; stock XML
    /// omission verified via Python BSA inspection of `Fallout - Misc.bsa`
    /// `menus\main\hud_main_menu.xml` (`XPAmount` omits `<string>`) and
    /// `menus\main\inventory_menu.xml` (`IM_ItemIcon` omits `<filename>`): `<text>`
    /// omitted `string` writes `"" -> "probe_txt_1" -> "probe_txt_2"`,
    /// `IM_ItemIcon/filename` `SetUIString`/`SetUIStringAlt` writes succeed starting from
    /// `"Interface\\Shared\\empty.dds"`, while omitted `texatlas`, `clicksound`,
    /// mismatched kinds, and unknown traits (`bogustrait`) stay `""` (no-op);
    /// hypothesis: materializing omitted `<image>` `filename` when initially absent and
    /// `SetUIStringEx` sharing the same setter path].
    pub fn missing_builtin_string_trait_target<'a>(&self, path: &'a str, count: Count) -> Option<(TileId, &'a str)> {
        let (tile, name) = self.unique_missing_trait_target(path, count, is_builtin_string_trait)?;
        let kind = self.tile(tile).kind.as_str();
        is_builtin_string_trait_for_kind(kind, name).then_some((tile, name))
    }
    fn unique_missing_trait_target<'a>(
        &self, path: &'a str, count: Count, accepts: impl FnOnce(&str) -> bool,
    ) -> Option<(TileId, &'a str)> {
        let mut stack = [""; 16];
        let mut heap = Vec::new();
        let (name, tiles) = split_slice(path, &mut stack, &mut heap).split_last()?;
        if !accepts(name) {
            return None;
        }
        let (root, children) = tiles.split_first()?;
        let mut found = None;
        let pseudo_roots = [self.screen, self.strings, self.globals];
        for tile in self.roots.iter().copied().filter(|&t| {
            let tile = self.tile(t);
            self.is_live(t)
                && !pseudo_roots.contains(&Some(t))
                && tile.kind.eq_ignore_ascii_case("menu")
                && tile.name.eq_ignore_ascii_case(root)
        }) {
            if !self.record_unique_match(tile, children, count, &mut found) {
                return None;
            }
        }
        found.filter(|&tile| self.tile(tile).trait_index(name).is_none()).map(|tile| (tile, *name))
    }

    /// Record the first complete path and stop searching as soon as there are two.
    fn record_unique_match(&self, at: TileId, segs: &[&str], count: Count, found: &mut Option<TileId>) -> bool {
        let Some((seg, rest)) = segs.split_first() else { return found.replace(at).is_none() };
        let (name, index) = parse_seg(seg);
        if let Some(index) = index {
            return self.find_indexed_child(at, name, index, count)
                .is_none_or(|child| self.record_unique_match(child, rest, count, found));
        }
        self.tile(at)
            .children
            .iter()
            .copied()
            .filter(|&child| name == "*" || self.tile(child).name.eq_ignore_ascii_case(name))
            .all(|child| self.record_unique_match(child, rest, count, found))
    }

    /// `ModUIFloat`: adds to a trait by path as [`Ui::mod_float`], the trait kept as a
    /// script's write ([`Ui::set_by_script`]).
    pub fn mod_float_by_script(&mut self, path: &str, by: f64) -> bool {
        let Some((t, k)) = self.find_trait_counted_cached(path, Count::FromLast) else { return false };
        let v = self.tile(t).traits[k].value.num() + by;
        self.drop_expression(t, k);
        self.set_at(t, k, Value::Num(v));
        true
    }

    /// Makes an expression trait a plain value holding what it holds now [design]: its
    /// subscriptions forgotten and its sources cleared, so no update works it out again.
    /// Nothing for a plain trait.
    fn drop_expression(&mut self, t: TileId, k: usize) {
        let slot = t.index as usize;
        if self.tiles[slot].traits[k].expr.is_none() {
            return;
        }
        self.forget_expression(t, k as u32);
        let tr = &mut self.tiles[slot].traits[k];
        tr.expr = None;
        tr.sources.clear();
        tr.struct_deps.clear();
        tr.seen_valid = false;
        self.tiles[slot].unmark_expr_trait(k as u32);
        let key = (t.index, k as u32);
        self.dirty_exprs.retain(|d| *d != key);
    }

    /// Sets a tile's trait by name, making it when it is not there (the engine's own
    /// writes: the game code's `io()` traits, `screen()`'s size).
    /// Nothing for an id whose tile is unloaded.
    #[track_caller]
    pub fn set_trait(&mut self, tile: TileId, name: &str, v: Value) {
        self.entered("set_trait");
        if !self.is_live(tile) {
            return;
        }
        let k = self.trait_or_new(tile, name);
        self.set_at(tile, k, v);
    }

    /// Publish the player character strings used by XML text expressions.
    pub fn set_player_text(&mut self, texts: [&str; expr::PLAYER_TEXT_CODES.len()]) {
        let Some(strings) = self.strings else { return };
        for (name, text) in expr::PLAYER_TEXT_CODES.into_iter().zip(texts) {
            if !matches!(self.tile(strings).get(name), Some(Value::Str(old)) if old == text) {
                self.set_trait_str(strings, name, text);
            }
        }
    }

    /// Sets a tile's string trait without allocating a new `String` when the trait
    /// already holds the exact same text [design].
    #[track_caller]
    pub fn set_trait_str(&mut self, tile: TileId, name: &str, value: &str) {
        self.entered("set_trait");
        if !self.is_live(tile) {
            return;
        }
        let k = self.trait_or_new(tile, name);
        let unchanged = matches!(&self.tiles[tile.index as usize].traits[k].value, Value::Str(s) if s == value);
        if unchanged {
            self.gen += 1;
            self.trait_writes += 1;
            let gen = self.gen;
            let write_serial = self.next_write_serial();
            let tr = &mut self.tiles[tile.index as usize].traits[k];
            tr.write_serial = write_serial;
            tr.built_in_label = None;
            tr.evaluated = gen;
            tr.seen_valid = false;
            if tr.expr.is_some() {
                self.dirty_exprs.push((tile.index, k as u32));
            }
        } else {
            self.set_at(tile, k, Value::Str(value.to_string()));
        }
    }

    /// The index of a live tile's trait by name, made (empty) when it is not there.
    fn trait_or_new(&mut self, tile: TileId, name: &str) -> usize {
        match self.tile(tile).trait_index(name) {
            Some(k) => k,
            None => {
                let slot = self.slot(tile).expect("a loaded tile");
                self.tiles[slot].traits.push(Trait::new(name.to_string(), Value::default(), None, 0));
                self.tiles[slot].push_trait_hash(trait_key(name));
                self.tiles[slot].traits_shape += 1;
                if name.eq_ignore_ascii_case("childcount") {
                    self.tiles[slot].explicit_childcount = true;
                }
                self.dirty = true;
                self.bump_shape(tile);
                self.tiles[slot].traits.len() - 1
            }
        }
    }

    /// Gives a tile's trait the operators `ops`, making the trait when it is not there (the
    /// engine's own expression writes: an adapter that moves a mod's expression-driven place
    /// keeps the file's operators working). The value is worked out afresh on the next
    /// [`Ui::update`]; until then the trait keeps the value it had [design]. Nothing for an
    /// id whose tile is unloaded.
    #[track_caller]
    pub fn set_trait_expr(&mut self, tile: TileId, name: &str, ops: Vec<crate::expr::Op>) {
        self.entered("set_trait_expr");
        if !self.is_live(tile) {
            return;
        }
        let k = self.trait_or_new(tile, name);
        self.gen += 1;
        let gen = self.gen;
        let write_serial = self.next_write_serial();
        let slot = self.slot(tile).expect("a loaded tile");
        self.forget_expression(tile, k as u32);
        let tr = &mut self.tiles[slot].traits[k];
        tr.expr = Some(ops);
        tr.changed = gen;
        tr.write_serial = write_serial;
        tr.evaluated = 0;
        tr.built_in_label = None;
        tr.sources.clear();
        tr.struct_deps.clear();
        tr.seen_valid = false;
        self.tiles[slot].mark_expr_trait(k as u32);
        self.value_gen += 1;
        self.dirty = true;
        self.queue_trait_change(tile, k as u32, true);
    }

    /// [design] The setting whose built-in label `name` of `tile` still holds as the file wrote
    /// it: a value a plugin, a mod's file or a script chose answers none.
    pub fn built_in_label(&self, tile: TileId, name: &str) -> Option<&str> {
        let t = self.tile(tile);
        t.traits[t.trait_index(name)?].built_in_label.as_deref()
    }

    /// Trait writes from outside so far ([`Ui::set_trait`] and the like) and how many of
    /// them changed the value, for measuring what a frame writes (the engine's
    /// `NVF_PLAY_TEST_TILE_COUNTS`).
    pub fn trait_write_counts(&self) -> (u64, u64) {
        (self.trait_writes, self.trait_changes)
    }

    /// Last accepted external setter/XML insertion or replacement, including equal values.
    /// None for a missing/stale target or an exhausted clock. Expression evaluation does
    /// not advance it; an expression may have a serial but is not thereby a writable sink.
    pub fn trait_write_serial(&self, tile: TileId, name: &str) -> Option<TraitWriteSerial> {
        let t = self.tile(tile);
        t.traits.get(t.trait_index(name)?)?.write_serial
    }

    /// Atomically write 1..=8 distinct existing plain traits whose complete IDs and
    /// external-write tokens still match. Limits (4096-byte names, 65536-byte values)
    /// are engine policy. Validate all targets and counters before the first write.
    /// Success calls `set_at` directly, without `set_trait`'s reshape-diagnostic entrypoint;
    /// the batch neither creates traits nor reshapes the tree.
    pub fn set_existing_batch_if_unchanged(&mut self, writes: &[ConditionalTraitWrite<'_>]) -> Option<Vec<TraitWriteSerial>> {
        if writes.is_empty() || writes.len() > 8 { return None; }
        let count=u64::try_from(writes.len()).ok()?;
        self.last_write_serial.checked_add(count)?;
        self.gen.checked_add(count)?;
        self.trait_writes.checked_add(count)?;
        let mut bytes=0usize;
        for write in writes {
            if write.name.len()>4096 { return None; }
            bytes=bytes.checked_add(match &write.value {Value::Str(s)|Value::Sym(s)=>s.len(),Value::Num(_)=>8})?;
            if bytes>65536 { return None; }
        }
        let mut at = Vec::with_capacity(writes.len());
        for (i, write) in writes.iter().enumerate() {
            if writes[..i].iter().any(|other| other.tile == write.tile && other.name.eq_ignore_ascii_case(write.name)) { return None; }
            let tile = self.tile(write.tile);
            if !tile.live { return None; }
            let index = tile.trait_index(write.name)?;
            let tr = &tile.traits[index];
            if tr.expr.is_some() || tr.write_serial != Some(write.expected) { return None; }
            at.push((write.tile, index));
        }
        let changes=writes.iter().zip(&at).filter(|(write,(tile,index))|write.value.differs(&self.tiles[tile.index as usize].traits[*index].value)).count();
        self.trait_changes.checked_add(u64::try_from(changes).ok()?)?;
        let mut assigned = Vec::with_capacity(writes.len());
        for (write, (tile, index)) in writes.iter().zip(at) {
            self.set_at(tile, index, write.value.clone());
            assigned.push(self.trait_write_serial(tile, write.name).expect("bounded checked batch reserved serials"));
        }
        Some(assigned)
    }

    fn next_write_serial(&mut self) -> Option<TraitWriteSerial> {
        let next = self.last_write_serial.checked_add(1)?;
        self.last_write_serial = next;
        NonZeroU64::new(next).map(TraitWriteSerial)
    }

    fn set_at(&mut self, t: TileId, k: usize, v: Value) {
        self.gen += 1;
        self.trait_writes += 1;
        let gen = self.gen;
        let write_serial = self.next_write_serial();
        let tr = &mut self.tiles[t.index as usize].traits[k];
        tr.write_serial = write_serial;
        let differs = v.differs(&tr.value);
        if differs {
            tr.changed = gen;
            self.dirty = true;
            self.trait_changes += 1;
        }
        tr.value = v;
        tr.built_in_label = None;
        // A trait set from outside keeps its value until a source changes again. What it
        // read last may have changed before this write, so the next update works it out
        // to learn its sources again.
        tr.evaluated = gen;
        tr.seen_valid = false;
        let has_expr = tr.expr.is_some();
        if differs {
            self.value_gen += 1;
            self.queue_trait_change(t, k as u32, has_expr);
        } else if has_expr {
            self.dirty_exprs.push((t.index, k as u32));
        }
    }

    fn queue_trait_change(&mut self, tile: TileId, index: u32, expression: bool) {
        let key = (tile.index, index);
        if let Some(readers) = self.dependents.get(&key) {
            self.dirty_exprs.extend_from_slice(readers);
        }
        if expression {
            self.dirty_exprs.push(key);
        }
    }

    /// Takes a trait off a tile, as if it had never had it (an engine's own write undone
    /// [design]): what reads it reads nothing again. False when the tile has none.
    #[track_caller]
    pub fn remove_trait(&mut self, tile: TileId, name: &str) -> bool {
        self.entered("remove_trait");
        if !self.is_live(tile) {
            return false;
        }
        let Some(k) = self.tile(tile).trait_index(name) else { return false };
        // Whoever read it last works its value out afresh: with no source newer than its own
        // last working out, `update` would keep what it had. Other traits written from outside
        // keep theirs. The kept sources name traits by index, and those after it move down one:
        // a second removal before the next update must find the right readers too.
        let k32 = k as u32;
        // The expressions whose index entries the removal changes: every reader of this trait
        // or of a later one of the tile (the sources it keeps move down one), and the tile's
        // own expression traits from it on (their keys move down one). Every other entry stays
        // as it is. While the index is exact (`index_has_stale`), it lists every live reader
        // of a trait, so these are found there and redone alone; otherwise the whole index is
        // rebuilt as before.
        #[cfg(test)]
        let exact = !self.index_has_stale && !self.always_reindex;
        #[cfg(not(test))]
        let exact = !self.index_has_stale;
        let touched = exact.then(|| {
            let traits = self.tiles[tile.index as usize].traits.len() as u32;
            let mut touched = Vec::new();
            for j in k32..traits {
                if let Some(readers) = self.dependents.get(&(tile.index, j)) {
                    touched.extend_from_slice(readers);
                }
            }
            touched.extend(self.tiles[tile.index as usize].expr_traits.iter().filter(|&&x| x >= k32).map(|&x| (tile.index, x)));
            touched.sort_unstable();
            touched.dedup();
            // An entry naming no live tile's trait means the index drifted (a path that
            // changed an expression without forgetting and indexing it again): the whole
            // rebuild below sets it right, as every removal did before.
            let sound = touched.iter().all(|&(id, index)| self.tiles.get(id as usize).is_some_and(|t| t.live && (index as usize) < t.traits.len()));
            debug_assert!(sound, "an exact index lists live readers' traits only");
            sound.then_some(touched)
        });
        let touched = touched.flatten();
        self.dirty_exprs.retain_mut(|(id, index)| {
            if *id != tile.index {
                return true;
            }
            if *index == k32 {
                return false;
            }
            if *index > k32 {
                *index -= 1;
            }
            true
        });
        match &touched {
            Some(touched) => {
                // Their subscriptions go while their sources are still as indexed; no other
                // live trait reads this tile's traits from `k` on. All at once: many readers
                // of one source would each scan its reader list again.
                self.forget_expressions(touched);
                for &(id, index) in touched {
                    self.drop_removed_source(tile, k32, id as usize, index as usize);
                }
            }
            None => {
                for id in 0..self.tiles.len() {
                    if !self.tiles[id].live {
                        continue;
                    }
                    for index in 0..self.tiles[id].traits.len() {
                        self.drop_removed_source(tile, k32, id, index);
                    }
                }
            }
        }
        let slot = self.slot(tile).expect("a loaded tile");
        self.tiles[slot].traits.remove(k);
        self.tiles[slot].remove_trait_hash(k);
        self.tiles[slot].expr_traits.retain_mut(|x| {
            if *x == k32 {
                return false;
            }
            if *x > k32 {
                *x -= 1;
            }
            true
        });
        self.tiles[slot].traits_shape += 1;
        if name.eq_ignore_ascii_case("childcount") {
            self.tiles[slot].explicit_childcount = false;
        }
        match touched {
            Some(touched) => {
                // Indexed again under their keys after the move, from their kept sources: the
                // entries a rebuild would make for them. The removed trait is not indexed.
                for (id, index) in touched {
                    if (id, index) == (tile.index, k32) {
                        continue;
                    }
                    let index = index - u32::from(id == tile.index && index > k32);
                    // `expr_traits` stays sorted: pushed at the end, inserted and removed by
                    // search, shifted down as a whole above.
                    if self.tiles[id as usize].expr_traits.binary_search(&index).is_ok() {
                        self.index_expression(self.id_at(id as usize), index);
                    }
                }
            }
            None => self.reindex_expressions(),
        }
        self.bump_shape(tile);
        self.gen += 1;
        self.dirty = true;
        true
    }

    /// One trait's part of [`Ui::remove_trait`]: the source on trait `k` of `tile` is dropped
    /// (the trait works its value out afresh) and those on later traits of the tile move down
    /// one.
    fn drop_removed_source(&mut self, tile: TileId, k32: u32, id: usize, index: usize) {
        let tr = &mut self.tiles[id].traits[index];
        let mut read = false;
        tr.sources.retain_mut(|source| {
            if source.0 != tile {
                return true;
            }
            if source.1 == k32 {
                read = true;
                return false;
            }
            if source.1 > k32 {
                source.1 -= 1;
            }
            true
        });
        if read {
            tr.evaluated = 0;
            let index = index as u32;
            if id != tile.index as usize || index != k32 {
                let new_index = index - u32::from(id == tile.index as usize && index > k32);
                self.dirty_exprs.push((id as u32, new_index));
            }
        }
    }

    /// Whether a path names a live menu, tile or trait (`IsComponentLoaded`).
    pub fn is_loaded(&self, path: &str) -> bool {
        self.find_tile(path).is_some() || self.find_trait(path).is_some()
    }

    // ---- injection --------------------------------------------------------------------

    /// Puts XML text into the tile a path names (`InjectUIComponent`): tiles, templates,
    /// traits and includes, as if the tile's file had them at its end. False when the
    /// path names no tile.
    #[track_caller]
    pub fn inject_text(&mut self, src: &dyn Source, at: &str, text: &str) -> bool {
        self.entered("inject_text");
        let Some(tile) = self.find_tile(at) else { return false };
        let doc = xml::parse(text);
        for w in &doc.warnings {
            self.warnings.push(format!("injected into {at}: {w}"));
        }
        self.fill(src, tile, &doc.nodes, 0, &Origin::Injected);
        true
    }

    /// Puts a file's XML into the tile a path names (`InjectUIXML`); the file's path is
    /// under the game's folder (`data\menus\…`) [documented: InjectUIXML notes] or under
    /// `Data`. False when the path names no tile or the file is not there.
    #[track_caller]
    pub fn inject_file(&mut self, src: &dyn Source, at: &str, file: &str) -> bool {
        self.entered("inject_file");
        let f = file.replace('/', "\\");
        let f = match f.get(..5) {
            Some(head) if head.eq_ignore_ascii_case("data\\") => &f[5..],
            _ => &f[..],
        };
        let Some(bytes) = src.read(f) else { return false };
        self.inject_text(src, at, &xml::decode(&bytes))
    }

    /// Makes a tile from a template under the tile a path names
    /// (`AddTileFromTemplate`): the template is looked for on that tile and then on the
    /// tiles above it [hypothesis], the new tile named `name` when given. Returns it.
    #[track_caller]
    pub fn add_from_template(&mut self, src: &dyn Source, at: &str, template: &str, name: Option<&str>) -> Option<TileId> {
        self.entered("add_from_template");
        self.add_template(src, at, template, name, Origin::Template)
    }

    /// [design] Make engine-owned template copies, including every top-level tile and
    /// descendant in the template body. These copies are excluded from mod tile roots.
    #[track_caller]
    pub fn add_code_tile_from_template(&mut self, src: &dyn Source, at: &str, template: &str, name: Option<&str>) -> Option<TileId> {
        self.entered("add_code_tile_from_template");
        self.add_template(src, at, template, name, Origin::Code)
    }

    /// [design] Like [`Ui::add_code_tile_from_template`], attaching directly under `parent`
    /// by [`TileId`] instead of resolving a string path. Avoids sibling collisions when
    /// multiple list rows share the same display name or contain path delimiters (`/`, `\`,
    /// `:`).
    #[track_caller]
    pub fn add_code_tile_from_template_under(&mut self, src: &dyn Source, parent: TileId, template: &str, name: Option<&str>) -> Option<TileId> {
        self.entered("add_code_tile_from_template_under");
        self.add_template_under(src, parent, template, name, Origin::Code)
    }

    fn add_template(&mut self, src: &dyn Source, at: &str, template: &str, name: Option<&str>, origin: Origin) -> Option<TileId> {
        let parent = self.find_tile(at)?;
        self.add_template_under(src, parent, template, name, origin)
    }

    fn template_body(&self, parent: TileId, template: &str) -> Option<Vec<Node>> {
        let mut look = Some(parent);
        loop {
            let t = look?;
            if let Some(tp) = self.tile(t).templates.iter().find(|tp| tp.name.eq_ignore_ascii_case(template)) {
                return Some(tp.body.clone());
            }
            look = self.tile(t).parent;
        }
    }

    /// [design] Compile a template once for repeated instantiation: tile shape and parsed
    /// traits are recorded so each copy only clones them. `None` for a missing template or
    /// one whose body still has an unresolved include (the direct path reads its source).
    #[track_caller]
    pub fn compile_template_under(&mut self, src: &dyn Source, parent: TileId, template: &str) -> Option<CompiledTemplate> {
        self.entered("compile_template_under");
        if !self.is_live(parent) {
            return None;
        }
        let body = self.template_body(parent, template)?;
        if nodes_include(&body) {
            return None;
        }
        let nodes = self.compile_nodes(src, &body)?;
        Some(CompiledTemplate { nodes })
    }

    /// [design] Instantiate a template compiled by [`Ui::compile_template_under`].
    #[track_caller]
    pub fn add_compiled_template_under(&mut self, parent: TileId, template: &CompiledTemplate, name: Option<&str>, origin: Origin) -> Option<TileId> {
        self.entered("add_compiled_template_under");
        if !self.is_live(parent) {
            return None;
        }
        let before = self.tile(parent).children.len();
        self.fill_compiled(parent, &template.nodes, &origin, name);
        let made = *self.tile(parent).children.get(before)?;
        Some(made)
    }

    fn compile_nodes(&mut self, src: &dyn Source, nodes: &[Node]) -> Option<Vec<CompiledNode>> {
        let mut out = Vec::new();
        for n in nodes {
            let Node::Element(e) = n else { continue };
            if is_tile(e) {
                let children = self.compile_nodes(src, &e.children)?;
                out.push(CompiledNode::Tile {
                    kind: e.name.clone(),
                    name: e.attr("name").unwrap_or("").to_string(),
                    children,
                });
            } else if e.is("template") {
                let name = e.attr("name").unwrap_or("").to_string();
                let body = self.expand_includes(src, &e.children, 0);
                if nodes_include(&body) {
                    return None;
                }
                out.push(CompiledNode::Template { name, body });
            } else if e.is("include") {
                return None;
            } else {
                out.push(CompiledNode::Trait(self.compile_trait(src, e)));
            }
        }
        Some(out)
    }

    fn fill_compiled(&mut self, parent: TileId, nodes: &[CompiledNode], origin: &Origin, mut top_name: Option<&str>) {
        for node in nodes {
            match node {
                CompiledNode::Tile { kind, name, children } => {
                    let name = top_name.take().unwrap_or(name.as_str());
                    let child = self.new_tile(kind, name, Some(parent), origin.clone());
                    self.fill_compiled(child, children, origin, None);
                }
                CompiledNode::Template { name, body } => {
                    let slot = self.slot(parent).expect("a loaded tile");
                    if !self.tiles[slot].templates.iter().any(|tp| tp.name.eq_ignore_ascii_case(name) && nodes_same(&tp.body, body, true)) {
                        self.tiles[slot].templates.push(Template { name: name.clone(), body: body.clone() });
                        self.bump_shape(parent);
                    }
                }
                CompiledNode::Trait(compiled) => self.write_compiled_trait(parent, compiled),
            }
        }
    }

    fn add_template_under(&mut self, src: &dyn Source, parent: TileId, template: &str, name: Option<&str>, origin: Origin) -> Option<TileId> {
        if !self.is_live(parent) {
            return None;
        }
        let mut body = self.template_body(parent, template)?;
        if let Some(n) = name {
            if let Some(Node::Element(first)) = body.iter_mut().find(|node| matches!(node, Node::Element(e) if is_tile(e))) {
                if let Some((_, val)) = first.attrs.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("name")) {
                    *val = n.to_string();
                } else {
                    first.attrs.push(("name".into(), n.to_string()));
                }
            }
        }
        let before = self.tile(parent).children.len();
        self.fill(src, parent, &body, 0, &origin);
        let made = *self.tile(parent).children.get(before)?;
        Some(made)
    }

    /// [design] Top-most live mod-added roots in file order, including the menu itself
    /// when loaded loose. Loose provenance is captured at load; code tiles are not roots.
    pub fn mod_added_tiles(&self, menu: TileId) -> Vec<TileId> {
        if !self.tile(menu).live || self.tile(menu).kind != "menu" {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut stack = vec![menu];
        while let Some(id) = stack.pop() {
            let tile = self.tile(id);
            if !tile.live {
                continue;
            }
            if tile.origin.mod_added() || self.uio_tiles.contains(&id) {
                out.push(id);
            } else {
                stack.extend(tile.children.iter().rev().copied());
            }
        }
        out
    }

    /// [design] Whether [`Ui::mod_added_tiles`] of `menu` has any, without walking it:
    /// from the count kept as tiles are made, unloaded or change origin, so the engine may
    /// ask every frame [design: #938].
    pub fn has_mod_added_tiles(&self, menu: TileId) -> bool {
        let tile = self.tile(menu);
        tile.live && tile.kind == "menu" && self.mod_tiles.get(&menu).is_some_and(|&n| n > 0)
    }

    /// [design] The name paths ([`Ui::path_of`], lower case) of every live tile under
    /// `root`, itself included: what a menu file's tiles are called when one source builds
    /// them, to tell a loose replacement's own tiles from the archived file's
    /// (menu-xml.md §7).
    pub fn name_paths(&self, root: TileId) -> HashSet<String> {
        let mut out = HashSet::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let tile = self.tile(id);
            if tile.live {
                out.insert(self.path_of(id).to_ascii_lowercase());
                stack.extend(tile.children.iter().copied());
            }
        }
        out
    }

    /// [design] [`Ui::name_paths`] of the menu file at `path` as `src` builds it alone, in
    /// a tree of its own (`None` when the file cannot be read): the vanilla names a loose
    /// replacement is compared against.
    pub fn file_name_paths(src: &dyn Source, path: &str) -> Option<HashSet<String>> {
        let mut ui = Ui::new();
        let root = ui.load_menu(src, path).ok()?;
        Some(ui.name_paths(root))
    }

    /// [design] [`Ui::file_name_paths`] of the archived copy of the menu file at `path`
    /// ([`Archived`]), also under a loose replacement: the names [`Ui::mod_tile_drawn`]
    /// compares a loose file's tiles with (#975). `None` when no archive has the file.
    pub fn archived_name_paths(src: &dyn Source, path: &str) -> Option<HashSet<String>> {
        Ui::file_name_paths(&Archived(src), path)
    }

    /// [design] Whether a tile inside a root of [`Ui::mod_added_tiles`] is the mod's own,
    /// to draw over NVForever's HUD: never a `Code` tile; always an `Injected` or
    /// `Template` one; a `File` tile (a loose replacement's, or an archived prefab's it
    /// includes) only when `vanilla` holds the archived file's names
    /// ([`Ui::file_name_paths`]) and not this tile's name path. Without the vanilla names no
    /// `File` tile is drawn, except a loose UIO include and its file descendants [design].
    pub fn mod_tile_drawn(&self, id: TileId, vanilla: Option<&HashSet<String>>) -> bool {
        match &self.tile(id).origin {
            Origin::Code => false,
            Origin::Injected | Origin::Template => true,
            Origin::File { .. } => {
                // [design] A loose UIO file is an explicit addition, even when no
                // archived comparison exists or a vanilla tile has the same name.
                if self.uio_tiles.contains(&id) {
                    return true;
                }
                vanilla.is_some_and(|names| !names.contains(self.tile(id).path_lower.as_str()))
            }
        }
    }

    // ---- working traits out -----------------------------------------------------------

    /// Drop an expression's subscriptions before replacing its operations or tile [design].
    fn forget_expression(&mut self, tile: TileId, index: u32) {
        let key = (tile.index, index);
        for &(source, trait_index) in &self.tiles[tile.index as usize].traits[index as usize].sources {
            let source_key = (source.index, trait_index);
            if let std::collections::hash_map::Entry::Occupied(mut entry) = self.dependents.entry(source_key) {
                entry.get_mut().retain(|reader| *reader != key);
                if entry.get().is_empty() {
                    entry.remove();
                }
            }
        }
        if let Some(watches) = self.expression_watches.remove(&key) {
            for watch in watches {
                if let std::collections::hash_map::Entry::Occupied(mut entry) = self.shape_watchers.entry(watch) {
                    entry.get_mut().remove(&key);
                    if entry.get().is_empty() {
                        entry.remove();
                    }
                }
            }
        }
    }

    /// [`Ui::forget_expression`] for many expressions at once, `keys` sorted and without
    /// repeats: each source they read has its reader list scanned once, not once per reader,
    /// so the work stays within a log factor of a whole rebuild's however many readers share a
    /// source.
    /// While the index is exact a reader is listed under a source only if it reads it, so
    /// dropping every key of `keys` from those lists drops what one call per key would.
    fn forget_expressions(&mut self, keys: &[(u32, u32)]) {
        debug_assert!(keys.windows(2).all(|w| w[0] < w[1]), "sorted, no repeats");
        let mut sources: Vec<(u32, u32)> = Vec::new();
        for &(id, index) in keys {
            sources.extend(self.tiles[id as usize].traits[index as usize].sources.iter().map(|&(source, trait_index)| (source.index, trait_index)));
        }
        sources.sort_unstable();
        sources.dedup();
        for source_key in sources {
            if let std::collections::hash_map::Entry::Occupied(mut entry) = self.dependents.entry(source_key) {
                entry.get_mut().retain(|reader| keys.binary_search(reader).is_err());
                if entry.get().is_empty() {
                    entry.remove();
                }
            }
        }
        for &key in keys {
            if let Some(watches) = self.expression_watches.remove(&key) {
                for watch in watches {
                    if let std::collections::hash_map::Entry::Occupied(mut entry) = self.shape_watchers.entry(watch) {
                        entry.get_mut().remove(&key);
                        if entry.get().is_empty() {
                            entry.remove();
                        }
                    }
                }
            }
        }
    }

    fn index_expression(&mut self, tile: TileId, index: u32) {
        let key = (tile.index, index);
        let entry = &self.tiles[tile.index as usize];
        let root = entry.root;
        let tr = &entry.traits[index as usize];
        let mut watches = Vec::new();
        let mut watch_root = |other| {
            let watch = ShapeWatch::Root(other);
            if other != root && !watches.contains(&watch) {
                watches.push(watch);
            }
        };
        for &(source, trait_index) in &tr.sources {
            let source_slot = source.index as usize;
            if self.slot_gens.get(source_slot) != Some(&source.gen) || !self.tiles[source_slot].live {
                continue;
            }
            watch_root(self.tiles[source_slot].root);
            let readers = self.dependents.entry((source.index, trait_index)).or_default();
            if readers.last() != Some(&key) {
                readers.push(key);
            }
        }
        for &dep in &tr.struct_deps {
            match dep {
                StructDep::Children { tile, .. } | StructDep::ChildCount { tile } | StructDep::MissingTrait { tile, .. } => watch_root(self.root_of(tile)),
                StructDep::DescendantName { root, .. } => watch_root(root),
                StructDep::RootName { .. } => {}
            }
        }
        watches.extend(tr.struct_deps.iter().filter_map(|dep| match *dep {
            StructDep::RootName { key, .. } => Some(ShapeWatch::RootName(key)),
            _ => None,
        }));
        for &watch in &watches {
            self.shape_watchers.entry(watch).or_default().insert(key);
        }
        if !watches.is_empty() {
            self.expression_watches.insert(key, watches);
        }
    }

    /// Explicit trait removal compacts indices, including the indices read by other menus [design].
    fn reindex_expressions(&mut self) {
        #[cfg(test)]
        {
            self.full_reindexes += 1;
        }
        self.dependents.clear();
        self.shape_watchers.clear();
        self.expression_watches.clear();
        for id in 0..self.tiles.len() {
            if !self.tiles[id].live {
                continue;
            }
            let tile = self.id_at(id);
            for offset in 0..self.tiles[id].expr_traits.len() {
                self.index_expression(tile, self.tiles[id].expr_traits[offset]);
            }
        }
        self.index_has_stale = false;
    }

    fn queue_structural_changes(&mut self) {
        let mut subtree = Vec::new();
        for root in self.dirty_roots.drain() {
            if let Some(readers) = self.shape_watchers.get(&ShapeWatch::Root(root)) {
                self.dirty_exprs.extend(readers);
            }
            subtree.push(root);
            while let Some(tile) = subtree.pop() {
                if let Some(entry) = self.tiles.get(tile.index as usize).filter(|entry| {
                    entry.live && self.slot_gens[tile.index as usize] == tile.gen
                }) {
                    self.dirty_exprs.extend(entry.expr_traits.iter().map(|&k| (tile.index, k)));
                    subtree.extend_from_slice(&entry.children);
                }
            }
        }
        for name in self.dirty_root_names.drain() {
            if let Some(readers) = self.shape_watchers.get(&ShapeWatch::RootName(name)) {
                self.dirty_exprs.extend(readers);
            }
        }
    }

    fn eval_trait_slot(
        &mut self,
        id: usize,
        k: usize,
        roots_shape: u64,
        sources: &mut Vec<(TileId, u32)>,
        struct_deps: &mut Vec<StructDep>,
    ) -> bool {
        if !self.tiles.get(id).is_some_and(|t| t.live) {
            return false;
        }
        let Some(tr) = self.tiles[id].traits.get(k) else {
            return false;
        };
        if tr.expr.is_none() {
            return false;
        }
        #[cfg(test)]
        {
            self.expression_visits += 1;
        }
        let tid = self.id_at(id);
        let root = self.tiles[id].root;
        let root_slot = self.slot(root);
        let root_shape = root_slot.map_or(0, |r| self.tiles[r].root_shape);
        let root_unchanged = tr.seen_root_shape == root_shape;
        let roots_unchanged = tr.seen_roots_shape == roots_shape;
        // What it read last (trait sources and structural resolution deps),
        // unchanged since: working it out would find the same and skip it.
        let skip = tr.evaluated != 0
            && tr.seen_valid
            && tr.struct_deps.iter().all(|&dep| self.struct_dep_holds(dep, tr.evaluated, root_unchanged, roots_unchanged))
            && tr.sources.iter().all(|&(t, j)| {
                self.slot(t).is_some_and(|i| self.tiles[i].traits.get(j as usize).is_some_and(|st| st.changed <= tr.evaluated))
            });
        #[cfg(test)]
        let skip = skip && !self.never_skip;
        if skip {
            if !root_unchanged || !roots_unchanged {
                let tr = &mut self.tiles[id].traits[k];
                tr.seen_root_shape = root_shape;
                tr.seen_roots_shape = roots_shape;
            }
            return false;
        }
        #[cfg(test)]
        {
            self.evaluations += 1;
        }
        let mut deps = 0;
        sources.clear();
        struct_deps.clear();
        let v = {
            let ops = self.tiles[id].traits[k].expr.as_deref().expect("checked expr.is_some()");
            self.eval_reading(tid, ops, &mut deps, sources, Some(struct_deps))
        };
        if let Some(r) = root_slot {
            self.tiles[r].root_evaluated = true;
        }
        let tr = &self.tiles[id].traits[k];
        let sources_changed = tr.sources != *sources;
        let bindings_changed = sources_changed || tr.struct_deps != *struct_deps;
        if bindings_changed {
            self.forget_expression(tid, k as u32);
        }
        let tr = &mut self.tiles[id].traits[k];
        if sources_changed {
            tr.sources.clone_from(sources);
        }
        tr.struct_deps.clone_from(struct_deps);
        let seen_valid = tr.seen_valid;
        tr.seen_valid = true;
        tr.seen_root_shape = root_shape;
        tr.seen_roots_shape = roots_shape;
        let evaluated_before = tr.evaluated;
        if bindings_changed {
            self.index_expression(tid, k as u32);
        }
        // A direct write owns the value until a source changes. A structural rebind
        // of an evaluated expression also counts as a source change, even to absence.
        if evaluated_before != 0 && deps <= evaluated_before && !(seen_valid && sources_changed) {
            return false;
        }
        let differs = v.differs(&self.tiles[id].traits[k].value);
        self.gen += 1;
        let gen = self.gen;
        let tr = &mut self.tiles[id].traits[k];
        tr.evaluated = gen;
        if differs {
            tr.value = v;
            tr.changed = gen;
            self.value_gen += 1;
            true
        } else {
            false
        }
    }

    /// Works out every trait with an expression whose sources changed since it was last
    /// worked out (all of them the first time), again and again until nothing changes.
    /// Returns how many trait values changed. Nothing to do when nothing changed since it
    /// last finished.
    pub fn update(&mut self) -> usize {
        if self.shape != self.shape_at_update {
            self.shape_at_update = self.shape;
            self.reshaped_run += 1;
        } else {
            self.reshaped_run = 0;
            self.reshape_kinds.clear();
        }
        self.update_values()
    }

    /// The trait pass of [`Ui::update`] without its frame bookkeeping (the count of
    /// frames that reshaped the tree is left alone). For a script that reads a trait in the
    /// middle of a frame, right after it changed the tree.
    pub fn update_values(&mut self) -> usize {
        if !self.dirty {
            return 0;
        }
        let mut changed = 0;
        let mut sources = Vec::new();
        let mut struct_deps = Vec::new();
        #[cfg(test)]
        {
            self.passes = 0;
        }
        self.queue_structural_changes();
        let mut next_wave = std::mem::take(&mut self.dirty_exprs);
        let mut current: BinaryHeap<Reverse<(u32, u32)>> = BinaryHeap::new();
        let roots_shape = self.roots_shape;
        for _ in 0..MAX_PASSES {
            #[cfg(test)]
            {
                self.passes += 1;
                if self.never_skip {
                    next_wave.extend(self.tiles.iter().enumerate().filter(|(_, t)| t.live).flat_map(|(id, t)| {
                        t.expr_traits.iter().map(move |&k| (id as u32, k))
                    }));
                }
            }
            current.extend(next_wave.drain(..).map(Reverse));
            let mut this_pass = 0;
            let mut last = None;
            while let Some(Reverse((id, k))) = current.pop() {
                if last == Some((id, k)) {
                    continue;
                }
                last = Some((id, k));
                if self.eval_trait_slot(id as usize, k as usize, roots_shape, &mut sources, &mut struct_deps) {
                    this_pass += 1;
                    if let Some(deps) = self.dependents.get(&(id, k)) {
                        for &(d_id, d_k) in deps {
                            if (d_id, d_k) > (id, k) {
                                current.push(Reverse((d_id, d_k)));
                            } else {
                                next_wave.push((d_id, d_k));
                            }
                        }
                    }
                }
            }
            changed += this_pass;
            if this_pass == 0 {
                self.dirty = false;
                self.dirty_exprs = next_wave;
                return changed;
            }
        }
        self.dirty_exprs = next_wave;
        let loop_warning = format!("update: traits still changing after {MAX_PASSES} passes (a loop?)");
        if self.warnings.last() != Some(&loop_warning) {
            self.warnings.push(loop_warning);
        }
        changed
    }

    fn struct_dep_holds(&self, dep: StructDep, evaluated: u64, root_unchanged: bool, roots_unchanged: bool) -> bool {
        match dep {
            StructDep::Children { tile, seen } => self.slot(tile).is_some_and(|i| self.tiles[i].children_changed == seen),
            StructDep::ChildCount { tile } => {
                self.slot(tile).is_some_and(|i| !self.tiles[i].explicit_childcount && self.tiles[i].children_changed <= evaluated)
            }
            StructDep::MissingTrait { tile, seen_traits } => self.slot(tile).is_some_and(|i| self.tiles[i].traits_shape == seen_traits),
            StructDep::RootName { key, seen } => roots_unchanged || self.root_name_version(key) == seen,
            StructDep::DescendantName { root, key, seen } => root_unchanged || (self.is_live(root) && self.descendant_name_version(root, key) == seen),
        }
    }

    fn record_dep(deps: &mut Option<&mut Vec<StructDep>>, dep: StructDep) {
        if let Some(list) = deps.as_deref_mut() {
            if !list.contains(&dep) {
                list.push(dep);
            }
        }
    }

    /// Whether [`Ui::update`] has something to work out.
    #[cfg(test)]
    pub(crate) fn dirty(&self) -> bool {
        self.dirty
    }

    /// The tile a source names, seen from `me`.
    pub fn resolve(&self, me: TileId, src: &Src) -> Option<TileId> {
        self.resolve_recording(me, src, None)
    }

    fn resolve_recording(&self, me: TileId, src: &Src, mut struct_deps: Option<&mut Vec<StructDep>>) -> Option<TileId> {
        let parent = |t: TileId| self.tile(t).parent;
        let child_named = |t: TileId, n: &str| self.tile(t).children.iter().copied().find(|&c| self.tile(c).name.eq_ignore_ascii_case(n));
        match src {
            Src::Me => Some(me),
            Src::Parent => parent(me),
            Src::Grandparent => parent(parent(me)?),
            Src::Ancestor(n) => {
                // Tiles are never reparented or renamed after creation, so ancestor
                // lookup for a live tile never changes [design].
                let mut at = parent(me);
                while let Some(t) = at {
                    if self.tile(t).name.eq_ignore_ascii_case(n) {
                        return Some(t);
                    }
                    at = parent(t);
                }
                None
            }
            Src::Child(None) => {
                Self::record_dep(&mut struct_deps, StructDep::Children { tile: me, seen: self.tile(me).children_changed });
                self.tile(me).children.first().copied()
            }
            Src::Child(Some(n)) => {
                Self::record_dep(&mut struct_deps, StructDep::Children { tile: me, seen: self.tile(me).children_changed });
                child_named(me, n)
            }
            // A menu's siblings are the other menus [observed: Vanilla UI Plus's start menu
            // reads `<copy src="sibling(HUDMainMenu)" trait="_VUI+"/>` on its root, and its
            // own check shows an "installation error" unless that gives its 1, #2298].
            Src::Sibling(Some(n)) if parent(me).is_none() => {
                let key = name_key(n);
                Self::record_dep(&mut struct_deps, StructDep::RootName { key, seen: self.root_name_version(key) });
                self.root_named(n).filter(|&r| r != me)
            }
            Src::Sibling(n) => {
                let p = parent(me)?;
                Self::record_dep(&mut struct_deps, StructDep::Children { tile: p, seen: self.tile(p).children_changed });
                let kids = &self.tile(p).children;
                match n {
                    // When a tile looks up `sibling(name)` matching its own name, search
                    // preceding siblings in reverse order so the first matching tile
                    // resolves to `None` instead of forming a cycle with the next row
                    // [hypothesis: observed in Modern Help Menu 1.0.6 (Nexus mod 94135),
                    // `Menus/Prefabs/Stentorious/ModernHelpMenu/StartMenu/Main.xml`
                    // (`HelpMenuCategoryTemplate` / `HelpMenuEntryTemplate` instantiated as
                    // sibling `Entry` tiles under `WindowEntry/ListBox` computing `y` and
                    // `_total_height` from `sibling(Entry)`); 0 vanilla uses across all 121
                    // menu XML files in `Fallout - Misc.bsa` (verified with `fnvtool bsa
                    // list` and `fnvtool bsa extract`), so unmodded vanilla menus are
                    // unaffected; see `docs/spec-notes/menu-xml.md` §4.2].
                    Some(n) if self.tile(me).name.eq_ignore_ascii_case(n) => {
                        let at = kids.iter().position(|&c| c == me)?;
                        kids[..at].iter().rev().copied().find(|&c| self.tile(c).name.eq_ignore_ascii_case(n))
                    }
                    Some(n) => kids.iter().copied().find(|&c| c != me && self.tile(c).name.eq_ignore_ascii_case(n)),
                    None => {
                        let at = kids.iter().position(|&c| c == me)?;
                        at.checked_sub(1).map(|k| kids[k])
                    }
                }
            }
            Src::Screen => self.screen,
            Src::Globals => self.globals,
            Src::Strings => self.strings,
            Src::Io => Some(self.root_of(me)),
            Src::Named(n) => {
                let root = self.root_of(me);
                let key = name_key(n);
                // `src="me"`, the brackets left off, is the tile itself when no tile bears
                // the name [observed: MCM 1.5's Options.xml, `<_x1> <copy src="me"
                // trait="x"/> <add> 20 </add> </_x1>` on MCM_Options, whose rows stand in
                // the right pane in the original; read as a name it gave 0 and the rows
                // stood at the screen's left, the owner's run of 2026-11-12].
                // Likewise every source that takes no argument: `parent`, `grandparent`,
                // `child`, `sibling`, `globals`, `screen`, `io` and `strings` [observed:
                // Vanilla UI Plus writes them so throughout its menus, `parent` 1,739 times,
                // `sibling` 614, `child` 15 in the Blue Moon list's files; its MCM
                // OptionRect.xml places each option's title by `<copy src="parent"
                // trait="_y"/>`, and read as a name every title stood at y 0, one over the
                // other at the top of the screen, the owner's run of 2026-11-13, #2298].
                Self::record_dep(&mut struct_deps, StructDep::DescendantName { root, key, seen: self.descendant_name_version(root, key) });
                if let Some(found) = self.find_named(root, n) {
                    return Some(found);
                }
                Self::record_dep(&mut struct_deps, StructDep::RootName { key, seen: self.root_name_version(key) });
                if let Some(found) = self.root_named(n) {
                    return Some(found);
                }
                let bare = Src::parse(&format!("{n}()"));
                match bare {
                    Src::Me | Src::Parent | Src::Grandparent | Src::Child(None) | Src::Sibling(None) | Src::Globals | Src::Screen | Src::Io | Src::Strings => {
                        self.resolve_recording(me, &bare, struct_deps)
                    }
                    _ => None,
                }
            }
        }
    }

    /// The first tile of that name under `root`, in file order.
    fn find_named(&self, root: TileId, name: &str) -> Option<TileId> {
        let names = self.root_names.get(&root)?.get_or_init(|| {
            let mut names = HashMap::new();
            let mut stack = vec![root];
            while let Some(t) = stack.pop() {
                #[cfg(test)]
                self.named_source_visits.fetch_add(1, Ordering::Relaxed);
                if t != root {
                    names.entry(self.tile(t).name.to_ascii_lowercase()).or_insert(t);
                }
                stack.extend(self.tile(t).children.iter().rev().copied());
            }
            names
        });
        // Avoid heap-allocating a lowercased String on the hot path for ASCII names <= 128 bytes.
        let bytes = name.as_bytes();
        if bytes.len() <= 128 && bytes.is_ascii() {
            let mut buf = [0u8; 128];
            for (dst, &b) in buf.iter_mut().zip(bytes) {
                *dst = b.to_ascii_lowercase();
            }
            // SAFETY: ASCII lowercase bytes are valid UTF-8.
            let lower = unsafe { std::str::from_utf8_unchecked(&buf[..bytes.len()]) };
            names.get(lower).copied()
        } else {
            names.get(&name.to_ascii_lowercase()).copied()
        }
    }

    fn read_trait(
        &self,
        me: TileId,
        src: &Src,
        name: &str,
        deps: &mut u64,
        sources: &mut Vec<(TileId, u32)>,
        mut struct_deps: Option<&mut Vec<StructDep>>,
    ) -> Value {
        let Some(t) = self.resolve_recording(me, src, struct_deps.as_deref_mut()) else { return Value::default() };
        match self.tile(t).trait_index(name) {
            Some(k) => {
                let tr = &self.tile(t).traits[k];
                *deps = (*deps).max(tr.changed);
                sources.push((t, k as u32));
                tr.value.clone()
            }
            // [design: menu-xml.md §6.1] Explicit list counts keep precedence.
            // Do not insert a trait: absence also guards pause-column initialization.
            None if name.eq_ignore_ascii_case("childcount") => {
                let tile = self.tile(t);
                Self::record_dep(&mut struct_deps, StructDep::ChildCount { tile: t });
                *deps = (*deps).max(tile.children_changed);
                Value::Num(tile.children.len() as f64)
            }
            // A trait not there reads 0 [hypothesis], except omitted built-in
            // visibility/opacity/brightness traits on real UI tiles (excluding
            // `screen`, `strings`, and `globals`), per tile kind (applying `GetUIFloat`
            // observations to XML `<copy>` reads is [hypothesis]):
            // - `<text>`: `alpha=255`, `brightness=255` [observed: Fallout: New Vegas
            //   1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 + JohnnyGuitarNVSE
            //   528, 2026-12-08, GSDocMitchellHouse, FalloutNV.esm only, isolated staging
            //   copy, read-only, tools/capture/nvse/catalogs/wave4_ui_trait_defaults.json;
            //   `fnvtool bsa extract` on `Fallout - Misc.bsa` `menus\main\hud_main_menu.xml`
            //   confirms `XPAmount` omits `<alpha>`/`<brightness>` and authors `<visible>`],
            //   `visible=1` [design: matches NVForever's visible-by-default rendering for
            //   unauthored `<text>` tiles]
            // - `<menu>`: `alpha` and `brightness` missing (-999 -> 0) [observed: same
            //   catalog (`HUDMainMenu` `brightness=-999`) and
            //   `tools/capture/nvse/catalogs/image_omitted_trait_defaults.json` (2026-12-17,
            //   closed `InventoryMenu`: `im_menu=-999,-999,0`, `im_menu_rgb=-999,-999,-999`);
            //   `fnvtool bsa extract` confirms `HUDMainMenu` omits `<brightness>` and
            //   authors `<alpha>`/`<visible>`]; omitted `visible` stays at 0 (absent)
            //   until a live `<menu>` omitted-`visible` probe runs (`im_menu=-999,-999,0`)
            // - `<rect>`: `visible=1`, `alpha`/`brightness` missing (-999 -> 0)
            //   [observed: `wave4_ui_trait_defaults.json`; `fnvtool bsa extract` confirms
            //   `HitPoints`, `XPMeter`, `RadiationMeter`, and `IM_HeadlineRect` omit all three]
            // - `<image>`: `alpha=255`, `brightness=255`, `visible=1` [observed: Fallout:
            //   New Vegas 1.4.0.525 (040020D0) + xNVSE 6.4.9 + JIP LN NVSE 57.30 +
            //   JohnnyGuitarNVSE 528, 2026-12-17, GSDocMitchellHouse, FalloutNV.esm only,
            //   isolated staging copy, read-only,
            //   tools/capture/nvse/catalogs/image_omitted_trait_defaults.json:
            //   `xpp=255,255,0`, `head=0,255,1`, `ddt=255,255,0`, `im_v1=255,255,1`,
            //   `im_h1=255,255,1`, `im_rose=255,255,1`, `im_bg=255,90,1`, and RGB
            //   `xpp_rgb=255,255,255`, `head_rgb=255,255,255`, `ddt_rgb=255,255,255`,
            //   `im_v1_rgb=255,255,255`, `im_h1_rgb=255,255,255`, `im_rose_rgb=255,255,255`,
            //   `im_bg_rgb=255,255,255`; `fnvtool bsa extract` on `Fallout - Misc.bsa`
            //   confirms each queried omitted trait was unauthored in stock XML]
            // - `screen`/`strings`/`globals`: all missing (-999 -> 0) [observed: same catalog]
            // Keeps `red`/`green`/`blue` at 0 for `<systemcolor>` inheritance (#6742).
            None => {
                let tile = self.tile(t);
                Self::record_dep(&mut struct_deps, StructDep::MissingTrait { tile: t, seen_traits: tile.traits_shape });
                if *src == Src::Strings && name.starts_with('&') && expr::PLAYER_TEXT_CODES.contains(&name) {
                    Value::Str(name.into())
                } else if ![self.screen, self.strings, self.globals].contains(&Some(t)) {
                    let kind = tile.kind.as_str();
                    let is_alpha_255 = name.eq_ignore_ascii_case("alpha")
                        && (kind.eq_ignore_ascii_case("text") || kind.eq_ignore_ascii_case("image"));
                    let is_brightness_255 = name.eq_ignore_ascii_case("brightness")
                        && (kind.eq_ignore_ascii_case("text") || kind.eq_ignore_ascii_case("image"));
                    if kind.eq_ignore_ascii_case("menu") {
                        Value::default()
                    } else if is_alpha_255 || is_brightness_255 {
                        Value::Num(255.0)
                    } else if name.eq_ignore_ascii_case("visible") {
                        Value::Num(1.0)
                    } else {
                        Value::default()
                    }
                } else {
                    Value::default()
                }
            }
        }
    }

    /// Works out an operator list on tile `me`; `deps` takes the latest change count of
    /// anything read.
    pub fn eval(&self, me: TileId, ops: &[Op], deps: &mut u64) -> Value {
        self.eval_reading(me, ops, deps, &mut Vec::new(), None)
    }

    /// [`Ui::eval`], and the traits read (tile, index) put in `sources` (plus structural
    /// resolution conditions in `struct_deps`). What it reads depends only on those
    /// conditions and the values read (`_filename_<n>` on a value worked out before), so
    /// while none changed it reads the same.
    fn eval_reading(
        &self,
        me: TileId,
        ops: &[Op],
        deps: &mut u64,
        sources: &mut Vec<(TileId, u32)>,
        mut struct_deps: Option<&mut Vec<StructDep>>,
    ) -> Value {
        let mut acc = Value::default();
        for (k, op) in ops.iter().enumerate() {
            let arg = match &op.arg {
                Arg::None => Value::default(),
                Arg::Const(v) => v.clone(),
                Arg::Seq(inner) => self.eval_reading(me, inner, deps, sources, struct_deps.as_deref_mut()),
                Arg::Ref { src, name } => {
                    // `<copy … trait="_filename_"/>` after a number reads `_filename_<n>`
                    // [hypothesis: the meter and barter files pick a picture so]; after a
                    // constant with a known number, by it (`&false;` 0, `&true;` 1,
                    // menu-xml.md §2.3; an unknown constant names no suffix) [hypothesis:
                    // the meter prefab's `_SolidMeter` and vertical_fade_line.xml's
                    // `_bottom_to_top` are `&false;`/`&true;` before the copy, and their
                    // `_filename_0`/`_Filename_1` are the two pictures; T15a].
                    let name: std::borrow::Cow<'_, str> = match (&acc, name.ends_with('_')) {
                        (Value::Num(n), true) if op.kind == OpKind::Copy => std::borrow::Cow::Owned(format!("{name}{}", *n as i64)),
                        (v, true) if op.kind == OpKind::Copy => match v.sym_name().as_deref().and_then(crate::value::sym_number) {
                            Some(n) => std::borrow::Cow::Owned(format!("{name}{}", n as i64)),
                            None => std::borrow::Cow::Borrowed(name.as_str()),
                        },
                        _ => std::borrow::Cow::Borrowed(name.as_str()),
                    };
                    self.read_trait(me, src, &name, deps, sources, struct_deps.as_deref_mut())
                }
            };
            acc = apply(op.kind, acc, arg, me, k);
        }
        acc
    }
}

fn is_tile(e: &Element) -> bool {
    TILE_KINDS.iter().any(|k| e.is(k))
}

fn uio_include(file: &str) -> Node {
    Node::Element(Element {
        name: "include".into(),
        attrs: vec![("src".into(), file.into()), ("nvf_uio".into(), "true".into())],
        ..Element::default()
    })
}

fn has_named_node(nodes: &[Node], name: &str) -> bool {
    for node in nodes {
        if let Node::Element(e) = node {
            if is_tile(e) && e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                return true;
            }
            if has_named_node(&e.children, name) {
                return true;
            }
        }
    }
    false
}

fn named_nodes<'a>(nodes: &'a mut [Node], name: &str) -> Option<&'a mut Vec<Node>> {
    for node in nodes {
        if let Node::Element(e) = node {
            if is_tile(e) && e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(name)) {
                return Some(&mut e.children);
            }
            if let Some(found) = named_nodes(&mut e.children, name) {
                return Some(found);
            }
        }
    }
    None
}

fn untargeted_nodes(nodes: &mut Vec<Node>) -> Option<&mut Vec<Node>> {
    match nodes.iter().position(|n| matches!(n, Node::Element(e) if e.is("menu"))) {
        Some(i) => match &mut nodes[i] {
            Node::Element(e) => Some(&mut e.children),
            _ => unreachable!(),
        },
        None => Some(nodes),
    }
}

/// An include's file: under `menus\prefabs\` [observed: every vanilla include names a
/// file there; MCM's `MCM\MCM.xml` a file in a folder under it], collapsing `.` and
/// `..` path segments so sibling paths under `menus\` (such as `..\sibling\file.xml`)
/// match UIO's path resolution while preserving authored case [design].
pub fn prefab_path(file: &str) -> String {
    let raw = format!("menus\\prefabs\\{}", file.trim().replace('/', "\\"));
    let mut parts = Vec::new();
    for part in raw.split('\\') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("\\")
}

fn parse_seg(seg: &str) -> (&str, Option<usize>) {
    match seg.rsplit_once(':') {
        Some((n, k)) => match k.trim().parse::<usize>() {
            Ok(idx) => (n, Some(idx)),
            Err(_) => (seg, None),
        },
        None => (seg, None),
    }
}

fn next_path_segment(mut path: &str) -> Option<(&str, &str)> {
    while !path.is_empty() {
        let (head, rest) = path.split_once(['/', '\\']).unwrap_or((path, ""));
        let head = head.trim();
        if !head.is_empty() {
            return Some((head, rest));
        }
        path = rest;
    }
    None
}

/// Built-in numeric trait names explicitly sourced in `docs/spec-notes/menu-xml.md`:
/// - §3.1 (stock menu XML census): `alpha`, `depth`, `x`, `y`, `width`, `height`, `red`,
///   `green`, `blue`, `brightness`, `zoom`, `cropx`, `cropy`, `locus`, `clips`, `target`,
///   `wheelable`, `systemcolor`, `justify`, `font`, `wrapwidth`, `id`, `tile`
/// - §3.1.1 (stock menu XML): `clipwindow`
/// - §3.1.4 (GECK wiki "Rotation UI directives", rev 39961 & `menus\main\map_menu.xml`):
///   `rotateangle`, `rotateaxisx`, `rotateaxisy`
/// - §3.2 (GECK wiki Target/Mouseover/Clicked/Wheelmoved pages, export of 2026-10-28):
///   `clicked`, `mouseover`, `wheelmoved`
/// - §10.1 (original-game capture `mcm976*`): `listindex`
/// - §3 (stock menu XML comments): `user0`..`user23`
fn is_builtin_numeric_trait(name: &str) -> bool {
    const BUILTIN_NUMERIC_TRAITS: &[&str] = &[
        "alpha", "depth", "x", "y", "width", "height",
        "red", "green", "blue", "brightness",
        "zoom", "rotateangle", "rotateaxisx", "rotateaxisy", "cropx", "cropy",
        "locus", "clips", "clipwindow", "target", "wheelable", "wheelmoved",
        "systemcolor", "justify", "font", "wrapwidth",
        "id", "listindex", "clicked", "mouseover", "tile",
    ];
    if BUILTIN_NUMERIC_TRAITS.iter().any(|t| name.eq_ignore_ascii_case(t)) {
        return true;
    }
    let bytes = name.as_bytes();
    if bytes.len() > 4 && bytes[..4].eq_ignore_ascii_case(b"user") {
        let rest = &name[4..];
        if (rest.len() == 1 || !rest.starts_with('0')) && rest.bytes().all(|b| b.is_ascii_digit()) {
            return rest.parse::<u8>().is_ok_and(|n| n <= 23);
        }
    }
    false
}

fn is_builtin_string_trait(name: &str) -> bool {
    name.eq_ignore_ascii_case("string") || name.eq_ignore_ascii_case("filename")
}

fn is_builtin_string_trait_for_kind(kind: &str, name: &str) -> bool {
    if name.eq_ignore_ascii_case("string") {
        kind.eq_ignore_ascii_case("text")
    } else if name.eq_ignore_ascii_case("filename") {
        kind.eq_ignore_ascii_case("image")
    } else {
        false
    }
}

fn split_slice<'a, 'b>(path: &'a str, stack: &'b mut [&'a str; 16], heap: &'b mut Vec<&'a str>) -> &'b [&'a str] {
    let mut len = 0usize;
    for s in path.split(['/', '\\']).map(str::trim).filter(|s| !s.is_empty()) {
        if heap.is_empty() && len < stack.len() {
            stack[len] = s;
            len += 1;
        } else {
            if heap.is_empty() {
                heap.extend_from_slice(&stack[..len]);
            }
            heap.push(s);
        }
    }
    if heap.is_empty() { &stack[..len] } else { heap.as_slice() }
}

/// Invalid/overflowing extra-operator results do not enter renderer traits [hypothesis].
fn finite_extra(value: f64) -> Value {
    Value::Num(if value.is_finite() { value } else { 0.0 })
}

/// Signed 32-bit integer bitwise/shift operators (`mcm-rgb-integer-consumers.md`).
/// [observed: Fallout: New Vegas 1.4.0.525 + xNVSE 6.4.9 + UI Organizer 230, 2026-11-24,
/// `GSDocMitchellHouse` (`0x00103DF9`), 10 official base masters, isolated clean-room
/// staging copy (synthetic prefab XML staged strictly inside the isolated copy and removed
/// after exit; read-only `PrintToConsole` probe; zero writes to game install or Saves),
/// `w4e_10_mcm_rgb_negative_frac_shift` (`tools/capture/nvse/catalogs/wave4e_mods.json`,
/// PR #3803 / #3802):
/// `PROBE|w4e_10_mcm_rgb_negative_frac_shift|rgb=255,128,64|land(neg=255,frac=4)|shl(neg=-20,frac=8,s32=0)|shr(neg=-4)`;
/// zero DLL, PDB, or third-party source consulted]
/// Finite operands are rounded to nearest `i32` (`.5` half-away-from-zero tie-breaking
/// `[design]`). Non-numeric, nonfinite, out-of-`i32`-range operands and negative shift counts
/// leave `acc` unchanged `[design]`. Shift counts `>= 32` yield `0` (`shl` `[observed]`;
/// `shr` `[design]`).
fn integer_extra(kind: OpKind, acc: Value, arg: Value) -> Value {
    let to_i32 = |value: &Value| match value {
        Value::Num(n) if n.is_finite() => {
            let rounded = n.round();
            if (i32::MIN as f64..=i32::MAX as f64).contains(&rounded) {
                Some(rounded as i32)
            } else {
                None
            }
        }
        _ => None,
    };
    let (Some(x), Some(y)) = (to_i32(&acc), to_i32(&arg)) else { return acc };
    let result = match kind {
        OpKind::BitAnd => Some(x & y),
        OpKind::ShiftLeft if y < 0 => None,
        OpKind::ShiftLeft if y >= 32 => Some(0),
        OpKind::ShiftLeft => Some(x.wrapping_shl(y as u32)),
        OpKind::ShiftRight if y < 0 => None,
        OpKind::ShiftRight if y >= 32 => Some(0),
        OpKind::ShiftRight => Some(x >> (y as u32)),
        _ => None,
    };
    result.map(|value| Value::Num(f64::from(value))).unwrap_or(acc)
}

fn apply(kind: OpKind, acc: Value, a: Value, me: TileId, k: usize) -> Value {
    let (x, y) = (acc.num(), a.num());
    let num = Value::Num;
    match kind {
        OpKind::Copy | OpKind::Ref => a,
        OpKind::AppendText => {
            let mut text = acc.text();
            text.push_str(&a.text());
            Value::Str(text)
        }
        OpKind::Add => num(x + y),
        OpKind::Sub => num(x - y),
        OpKind::Mul => num(x * y),
        // Dividing by 0 leaves the value [hypothesis].
        OpKind::Div => num(if y == 0.0 { x } else { x / y }),
        OpKind::Mod => num(if y == 0.0 { x } else { x % y }),
        OpKind::Min => num(x.min(y)),
        OpKind::Max => num(x.max(y)),
        // The rounding operators work on the value; what is written in them (always 0
        // or 1 in the vanilla files [observed]) is not used [hypothesis].
        OpKind::Floor => num(x.floor()),
        OpKind::Ceil => num(x.ceil()),
        OpKind::Round => num(x.round()),
        OpKind::Trunc => num(x.trunc()),
        OpKind::Abs => num(x.abs()),
        // [documented: ui-neg-operator.md] Unlike abs/floor, neg uses the argument.
        OpKind::Neg => num(-y),
        // UIO's unary arguments and accumulated exponentiation. Only the added
        // operators use this finite-output policy; existing arithmetic is unchanged.
        OpKind::Sin => finite_extra(y.to_radians().sin()),
        OpKind::Cos => finite_extra(y.to_radians().cos()),
        OpKind::Log => finite_extra(y.ln()),
        OpKind::Pow => finite_extra(x.powf(y)),
        // [documented: ui-bit-test-operator.md] The argument selects one bit.
        // Limit conversion to consecutive exactly representable nonnegative
        // integers. Native signed/coercion/width behavior remains unobserved.
        OpKind::BitTest => {
            let valid = x.is_finite() && (0.0..=9_007_199_254_740_992.0).contains(&x)
                && x.fract() == 0.0 && y.is_finite() && y >= 0.0 && y.fract() == 0.0;
            Value::from_bool(valid && y <= 53.0 && (x as u64 & (1_u64 << y as u32)) != 0)
        }
        OpKind::BitAnd | OpKind::ShiftLeft | OpKind::ShiftRight => integer_extra(kind, acc, a),
        // A whole number from 0 below the argument, the same for this tile and operator
        // every time [design: when the original draws is not known].
        OpKind::Rand => {
            let n = y.max(1.0) as u64;
            let h = (me.index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (k as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
            num((h >> 33) as f64 % n as f64)
        }
        OpKind::Eq => Value::from_bool(acc.same(&a)),
        OpKind::Neq => Value::from_bool(!acc.same(&a)),
        OpKind::Lt => Value::from_bool(x < y),
        OpKind::Lte => Value::from_bool(x <= y),
        OpKind::Gt => Value::from_bool(x > y),
        OpKind::Gte => Value::from_bool(x >= y),
        OpKind::And => Value::from_bool(acc.truthy() && a.truthy()),
        OpKind::Or => Value::from_bool(acc.truthy() || a.truthy()),
        OpKind::Not => Value::from_bool(!a.truthy()),
        // A false condition makes what was worked out so far 0, and the operators after
        // it go on from there [hypothesis: fits every vanilla use, menu-xml.md §4.3].
        OpKind::OnlyIf => {
            if a.truthy() {
                acc
            } else {
                Value::default()
            }
        }
        OpKind::OnlyIfNot => {
            if a.truthy() {
                Value::default()
            } else {
                acc
            }
        }
    }
}

#[cfg(test)]
#[path = "trait_hash_and_expr_index_tests.rs"]
mod trait_hash_and_expr_index_tests;

#[cfg(test)]
#[path = "remove_trait_index_tests.rs"]
mod remove_trait_index_tests;

#[cfg(test)]
mod write_serial_tests {
    use super::*;

    #[test]
    fn trait_write_serial_exhaustion_keeps_legacy_values_without_reusing_tokens() {
        let mut ui = Ui::new();
        let screen = ui.screen();
        ui.set_trait(screen, "x", Value::Num(12.0));
        let old = ui.trait_write_serial(screen, "x").unwrap();
        let clock = ui.last_write_serial;
        assert!(!ui.set_float("screen()/missing", 1.0));
        assert!(!ui.set_existing(screen, "missing", Value::Num(1.0)));
        assert_eq!(ui.last_write_serial, clock);
        ui.last_write_serial = u64::MAX - 1;
        ui.set_trait(screen, "x", Value::Num(12.0));
        let last = ui.trait_write_serial(screen, "x").unwrap();
        assert_ne!(old, last);
        assert_eq!(ui.last_write_serial, u64::MAX);
        ui.set_trait(screen, "x", Value::Num(13.0));
        assert_eq!(ui.trait_write_serial(screen, "x"), None);
        assert_eq!(ui.tile(screen).get("x"), Some(&Value::Num(13.0)));
        ui.set_trait(screen, "x", Value::Num(14.0));
        assert_eq!(ui.tile(screen).get("x"), Some(&Value::Num(14.0)));
        assert_eq!(ui.trait_write_serial(screen, "x"), None);
        let src = MemSource::default();
        assert!(ui.inject_text(&src, "screen()", "<x>15</x><y>24</y>"));
        assert_eq!(ui.tile(screen).get("x"), Some(&Value::Num(15.0)));
        assert_eq!(ui.tile(screen).get("y"), Some(&Value::Num(24.0)));
        assert_eq!(ui.trait_write_serial(screen, "x"), None);
        assert_eq!(ui.trait_write_serial(screen, "y"), None);
        assert_eq!(ui.last_write_serial, u64::MAX);
    }
    #[test]
    fn conditional_batch_rejects_an_equal_external_writer_without_partial_values() {
        let mut ui=Ui::new();let tile=ui.screen();
        ui.set_trait(tile,"x",Value::Num(1.0));ui.set_trait(tile,"y",Value::Num(2.0));
        let x=ui.trait_write_serial(tile,"x").unwrap();let y=ui.trait_write_serial(tile,"y").unwrap();
        ui.set_trait(tile,"x",Value::Num(1.0));let before=ui.trait_write_counts();
        assert!(ui.set_existing_batch_if_unchanged(&[
            ConditionalTraitWrite {tile,name:"y",expected:y,value:Value::Num(9.0)},
            ConditionalTraitWrite {tile,name:"x",expected:x,value:Value::Num(8.0)},
        ]).is_none());
        assert_eq!(ui.trait_write_counts(),before);assert_eq!(ui.tile(tile).get("y"),Some(&Value::Num(2.0)));
    }
    #[test]
    fn conditional_batch_checks_exhaustion_before_any_accepted_legacy_write() {
        let mut ui=Ui::new();let tile=ui.screen();ui.set_trait(tile,"x",Value::Num(1.0));ui.set_trait(tile,"y",Value::Num(2.0));
        let x=ui.trait_write_serial(tile,"x").unwrap();let y=ui.trait_write_serial(tile,"y").unwrap();
        ui.last_write_serial=u64::MAX-1;let before=ui.trait_write_counts();
        assert!(ui.set_existing_batch_if_unchanged(&[
            ConditionalTraitWrite {tile,name:"x",expected:x,value:Value::Num(8.0)},
            ConditionalTraitWrite {tile,name:"y",expected:y,value:Value::Num(9.0)},
        ]).is_none());assert_eq!(ui.last_write_serial,u64::MAX-1);assert_eq!(ui.trait_write_counts(),before);
        assert_eq!(ui.tile(tile).get("x"),Some(&Value::Num(1.0)));assert_eq!(ui.tile(tile).get("y"),Some(&Value::Num(2.0)));
    }
    #[test]
    fn conditional_batch_assigns_all_sinks_and_rejects_aliasing_duplicates() {
        let mut ui=Ui::new();let tile=ui.screen();ui.set_trait(tile,"x",Value::Num(1.0));ui.set_trait(tile,"y",Value::Num(2.0));
        let x=ui.trait_write_serial(tile,"x").unwrap();let y=ui.trait_write_serial(tile,"y").unwrap();
        assert!(ui.set_existing_batch_if_unchanged(&[ConditionalTraitWrite {tile,name:"x",expected:x,value:Value::Num(3.0)},ConditionalTraitWrite {tile,name:"X",expected:x,value:Value::Num(4.0)}]).is_none());
        let got=ui.set_existing_batch_if_unchanged(&[ConditionalTraitWrite {tile,name:"x",expected:x,value:Value::Num(3.0)},ConditionalTraitWrite {tile,name:"y",expected:y,value:Value::Num(4.0)}]).unwrap();
        assert_eq!(got.len(),2);assert_ne!(got[0],x);assert_ne!(got[0],got[1]);assert_eq!(ui.tile(tile).get("x"),Some(&Value::Num(3.0)));assert_eq!(ui.tile(tile).get("y"),Some(&Value::Num(4.0)));
    }

    #[test]
    fn conditional_batch_rejects_expression_sink_before_any_plain_sink_write() {
        let src = MemSource::default().with("batch.xml", r#"<menu name="Batch"><x>1</x><y><copy src="me()" trait="x"/></y></menu>"#);
        let mut ui = Ui::new();
        let tile = ui.load_menu(&src, "batch.xml").unwrap();
        ui.update();
        let x = ui.trait_write_serial(tile, "x").unwrap();
        let y = ui.trait_write_serial(tile, "y").unwrap();
        let before = ui.trait_write_counts();
        assert!(ui.tile(tile).traits[ui.tile(tile).trait_index("y").unwrap()].expr.is_some());
        assert!(ui.set_existing_batch_if_unchanged(&[
            ConditionalTraitWrite { tile, name: "x", expected: x, value: Value::Num(8.) },
            ConditionalTraitWrite { tile, name: "y", expected: y, value: Value::Num(9.) },
        ]).is_none());
        assert_eq!(ui.trait_write_counts(), before);
        assert_eq!(ui.tile(tile).get("x"), Some(&Value::Num(1.)));
        assert_eq!(ui.tile(tile).get("y"), Some(&Value::Num(1.)));
    }

    #[test]
    fn conditional_batch_rejects_old_tile_generation_after_reload_without_partial_write() {
        let src = MemSource::default().with("batch.xml", r#"<menu name="Batch"><x>1</x></menu>"#);
        let mut ui = Ui::new();
        let old = ui.load_menu(&src, "batch.xml").unwrap();
        let expected = ui.trait_write_serial(old, "x").unwrap();
        let current = ui.load_menu(&src, "batch.xml").unwrap();
        assert_ne!(old, current);
        let now = ui.trait_write_serial(current, "x").unwrap();
        let before = ui.trait_write_counts();
        assert!(ui.set_existing_batch_if_unchanged(&[
            ConditionalTraitWrite { tile: current, name: "x", expected: now, value: Value::Num(8.) },
            ConditionalTraitWrite { tile: old, name: "x", expected, value: Value::Num(9.) },
        ]).is_none());
        assert_eq!(ui.trait_write_counts(), before);
        assert_eq!(ui.tile(current).get("x"), Some(&Value::Num(1.)));
    }

    #[test]
    fn indexed_name_and_path_number_repeated_siblings_only() {
        let xml = r#"<menu name="BarterMenu">
            <rect name="BarterCategories">
                <rect name="Header"/>
                <rect name="BC_Category"/>
                <rect name="BC_Category"/>
                <rect name="BC_Category"/>
            </rect>
        </menu>"#;
        let src = MemSource::default().with("barter.xml", xml);
        let mut ui = Ui::new();
        let root = ui.load_menu(&src, "barter.xml").unwrap();
        let group = ui.tile(root).children[0];
        let children = ui.tile(group).children.clone();
        assert_eq!(ui.indexed_name_of(children[0]), "Header");
        assert_eq!(ui.indexed_path_of(children[0]), "BarterMenu/BarterCategories/Header");
        assert_eq!(ui.indexed_name_of(children[1]), "BC_Category:0");
        assert_eq!(ui.indexed_path_of(children[1]), "BarterMenu/BarterCategories/BC_Category:0");
        assert_eq!(ui.indexed_name_of(children[2]), "BC_Category:1");
        assert_eq!(ui.indexed_name_of(children[3]), "BC_Category:2");
    }

    #[test]
    fn trait_index_bucket_table_handles_large_tiles_case_insensitively_and_across_removals() {
        let mut ui = Ui::new();
        let src = MemSource::default().with("many.xml", r#"<menu name="Many"/>"#);
        let root = ui.load_menu(&src, "many.xml").unwrap();
        for i in 0..24 {
            ui.set_trait(root, &format!("user{i}"), Value::Num(i as f64));
        }
        for i in 0..24 {
            assert_eq!(ui.tile(root).get(&format!("user{i}")), Some(&Value::Num(i as f64)));
            assert_eq!(ui.tile(root).get(&format!("USER{i}")), Some(&Value::Num(i as f64)));
        }
        assert!(ui.tile(root).get("missing_trait").is_none());
        assert!(ui.remove_trait(root, "USER5"));
        assert!(ui.remove_trait(root, "user19"));
        assert!(ui.tile(root).get("user5").is_none());
        assert!(ui.tile(root).get("user19").is_none());
        for i in 0..24 {
            if i != 5 && i != 19 {
                assert_eq!(ui.tile(root).get(&format!("User{i}")), Some(&Value::Num(i as f64)));
            }
        }
    }
}
