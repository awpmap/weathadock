// Builds the iPhone web app and the Scriptable widget into dist/ (git-ignored):
//   dist/web/            the site GitHub Pages serves at /weathadock/
//   dist/web/widget/     the widget code the Scriptable loader downloads, plus manifest.json
//   dist/core.cjs        the core alone, for the Node tests
// Steps: crates/web -> wasm (cargo, profile "web") -> wasm-opt lowering -> wasm2js -> a classic script
// that needs neither WebAssembly nor TextEncoder (Scriptable's JavaScriptCore has neither).
// Every asset gets its content hash in its name, so a Home Screen app never mixes two builds.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { cpSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const ROOT = join(HERE, "..", "..");
const DIST = join(ROOT, "dist");
const BIN = join(HERE, "node_modules", "binaryen", "bin");
const run = (cmd, args, opts = {}) => execFileSync(cmd, args, { stdio: ["ignore", "pipe", "inherit"], cwd: ROOT, ...opts });
const hash = (text) => createHash("sha256").update(text).digest("hex").slice(0, 10);

// ---------------------------------------------------------------- core
function buildCore() {
  // --remap-path-prefix keeps the build machine's paths out of the shipped file.
  const flags = [`--remap-path-prefix=${ROOT}=.`, `--remap-path-prefix=${process.env.HOME || "/root"}=~`].join(" ");
  run("cargo", ["build", "--locked", "--profile", "web", "-p", "weathadock-web", "--target", "wasm32-unknown-unknown"], {
    env: { ...process.env, RUSTFLAGS: `${process.env.RUSTFLAGS || ""} ${flags}`.trim() },
  });
  const wasm = join(ROOT, "target", "wasm32-unknown-unknown", "web", "weathadock_web.wasm");
  const tmp = join(DIST, "tmp");
  mkdirSync(tmp, { recursive: true });
  const features = ["--enable-bulk-memory", "--enable-nontrapping-float-to-int", "--enable-sign-ext", "--enable-mutable-globals", "--enable-multivalue", "--enable-reference-types"];
  // Lower what wasm2js cannot translate; keep every exported function out of the others (smaller
  // functions compile with less memory in a JIT-less engine: the widget has about 30 MB).
  run(join(BIN, "wasm-opt"), [...features, "--llvm-memory-copy-fill-lowering", "--llvm-nontrapping-fptoint-lowering", "--signext-lowering",
    "--one-caller-inline-max-function-size=0", "-Oz", wasm, "-o", join(tmp, "low.wasm")]);
  run(join(BIN, "wasm2js"), ["--enable-bulk-memory", "--enable-mutable-globals", "-Oz", join(tmp, "low.wasm"), "-o", join(tmp, "core.mjs")]);
  let body = readFileSync(join(tmp, "core.mjs"), "utf8");
  // ES module -> a function body that returns the exports (works as a classic script, in Scriptable
  // through new Function, and in Node).
  const exportsSeen = [];
  body = body.replace(/^export var (\w+) = retasmFunc\.(\w+);$/gm, (_, a) => { exportsSeen.push(a); return ""; });
  if (!["memory", "alloc", "call", "out_ptr"].every((n) => exportsSeen.includes(n))) throw new Error("wasm2js exports changed: " + exportsSeen);
  if (/^\s*(import|export)\s/m.test(body)) throw new Error("unexpected import/export left in wasm2js output");
  const wrapper = readFileSync(join(HERE, "..", "..", "web", "js", "core-shell.js"), "utf8");
  const core = wrapper.replace("/*@WASM2JS@*/", () => body + "\nreturn retasmFunc;");
  return core;
}

async function minify(code, name) {
  const esbuild = await import("esbuild");
  const out = await esbuild.transform(code, { minify: true, target: "es2019", legalComments: "none", charset: "utf8" });
  if (!out.code) throw new Error("minify failed: " + name);
  return out.code;
}

// ---------------------------------------------------------------- site
function listFiles(dir) {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f);
    return statSync(p).isDirectory() ? listFiles(p) : [p];
  });
}

async function main() {
  const skipCore = process.argv.includes("--reuse-core") && existsSync(join(DIST, "core.cjs"));
  rmSync(join(DIST, "web"), { recursive: true, force: true });
  mkdirSync(join(DIST, "web"), { recursive: true });
  const coreRaw = skipCore ? readFileSync(join(DIST, "core.raw.js"), "utf8") : buildCore();
  writeFileSync(join(DIST, "core.raw.js"), coreRaw);
  const core = await minify(coreRaw, "core");
  writeFileSync(join(DIST, "core.cjs"), core + "\nmodule.exports = globalThis.WD.core;\n");

  const web = join(ROOT, "web");
  const out = join(DIST, "web");
  // Shared scripts: the renderer's icon set is used as is, so both apps draw the same pictures.
  const shared = {
    "js/icons.js": readFileSync(join(ROOT, "src", "renderer", "icons.js"), "utf8"),
    "js/core.js": core,
  };
  for (const f of listFiles(web)) {
    const rel = relative(web, f).replaceAll("\\", "/");
    if (rel === "js/core-shell.js" || rel.startsWith("widget/")) continue;
    shared[rel] = readFileSync(f, rel.endsWith(".png") ? null : "utf8");
  }
  const loaderSrc = readFileSync(join(web, "widget", "WeathaDock.js"), "utf8");
  if (!loaderSrc.includes('"@ZIP@"') || !loaderSrc.includes('"@SITE@"')) throw new Error("loader placeholders missing");
  shared["js/widget-file.js"] = shared["js/widget-file.js"].replace('/*@LOADER@*/""', () => JSON.stringify(loaderSrc));
  if (shared["js/widget-file.js"].includes("@LOADER@")) throw new Error("loader not embedded");
  // Hash every asset except the entry points whose names must stay put.
  const FIXED = new Set(["index.html", "sw.js", "manifest.webmanifest"]);
  const names = {};
  for (const [rel, content] of Object.entries(shared)) {
    if (FIXED.has(rel) || rel.startsWith("icons/")) { names[rel] = rel; continue; }
    let text = content;
    if (rel.endsWith(".js") && rel !== "js/core.js") text = await minify(content, rel);
    shared[rel] = text;
    names[rel] = rel.replace(/(\.\w+)$/, `.${hash(text)}$1`);
  }
  const build = hash(Object.keys(names).sort().map((k) => names[k]).join("|"));
  let index = shared["index.html"].replaceAll("@BUILD@", build);
  for (const [rel, named] of Object.entries(names)) {
    if (rel !== named) index = index.replaceAll(`"${rel}"`, `"${named}"`);
  }
  if (/"(js|css)\/[\w-]+\.(js|css)"/.test(index)) throw new Error("index.html names an asset the build did not hash");
  const assets = Object.entries(names).filter(([rel]) => !["sw.js", "index.html"].includes(rel)).map(([, n]) => n);
  const sw = shared["sw.js"].replace("@BUILD@", build).replace("[/*@ASSETS@*/]", JSON.stringify(["./", ...assets]));
  for (const [rel, content] of Object.entries(shared)) {
    const dest = join(out, names[rel]);
    mkdirSync(dirname(dest), { recursive: true });
    writeFileSync(dest, rel === "index.html" ? index : rel === "sw.js" ? sw : content);
  }
  writeFileSync(join(out, "version.json"), JSON.stringify({ build }) + "\n");
  writeFileSync(join(out, ".nojekyll"), "");

  // ---- the Scriptable widget: one file with everything it needs
  const wsrc = join(web, "widget");
  const parts = [core, shared["js/fmt.js"], shared["js/net.js"], await minify(readFileSync(join(wsrc, "widget.js"), "utf8"), "widget")];
  const widgetCode = "/*WD-WIDGET*/\n" + parts.join("\n;\n") + "\n;return globalThis.WD.widget;\n/*WD-WIDGET-END*/\n";
  const wname = `widget.${hash(widgetCode)}.js`;
  mkdirSync(join(out, "widget"), { recursive: true });
  writeFileSync(join(out, "widget", wname), widgetCode);
  writeFileSync(join(out, "widget", "manifest.json"), JSON.stringify({ build, file: wname, size: Buffer.byteLength(widgetCode), sha: createHash("sha256").update(widgetCode).digest("hex") }) + "\n");
  rmSync(join(DIST, "tmp"), { recursive: true, force: true });
  const kb = (p) => (statSync(p).size / 1024).toFixed(0) + " KB";
  console.log(`build ${build}: core ${kb(join(DIST, "core.cjs"))}, widget ${kb(join(out, "widget", wname))}`);
}

main().catch((e) => { console.error(e); process.exit(1); });
