# RNDR Fold

Fold is part of `rndr_motion`. Existing viewport clients get the new submission
path automatically. The new public entry point is `Scene3d::pick_many` for
callers that already have a group of rays, such as an editor brush stroke.

```rust
let samples = [[0.50, 0.50], [0.51, 0.50], [0.52, 0.51]];
let hits = scene.pick_many(&samples, width as f32 / height as f32);
for (point, hit) in samples.into_iter().zip(hits) {
    if let Some(hit) = hit {
        println!("{point:?} hit cube {} at {:?}", hit.cube, hit.uv);
    }
}
```

## Where to extend it

| Work | Owner | What a change must preserve |
| --- | --- | --- |
| View selection | [rndr_fold.rs](../crates/rndr_motion/src/rndr_fold.rs) | Rebuild visibility each frame. Test the camera and each sun cascade separately. A local lamp can see a caster outside all those views. |
| Local lights | [lights.wgsl](../crates/rndr_motion/src/lights.wgsl), [lamps.rs](../crates/rndr_motion/src/lamps.rs) | Read active items directly from binding 10. Keep the lamp planner in charge of map invalidation and caster selection. |
| Procedural shapes | [viewport.rs](../crates/rndr_motion/src/viewport.rs), [sphere.rs](../crates/rndr_motion/src/viewport/sphere.rs) | Batch adjacent opaque bare parts with identical vertex ranges and pass membership. Keep paint bindings, custom forms, transparent order, seams, poles and wireframe corner IDs. |
| Imported geometry | [skin/fold.rs](../crates/rndr_motion/src/skin/fold.rs) | Index only when it saves bytes, retaining source vertex identity. Preserve corner order across morphs, materials and shadow passes. |
| Actor buffers | [skin.rs](../crates/rndr_motion/src/skin.rs) | Compare pose and material bytes before reuse. Share expressions by model, layout and exact weight bits. Reordering or replacing an actor must work without stable slot identity. |
| Placement | [document.rs](../crates/rndr_motion/src/document.rs) | Resolve short chains locally. Use the tree solver when a joint is planted or a chain exceeds eight ancestors. Whole-document placement falls back if dependencies are out of order. |
| Navigation | [nav.rs](../crates/rndr_motion/src/nav.rs) | Build sparse row offsets lazily for ordered grids. Preserve polygon order, height ties and tolerances. Irregular or overlapping geometry keeps the linear scan. |
| Picking | [scene.rs](../crates/rndr_motion/src/scene.rs), [model.rs](../crates/rndr_motion/src/model.rs) | Match repeated scalar picks, including misses and ties. Share deformation only inside one call. Use bounds from the current pose. |

The renderer groups eligible rigid geometry into contiguous blocks of 512
triangles. It merges adjacent surviving ranges in source order. Pieces with
fewer than 64 triangles, morphs or unsupported weights keep full draws. Local
lamp passes draw the full selected model. A camera mask cannot reject it.
For procedural instances, a bit per dirty lamp layer prevents merging two
shapes that cast into different maps.

Wireframe changes rebuild imported geometry and clear expression caches.
This can cost a frame on a large model. Retained pose bytes, block bounds,
indices and active expression buffers trade memory for work. A cast with all
unique expressions still pays for every deformation.

## Reproduce the comparison

The first commit in this series adds only probes and comparison scripts to
`64029ea9`. It uses scalar picking. The next commit changes only local-light
access and its regression tests. Use either as a control. When comparing later
changes, build both revisions with the same probe, toolchain, features and GPU.
Keep unrelated workloads idle. The following Bash commands use the probe-only
commit and the current checkout.

```bash
set -euo pipefail
out=$(mktemp -d)
mkdir "$out/base"
git archive 68e436ae87cb7bcfa1f13791e4b97c86e291a77a | tar -xf - -C "$out/base"
export CARGO_TARGET_DIR="$PWD/target"
export WGPU_BACKEND=vulkan  # Linux test machine
build_probe() {
  cargo test --release --locked -p rndr_motion --test fold_probe \
    --no-run --message-format=json > "$out/$1.json"
  exe=$(python3 -c 'import json,sys
print(next(x["executable"] for x in map(json.loads,sys.stdin)
           if x.get("executable") and x["target"]["name"]=="fold_probe"))' < "$out/$1.json")
  cp "$exe" "$out/$1"
}
(cd "$out/base" && build_probe reference)
build_probe candidate
python3 scripts/compare-fold.py "$out/reference" "$out/candidate" --stress
python3 scripts/compare-fold.py "$out/reference" "$out/candidate" --sweep
python3 scripts/compare-fold.py "$out/reference" "$out/candidate"
python3 scripts/compare-pipeline.py "$out/reference" "$out/candidate"
```

The ordinary viewport comparison accepts `--check-only` to skip timings.
Run the release probes explicitly. Normal test runs ignore all four.
The viewport scripts check raw RGBA for 55 mode transitions, 30 moving-camera
frames and 66 lighting, material and clipping cases. The pipeline comparison
checks 67 more frames, plus a trace of 7,680 agent states and 6,144 picks per
run. A mismatch stops the comparison. The character fixtures come from the
repository tests. No external game assets are needed.

## Measurement scope

Linux x86-64, Ryzen 5 7640HS, Radeon 760M, RADV Vulkan, 1280 × 720, release
builds. The two executables run in ABBA BAAB order. The viewport probe times
30 frames after eight warmups with synchronous pixel readback. Actor runs time
32 frames after eight warmups, through submission and GPU completion, with
readback in a separate run. These are elapsed times on an offscreen exporter.
Native presentation, input latency, Metal and other drivers need separate runs.

The walk fixture moves 64 characters and 64 proxies on a flat 64 × 64
navigation grid. Its 100 buildings are scenery. Picking is a separate editor
workload with 400 blocks and 64 characters. Timings for different workloads
cannot be multiplied. The original shader passes a 2,576-byte light uniform
by value and copies the array locally. That path is unusually costly on this
driver, even in scenes with zero active lights. Use the light-only control
before attributing improvements to other changes.

### Results on the test machine

The reference uses the engine at `64029ea9`. Both builds use the shadow-capable
lamp planner. All 218 RGBA pairs matched byte for byte. The eight simulation
and picking traces matched as well. Numbers below are milliseconds. The
last column pairs the reference and Fold p95 values.

| Workload | Samples per build | Reference median | Fold median | p95, reference / Fold |
| --- | ---: | ---: | ---: | ---: |
| One actor, readback | 120 | 6.734 | 2.196 | 7.731 / 2.392 |
| Crowd, readback | 120 | 48.296 | 5.868 | 52.189 / 6.888 |
| Blocks, readback | 120 | 151.894 | 5.072 | 159.831 / 5.541 |
| Mixed, readback | 120 | 41.568 | 3.704 | 45.359 / 4.637 |
| Spheres, readback | 120 | 170.629 | 4.522 | 177.437 / 5.204 |
| Static roots, tick to completion | 128 | 70.143 | 5.722 | 74.014 / 7.010 |
| Quarter moving, tick to completion | 128 | 70.639 | 5.240 | 74.274 / 5.861 |
| All moving, tick to completion | 128 | 69.856 | 5.250 | 73.583 / 5.973 |
| Walk, tick to completion | 128 | 109.031 | 5.552 | 115.384 / 6.316 |
| 128-agent simulation step | 240 | 2.841 | 0.057 | 2.978 / 0.074 |
| 256 rays, scalar vs batch | 96 | 245.885 | 3.793 | 255.108 / 3.873 |

The large ratios belong to these fixtures on this driver. For instance, the
walk case measures the whole update through GPU completion. The submit call
alone took 2.853 ms on the reference and 1.295 ms on Fold. The remaining
difference includes simulation, synchronization and outstanding GPU work.
Use per-pass GPU timestamps to attribute it further. Neither measurement
establishes a speedup for a shipping game.

### How much remains after the lighting fix?

A second ABBA BAAB run compared the light-only commit `dd75101b` with Fold.
All 55 mode and transition captures matched. Each row covers 120 timed
readbacks per build. Use the two medians in the same row when comparing
changes. The Fold timings vary slightly between runs.

| Scene | Direct light reads only, ms | Fold, ms | Ratio |
| --- | ---: | ---: | ---: |
| Single | 2.378 | 2.088 | 1.14× |
| Crowd | 7.147 | 4.926 | 1.45× |
| Blocks | 13.422 | 4.576 | 2.93× |
| Mixed | 7.621 | 3.673 | 2.07× |
| Spheres | 5.841 | 4.555 | 1.28× |

The direct read accounts for most of the reduction on this machine. For
follow-up work, keep that fix in both arms and measure against the current
Fold path. Recheck casters that enter or leave a lamp map, a wireframe
round trip and a model swap before comparing timings.
