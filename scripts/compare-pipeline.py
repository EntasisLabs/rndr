"""Compare release fold_probe binaries. See docs/rndr-fold.md."""

import argparse
import json
import math
import os
from pathlib import Path
from statistics import median
import subprocess
from tempfile import TemporaryDirectory


def run(exe, test, **env):
    clean = dict(os.environ)
    for name in ("FOLD_ACTORS", "FOLD_TRACE"):
        clean.pop(name, None)
    result = subprocess.check_output(
        [exe, "--ignored", "--exact", test, "--nocapture"],
        env={**clean, **env}, text=True,
    )
    if "1 passed" not in result:
        raise SystemExit(f"Missing test {test} in {exe}")
    return result


def compare(exes):
    expected = {"step_ns": 60, "pick_ns": 24}
    for case in ("still", "partial", "moving", "walk"):
        for phase in ("pipeline", "submit", "total"):
            expected[f"{case}_{phase}_us"] = 32
    with TemporaryDirectory() as temp:
        folders = [Path(temp) / str(i) for i in range(2)]
        for exe, folder in zip(exes, folders):
            run(exe, "fold_actors", FOLD_ACTORS=folder)
        for case in ("still", "partial", "moving", "walk"):
            for frame in range(40 if case == "walk" else 9):
                name = f"{case}-{frame}.rgba"
                a, b = [(folder / name).read_bytes() for folder in folders]
                if len(a) != 1280 * 720 * 4 or a != b:
                    raise SystemExit(f"Frame mismatch in {name}")
        print("67 identical RGBA frames", flush=True)
        samples = [{key: [] for key in expected} for _ in exes]
        reference = None
        for step, i in enumerate((0, 1, 1, 0, 1, 0, 0, 1)):
            path = Path(temp) / f"{step}.bin"
            report = run(exes[i], "fold_pipeline", FOLD_TRACE=path)
            trace = path.read_bytes()
            if reference is None:
                reference = trace
            if not trace or trace != reference:
                raise SystemExit(f"Simulation or pick mismatch at run {step}")
            report += run(exes[i], "fold_actors")
            seen = set()
            for line in report.splitlines():
                key, _, raw = line.partition(" ")
                if key in expected:
                    values = json.loads(raw)
                    if key in seen or len(values) != expected[key]:
                        raise SystemExit(f"Bad sample count for {key}")
                    samples[i][key].extend(values)
                    seen.add(key)
            if seen != set(expected):
                raise SystemExit("Incomplete timing report")
            print(f"{step + 1}/8 {exes[i].name} matched {len(trace)} trace bytes", flush=True)
    print("metric               n    base_ms   new_ms    ratio    base_p95    new_p95")
    for key in expected:
        scale = 1e6 if key.endswith("_ns") else 1e3
        a, b = [sorted(t / scale for t in x[key]) for x in samples]
        p = math.ceil(len(a) * 0.95) - 1
        print(f"{key:20} {len(a):3} {median(a):9.4f} {median(b):8.4f}"
              f" {median(a)/median(b):7.3f}x {a[p]:10.4f} {b[p]:10.4f}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    args = parser.parse_args()
    if args.baseline.samefile(args.candidate):
        raise SystemExit("Pass two distinct executables")
    compare([args.baseline.resolve(), args.candidate.resolve()])
