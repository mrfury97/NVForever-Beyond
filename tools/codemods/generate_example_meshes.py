# Original procedural demonstration assets; GPL-3.0-or-later.
# Copyright (C) 2026 NVForever contributors. AI-assisted-by: Codex.
#
# Regenerate every checked-in example mesh (deterministic, stdlib only),
# from the repository root:
#   python tools/codemods/generate_example_meshes.py --output-root examples/codemods
# The automaton/cyberware sections below are the original procedural
# generators for those assets, committed here so the checked-in .glb
# files can be rebuilt byte-for-byte (see
# tools/codemods/tests/test_example_meshes.py).
import argparse
import json
import math
import struct
import zlib
from pathlib import Path


def png(color):
    def chunk(tag, data):
        return struct.pack('>I', len(data)) + tag + data + struct.pack('>I', zlib.crc32(tag + data) & 0xffffffff)
    pixels = bytes([0, *color, *color, 0, *color, *color])
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', 2, 2, 8, 6, 0, 0, 0)) + chunk(b'IDAT', zlib.compress(pixels, 9)) + chunk(b'IEND', b'')


def make(parts, color):
    positions = [(-.5,-.5,-.5),(.5,-.5,-.5),(.5,.5,-.5),(-.5,.5,-.5),(-.5,-.5,.5),(.5,-.5,.5),(.5,.5,.5),(-.5,.5,.5)]
    uv = [(0,0),(1,0),(1,1),(0,1),(0,0),(1,0),(1,1),(0,1)]
    indices = [0,2,1,0,3,2,4,5,6,4,6,7,0,1,5,0,5,4,1,2,6,1,6,5,2,3,7,2,7,6,3,0,4,3,4,7]
    binary = bytearray(); views=[]
    def add(data, target=None):
        while len(binary)%4: binary.append(0)
        offset=len(binary);binary.extend(data); view={'buffer':0,'byteOffset':offset,'byteLength':len(data)}
        if target is not None:view['target']=target
        views.append(view);return len(views)-1
    pos=add(b''.join(struct.pack('<3f',*p) for p in positions),34962)
    tex=add(b''.join(struct.pack('<2f',*p) for p in uv),34962)
    idx=add(struct.pack('<36H',*indices),34963)
    img=add(png(color))
    nodes=[{'name':'root','children':list(range(1,len(parts)+1))}]
    # Match nvf-play::space::to_bevy: game +Z becomes glTF +Y and
    # game +Y (north/forward) becomes glTF -Z. Extents only permute.
    for name, translation, scale in parts:
        x, y, z = translation
        sx, sy, sz = scale
        nodes.append({'name':name, 'mesh':0, 'translation':[x, z, -y], 'scale':[sx, sz, sy]})
    doc={'asset':{'version':'2.0','generator':'NVForever original primitive examples'},'scene':0,'scenes':[{'nodes':[0]}], 'nodes':nodes,
      'meshes':[{'primitives':[{'attributes':{'POSITION':0,'TEXCOORD_0':1},'indices':2,'material':0}]}],
      'materials':[{'pbrMetallicRoughness':{'baseColorTexture':{'index':0},'metallicFactor':0.0,'roughnessFactor':0.8}}],
      'textures':[{'source':0}], 'images':[{'bufferView':img,'mimeType':'image/png'}],
      'buffers':[{'byteLength':len(binary)}], 'bufferViews':views,
      'accessors':[{'bufferView':pos,'componentType':5126,'count':8,'type':'VEC3','min':[-.5,-.5,-.5],'max':[.5,.5,.5]},
                   {'bufferView':tex,'componentType':5126,'count':8,'type':'VEC2'},
                   {'bufferView':idx,'componentType':5123,'count':36,'type':'SCALAR'}]}
    j=json.dumps(doc,sort_keys=True,separators=(',',':'),ensure_ascii=True).encode('ascii')
    j+=b' '*((-len(j))%4);binary.extend(b'\0'*((-len(binary))%4))
    return struct.pack('<4sII',b'glTF',2,12+8+len(j)+8+len(binary))+struct.pack('<I4s',len(j),b'JSON')+j+struct.pack('<I4s',len(binary),b'BIN\0')+binary


# --- Automaton showcase rig (original procedural generator). ---
def _automaton_box(cx, cy, cz, sx, sy, sz, joint_idx):
    hx, hy, hz = sx * 0.5, sy * 0.5, sz * 0.5
    faces = [
        # +Z
        ([0, 0, 1], [(-hx, -hy, hz), (hx, -hy, hz), (hx, hy, hz), (-hx, hy, hz)]),
        # -Z
        ([0, 0, -1], [(hx, -hy, -hz), (-hx, -hy, -hz), (-hx, hy, -hz), (hx, hy, -hz)]),
        # +X
        ([1, 0, 0], [(hx, -hy, hz), (hx, -hy, -hz), (hx, hy, -hz), (hx, hy, hz)]),
        # -X
        ([-1, 0, 0], [(-hx, -hy, -hz), (-hx, -hy, hz), (-hx, hy, hz), (-hx, hy, -hz)]),
        # +Y
        ([0, 1, 0], [(-hx, hy, hz), (hx, hy, hz), (hx, hy, -hz), (-hx, hy, -hz)]),
        # -Y
        ([0, -1, 0], [(-hx, -hy, -hz), (hx, -hy, -hz), (hx, -hy, hz), (-hx, -hy, hz)]),
    ]
    positions, normals, joints, weights, indices = [], [], [], [], []
    for n, quad in faces:
        base = len(positions)
        for dx, dy, dz in quad:
            positions.append((cx + dx, cy + dy, cz + dz))
            normals.append(tuple(n))
            joints.append((joint_idx, 0, 0, 0))
            weights.append((1.0, 0.0, 0.0, 0.0))
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3])
    return positions, normals, joints, weights, indices

def _automaton_merge_parts(parts):
    pos, nrm, jnt, wgt, idx = [], [], [], [], []
    for p, n, j, w, i in parts:
        off = len(pos)
        pos.extend(p)
        nrm.extend(n)
        jnt.extend(j)
        wgt.extend(w)
        idx.extend([k + off for k in i])
    return pos, nrm, jnt, wgt, idx

def _automaton_quat_y(rad):
    h = rad * 0.5
    return (0.0, math.sin(h), 0.0, math.cos(h))

def _automaton_quat_z(rad):
    h = rad * 0.5
    return (0.0, 0.0, math.sin(h), math.cos(h))

def _automaton_quat_x(rad):
    h = rad * 0.5
    return (math.sin(h), 0.0, 0.0, math.cos(h))

def make_automaton():
    # Joint indices in skin.joints:
    # 0: Root      (node 1) bind world = (0.0, 0.75, 0.0)
    # 1: Torso     (node 2) bind world = (0.0, 1.30, 0.0)
    # 2: Head      (node 3) bind world = (0.0, 1.82, 0.0)
    # 3: ShoulderR (node 4) bind world = (0.42, 1.58, 0.0)
    # 4: ElbowR    (node 5) bind world = (0.87, 1.58, 0.0)
    # 5: HandR     (node 6) bind world = (1.32, 1.58, 0.0)
    # 6: LegL      (node 7) bind world = (-0.22, 0.40, 0.0)
    # 7: LegR      (node 8) bind world = (0.22, 0.40, 0.0)
    # 8: ArmL      (node 9) bind world = (-0.42, 1.58, 0.0)
    bind_world = [
        (0.0, 0.75, 0.0),
        (0.0, 1.30, 0.0),
        (0.0, 1.82, 0.0),
        (0.42, 1.58, 0.0),
        (0.87, 1.58, 0.0),
        (1.32, 1.58, 0.0),
        (-0.22, 0.40, 0.0),
        (0.22, 0.40, 0.0),
        (-0.42, 1.58, 0.0),
    ]

    # Primitive 0: Brushed steel/teal chassis (pelvis, torso, legs, left arm)
    body_geom = _automaton_merge_parts([
        _automaton_box(0.0, 0.75, 0.0, 0.56, 0.24, 0.34, 0),      # Root pelvis
        _automaton_box(0.0, 1.30, 0.0, 0.68, 0.76, 0.40, 1),      # Torso chest
        _automaton_box(-0.22, 0.38, 0.0, 0.20, 0.76, 0.22, 6),    # LegL
        _automaton_box(0.22, 0.38, 0.0, 0.20, 0.76, 0.22, 7),     # LegR
        _automaton_box(-0.48, 1.30, 0.0, 0.18, 0.66, 0.18, 8),    # ArmL
    ])

    # Primitive 1: Glowing cyan head & chest core
    visor_geom = _automaton_merge_parts([
        _automaton_box(0.0, 1.88, 0.0, 0.40, 0.34, 0.36, 2),      # Head housing
        _automaton_box(0.0, 1.36, 0.22, 0.24, 0.20, 0.06, 1),     # Chest core
    ])

    # Primitive 2: High-contrast gold/amber right IK arm (ShoulderR -> ElbowR -> HandR)
    ik_arm_geom = _automaton_merge_parts([
        _automaton_box(0.64, 1.58, 0.0, 0.44, 0.17, 0.17, 3),     # Upper arm (ShoulderR)
        _automaton_box(1.09, 1.58, 0.0, 0.44, 0.14, 0.14, 4),     # Forearm (ElbowR)
        _automaton_box(1.38, 1.58, 0.0, 0.18, 0.18, 0.18, 5),     # Hand claw (HandR)
    ])

    bin_buf = bytearray()
    buffer_views = []
    accessors = []

    def add_view(data_bytes):
        while len(bin_buf) % 4 != 0:
            bin_buf.append(0)
        off = len(bin_buf)
        bin_buf.extend(data_bytes)
        bv_idx = len(buffer_views)
        buffer_views.append({"buffer": 0, "byteOffset": off, "byteLength": len(data_bytes)})
        return bv_idx

    def add_accessor(bv_idx, comp_type, count, acc_type, min_v=None, max_v=None):
        acc = {
            "bufferView": bv_idx,
            "componentType": comp_type,
            "count": count,
            "type": acc_type,
        }
        if min_v is not None:
            acc["min"] = min_v
        if max_v is not None:
            acc["max"] = max_v
        idx = len(accessors)
        accessors.append(acc)
        return idx

    def pack_prim(geom, mat_idx):
        pos, nrm, jnt, wgt, indices = geom
        pos_b = b"".join(struct.pack("<3f", *v) for v in pos)
        nrm_b = b"".join(struct.pack("<3f", *v) for v in nrm)
        jnt_b = b"".join(struct.pack("<4B", *v) for v in jnt)
        wgt_b = b"".join(struct.pack("<4f", *v) for v in wgt)
        idx_b = b"".join(struct.pack("<H", i) for i in indices)

        min_p = [min(v[k] for v in pos) for k in range(3)]
        max_p = [max(v[k] for v in pos) for k in range(3)]

        a_pos = add_accessor(add_view(pos_b), 5126, len(pos), "VEC3", min_p, max_p)
        a_nrm = add_accessor(add_view(nrm_b), 5126, len(nrm), "VEC3")
        a_jnt = add_accessor(add_view(jnt_b), 5121, len(jnt), "VEC4")
        a_wgt = add_accessor(add_view(wgt_b), 5126, len(wgt), "VEC4")
        a_idx = add_accessor(add_view(idx_b), 5123, len(indices), "SCALAR")
        return {
            "attributes": {
                "POSITION": a_pos,
                "NORMAL": a_nrm,
                "JOINTS_0": a_jnt,
                "WEIGHTS_0": a_wgt,
            },
            "indices": a_idx,
            "material": mat_idx,
        }

    prims = [
        pack_prim(body_geom, 0),
        pack_prim(visor_geom, 1),
        pack_prim(ik_arm_geom, 2),
    ]

    # Inverse bind matrices (column-major 4x4 translation by -bind_world)
    ibm_bytes = bytearray()
    for bx, by, bz in bind_world:
        cols = [
            1.0, 0.0, 0.0, 0.0,
            0.0, 1.0, 0.0, 0.0,
            0.0, 0.0, 1.0, 0.0,
            -bx, -by, -bz, 1.0,
        ]
        ibm_bytes.extend(struct.pack("<16f", *cols))
    a_ibm = add_accessor(add_view(bytes(ibm_bytes)), 5126, len(bind_world), "MAT4")

    # Animation 0: "idle_sway" (2.0s loop)
    t_idle = [0.0, 0.5, 1.0, 1.5, 2.0]
    a_t_idle = add_accessor(add_view(struct.pack(f"<{len(t_idle)}f", *t_idle)), 5126, len(t_idle), "SCALAR", [0.0], [2.0])
    root_bob = [(0.0, 0.75, 0.0), (0.0, 0.80, 0.0), (0.0, 0.75, 0.0), (0.0, 0.72, 0.0), (0.0, 0.75, 0.0)]
    a_root_bob = add_accessor(add_view(b"".join(struct.pack("<3f", *v) for v in root_bob)), 5126, len(root_bob), "VEC3")
    torso_twist = [_automaton_quat_y(0.0), _automaton_quat_y(0.14), _automaton_quat_y(0.0), _automaton_quat_y(-0.14), _automaton_quat_y(0.0)]
    a_torso_twist = add_accessor(add_view(b"".join(struct.pack("<4f", *q) for q in torso_twist)), 5126, len(torso_twist), "VEC4")
    head_scan = [_automaton_quat_y(0.0), _automaton_quat_y(-0.25), _automaton_quat_y(0.0), _automaton_quat_y(0.25), _automaton_quat_y(0.0)]
    a_head_scan = add_accessor(add_view(b"".join(struct.pack("<4f", *q) for q in head_scan)), 5126, len(head_scan), "VEC4")

    # Animation 1: "arm_wave" (1.6s loop)
    t_wave = [0.0, 0.4, 0.8, 1.2, 1.6]
    a_t_wave = add_accessor(add_view(struct.pack(f"<{len(t_wave)}f", *t_wave)), 5126, len(t_wave), "SCALAR", [0.0], [1.6])
    arml_wave = [_automaton_quat_z(-0.2), _automaton_quat_z(-1.1), _automaton_quat_z(-0.6), _automaton_quat_z(-1.1), _automaton_quat_z(-0.2)]
    a_arml_wave = add_accessor(add_view(b"".join(struct.pack("<4f", *q) for q in arml_wave)), 5126, len(arml_wave), "VEC4")
    torso_lean = [_automaton_quat_x(0.0), _automaton_quat_x(0.06), _automaton_quat_x(0.0), _automaton_quat_x(-0.06), _automaton_quat_x(0.0)]
    a_torso_lean = add_accessor(add_view(b"".join(struct.pack("<4f", *q) for q in torso_lean)), 5126, len(torso_lean), "VEC4")

    while len(bin_buf) % 4 != 0:
        bin_buf.append(0)

    gltf = {
        "asset": {"version": "2.0", "generator": "NVForever Automaton Generator"},
        "scene": 0,
        "scenes": [{"nodes": [0, 1]}],
        "nodes": [
            {"name": "AutomatonMesh", "mesh": 0, "skin": 0},
            {"name": "Root", "translation": [0.0, 0.75, 0.0], "children": [2, 7, 8]},
            {"name": "Torso", "translation": [0.0, 0.55, 0.0], "children": [3, 4, 9]},
            {"name": "Head", "translation": [0.0, 0.52, 0.0]},
            {"name": "ShoulderR", "translation": [0.42, 0.28, 0.0], "children": [5]},
            {"name": "ElbowR", "translation": [0.45, 0.0, 0.0], "children": [6]},
            {"name": "HandR", "translation": [0.45, 0.0, 0.0]},
            {"name": "LegL", "translation": [-0.22, -0.35, 0.0]},
            {"name": "LegR", "translation": [0.22, -0.35, 0.0]},
            {"name": "ArmL", "translation": [-0.42, 0.28, 0.0]},
        ],
        "skins": [
            {
                "name": "AutomatonSkin",
                "inverseBindMatrices": a_ibm,
                "skeleton": 1,
                "joints": [1, 2, 3, 4, 5, 6, 7, 8, 9],
            }
        ],
        "meshes": [{"name": "Automaton", "primitives": prims}],
        "materials": [
            {
                "name": "SteelTeal",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [0.22, 0.48, 0.58, 1.0],
                    "metallicFactor": 0.75,
                    "roughnessFactor": 0.35,
                },
            },
            {
                "name": "CyanVisor",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [0.15, 0.92, 1.0, 1.0],
                    "metallicFactor": 0.2,
                    "roughnessFactor": 0.2,
                },
                "emissiveFactor": [0.18, 0.85, 1.0],
            },
            {
                "name": "AmberIkArm",
                "pbrMetallicRoughness": {
                    "baseColorFactor": [1.0, 0.62, 0.12, 1.0],
                    "metallicFactor": 0.65,
                    "roughnessFactor": 0.3,
                },
                "emissiveFactor": [0.45, 0.22, 0.02],
            },
        ],
        "animations": [
            {
                "name": "idle_sway",
                "samplers": [
                    {"input": a_t_idle, "interpolation": "LINEAR", "output": a_root_bob},
                    {"input": a_t_idle, "interpolation": "LINEAR", "output": a_torso_twist},
                    {"input": a_t_idle, "interpolation": "LINEAR", "output": a_head_scan},
                ],
                "channels": [
                    {"sampler": 0, "target": {"node": 1, "path": "translation"}},
                    {"sampler": 1, "target": {"node": 2, "path": "rotation"}},
                    {"sampler": 2, "target": {"node": 3, "path": "rotation"}},
                ],
            },
            {
                "name": "arm_wave",
                "samplers": [
                    {"input": a_t_wave, "interpolation": "LINEAR", "output": a_arml_wave},
                    {"input": a_t_wave, "interpolation": "LINEAR", "output": a_torso_lean},
                ],
                "channels": [
                    {"sampler": 0, "target": {"node": 9, "path": "rotation"}},
                    {"sampler": 1, "target": {"node": 2, "path": "rotation"}},
                ],
            },
        ],
        "accessors": accessors,
        "bufferViews": buffer_views,
        "buffers": [{"byteLength": len(bin_buf)}],
    }

    jb_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(jb_bytes) % 4 != 0:
        jb_bytes += b" "

    total_len = 12 + 8 + len(jb_bytes) + 8 + len(bin_buf)
    glb = bytearray()
    glb.extend(struct.pack("<3I", 0x46546C67, 2, total_len))
    glb.extend(struct.pack("<2I", len(jb_bytes), 0x4E4F534A))
    glb.extend(jb_bytes)
    glb.extend(struct.pack("<2I", len(bin_buf), 0x004E4942))
    glb.extend(bin_buf)
    return bytes(glb)

# --- Cyberware core showcase mesh (original procedural generator). ---
def make_cyberware():


    def _cyberware_box(cx, cy, cz, sx, sy, sz):
        hx, hy, hz = sx*0.5, sy*0.5, sz*0.5
        faces = [
            ((0,0,1),  [(-hx,-hy,hz),(hx,-hy,hz),(hx,hy,hz),(-hx,hy,hz)]),
            ((0,0,-1), [(hx,-hy,-hz),(-hx,-hy,-hz),(-hx,hy,-hz),(hx,hy,-hz)]),
            ((1,0,0),  [(hx,-hy,hz),(hx,-hy,-hz),(hx,hy,-hz),(hx,hy,hz)]),
            ((-1,0,0), [(-hx,-hy,-hz),(-hx,-hy,hz),(-hx,hy,hz),(-hx,hy,-hz)]),
            ((0,1,0),  [(-hx,hy,hz),(hx,hy,hz),(hx,hy,-hz),(-hx,hy,-hz)]),
            ((0,-1,0), [(-hx,-hy,-hz),(hx,-hy,-hz),(hx,-hy,hz),(-hx,-hy,hz)]),
        ]
        pos, nrm, idx = [], [], []
        for n, verts in faces:
            base = len(pos)
            for vx, vy, vz in verts:
                pos.append((cx+vx, cy+vy, cz+vz))
                nrm.append(n)
            idx.extend([base, base+1, base+2, base, base+2, base+3])
        return pos, nrm, idx

    def _cyberware_octa_prism(cx, cy, cz, r_bot, r_top, h, segs=12):
        pos, nrm, idx = [], [], []
        y0, y1 = cy - h*0.5, cy + h*0.5
        for i in range(segs):
            a0 = 2*math.pi*i/segs
            a1 = 2*math.pi*(i+1)/segs
            am = 0.5*(a0+a1)
            nx, nz = math.cos(am), math.sin(am)
            base = len(pos)
            verts = [
                (cx + r_bot*math.cos(a0), y0, cz + r_bot*math.sin(a0)),
                (cx + r_bot*math.cos(a1), y0, cz + r_bot*math.sin(a1)),
                (cx + r_top*math.cos(a1), y1, cz + r_top*math.sin(a1)),
                (cx + r_top*math.cos(a0), y1, cz + r_top*math.sin(a0)),
            ]
            for v in verts:
                pos.append(v); nrm.append((nx, 0.0, nz))
            idx.extend([base, base+1, base+2, base, base+2, base+3])
        # Top & bottom caps
        for cap_y, cap_r, ny, rev in [(y1, r_top, 1.0, False), (y0, r_bot, -1.0, True)]:
            c_idx = len(pos)
            pos.append((cx, cap_y, cz)); nrm.append((0.0, ny, 0.0))
            ring_start = len(pos)
            for i in range(segs):
                a = 2*math.pi*i/segs
                pos.append((cx + cap_r*math.cos(a), cap_y, cz + cap_r*math.sin(a)))
                nrm.append((0.0, ny, 0.0))
            for i in range(segs):
                j = (i+1)%segs
                if rev:
                    idx.extend([c_idx, ring_start+i, ring_start+j])
                else:
                    idx.extend([c_idx, ring_start+j, ring_start+i])
        return pos, nrm, idx

    def _cyberware_sphere(cx, cy, cz, r, rings=10, segs=16):
        pos, nrm, idx = [], [], []
        for iy in range(rings+1):
            v = iy / rings
            phi = math.pi * v
            for ix in range(segs+1):
                u = ix / segs
                theta = 2*math.pi * u
                nx = math.sin(phi)*math.cos(theta)
                ny = math.cos(phi)
                nz = math.sin(phi)*math.sin(theta)
                pos.append((cx+r*nx, cy+r*ny, cz+r*nz))
                nrm.append((nx, ny, nz))
        stride = segs + 1
        for iy in range(rings):
            for ix in range(segs):
                a = iy*stride + ix
                b = a + 1
                c = a + stride
                d = c + 1
                idx.extend([a, c, b, b, c, d])
        return pos, nrm, idx

    def _cyberware_merge(parts):
        pos, nrm, idx = [], [], []
        for p, n, i in parts:
            base = len(pos)
            pos.extend(p); nrm.extend(n)
            idx.extend([x+base for x in i])
        return pos, nrm, idx

    # Material 0: Brushed Titanium Chassis
    titanium = _cyberware_merge([
        _cyberware_octa_prism(0, -0.78, 0, 0.72, 0.62, 0.16, 12),   # Pedestal base
        _cyberware_octa_prism(0, -0.58, 0, 0.48, 0.56, 0.28, 8),    # Lower torso mount
        _cyberware_box(0, -0.18, 0, 0.92, 0.52, 0.46),              # Armored chest
        _cyberware_box(-0.56, -0.12, 0, 0.26, 0.36, 0.42),          # Left pauldron
        _cyberware_box( 0.56, -0.12, 0, 0.26, 0.36, 0.42),          # Right pauldron
        _cyberware_octa_prism(0, 0.22, 0, 0.22, 0.20, 0.26, 10),    # Neck column
        _cyberware_box(0, 0.56, 0, 0.44, 0.46, 0.48),               # Cybernetic head
        _cyberware_box(0, 0.82, -0.04, 0.14, 0.14, 0.36),           # Crest fin
    ])

    # Material 1: Glowing Cyan Neuro-Core & Visor
    cyan_glow = _cyberware_merge([
        _cyberware_sphere(0, -0.12, 0.22, 0.16, 10, 16),            # Chest neuro core orb
        _cyberware_box(0, 0.58, 0.24, 0.38, 0.10, 0.06),            # Optical visor strip
        _cyberware_octa_prism(0, -0.70, 0, 0.66, 0.66, 0.04, 16),   # Base cyan light ring
    ])

    # Material 2: Amber Gold Trim & Accent Rings
    amber_gold = _cyberware_merge([
        _cyberware_octa_prism(0, -0.12, 0.22, 0.22, 0.22, 0.06, 12), # Core housing bezel
        _cyberware_box(-0.56, 0.08, 0.0, 0.28, 0.05, 0.44),          # Left shoulder amber trim
        _cyberware_box( 0.56, 0.08, 0.0, 0.28, 0.05, 0.44),          # Right shoulder amber trim
        _cyberware_box(-0.24, 0.56, 0.0, 0.06, 0.16, 0.16),          # Left ear sensor
        _cyberware_box( 0.24, 0.56, 0.0, 0.06, 0.16, 0.16),          # Right ear sensor
    ])

    bin_buf = bytearray()
    buffer_views = []
    accessors = []
    primitives = []

    def _cyberware_add_chunk(data, target=None):
        while len(bin_buf) % 4 != 0:
            bin_buf.append(0)
        offset = len(bin_buf)
        bin_buf.extend(data)
        bv = {"buffer": 0, "byteOffset": offset, "byteLength": len(data)}
        if target is not None:
            bv["target"] = target
        idx = len(buffer_views)
        buffer_views.append(bv)
        return idx

    for mat_idx, (pos, nrm, idx) in enumerate([titanium, cyan_glow, amber_gold]):
        p_bytes = b"".join(struct.pack("<fff", *v) for v in pos)
        n_bytes = b"".join(struct.pack("<fff", *v) for v in nrm)
        i_bytes = b"".join(struct.pack("<H", x) for x in idx)
        p_bv = _cyberware_add_chunk(p_bytes, 34962)
        n_bv = _cyberware_add_chunk(n_bytes, 34962)
        i_bv = _cyberware_add_chunk(i_bytes, 34963)
        pmin = [min(v[k] for v in pos) for k in range(3)]
        pmax = [max(v[k] for v in pos) for k in range(3)]
        p_acc = len(accessors)
        accessors.append({"bufferView": p_bv, "componentType": 5126, "count": len(pos), "type": "VEC3", "min": pmin, "max": pmax})
        n_acc = len(accessors)
        accessors.append({"bufferView": n_bv, "componentType": 5126, "count": len(nrm), "type": "VEC3"})
        i_acc = len(accessors)
        accessors.append({"bufferView": i_bv, "componentType": 5123, "count": len(idx), "type": "SCALAR"})
        primitives.append({"attributes": {"POSITION": p_acc, "NORMAL": n_acc}, "indices": i_acc, "material": mat_idx})

    gltf = {
        "asset": {"version": "2.0", "generator": "NVForever Cyberware Core"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [{"name": "CyberwareCore", "mesh": 0}],
        "meshes": [{"name": "CyberwareCoreMesh", "primitives": primitives}],
        "materials": [
            {"name": "TitaniumChassis", "pbrMetallicRoughness": {"baseColorFactor": [0.36, 0.42, 0.50, 1.0], "metallicFactor": 0.78, "roughnessFactor": 0.28}},
            {"name": "CyanNeuroCore", "pbrMetallicRoughness": {"baseColorFactor": [0.18, 0.90, 1.0, 1.0], "metallicFactor": 0.2, "roughnessFactor": 0.2}, "emissiveFactor": [0.15, 0.85, 1.0]},
            {"name": "AmberTrim", "pbrMetallicRoughness": {"baseColorFactor": [0.96, 0.68, 0.20, 1.0], "metallicFactor": 0.85, "roughnessFactor": 0.25}, "emissiveFactor": [0.45, 0.26, 0.04]},
        ],
        "buffers": [{"byteLength": len(bin_buf)}],
        "bufferViews": buffer_views,
        "accessors": accessors,
    }

    jb_bytes = json.dumps(gltf, separators=(",", ":")).encode("utf-8")
    while len(jb_bytes) % 4 != 0:
        jb_bytes += b" "
    while len(bin_buf) % 4 != 0:
        bin_buf.append(0)

    total_len = 12 + 8 + len(jb_bytes) + 8 + len(bin_buf)
    glb = bytearray()
    glb.extend(struct.pack("<3I", 0x46546C67, 2, total_len))
    glb.extend(struct.pack("<2I", len(jb_bytes), 0x4E4F534A))
    glb.extend(jb_bytes)
    glb.extend(struct.pack("<2I", len(bin_buf), 0x004E4942))
    glb.extend(bin_buf)
    return bytes(glb)

def main():
    parser=argparse.ArgumentParser();parser.add_argument('--output-root',type=Path,required=True);args=parser.parse_args()
    assets={
      'bounty-camp/assets/bounty_kiosk.glb':([('pedestal',[0,0,32],[24,24,64]),('screen',[0,0,72],[32,8,20])],(45,120,130,255)),
      'wasteland-companion/assets/camp_beacon.glb':([('base',[0,0,8],[28,28,16]),('beacon',[0,0,40],[12,12,64])],(230,170,50,255)),
      'wasteland-buggy/assets/mojave_buggy.glb':([('chassis',[0,0,28],[120,64,24]),('wheel_fl',[-40,38,12],[24,12,24]),('wheel_fr',[40,38,12],[24,12,24]),('wheel_rl',[-40,-38,12],[24,12,24]),('wheel_rr',[40,-38,12],[24,12,24]),('steering_wheel',[0,15,46],[18,4,18])],(170,80,35,255))}
    for relative,(parts,color) in assets.items():
        path=args.output_root/relative;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(make(parts,color))
    special = {
      'automaton-rig-showcase/assets/automaton.glb': make_automaton(),
      'cyberware-loadout-ui/assets/cyberware_core.glb': make_cyberware(),
    }
    for relative, data in special.items():
        path=args.output_root/relative;path.parent.mkdir(parents=True,exist_ok=True);path.write_bytes(data)
if __name__=='__main__':main()
