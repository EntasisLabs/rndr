#!/usr/bin/env python3
"""Packs the CC0 data of MakeHuman into `people.bin`.

    python3 -I pack.py path/to/makehuman/makehuman/data

What is read are data files only: the base mesh, its shapes, the skeleton and its weights.
They are from https://github.com/makehumancommunity/makehuman at commit
a8bc2d54ff0ac92e78ff71431b1023eda42bf482 and were released as CC0 (see `LICENSE.md`).

Everyone is an adult, so shapes for children aren't taken. Neither is anything that only
matters without clothes on.
"""
import json
import struct
import sys
import zlib
from pathlib import Path

# A shape moves a point by whole steps of this, in the units of the file (10 cm).
STEP = 0.004

# The bones of a game character, and which ones of the file each of them stands for. A
# bone starts where the first of those does. The names are those of Mixamo.
BONES = [
    ("Hips", None, "spine05", ["root", "pelvis.L", "pelvis.R", "spine05"]),
    ("Spine", "Hips", "spine04", ["spine04"]),
    ("Spine1", "Spine", "spine03", ["spine03"]),
    ("Spine2", "Spine1", "spine02", ["spine02", "spine01", "breast.L", "breast.R"]),
    ("Neck", "Spine2", "neck01", ["neck01", "neck02", "neck03"]),
    ("Head", "Neck", "head", ["head"]),
    ("Jaw", "Head", "jaw", ["jaw"]),
]
for side, s in [("Left", "L"), ("Right", "R")]:
    BONES += [
        (f"{side}Eye", "Head", f"eye.{s}", [f"eye.{s}"]),
        (f"{side}Shoulder", "Spine2", f"clavicle.{s}", [f"clavicle.{s}", f"shoulder01.{s}"]),
        (f"{side}Arm", f"{side}Shoulder", f"upperarm01.{s}", [f"upperarm01.{s}", f"upperarm02.{s}"]),
        (f"{side}ForeArm", f"{side}Arm", f"lowerarm01.{s}", [f"lowerarm01.{s}", f"lowerarm02.{s}"]),
        (f"{side}Hand", f"{side}ForeArm", f"wrist.{s}", [f"wrist.{s}"] + [f"metacarpal{n}.{s}" for n in range(1, 5)]),
        (f"{side}UpLeg", "Hips", f"upperleg01.{s}", [f"upperleg01.{s}", f"upperleg02.{s}"]),
        (f"{side}Leg", f"{side}UpLeg", f"lowerleg01.{s}", [f"lowerleg01.{s}", f"lowerleg02.{s}"]),
        (f"{side}Foot", f"{side}Leg", f"foot.{s}", [f"foot.{s}"]),
        (f"{side}ToeBase", f"{side}Foot", f"toe2-1.{s}",
         [f"toe{a}-{b}.{s}" for a in range(1, 6) for b in range(1, 4)]),
    ]
    for at, finger in enumerate(["Thumb", "Index", "Middle", "Ring", "Pinky"], 1):
        for part in range(1, 4):
            up = f"{side}Hand" if part == 1 else f"{side}Hand{finger}{part - 1}"
            BONES.append((f"{side}Hand{finger}{part}", up, f"finger{at}-{part}.{s}", [f"finger{at}-{part}.{s}"]))
# What goes along with one of the bones above.
JAWED = ["special04", "oris0", "tongue"]

# Sliders: a group, what it is called, and the files for less and for more.
BOTH = ["l-", "r-"]


def two(kind, name, less="decr", more="incr"):
    return [[f"{kind}/{s}{name}-{less}" for s in BOTH], [f"{kind}/{s}{name}-{more}" for s in BOTH]]


def one(name, less="decr", more="incr"):
    return [[f"{name}-{less}"], [f"{name}-{more}"]]


SLIDERS = [
    ("Body", "Shoulders", *one("measure/measure-shoulder-dist")),
    ("Body", "Chest", *one("measure/measure-bust-circ")),
    ("Body", "Waist", *one("measure/measure-waist-circ")),
    ("Body", "Hips", *one("measure/measure-hips-circ")),
    ("Body", "V shape", *one("torso/torso-vshape")),
    ("Body", "Belly", *one("stomach/stomach-tone")[::-1]),
    ("Body", "Neck size", *one("measure/measure-neck-circ")),
    ("Body", "Neck length", *one("neck/neck-scale-vert")),
    ("Body", "Arm size", *two("armslegs", "upperarm-muscle")),
    ("Body", "Forearm size", *two("armslegs", "lowerarm-muscle")),
    ("Body", "Hand size", *two("armslegs", "hand-scale")),
    ("Body", "Thigh size", *one("measure/measure-thigh-circ")),
    ("Body", "Calf size", *one("measure/measure-calf-circ")),
    ("Body", "Leg length", *one("armslegs/upperlegs-height")),
    ("Body", "Shin length", *one("armslegs/lowerlegs-height")),
    ("Body", "Foot size", *two("armslegs", "foot-scale")),
    ("Head", "Head width", *one("head/head-scale-horiz")),
    ("Head", "Head height", *one("head/head-scale-vert")),
    ("Head", "Head depth", *one("head/head-scale-depth")),
    ("Head", "Face fullness", *one("head/head-fat")),
    ("Head", "Oval", [], ["head/head-oval"]),
    ("Head", "Round", [], ["head/head-round"]),
    ("Head", "Square", [], ["head/head-square"]),
    ("Head", "Heart", [], ["head/head-invertedtriangular"]),
    ("Head", "Forehead", *one("forehead/forehead-scale-vert")),
    ("Head", "Cheekbones", *two("cheek", "cheek-bones")),
    ("Head", "Cheeks", *two("cheek", "cheek-volume")),
    ("Head", "Jaw width", *one("chin/chin-width")),
    ("Head", "Jaw angle", *one("chin/chin-bones")),
    ("Head", "Jaw drop", *one("chin/chin-jaw-drop")),
    ("Head", "Chin height", *one("chin/chin-height")),
    ("Head", "Chin forward", *one("chin/chin-prominent")),
    ("Head", "Chin cleft", *one("chin/chin-cleft")),
    ("Eyes", "Eye size", *two("eyes", "eye-scale")),
    ("Eyes", "Eye spacing", *two("eyes", "eye-trans", "in", "out")),
    ("Eyes", "Eye height", *two("eyes", "eye-trans", "down", "up")),
    ("Eyes", "Eye open", *two("eyes", "eye-height2")),
    ("Eyes", "Inner corner", *two("eyes", "eye-corner1", "down", "up")),
    ("Eyes", "Outer corner", *two("eyes", "eye-corner2", "down", "up")),
    ("Eyes", "Eyelid fold", *two("eyes", "eye-epicanthus", "out", "in")),
    ("Eyes", "Brow angle", *one("eyebrows/eyebrows-angle", "down", "up")),
    ("Eyes", "Brow height", *one("eyebrows/eyebrows-trans", "down", "up")),
    ("Eyes", "Brow depth", *one("eyebrows/eyebrows-trans", "backward", "forward")),
    ("Nose", "Nose size", *one("nose/nose-volume")),
    ("Nose", "Nose length", *one("nose/nose-scale-vert")),
    ("Nose", "Nose width", *one("nose/nose-scale-horiz")),
    ("Nose", "Nose forward", *one("nose/nose-scale-depth")),
    ("Nose", "Bridge width", *one("nose/nose-width1")),
    ("Nose", "Nose bump", *one("nose/nose-hump")),
    ("Nose", "Nose curve", *one("nose/nose-curve", "concave", "convex")),
    ("Nose", "Nose tip", *one("nose/nose-point", "down", "up")),
    ("Nose", "Tip width", *one("nose/nose-point-width")),
    ("Nose", "Nostrils", *one("nose/nose-nostrils-width")),
    ("Mouth", "Mouth width", *one("mouth/mouth-scale-horiz")),
    ("Mouth", "Mouth height", *one("mouth/mouth-trans", "down", "up")),
    ("Mouth", "Mouth forward", *one("mouth/mouth-trans", "backward", "forward")),
    ("Mouth", "Upper lip", *one("mouth/mouth-upperlip-volume")),
    ("Mouth", "Lower lip", *one("mouth/mouth-lowerlip-volume")),
    ("Mouth", "Mouth corners", *one("mouth/mouth-angles", "down", "up")),
    ("Ears", "Ear size", *two("ears", "ear-scale")),
    ("Ears", "Ears out", *two("ears", "ear-wing")),
    ("Ears", "Ear lobes", *two("ears", "ear-lobe")),
    ("Ears", "Pointed ears", [], [f"ears/{s}ear-shape-pointed" for s in BOTH]),
]

# What a face can do: shapes that stay in the character.
FACES = [
    ("Blink", ["eye-left-closure", "eye-right-closure"]),
    ("Blink left", ["eye-left-closure"]),
    ("Blink right", ["eye-right-closure"]),
    ("Squint", ["eye-left-slit", "eye-right-slit"]),
    ("Eyes wide", ["eye-left-opened-up", "eye-right-opened-up"]),
    ("Brows up", ["eyebrows-left-up", "eyebrows-right-up"]),
    ("Brows down", ["eyebrows-left-down", "eyebrows-right-down"]),
    ("Worried", ["eyebrows-left-inner-up", "eyebrows-right-inner-up"]),
    ("Smile", ["mouth-corner-puller"]),
    ("Frown", ["mouth-depression"]),
    ("Mouth open", ["mouth-open"]),
    ("Pucker", ["mouth-pursing"]),
    ("Grit teeth", ["mouth-retraction"]),
    ("Sneer", ["nose-left-elevation", "nose-right-elevation"]),
]

MESHES = {
    "body": "body",
    "helper-tights": "tights",
    "helper-skirt": "skirt",
    "helper-hair": "hair",
    "helper-l-eye": "eyes",
    "helper-r-eye": "eyes",
    "helper-l-eyelashes-1": "lashes",
    "helper-l-eyelashes-2": "lashes",
    "helper-r-eyelashes-1": "lashes",
    "helper-r-eyelashes-2": "lashes",
    "helper-upper-teeth": "teeth",
    "helper-lower-teeth": "teeth",
    "helper-tongue": "tongue",
}


def macros():
    """The shapes that make up someone's build. Height and proportions hardly depend on how
    strong or heavy someone is, so there is one of each."""
    for sex in ["female", "male"]:
        for age in ["young", "old"]:
            for muscle in ["min", "average", "max"]:
                for weight in ["min", "average", "max"]:
                    name = f"{sex}-{age}-{muscle}muscle-{weight}weight"
                    yield name, f"macrodetails/universal-{name}"
            usual = f"{sex}-{age}-averagemuscle-averageweight"
            for tall in ["min", "max"]:
                yield f"{sex}-{age}-{tall}height", f"macrodetails/height/{usual}-{tall}height"
            for kind in ["ideal", "uncommon"]:
                yield f"{sex}-{age}-{kind}", f"macrodetails/proportions/{usual}-{kind}proportions"
            for face in ["african", "asian", "caucasian"]:
                yield f"{face}-{sex}-{age}", f"macrodetails/{face}-{sex}-{age}"


def varint(n):
    out = bytearray()
    while n > 127:
        out.append(n & 127 | 128)
        n >>= 7
    out.append(n)
    return bytes(out)


def zigzag(n):
    return n * 2 if n >= 0 else -n * 2 - 1


def main():
    data = Path(sys.argv[1])
    points, uvs, groups = [], [], {}
    group = None
    for line in (data / "3dobjs/base.obj").read_text().splitlines():
        kind, *rest = line.split() or [""]
        if kind == "v":
            points.append(tuple(map(float, rest)))
        elif kind == "vt":
            uvs.append(tuple(map(float, rest[:2])))
        elif kind == "g":
            group = MESHES.get(rest[0])
        elif kind == "f" and group:
            corners = [tuple(int(n) - 1 for n in part.split("/")[:2]) for part in rest]
            corners += corners[-1:] * (4 - len(corners))
            groups.setdefault(group, []).append(corners)

    skeleton = json.loads((data / "rigs/default.mhskel").read_text())
    weights = json.loads((data / "rigs/default_weights.mhw").read_text())["weights"]
    at = {name: i for i, (name, *_) in enumerate(BONES)}
    owner = {bone: i for i, (_, _, _, bones) in enumerate(BONES) for bone in bones}

    def owned(bone):
        """Which of ours moves what a bone of the file does."""
        while bone not in owner:
            if any(bone.startswith(start) for start in JAWED):
                return at["Jaw"]
            bone = skeleton["bones"][bone]["parent"]
        return owner[bone]

    shares = [{} for _ in points]
    for bone, all_of in weights.items():
        mine = owned(bone)
        for point, share in all_of:
            shares[point][mine] = shares[point].get(mine, 0.0) + share

    def shape(files, start=""):
        sum_of = {}
        for file in files:
            for line in (data / "targets" / f"{start}{file}.target").read_text().splitlines():
                if line and not line.startswith("#"):
                    point, *by = line.split()
                    before = sum_of.get(int(point), (0.0, 0.0, 0.0))
                    sum_of[int(point)] = tuple(a + float(b) for a, b in zip(before, by))
        steps = {p: tuple(round(c / STEP) for c in by) for p, by in sum_of.items()}
        return sorted((p, by) for p, by in steps.items() if any(by))

    shapes = [(name, shape([file])) for name, file in macros()]
    sliders = []
    for group, name, less, more in SLIDERS:
        ends = []
        for files in [less, more]:
            ends.append(len(shapes) if files else None)
            if files:
                shapes.append((name, shape(files)))
        sliders.append({"group": group, "name": name, "less": ends[0], "more": ends[1]})
    faces = []
    for name, files in FACES:
        faces.append({"name": name, "shape": len(shapes)})
        shapes.append((name, shape(files, "expression/units/caucasian/")))

    head = {
        "step": STEP,
        "points": len(points),
        "uvs": len(uvs),
        "meshes": [{"name": name, "faces": len(faces_of)} for name, faces_of in groups.items()],
        "bones": [
            {
                "name": name,
                "parent": None if up is None else at[up],
                "at": skeleton["joints"][skeleton["bones"][of]["head"]],
            }
            for name, up, of, _ in BONES
        ],
        "shapes": [{"name": name, "moved": len(moved)} for name, moved in shapes],
        "sliders": sliders,
        "faces": faces,
    }
    out = bytearray()
    for axis in range(3):
        for point in points:
            out += struct.pack("<f", point[axis])
    for axis in range(2):
        for uv in uvs:
            out += struct.pack("<f", uv[axis])
    for faces_of in groups.values():
        for part in range(2):
            before = 0
            for corners in faces_of:
                for corner in corners:
                    out += varint(zigzag(corner[part] - before))
                    before = corner[part]
    for of in shares:
        most = sorted(of.items(), key=lambda s: -s[1])[:4]
        total = sum(share for _, share in most) or 1.0
        most = [(bone, round(share / total * 255)) for bone, share in most]
        most = [(bone, share) for bone, share in most if share]
        out.append(len(most))
        for bone, share in most:
            out += bytes([bone, share])
    for _, moved in shapes:
        before = -1
        for point, _ in moved:
            out += varint(point - before - 1)
            before = point
        for axis in range(3):
            last = 0
            for _, by in moved:
                out += varint(zigzag(by[axis] - last))
                last = by[axis]
    text = json.dumps(head, separators=(",", ":")).encode()
    raw = struct.pack("<I", len(text)) + text + bytes(out)
    packed = struct.pack("<I", len(raw)) + zlib.compress(raw, 9)
    Path(__file__).with_name("people.bin").write_bytes(packed)
    print(len(raw), "->", len(packed), "bytes,", len(shapes), "shapes")


main()
