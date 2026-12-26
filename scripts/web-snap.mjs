#!/usr/bin/env node
// Capture examples/web in headless Chromium: serve the page, load it, wait,
// and write PNG screenshots of the canvas. A sequence mode takes a frame
// series for animations.
//
//   node scripts/web-snap.mjs                          # hello app, WebGPU
//   node scripts/web-snap.mjs --demo fx --wait 2500    # effects showcase
//   node scripts/web-snap.mjs --demo fx --backend webgl --out shots/gl.png
//   node scripts/web-snap.mjs --demo fx --sequence 12 --interval 150 --out shots/fx
//   node scripts/web-snap.mjs --build --demo fx        # build pkg/ first
//
// Options:
//   --build            run scripts/web-build.sh first (with --backend webgl,
//                      WEBGL=1 scripts/web-build.sh)
//   --demo NAME        hello (default) or fx; passed as ?demo=NAME
//   --backend NAME     webgpu (default) or webgl. webgpu launches Chromium
//                      with WebGPU on SwiftShader's Vulkan, so it runs on a
//                      machine without a GPU. webgl launches it with WebGPU
//                      off, so the page falls back to the pkg/webgl/ build
//                      and draws with WebGL2 (ANGLE on SwiftShader).
//   --wait MS          wait after the canvas has its context (default 1500)
//   --frames N         then wait N more animation frames (default 2)
//   --sequence N       write N frames, NAME-000.png ... (default 0: one PNG)
//   --interval MS      time between sequence frames (default 100)
//   --out PATH         PNG path, or the name prefix in sequence mode
//                      (default local-captures/web-<demo>-<backend>)
//   --full             capture the whole page instead of the canvas
//   --scale N          device scale factor (default 1)
//   --port N           HTTP port (default: any free port)
//   --url URL          capture this URL instead of serving examples/web
//
// Sequence frames are spaced in wall-clock time. A software-rendered
// screenshot can take longer than --interval, and then frames land late:
// the times each frame was taken are in the JSON as `times` (ms after the
// first).
//
// It prints one JSON line: the backend the page reported, the build it
// loaded, console errors and the files written. It exits non-zero when the
// page fails to start.

import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { createServer } from "node:http";
import { mkdirSync, readFileSync, statSync } from "node:fs";
import { dirname, extname, join, normalize, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const require = createRequire(import.meta.url);
const { chromium } = require("playwright");

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const site = join(root, "examples", "web");

function parse(argv) {
  const opts = {
    build: false,
    demo: "hello",
    backend: "webgpu",
    wait: 1500,
    frames: 2,
    sequence: 0,
    interval: 100,
    out: null,
    full: false,
    scale: 1,
    port: 0,
    url: null,
  };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const value = () => {
      const next = argv[++i];
      if (next === undefined) throw new Error(`${arg} needs a value`);
      return next;
    };
    switch (arg) {
      case "--build": opts.build = true; break;
      case "--full": opts.full = true; break;
      case "--demo": opts.demo = value(); break;
      case "--backend": opts.backend = value(); break;
      case "--wait": opts.wait = Number(value()); break;
      case "--frames": opts.frames = Number(value()); break;
      case "--sequence": opts.sequence = Number(value()); break;
      case "--interval": opts.interval = Number(value()); break;
      case "--out": opts.out = value(); break;
      case "--scale": opts.scale = Number(value()); break;
      case "--port": opts.port = Number(value()); break;
      case "--url": opts.url = value(); break;
      case "-h":
      case "--help":
        console.log(readFileSync(fileURLToPath(import.meta.url), "utf8")
          .split("\n").filter((l) => l.startsWith("//")).map((l) => l.slice(3)).join("\n"));
        process.exit(0);
      default: throw new Error(`unknown option ${arg}`);
    }
  }
  if (!["webgpu", "webgl"].includes(opts.backend)) {
    throw new Error(`--backend is webgpu or webgl, not ${opts.backend}`);
  }
  opts.out ??= join("local-captures", `web-${opts.demo}-${opts.backend}`);
  return opts;
}

const types = {
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
  ".css": "text/css",
  ".png": "image/png",
};

// A static server for examples/web, with the wasm MIME type the browser
// needs for streaming compilation.
function serve(port) {
  const server = createServer((req, res) => {
    const path = decodeURIComponent(new URL(req.url, "http://x").pathname);
    let file = normalize(join(site, path));
    if (!file.startsWith(site)) {
      res.writeHead(403).end();
      return;
    }
    try {
      if (statSync(file).isDirectory()) file = join(file, "index.html");
      const body = readFileSync(file);
      res.writeHead(200, { "content-type": types[extname(file)] ?? "application/octet-stream" });
      res.end(body);
    } catch {
      res.writeHead(404).end();
    }
  });
  return new Promise((ok) => server.listen(port, "127.0.0.1", () => ok(server)));
}

const sleep = (ms) => new Promise((ok) => setTimeout(ok, ms));

async function main() {
  const opts = parse(process.argv.slice(2));
  if (opts.build) {
    const env = { ...process.env };
    if (opts.backend === "webgl") env.WEBGL = "1";
    execFileSync(join(root, "scripts", "web-build.sh"), { stdio: "inherit", env });
  }
  const server = opts.url ? null : await serve(opts.port);
  const base = opts.url ?? `http://127.0.0.1:${server.address().port}/`;
  const url = new URL(base);
  if (opts.demo !== "hello") url.searchParams.set("demo", opts.demo);

  // Software rendering for both backends. With only --enable-unsafe-webgpu,
  // headless Chromium gets an adapter but its frames never reach the
  // screenshot; Vulkan on SwiftShader composites them.
  const software = ["--use-angle=swiftshader", "--enable-features=Vulkan", "--use-vulkan=swiftshader"];
  const args = opts.backend === "webgpu"
    ? ["--enable-unsafe-webgpu", ...software]
    : ["--disable-features=WebGPU", ...software];
  const browser = await chromium.launch({ args });
  const result = { url: String(url), backend: null, build: null, errors: [], files: [] };
  try {
    const page = await browser.newPage({ deviceScaleFactor: opts.scale, viewport: { width: 1100, height: 760 } });
    page.on("console", (msg) => {
      if (msg.type() === "error") result.errors.push(msg.text());
    });
    page.on("pageerror", (err) => result.errors.push(String(err)));
    await page.goto(String(url));
    // Ready once the page has started rndr and the canvas has a context.
    const state = await page.waitForFunction(
      () => window.rndr && (window.rndr.error || (window.rndr.ready && window.rndr.backend)) && window.rndr,
      null,
      { timeout: 60000 },
    ).then((handle) => handle.jsonValue());
    result.backend = state.backend;
    result.build = state.build;
    if (state.error) throw new Error(state.error);
    await sleep(opts.wait);
    await page.evaluate((n) => new Promise((ok) => {
      const step = (left) => (left <= 0 ? ok() : requestAnimationFrame(() => step(left - 1)));
      step(n);
    }), opts.frames);

    const target = opts.full ? page : page.locator("#rndr");
    const shoot = async (path) => {
      mkdirSync(dirname(resolve(root, path)), { recursive: true });
      await target.screenshot({ path: resolve(root, path), fullPage: opts.full });
      result.files.push(path);
    };
    if (opts.sequence > 0) {
      const first = Date.now();
      result.times = [];
      for (let i = 0; i < opts.sequence; i++) {
        const started = Date.now();
        result.times.push(started - first);
        await shoot(`${opts.out}-${String(i).padStart(3, "0")}.png`);
        await sleep(Math.max(0, opts.interval - (Date.now() - started)));
      }
    } else {
      await shoot(opts.out.endsWith(".png") ? opts.out : `${opts.out}.png`);
    }
    result.status = await page.locator("#status").textContent();
  } finally {
    await browser.close();
    server?.close();
  }
  console.log(JSON.stringify(result));
}

main().catch((err) => {
  console.error(`web-snap: ${err.message ?? err}`);
  process.exit(1);
});
