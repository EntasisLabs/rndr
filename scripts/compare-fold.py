"""Compare two release builds of the same RNDR probe. See docs/rndr-fold.md."""

import argparse
import json
import math
import os
from pathlib import Path
from statistics import median
import subprocess
from tempfile import TemporaryDirectory

SCENES = ("single", "crowd", "blocks", "mixed", "spheres")
STRESS = ("point", "three", "full", "edge", "outside", "mapped")


def run(binary, width, frames, capture=None, *, stress=False, sweep=False):
    env = dict(os.environ, FOLD_WIDTH=str(width), FOLD_FRAMES=str(frames))
    env.pop("FOLD_CAPTURE", None)
    env.pop("FOLD_SWEEP", None)
    if sweep:
        env["FOLD_SWEEP"] = "1"
    if capture:
        env["FOLD_CAPTURE"] = str(capture)
    output = subprocess.check_output(
        [binary, "--ignored", "--exact", "fold_stress" if stress else "fold_probe", "--nocapture"],
        text=True, env=env,
    )
    timings = {}
    adapter = None
    for line in output.splitlines():
        if line.startswith("adapter="):
            adapter = line
        if line.startswith("fold "):
            _, scene, _, values = line.split(maxsplit=3)
            timings[scene] = json.loads(values)
    expected = () if sweep else STRESS if stress else SCENES
    if not adapter or set(timings) != set(expected) or any(
        len(times) != frames for times in timings.values()
    ):
        raise SystemExit(f"Incomplete probe in {binary}\n{output}")
    return adapter, timings


def verify(a, b, width, count=55):
    files = sorted(p.name for p in a.glob("*.rgba"))
    if len(files) != count or files != sorted(p.name for p in b.glob("*.rgba")):
        raise SystemExit("Incomplete capture set")
    size = width * (width * 9 // 16) * 4
    for name in files:
        reference = (a / name).read_bytes()
        if len(reference) != size or reference != (b / name).read_bytes():
            raise SystemExit(f"Pixel mismatch in {name}")
    print(f"{len(files)} identical RGBA frames ({len(files) * size:,} bytes)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--width", type=int, default=1280)
    parser.add_argument("--check-only", action="store_true", help="compare captures without timing")
    controls = parser.add_mutually_exclusive_group()
    controls.add_argument("--stress", action="store_true", help="check local lights and frustum edges only")
    controls.add_argument("--sweep", action="store_true", help="check the 30 timed mixed frames only")
    args = parser.parse_args()
    if not 128 <= args.width <= 3840:
        parser.error("width must be in 128..3840")
    binaries = [args.baseline.resolve(), args.candidate.resolve()]
    if binaries[0].samefile(binaries[1]):
        parser.error("pass two distinct executables")

    with TemporaryDirectory() as root:
        dirs = [Path(root) / name for name in ("reference", "candidate")]
        adapters = [
            run(exe, args.width, 0, d, stress=args.stress, sweep=args.sweep)[0]
            for exe, d in zip(binaries, dirs)
        ]
        if adapters[0] != adapters[1]:
            raise SystemExit(f"Different devices or sizes: {adapters}")
        print(adapters[0])
        verify(*dirs, args.width, 30 if args.sweep else len(STRESS if args.stress else SCENES) * 11)
    if args.check_only or args.stress or args.sweep:
        return

    samples = [{name: [] for name in SCENES} for _ in binaries]
    for i in [0, 1, 1, 0, 1, 0, 0, 1]:
        adapter, times = run(binaries[i], args.width, 30)
        if adapter != adapters[0]:
            raise SystemExit(f"Device changed to {adapter}")
        for name, values in times.items():
            samples[i][name].extend(values)
        print(binaries[i].name, "median us", *(median(times[k]) for k in SCENES), flush=True)

    print("scene      base_ms fold_ms speedup base_p95_ms fold_p95_ms")
    for name in SCENES:
        a, b = [sorted(value / 1000 for value in group[name]) for group in samples]
        p = math.ceil(0.95 * len(a)) - 1
        print(f"{name:<10} {median(a):7.3f} {median(b):7.3f} {median(a)/median(b):6.3f}x"
              f" {a[p]:10.3f} {b[p]:10.3f}")


if __name__ == "__main__":
    main()
