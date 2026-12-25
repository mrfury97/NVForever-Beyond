//! What the player's first-person view draws (docs/design/player-body.md §1.1): the
//! game's separate first-person rig `characters\_1stperson\skeleton.nif` with arms and
//! hands only. Headless rules on a resolved [`Appearance`].
//!
//! - Parts: the upper body and the hands (race parts and worn armour covering Upper Body,
//!   Left Hand or Right Hand) and the Pip-Boy (worn armour covering the PipBoy slot, on
//!   the forearm of the arms rig); no head, hair, head parts or other armour [hypothesis].
//! - Hands: a `…1st.nif` beside the hand model replaces it when it exists
//!   (`characters\_male\lefthand1st.nif`, `righthand1st.nif`,
//!   `lefthandpipboyglove1st.nif` and the female ones [observed: file list]).
//! - Upper body: shapes whose name begins with `Arms` are drawn [owner statement
//!   2026-10-09: "if the nif is not called arms it's not rendered"; observed: outfits name
//!   their sleeves `Arms`, `Arms02`, `Arms2`, `Arms01:0`, `Arms\t` beside `UpperBody`,
//!   caps and `PipBoyOn`/`PipBoyOff`; the race's `upperbody.nif` names its skin `Arms:0`
//!   and `Arms:1`]. For worn armour, a mixed `Arms…` shape supplies only its arm
//!   partitions to the first-person rig (#4977). Hand parts are drawn whole.
//! - With a Pip-Boy on, the outfit's `PipBoyOn…` sleeve is drawn too [owner statement
//!   2026-10-10, with two in-game screenshots: "we see a sleeve on the arm with a
//!   pipboy, it is rendered over the outfit using the pipboy on node"]. Without one the
//!   `PipBoyOff…` sleeve is drawn in its place [hypothesis: it is the same stretch of the
//!   left forearm; the original's player always wears a Pip-Boy. #2173: left on the
//!   third-person body, it floated in front of the view while that body's arms were
//!   hidden]. Which of the two an actor wears is decided where the parts are assembled
//!   ([`crate::mesh::hidden_for_pipboy`]), which leaves the other out.
//! - An upper-body model with no `Arms…` shape keeps its sleeves in shapes named for
//!   other things, beside the torso (the NCR Trooper Fatigues' `hest:0`, `objdefault01:0`,
//!   `objdefault02:0`, #2457). Of such a model the arm partitions of the skins are drawn
//!   ([`is_arm_body_part`], [`arms_by_partition`]) [observed: their partitions' bones and
//!   extents, docs/spec-notes/actors.md §1.2; hypothesis: the original draws those
//!   sleeves in first person, as it draws a jumpsuit's].
//! - An upper-body model with neither `Arms…` shapes nor arm partitions (such as a custom
//!   single-shape mod outfit without dismemberment partitions, #3227) falls back to
//!   selecting the triangles of its non-cap, non-sleeve skinned shapes weighted primarily
//!   to arm and hand bones ([`is_arm_bone`], [`partition_arm_triangles`]) [design, #3227].
//!   The third-person body (`--first-person-body`) splits the same arm partitions or
//!   arm-weighted triangles out of mixed shapes so the body's own arms hide while the
//!   first-person arms rig is up without hiding the torso [design, #3227].
//! - A held weapon's own addons (WEAP BIPL, the hand-to-hand weapons' hand models) are
//!   worn by the arms only when the weapon has no model of its own for the first-person
//!   view ([`wears_weapon_addons`], #3226): the Bladed Gauntlet, the knuckles and the
//!   other fist weapons with no MODL are drawn by their addon alone; a weapon with a
//!   MODL or a first-person model (the power fist's rigid gauntlet) is drawn by that
//!   model over the arms' bare hand, as before.

use crate::records::Weapon;
use crate::resolve::{slot, Appearance, Part};
use crate::ActorForms;
use fnv_sim::FormId;

/// The first-person skeleton [observed: the only non-`.kf` file in
/// `meshes\characters\_1stperson`].
pub const SKELETON: &str = r"meshes\characters\_1stperson\skeleton.nif";

/// How a part appears in first person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Show {
    /// Every shape.
    Whole,
    /// Only the shapes [`is_first_person_shape`] accepts.
    Arms,
}

/// The first-person variant of a hand model: `x.nif` → `x1st.nif`.
pub fn first_person_variant(model: &str) -> Option<String> {
    let stem = model.strip_suffix(".nif").or_else(|| model.strip_suffix(".NIF"))?;
    Some(format!("{stem}1st.nif"))
}

/// Whether the shape name starts with `Arms`.
pub fn is_arms_shape(name: &str) -> bool {
    name.trim().to_ascii_lowercase().starts_with("arms")
}

/// Whether a shape of an upper-body model is drawn in first person: the `Arms…` shapes
/// and the left forearm sleeves (`PipBoyOn…` worn with a Pip-Boy, `PipBoyOff…` without;
/// [`crate::mesh::hidden_for_pipboy`] leaves out the one not worn).
pub fn is_first_person_shape(name: &str) -> bool {
    is_arms_shape(name) || crate::mesh::pipboy_sleeve(name).is_some()
}

/// Whether a skin partition of body part `bp` (nif.xml `BSDismemberBodyPartType`,
/// documentation only; docs/spec-notes/dismemberment.md §2.5) is of an arm: BP_LEFTARM,
/// BP_LEFTARM2, BP_RIGHTARM, BP_RIGHTARM2 (3–6) and their torso sections (part × 1000)
/// [documented: the type's names; observed: in the NCR Trooper Fatigues those partitions
/// are skinned to the arm bones, the left one's 3000 from the shoulder down the upper arm
/// and 3 to the elbow, actors.md §1.2].
pub fn is_arm_body_part(bp: u16) -> bool {
    matches!(bp, 3..=6 | 3000 | 4000 | 5000 | 6000)
}

/// Whether `name` is an arm or hand bone of the human skeleton: the `Bip01 L UpperArm` and
/// `Bip01 R UpperArm` branches (upper arm, twist bones, forearm, foretwist, hand, thumb,
/// fingers), excluding torso, spine, clavicle, pauldron, head, leg, and weapon nodes
/// [observed: `fnvtool nif decode --schema schemas/nif` on `Fallout - Meshes.bsa`,
/// following child links in `meshes\characters\_male\skeleton.nif` and
/// `meshes\characters\_1stperson\skeleton.nif`; design, #3227, #6044].
pub fn is_arm_bone(name: &str) -> bool {
    let s = name.trim().to_ascii_lowercase();
    let Some(rest) = s.strip_prefix("bip01 ") else { return false };
    let rest = rest.trim_start();
    let Some(after_side) = rest
        .strip_prefix("l ")
        .or_else(|| rest.strip_prefix("r "))
        .or_else(|| rest.strip_prefix('l'))
        .or_else(|| rest.strip_prefix('r'))
    else {
        return false;
    };
    let part = after_side.trim_start();
    part.starts_with("upperarm")
        || part.starts_with("uparm")
        || part.starts_with("forearm")
        || part.starts_with("foretwist")
        || part.starts_with("hand")
        || part.starts_with("thumb")
        || part.starts_with("finger")
}

/// Whether a body partition of a mixed `Arms…` shape ([`mixed_arms_shape`]) is an arm all
/// the same: more than half its vertices weigh most on an arm bone ([`is_arm_bone`];
/// `top_bones`: each vertex's heaviest bone). Lonesome Road's Riot Gear labels the arms of
/// its `Arms2:0` as the torso (body part 0, beside its shoulders 5000 and 3000): 261 of that
/// partition's 307 vertices hang on arm bones, and drawn by its label the first-person arms
/// had no forearms or upper arms (#6044). Of the base game's and its DLC's worn models'
/// mixed `Arms…` shapes, the body partitions that are body (#4977's kind: torso, legs) have
/// at most 24 % of their vertices on arm bones, the mislabelled arms 85 % or more (the Riot
/// Gear, the Enclave officer's right forearm, `1950stylecasual02`'s right arm) [observed
/// 2026-12-05: every BSA of the base game and its DLC].
pub fn arm_weighted<'a>(top_bones: impl IntoIterator<Item = &'a str>) -> bool {
    let (mut arm, mut all) = (0usize, 0usize);
    for b in top_bones {
        all += 1;
        arm += usize::from(is_arm_bone(b));
    }
    all > 0 && arm * 2 > all
}

/// Whether a named arm shape has both arm and body partitions among the parts it draws.
pub fn mixed_arms_shape(name: &str, parts: impl IntoIterator<Item = u16>) -> bool {
    if !is_arms_shape(name) {
        return false;
    }
    let (mut arm, mut body) = (false, false);
    for bp in parts {
        let is_arm = is_arm_body_part(bp);
        arm |= is_arm;
        body |= !is_arm;
    }
    arm && body
}

/// Whether a shape of a model that has `Arms…` shapes is a sleeve by its partitions alone:
/// its name is no `Arms…` or forearm-sleeve name, and every partition it draws (`parts`,
/// caps left out) is of an arm ([`is_arm_body_part`]). Such a shape is drawn whole in
/// first person. Leather Armor, Reinforced (`mark2leather.nif`) names its left sleeve
/// `body:0` (partitions 3000 and 3, skinned from the left upper arm to the hand) beside
/// `Arms01:0`, where Leather Armor's `outfitm.nif` names the same sleeve `Arms02`
/// [observed: both models' partitions and bones, #5442]; drawn by name only, the
/// reinforced armour had no left forearm in first person.
pub fn arm_only_shape(name: &str, parts: impl IntoIterator<Item = u16>) -> bool {
    if is_first_person_shape(name) {
        return false;
    }
    let mut any = false;
    for bp in parts {
        if !is_arm_body_part(bp) {
            return false;
        }
        any = true;
    }
    any
}

/// Whether body part `bp` is an arm itself (BP_LEFTARM … BP_RIGHTARM2, 3–6), not one of
/// the arms' torso sections (3000–6000), where outfits keep their shoulder pads.
pub fn is_arm_limb_part(bp: u16) -> bool {
    matches!(bp, 3..=6)
}

/// Whether a shape of a model that has `Arms…` shapes keeps a sleeve beside other pieces
/// under a name for something else: its name is no `Arms…` or forearm-sleeve name, not every
/// partition it draws is an arm's ([`arm_only_shape`] draws those whole), and one is an arm
/// itself ([`is_arm_limb_part`]). Of such a shape the first-person rig draws those arm
/// partitions alone, for each arm the model's first-person shapes leave without a sleeve
/// ([`sleeve_weighted`]). Leather Armor, Reinforced (`mark2leather.nif`) keeps its right
/// sleeve in `Armor:0` as partition 5 (skinned from the right upper arm to the wrist),
/// beside both shoulder pads (5000 and 3000) and a few torso vertices (0), while its
/// `Arms01:0` has only a wrist cuff of that arm; Leather Armor's `outfitm.nif` names the
/// same sleeve `Arms` and keeps the pads in `Upperbody` [observed: both models' partitions,
/// bones and extents, #5839]. Drawn by name, the reinforced armour's right sleeve was
/// missing from the arms and, with the body in first person on, stayed on the third-person
/// body in front of the eye with the pads.
///
/// Of the base game's and its DLC's upper-body models with `Arms…` shapes, 18 shapes have
/// such a partition. In 11 of them it doubles an arm a named shape already sleeves (the
/// radiation suit's and the Enclave scientist's `UpperBody`, the Vault suit's `Upperbody`,
/// Boone's, the Powder Gangers'), which is why an arm already sleeved takes nothing more;
/// the arms take the right sleeve of this armour and of the centurion armour, and both
/// sleeves of the four NCR civilian shirts (`NCR_Shirt:0`, beside an `Arms01:0` that is only
/// a collar) and of Dead Money's hologram outfit [observed 2026-12-10: `fnvtool actor
/// meshes`, `upper_body_limb_in_other_shapes`, and each partition's heaviest bones].
pub fn limb_in_other_shape(name: &str, parts: impl IntoIterator<Item = u16>) -> bool {
    if is_first_person_shape(name) {
        return false;
    }
    let (mut limb, mut other) = (false, false);
    for bp in parts {
        limb |= is_arm_limb_part(bp);
        other |= !is_arm_body_part(bp);
    }
    limb && other
}

/// Whether an arm partition of a shape the first-person rig draws by its name sleeves the
/// arm, rather than being a cuff at the wrist: some of its vertices hang most on the upper
/// arm or the forearm (`Bip01 R UpperArm`, `Bip01 RUpArmTwistBone`, `Bip01 R Forearm` and
/// the left ones), not all on the forearm's twist bone or the hand (`top_bones`: each
/// vertex's heaviest bone). `mark2leather.nif`'s `Arms01:0` partition 5 is all on `Bip01 R
/// ForeTwist` (29 vertices, x 39…45): a cuff [observed, #5839].
pub fn sleeve_weighted<'a>(top_bones: impl IntoIterator<Item = &'a str>) -> bool {
    top_bones.into_iter().any(|b| {
        let n = b.to_ascii_lowercase();
        ["upperarm", "uparmtwist", "forearm"].iter().any(|k| n.contains(k))
    })
}

/// Per partition of a shape of an upper-body part the arms rig draws arms of (`by_partition`:
/// the model has no `Arms…` shape, [`arms_by_partition`]; `parts`: the body part of each
/// partition and whether it is a cap), whether the third-person body hides it while the arms
/// rig's arms are up, or `None` when no partition of it is hidden by these rules (the
/// first-person shapes by name, [`shape_shows`], and the mixed `Arms…` shapes,
/// [`mixed_arms_shape`], go by their own rules). The body hides what overlaps the arms rig's
/// arms, whether or not that rig draws the piece itself:
///
/// - A model drawn by partition: every arm partition ([`is_arm_body_part`]) of a shape
///   [`partition_arm_shape`] accepts, the ones the arms rig draws (the NCR Trooper Fatigues'
///   sleeves, #2457). Before, the body kept their upper-arm sections (3000–6000) beside the
///   arms rig's.
/// - A sleeve by its partitions alone ([`arm_only_shape`], #5442): whole.
/// - A sleeve kept under another name beside other pieces ([`limb_in_other_shape`], #5839):
///   every arm partition itself ([`is_arm_limb_part`]), the shoulder pads (3000–6000) and the
///   torso left. The arms rig takes only the arms no named shape sleeves; the body hides the
///   others too, which double a named sleeve (the radiation suit's `UpperBody:0`, partition
///   5): kept, the body's forearm stood beside the arms rig's wherever its pose put it in the
///   view, as a two-handed weapon's hold does with the left arm (#5863) [hypothesis: the
///   report's forearm is such a doubled or unclaimed arm partition; not checked on the
///   reporter's model].
pub fn hidden_arm_partitions(name: &str, by_partition: bool, parts: &[(u16, bool)]) -> Option<Vec<bool>> {
    let drawn = || parts.iter().filter(|(_, cap)| !cap).map(|&(bp, _)| bp);
    let per = |arm: fn(u16) -> bool| -> Vec<bool> { parts.iter().map(|&(bp, cap)| !cap && arm(bp)).collect() };
    let hidden = if by_partition {
        partition_arm_shape(name, drawn()).then(|| per(is_arm_body_part))
    } else if arm_only_shape(name, drawn()) {
        Some(parts.iter().map(|&(_, cap)| !cap).collect())
    } else if limb_in_other_shape(name, drawn()) {
        Some(per(is_arm_limb_part))
    } else {
        None
    };
    hidden.filter(|h| h.iter().any(|&a| a))
}

/// Biped slots of headgear: Head, Hair, Headband, Hat, Eye Glasses, Nose Ring, Earrings,
/// Mask, Mouth Object [documented: xEdit biped flag names, bits 0, 1, 9–14, 16; engineering
/// choice: which ones are near enough the eye to block the view]. With the body in first
/// person the body's head and what it wears there are hidden (player-body.md §1.5).
pub const HEAD_SLOTS: u32 = 1 | 1 << 1 | 0x7E << 8 | 1 << 16;

/// Whether a worn piece covering biped slots `slots` is hidden by its shapes rather than
/// whole when the body's head is hidden: it covers the upper body as well as a head slot
/// ([`HEAD_SLOTS`]). The Radiation Suit and the Advanced Radiation Suit (Upper Body,
/// Headband, Hat, Eye Glasses, Mask) draw their hood in shapes of its own (body parts 1 and
/// 1000) beside the torso, legs and feet [observed: `fnvtool esm decode` and `fnvtool nif
/// decode` of `armor\enclavescientist\outfitm.nif`, #6525]; hidden whole, the body in first
/// person showed nothing of the suit but its separate gloves. Headgear alone is hidden whole.
pub fn head_by_shape(slots: u32) -> bool {
    slots & HEAD_SLOTS != 0 && slots & slot::UPPER_BODY != 0
}

/// Whether a skin partition of body part `bp` is the head's: BP_HEAD, BP_HEAD2, BP_BRAIN (1,
/// 2, 13) and their torso sections, the neck (1000, 2000, 13000) [documented: nif.xml
/// `BSDismemberBodyPartType` names, documentation only; docs/spec-notes/dismemberment.md
/// §2.5: `headhuman.nif`'s head 1 above the neck ring 1000].
pub fn is_head_body_part(bp: u16) -> bool {
    matches!(bp, 1 | 2 | 13 | 1000 | 2000 | 13000)
}

/// Whether a skeleton bone is the head's or the neck's (`Bip01 Head`, `Bip01 Neck`, `Bip01
/// Neck1`, the head's children) [hypothesis: from the bone names].
pub fn is_head_bone(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("head") || n.contains("neck")
}

/// Whether a shape whose partitions are all labelled other than the head is the head's all
/// the same: more than half its vertices weigh most on a head or neck bone ([`is_head_bone`];
/// `top_bones`: each vertex's heaviest bone), as [`arm_weighted`] reads a mislabelled arm
/// [hypothesis: a hood labelled as the torso, as Lonesome Road's Riot Gear labels its arms].
pub fn head_weighted<'a>(top_bones: impl IntoIterator<Item = &'a str>) -> bool {
    let (mut head, mut all) = (0usize, 0usize);
    for b in top_bones {
        all += 1;
        head += usize::from(is_head_bone(b));
    }
    all > 0 && head * 2 > all
}

/// Per partition of a shape of a piece hidden by its shapes ([`head_by_shape`]; `parts`: the
/// body part of each partition and whether it is a cap), whether it is the head's
/// ([`is_head_body_part`]; caps are not). `None` when no drawn partition says (an unskinned
/// shape, or caps alone): the caller hides it with the head, as the whole piece was before.
pub fn head_partitions(parts: &[(u16, bool)]) -> Option<Vec<bool>> {
    parts.iter().any(|&(_, cap)| !cap).then(|| parts.iter().map(|&(bp, cap)| !cap && is_head_body_part(bp)).collect())
}

/// Whether an upper-body model whose shapes are named `names` is drawn in first person
/// by its arm partitions rather than by its shapes' names: it has no `Arms…` shape.
pub fn arms_by_partition<'a>(mut names: impl Iterator<Item = &'a str>) -> bool {
    !names.any(is_arms_shape)
}

/// Whether a shape named `name` with partitions of body parts `parts` is drawn, with its
/// arm partitions only, in first person by a model drawn [`arms_by_partition`]: a shape
/// that has one and is no forearm sleeve (those go by their names).
pub fn partition_arm_shape(name: &str, parts: impl IntoIterator<Item = u16>) -> bool {
    crate::mesh::pipboy_sleeve(name).is_none() && parts.into_iter().any(is_arm_body_part)
}

/// How an upper-body model's first-person arms were found [design, #3227].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmsSource {
    /// Shapes named `Arms…` (beside the worn `PipBoyOn…` / `PipBoyOff…` sleeve).
    ByName,
    /// Arm dismemberment partitions (`is_arm_body_part`) of non-cap, non-sleeve shapes (#2457).
    ByPartition,
    /// Triangles of non-cap, non-sleeve skinned shapes weighted primarily to arm/hand bones (#3227).
    ByWeights,
    /// Neither `Arms…` shapes, arm partitions, nor arm-weighted skinned triangles were found.
    None,
}

impl ArmsSource {
    /// Short label for diagnostics and logs (`"by name"`, `"by partition"`, `"by weights"`, `"none"`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ByName => "by name",
            Self::ByPartition => "by partition",
            Self::ByWeights => "by weights",
            Self::None => "none",
        }
    }
}

/// Summary of one shape in an upper-body model for [`classify_upper_body_arms`].
#[derive(Debug, Clone, Copy)]
pub struct UpperBodyShape<'a> {
    pub name: Option<&'a str>,
    pub cap: bool,
    /// Non-cap dismemberment partition body parts on this shape (empty if unpartitioned).
    pub body_parts: &'a [u16],
    /// Whether this skinned shape has at least one triangle selected by [`partition_arm_triangles`].
    pub has_arm_weights: bool,
}

/// Sum `(arm_weight, total_weight)` over positive joint weights of one skinned vertex.
pub fn vertex_arm_weight(joints: [u16; 4], weights: [f32; 4], arm_bone: &[bool]) -> (f32, f32) {
    let mut arm = 0.0f32;
    let mut total = 0.0f32;
    for (j, w) in joints.into_iter().zip(weights) {
        if w > 0.0 {
            total += w;
            if arm_bone.get(j as usize).copied().unwrap_or(false) {
                arm += w;
            }
        }
    }
    (arm, total)
}

/// Whether triangle `tri` belongs to the arms by skin weights: its three vertices'
/// combined weight on arm/hand bones is positive and at least half their combined weight
/// [design, #3227]. Chest triangles touching one shoulder vertex stay on the torso; sleeve,
/// upper-arm, forearm, and hand triangles go to the arms.
pub fn triangle_is_arm(tri: [u32; 3], joints: &[[u16; 4]], weights: &[[f32; 4]], arm_bone: &[bool]) -> bool {
    let mut arm = 0.0f32;
    let mut total = 0.0f32;
    for idx in tri {
        let i = idx as usize;
        if let (Some(&j), Some(&w)) = (joints.get(i), weights.get(i)) {
            let (a, t) = vertex_arm_weight(j, w, arm_bone);
            arm += a;
            total += t;
        }
    }
    arm > 0.0 && arm * 2.0 >= total
}

/// Partition triangle-list `indices` of a skinned shape into `(arm_indices, body_indices)`
/// using [`is_arm_bone`] and [`triangle_is_arm`] [design, #3227]. Every complete triangle
/// lands in exactly one output list, so third-person rendering draws the union with no
/// gaps or overlap.
pub fn partition_arm_triangles(indices: &[u32], joints: &[[u16; 4]], weights: &[[f32; 4]], bone_names: &[&str]) -> (Vec<u32>, Vec<u32>) {
    let arm_bone: Vec<bool> = bone_names.iter().map(|n| is_arm_bone(n)).collect();
    if !arm_bone.iter().any(|&b| b) {
        return (Vec::new(), indices.to_vec());
    }
    let mut arm = Vec::new();
    let mut body = Vec::new();
    for &t in indices.as_chunks::<3>().0 {
        if triangle_is_arm(t, joints, weights, &arm_bone) {
            arm.extend_from_slice(&t);
        } else {
            body.extend_from_slice(&t);
        }
    }
    (arm, body)
}

/// Classify how an upper-body model's first-person arms are found [design, #3227]:
/// 1. `ByName`: at least one shape is named `Arms…`.
/// 2. `ByPartition`: no `Arms…` shape, and at least one non-cap, non-sleeve shape has an
///    arm dismemberment partition (`is_arm_body_part`, #2457).
/// 3. `ByWeights`: neither of the above, and at least one non-cap, non-sleeve skinned
///    shape has arm-weighted triangles (`partition_arm_triangles`, #3227).
/// 4. `None`: none of the above.
pub fn classify_upper_body_arms(shapes: &[UpperBodyShape<'_>]) -> ArmsSource {
    if shapes.iter().any(|s| s.name.is_some_and(is_arms_shape)) {
        return ArmsSource::ByName;
    }
    if shapes.iter().any(|s| {
        !s.cap
            && s.name.is_none_or(|n| crate::mesh::pipboy_sleeve(n).is_none())
            && s.body_parts.iter().copied().any(is_arm_body_part)
    }) {
        return ArmsSource::ByPartition;
    }
    if shapes.iter().any(|s| {
        !s.cap
            && s.name.is_none_or(|n| crate::mesh::pipboy_sleeve(n).is_none())
            && s.has_arm_weights
    }) {
        return ArmsSource::ByWeights;
    }
    ArmsSource::None
}

/// How part `p` appears in first person, if at all.
pub fn show(actors: &ActorForms, p: &Part) -> Option<Show> {
    match p.role.as_str() {
        "body:upper_body" => Some(Show::Arms),
        "body:left_hand" | "body:right_hand" => Some(Show::Whole),
        "armor" => {
            let slots = actors.armors.get(&p.form)?.slots;
            if slots & slot::UPPER_BODY != 0 {
                Some(Show::Arms)
            } else if slots & (slot::LEFT_HAND | slot::RIGHT_HAND | slot::PIPBOY) != 0 {
                Some(Show::Whole)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Whether the first-person rig draws the shape named `name` of a part that shows as
/// `show` (`None`: the part is not in first person at all). The third-person body hides
/// the same shapes while the arms rig is up in front of it (player-body.md §1.5). A mixed
/// worn-armour `Arms…` shape is split by partition instead ([`mixed_arms_shape`], #4977).
pub fn shape_shows(show: Option<Show>, name: Option<&str>) -> bool {
    match show {
        Some(Show::Whole) => true,
        Some(Show::Arms) => name.is_some_and(is_first_person_shape),
        None => false,
    }
}

/// Whether the first-person arms wear held weapon `w`'s own addons (WEAP BIPL,
/// [`Weapon::addons`]): it has some and no model for the first-person view
/// ([`Weapon::model_for`] with no mods on: no WNAM "1st Person Model", no MODL). An ARMA
/// has no first-person model of its own, only a male and a female biped model
/// [documented: GECK wiki ArmorAddon; `schemas/fnv/objects.json` ARMA], so its biped
/// model is the one worn, a `…1st.nif` beside it taking its place as for any hand part
/// ([`appearance`]; none of the fist weapons' addon models has one [documented: asset
/// inspection, archive listings]). In FalloutNV.esm and the add-ons 21 weapons have a
/// BIPL and no MODL, all hand-to-hand weapons whose only model besides the ground object
/// is a Right Hand addon (the Bladed Gauntlet's `ARMABladedGuantlet`, the brass and
/// spiked knuckles, the deathclaw, mantis and yao guai gauntlets, Old World Blues'
/// gloves, …) [documented: record decode]. With the weapon's addons left off, the
/// first-person view drew nothing of the Bladed Gauntlet (#3226, [observed: a player's
/// log]); the others have the same record shape [hypothesis: the same happened to
/// them]. [hypothesis: the original draws the addon on the first-person arms, as it does
/// on the third-person body.] A weapon with a model of its
/// own (the power fist's `PowerFistRigid.NIF`, the boxing gloves, the Shishkebab) keeps
/// the bare hand under that model in first person, as before [hypothesis], unless that
/// model is one of its own addons ([`model_is_own_addon`], [`wears_weapon_addons_of`]).
pub fn wears_weapon_addons(w: &Weapon) -> bool {
    !w.addons.is_empty() && w.model_for(true, 0).is_none()
}

/// Whether held weapon `w`'s first-person model ([`Weapon::model_for`], no mods) is the
/// biped model of one of its own addons (WEAP BIPL members, male or female model): the
/// boxing gloves' MODL `boxingglovelt.NIF` is their Left Hand addon `ARMABoxingGloves`'s
/// model, the right glove `ARMABoxingGlovesRT` the other [documented: record decode,
/// #5859]. Paths are compared without case, slashes or a leading `meshes\`.
pub fn model_is_own_addon(actors: &ActorForms, w: &Weapon) -> bool {
    w.model_for(true, 0).is_some_and(|m| is_own_addon_model(actors, w, m))
}

/// Whether `model`, a model held weapon `w` would draw in the hand (a view's
/// [`Weapon::model_for`] with its mods), is the biped model of one of its own addons, as
/// [`model_is_own_addon`]. The body (and the first-person arms) already wear that addon,
/// so the model is not drawn in the hand in either view, nor on an NPC: hung from the
/// `Weapon` node, the boxing gloves' left glove showed as a third glove about a metre
/// from the hands in third person (#6595, [observed: a player's report and log]).
pub fn is_own_addon_model(actors: &ActorForms, w: &Weapon, model: &str) -> bool {
    let norm = |s: &str| {
        let s = s.replace('/', "\\").to_ascii_lowercase();
        s.strip_prefix("meshes\\").map(str::to_owned).unwrap_or(s)
    };
    let model = norm(model);
    w.addons.iter().filter_map(|a| actors.armors.get(a)).flat_map(|a| a.worn.iter().flatten()).any(|p| norm(p) == model)
}

/// Whether the first-person arms wear held weapon `w`'s own addons: as
/// [`wears_weapon_addons`], and also when its first-person model is one of those addons
/// ([`model_is_own_addon`]). A player saw the boxing gloves on the third-person body
/// and not in first person, where the arms had bare hands and the left glove's model hung
/// from the right forearm (#5859, [observed: a player's report and log]); the original
/// shows the gloves in first person [observed: the same report]. The weapon model is then
/// not drawn in first person over the worn gloves (nvforever `player_body`).
pub fn wears_weapon_addons_of(actors: &ActorForms, w: &Weapon) -> bool {
    wears_weapon_addons(w) || (!w.addons.is_empty() && model_is_own_addon(actors, w))
}

/// The items the first-person rig is dressed in, of those `worn` (armour and the held
/// weapon, as given to the resolver): all but a weapon with addons the arms do not wear
/// ([`wears_weapon_addons`]). The resolver gives a kept weapon's addons their slots as on
/// the third-person body: the race's hand and a worn addon on the same slot (an outfit's
/// glove) give way to them, one hand model per hand.
pub fn first_person_worn(actors: &ActorForms, worn: &[FormId]) -> Vec<FormId> {
    worn.iter().copied().filter(|id| actors.weapons.get(id).is_none_or(|w| w.addons.is_empty() || wears_weapon_addons_of(actors, w))).collect()
}

/// The addons (members of an ARMO's or a WEAP's BIPL) of the items `worn` that
/// appearance `a` draws, in its parts' order, each once.
pub fn worn_addons(actors: &ActorForms, worn: &[FormId], a: &Appearance) -> Vec<FormId> {
    let lists = |w: &FormId| actors.armors.get(w).map(|x| &x.addons).or_else(|| actors.weapons.get(w).map(|x| &x.addons));
    let listed = |id: &FormId| worn.iter().any(|w| lists(w).is_some_and(|l| l.contains(id)));
    let mut out: Vec<FormId> = Vec::new();
    for p in a.parts.iter().filter(|p| p.role == "armor") {
        if listed(&p.form) && !out.contains(&p.form) {
            out.push(p.form);
        }
    }
    out
}

/// The appearance the first-person rig draws: the parts that show, hands swapped for
/// their `1st` variants where `exists` says the file is there, of FaceGen only the
/// texture coefficients (the skin tint of arms and hands, as in third person), the
/// first-person skeleton. Each kept part comes with how it shows.
pub fn appearance(actors: &ActorForms, a: &Appearance, exists: impl Fn(&str) -> bool) -> (Appearance, Vec<Show>) {
    let mut out = a.clone();
    out.skeleton = SKELETON.to_string();
    let tint_only = |f: &crate::records::FaceGen| crate::records::FaceGen { fgts: f.fgts.clone(), ..Default::default() };
    out.facegen = a.facegen.as_ref().map(tint_only);
    out.race_facegen = a.race_facegen.as_ref().map(tint_only);
    out.parts.clear();
    let mut shows = Vec::new();
    for p in &a.parts {
        let Some(s) = show(actors, p) else { continue };
        let mut p = p.clone();
        if s == Show::Whole {
            if let Some(v) = first_person_variant(&p.model).filter(|v| exists(v)) {
                p.model = v;
            }
        }
        out.parts.push(p);
        shows.push(s);
    }
    (out, shows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::Armor;
    use fnv_sim::FormId;

    fn part(role: &str, form: u32, model: &str) -> Part {
        Part { role: role.into(), form: FormId(form), model: model.into(), texture: None }
    }

    #[test]
    fn arms_shapes() {
        for n in ["Arms", "Arms02", "Arms2", "Arms01:0", "Arms\t", "arms:1"] {
            assert!(is_arms_shape(n), "{n:?}");
        }
        for n in ["UpperBody", "PipBoyOn", "MeatCapLimbs", "body:0", "RightGlove:0"] {
            assert!(!is_arms_shape(n), "{n:?}");
        }
        for n in ["Arms", "Arms\t", "PipBoyOn", "PipBoyOn:0", "PipBoy0n:0", "PipBoyOff", "PipBoyOff:0", "pipboyoffmm_ncr:0"] {
            assert!(is_first_person_shape(n), "{n:?}");
        }
        for n in ["UpperBody", "MeatCapLimbs", "PipBoyArm:0", "PipboyLightEffect:0"] {
            assert!(!is_first_person_shape(n), "{n:?}");
        }
    }

    /// The left forearm sleeve goes with the arms whether a Pip-Boy is worn or not: one
    /// of the two is drawn by the arms rig, and so hidden on the third-person body under
    /// it, never left behind in the air (#2173).
    #[test]
    fn the_forearm_sleeve_is_an_arm_shape_with_and_without_a_pipboy() {
        let sleeves = ["PipBoyOn", "PipBoyOff"];
        for wears in [true, false] {
            let drawn: Vec<&str> = sleeves.iter().copied().filter(|n| !crate::mesh::hidden_for_pipboy(n, wears)).collect();
            assert_eq!(drawn, [if wears { "PipBoyOn" } else { "PipBoyOff" }]);
            assert!(drawn.iter().all(|n| shape_shows(Some(Show::Arms), Some(n))), "wears {wears}");
        }
    }

    #[test]
    fn an_outfit_without_arms_shapes_draws_its_arm_partitions() {
        // armor	roupersrmornvncrtrooperplain.nif (#2457): no `Arms…` shape; the
        // sleeves are partitions 3/3000 and 5/5000 of shapes named for other things.
        let names = ["meathead:0", "body:0", "upperbody2:0", "pipboyoff:0", "hest:0", "objdefault01:0", "objdefault02:0", "pipboyon:0"];
        assert!(arms_by_partition(names.iter().copied()));
        assert!(!arms_by_partition(["UpperBody", "Arms", "PipBoyOn", "PipBoyOff"].into_iter()), "a jumpsuit goes by its names");
        assert!(partition_arm_shape("hest:0", [0, 5000, 3000, 3]));
        assert!(partition_arm_shape("objdefault01:0", [3000, 5000]));
        assert!(partition_arm_shape("objdefault02:0", [0, 5]));
        assert!(!partition_arm_shape("body:0", [0, 7000, 10000, 10, 7]), "legs and torso");
        assert!(!partition_arm_shape("upperbody2:0", [0]));
        assert!(!partition_arm_shape("meatcap1:0", [103]), "a section cap");
        assert!(!partition_arm_shape("meatcap2:0", [203]), "a torso cap");
        assert!(!partition_arm_shape("pipboyoff:0", [3]), "the forearm sleeves go by their names");
        assert!(!partition_arm_shape("pipboyon:0", [3]));
        assert!((3..=6).all(is_arm_body_part) && [3000, 4000, 5000, 6000].into_iter().all(is_arm_body_part));
        assert!(![0, 1, 2, 7, 10, 103, 203, 1000, 7000, 65535].into_iter().any(is_arm_body_part));
    }

    /// #6044: a torso-labelled partition weighted to the arms is an arm; one of torso or
    /// legs is not.
    #[test]
    fn a_body_partition_weighted_to_the_arms_is_an_arm() {
        for b in ["Bip01 R UpperArm", "Bip01 LUpArmTwistBone", "Bip01 R Forearm", "Bip01 L ForeTwist", "Bip01 R Hand", "Bip01 L Finger11"] {
            assert!(is_arm_bone(b), "{b}");
        }
        for b in ["Bip01 L Clavicle", "Bip01 Spine2", "Bip01 Pelvis", "Bip01 R Thigh", "Bip01 Head"] {
            assert!(!is_arm_bone(b), "{b}");
        }
        // The Riot Gear's `Arms2:0` partition 0 (its heaviest bones, counted).
        let riot: Vec<&str> = [
            ("Bip01 R ForeTwist", 66),
            ("Bip01 R Forearm", 66),
            ("Bip01 L UpperArm", 27),
            ("Bip01 L Forearm", 27),
            ("Bip01 R UpperArm", 27),
            ("Bip01 RUpArmTwistBone", 25),
            ("Bip01 Spine2", 24),
            ("Bip01 LUpArmTwistBone", 23),
            ("Bip01 R Clavicle", 12),
            ("Bip01 L Clavicle", 10),
        ]
        .iter()
        .flat_map(|&(b, n)| std::iter::repeat_n(b, n))
        .collect();
        assert!(arm_weighted(riot));
        // A torso (the Marked Men NCR's, 23 % on arm bones at most of the body ones).
        let torso: Vec<&str> = [("Bip01 Spine2", 54), ("Bip01 Pelvis", 44), ("Bip01 LUpArmTwistBone", 27), ("Bip01 L Calf", 29)].iter().flat_map(|&(b, n)| std::iter::repeat_n(b, n)).collect();
        assert!(!arm_weighted(torso));
        // Half is not more than half; nothing is no arm.
        assert!(!arm_weighted(["Bip01 R Hand", "Bip01 Spine2"]));
        assert!(!arm_weighted([]));
    }

    #[test]
    fn shapes_of_a_part() {
        assert!(shape_shows(Some(Show::Whole), None));
        assert!(shape_shows(Some(Show::Whole), Some("RightGlove:0")));
        assert!(shape_shows(Some(Show::Arms), Some("Arms:0")));
        assert!(mixed_arms_shape("Arms06", [3, 5000, 0, 7]));
        assert!(!mixed_arms_shape("Arms:0", [3, 5000]));
        assert!(!mixed_arms_shape("Arms:0", [0, 7]));
        assert!(!mixed_arms_shape("Arms:0", []));
        assert!(!mixed_arms_shape("UpperBody", [3, 0]));
        assert!(!mixed_arms_shape("PipBoyOn", [3, 0]));
        assert!(shape_shows(Some(Show::Arms), Some("PipBoyOn")));
        assert!(shape_shows(Some(Show::Arms), Some("PipBoyOff:0")));
        assert!(!shape_shows(Some(Show::Arms), Some("UpperBody")));
        assert!(!shape_shows(Some(Show::Arms), None));
        assert!(!shape_shows(None, Some("Arms:0")));
    }

    #[test]
    fn variants_and_parts() {
        assert_eq!(first_person_variant(r"meshes\characters\_male\lefthand.nif").as_deref(), Some(r"meshes\characters\_male\lefthand1st.nif"));
        assert_eq!(first_person_variant("x.dds"), None);
        let mut actors = ActorForms::default();
        let armor = |slots| Armor { edid: None, slots, worn: [None, None], dt: 0.0, dr_raw: 0, power_armor: false, ragdoll_template: None, addons: Vec::new() };
        actors.armors.insert(FormId(0x10), armor(slot::UPPER_BODY | slot::LEFT_HAND));
        actors.armors.insert(FormId(0x11), armor(slot::RIGHT_HAND));
        actors.armors.insert(FormId(0x12), armor(slot::HAT));
        actors.armors.insert(FormId(0x13), armor(slot::PIPBOY));
        let parts = [
            part("body:upper_body", 1, r"meshes\characters\_male\upperbody.nif"),
            part("body:right_hand", 1, r"meshes\characters\_male\righthand.nif"),
            part("head:head", 1, r"meshes\characters\head\headhuman.nif"),
            part("hair", 2, r"meshes\characters\hair\hairbase.nif"),
            part("armor", 0x10, r"meshes\armor\x\outfit.nif"),
            part("armor", 0x11, r"meshes\armor\x\glover.nif"),
            part("armor", 0x12, r"meshes\armor\x\hat.nif"),
            part("armor", 0x13, r"meshes\pipboy3000\pipboyarm.nif"),
        ];
        let shows: Vec<_> = parts.iter().map(|p| show(&actors, p)).collect();
        assert_eq!(shows, [Some(Show::Arms), Some(Show::Whole), None, None, Some(Show::Arms), Some(Show::Whole), None, Some(Show::Whole)]);
    }

    #[test]
    fn arm_bone_classification_matches_skeleton_arm_and_hand_branches() {
        for bone in [
            "Bip01 L UpperArm",
            "Bip01 R UpperArm",
            "Bip01 LUpArmTwistBone",
            "Bip01 RUpArmTwistBone",
            "Bip01 L Forearm",
            "Bip01 R Forearm",
            "Bip01 L ForeTwist",
            "Bip01 R ForeTwist",
            "Bip01 R ForeTwistDriver",
            "Bip01 L Hand",
            "Bip01 R Hand",
            "Bip01 L Hand01",
            "Bip01 R Hand04",
            "Bip01 L Thumb1",
            "Bip01 R Thumb12",
            "Bip01 L Finger1",
            "Bip01 R Finger42",
        ] {
            assert!(is_arm_bone(bone), "expected arm bone: {bone:?}");
        }
        for bone in [
            "Bip01 Spine",
            "Bip01 Spine1",
            "Bip01 Spine2",
            "Bip01 Pelvis",
            "Bip01 Neck",
            "Bip01 Head",
            "Bip01 L Clavicle",
            "Bip01 R Clavicle",
            "Bip01 LPauldron",
            "Bip01 RPauldron",
            "Bip01 L Thigh",
            "Bip01 R Calf",
            "Bip01 L Foot",
            "Bip01 R Toe0",
            "Weapon",
            "Scene Root",
        ] {
            assert!(!is_arm_bone(bone), "expected non-arm bone: {bone:?}");
        }
    }

    /// Regression test for #3227: a custom outfit model with one unnamed skinned shape and
    /// no dismemberment arm partitions selects its arm/hand-weighted triangles by weights
    /// and cleanly separates them from the torso triangles.
    #[test]
    fn unnamed_single_shape_without_arm_partitions_selects_arms_by_weights() {
        let bones = ["Bip01 Spine2", "Bip01 L Clavicle", "Bip01 L UpperArm", "Bip01 L Forearm", "Bip01 R Hand"];
        // Vertices:
        // 0, 1: pure torso (Spine2)
        // 2: shoulder seam (0.6 Clavicle, 0.4 L UpperArm)
        // 3: upper arm (1.0 L UpperArm)
        // 4, 5: forearm / hand (1.0 L Forearm, 1.0 R Hand)
        let joints = [
            [0, 0, 0, 0],
            [0, 0, 0, 0],
            [1, 2, 0, 0],
            [2, 0, 0, 0],
            [3, 0, 0, 0],
            [4, 0, 0, 0],
        ];
        let weights = [
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.6, 0.4, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ];
        // Four triangles:
        // [0, 1, 2]: chest touching shoulder (arm 0.4 / 3.0) -> torso
        // [0, 1, 3]: chest touching upper arm (arm 1.0 / 3.0) -> torso
        // [2, 3, 4]: shoulder-to-forearm sleeve (arm 2.4 / 3.0) -> arm
        // [3, 4, 5]: pure arm/hand (arm 3.0 / 3.0) -> arm
        let indices = [0, 1, 2, 0, 1, 3, 2, 3, 4, 3, 4, 5];
        let (arm, body) = partition_arm_triangles(&indices, &joints, &weights, &bones);
        assert_eq!(arm, [2, 3, 4, 3, 4, 5]);
        assert_eq!(body, [0, 1, 2, 0, 1, 3]);

        // Single unnamed skinned shape with no arm partitions -> ByWeights.
        let model = [UpperBodyShape { name: None, cap: false, body_parts: &[], has_arm_weights: !arm.is_empty() }];
        assert_eq!(classify_upper_body_arms(&model), ArmsSource::ByWeights);
        assert_eq!(ArmsSource::ByWeights.as_str(), "by weights");

        // Precedence check: ByName > ByPartition > ByWeights > None.
        let by_name = [
            UpperBodyShape { name: Some("Arms:0"), cap: false, body_parts: &[3], has_arm_weights: true },
            UpperBodyShape { name: Some("UpperBody"), cap: false, body_parts: &[0], has_arm_weights: false },
        ];
        assert_eq!(classify_upper_body_arms(&by_name), ArmsSource::ByName);
        let by_partition = [UpperBodyShape { name: Some("hest:0"), cap: false, body_parts: &[0, 3000], has_arm_weights: true }];
        assert_eq!(classify_upper_body_arms(&by_partition), ArmsSource::ByPartition);
        let torso_only = [UpperBodyShape { name: None, cap: false, body_parts: &[0], has_arm_weights: false }];
        assert_eq!(classify_upper_body_arms(&torso_only), ArmsSource::None);
    }

    #[test]
    fn a_sleeve_named_for_something_else_counts_by_its_arm_partitions() {
        // Leather Armor, Reinforced's left sleeve (#5442).
        assert!(arm_only_shape("body:0", [3000, 3]));
        // Its torso and the mixed armour shape do not.
        assert!(!arm_only_shape("upperbody:0", [0, 7, 10, 10000, 7000]));
        assert!(!arm_only_shape("Armor:0", [0, 5, 5000, 3000]));
        // Named sleeves go by their names; a shape with no partitions is no sleeve.
        assert!(!arm_only_shape("Arms02", [3, 3000]));
        assert!(!arm_only_shape("PipBoyOff:0", [3]));
        assert!(!arm_only_shape("body:0", []));
    }

    /// #5839: Leather Armor, Reinforced's right sleeve is partition 5 of `Armor:0`, beside
    /// the shoulder pads (5000, 3000) and torso (0); only the sleeve is the arms'.
    #[test]
    fn a_sleeve_inside_a_shape_of_pads_gives_its_arm_partitions() {
        assert!(limb_in_other_shape("Armor:0", [0, 5, 5000, 3000]));
        assert!(is_arm_limb_part(5) && !is_arm_limb_part(5000) && !is_arm_limb_part(3000) && !is_arm_limb_part(0));
        // The model's other shapes: the left sleeve goes whole, the torso and named arms
        // shapes by their own rules.
        assert!(!limb_in_other_shape("body:0", [3000, 3]), "all arm: drawn whole");
        assert!(!limb_in_other_shape("upperbody:0", [0, 7, 10, 10000, 7000]));
        assert!(!limb_in_other_shape("Arms01:0", [0, 5]), "a named arms shape splits as #4977");
        // Leather Armor's `Upperbody` holds only the pads (sections), no sleeve.
        assert!(!limb_in_other_shape("Upperbody", [0, 10000, 10, 5000, 7000, 7, 3000]));
        assert!(!limb_in_other_shape("PipBoyOff:0", [3, 0]));
        assert!(!limb_in_other_shape("Armor:0", []));
        // `Arms01:0`'s partition 5 is a cuff, so the right arm has no sleeve by name;
        // the radiation suit's `Arms:0` partition 5 is one.
        assert!(!sleeve_weighted(["Bip01 R ForeTwist"; 29]));
        assert!(sleeve_weighted(["Bip01 R ForeTwist", "Bip01 R Forearm", "Bip01 R UpperArm"]));
        assert!(sleeve_weighted(["Bip01 LUpArmTwistBone"]));
        assert!(!sleeve_weighted(["Bip01 L Hand", "Bip01 L Finger1"]));
        assert!(!sleeve_weighted([]));
    }

    fn drawn(parts: &[u16]) -> Vec<(u16, bool)> {
        parts.iter().map(|&bp| (bp, false)).collect()
    }

    /// #5863: the third-person body hides every arm partition the arms rig's arms overlap,
    /// whether or not that rig draws the piece itself.
    #[test]
    fn the_body_hides_every_arm_partition_beside_the_arms_rig() {
        // Leather Armor, Reinforced: the left sleeve `body:0` whole, the right sleeve of
        // `Armor:0` without its pads and torso.
        assert_eq!(hidden_arm_partitions("body:0", false, &drawn(&[3000, 3])), Some(vec![true, true]));
        assert_eq!(hidden_arm_partitions("Armor:0", false, &drawn(&[0, 5, 5000, 3000])), Some(vec![false, true, false, false]));
        // The radiation suit's `UpperBody:0` (0, 5) doubles the sleeve its `Arms:0` draws:
        // the arms rig takes nothing of it, the body hides the arm all the same.
        assert_eq!(hidden_arm_partitions("UpperBody:0", false, &drawn(&[0, 5])), Some(vec![false, true]));
        // A torso with only upper-arm sections (pads) and a shape with no arm: kept.
        assert_eq!(hidden_arm_partitions("Upperbody", false, &drawn(&[0, 10000, 10, 5000, 7000, 7, 3000])), None);
        assert_eq!(hidden_arm_partitions("Legs:0", false, &drawn(&[7, 10])), None);
        // Named shapes go by their own rules.
        assert_eq!(hidden_arm_partitions("Arms01:0", false, &drawn(&[0, 5])), None);
        assert_eq!(hidden_arm_partitions("PipBoyOff:0", false, &drawn(&[3, 0])), None);
        // A model with no `Arms…` shape (the NCR Trooper Fatigues, #2457): the upper-arm
        // sections the arms rig draws go too.
        assert_eq!(hidden_arm_partitions("hest:0", true, &drawn(&[0, 3000, 3, 7])), Some(vec![false, true, true, false]));
        assert_eq!(hidden_arm_partitions("hest:0", true, &drawn(&[0, 7])), None);
        assert_eq!(hidden_arm_partitions("PipBoyOn:0", true, &drawn(&[3])), None);
        // Caps are never hidden by these rules, nor counted.
        assert_eq!(hidden_arm_partitions("body:0", false, &[(3, false), (203, true)]), Some(vec![true, false]));
        assert_eq!(hidden_arm_partitions("body:0", false, &[(3, true)]), None);
        assert_eq!(hidden_arm_partitions("body:0", false, &[]), None);
    }

    /// #6525: a suit covering the upper body and head slots hides its hood alone.
    #[test]
    fn a_suit_with_a_hood_hides_the_hood_alone() {
        // A suit with a hood: Upper Body, Headband, Hat, Eye Glasses, Mask (bits 2, 9, 10, 11, 14).
        let suit = slot::UPPER_BODY | 1 << 9 | 1 << 10 | 1 << 11 | 1 << 14;
        assert!(head_by_shape(suit));
        // Headgear alone, a hat or a helmet, is hidden whole; an outfit without one, not at all.
        assert!(!head_by_shape(slot::HAT | slot::HAIR));
        assert!(!head_by_shape(slot::UPPER_BODY | slot::LEFT_HAND | slot::RIGHT_HAND));
        assert_eq!(HEAD_SLOTS & slot::UPPER_BODY, 0);
        // `outfitm.nif`: the hood shapes (1, 1000) go, the torso and legs stay.
        assert_eq!(head_partitions(&drawn(&[1])), Some(vec![true]));
        assert_eq!(head_partitions(&drawn(&[1000])), Some(vec![true]));
        assert_eq!(head_partitions(&drawn(&[0, 5, 7, 10, 3000, 5000, 7000, 10000])), Some(vec![false; 8]));
        // A shape of both is split; its caps are neither.
        assert_eq!(head_partitions(&[(0, false), (1, false), (201, true)]), Some(vec![false, true, false]));
        // Nothing said (unskinned, caps alone): the caller hides it with the head, as before.
        assert_eq!(head_partitions(&[]), None);
        assert_eq!(head_partitions(&[(201, true)]), None);
        assert!(is_head_body_part(2) && is_head_body_part(13) && is_head_body_part(2000) && is_head_body_part(13000));
        assert!(!is_head_body_part(0) && !is_head_body_part(3) && !is_head_body_part(3000) && !is_head_body_part(101));
        // A hood labelled as the torso: read by its bones.
        assert!(head_weighted(["Bip01 Head", "Bip01 Neck1", "Bip01 Spine2"]));
        assert!(!head_weighted(["Bip01 Spine2", "Bip01 Spine1", "Bip01 Head"]));
        assert!(!head_weighted(["Bip01 L Clavicle"]));
        assert!(!head_weighted([]));
    }
}
