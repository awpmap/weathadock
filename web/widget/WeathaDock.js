// WeathaDock for Scriptable: Home Screen and Lock Screen weather widgets.
// This small script keeps itself up to date: it downloads the current WeathaDock widget code from
// the WeathaDock web app (at most every 6 hours) and keeps the last version that worked.
// Your place is the ZIP code below; a widget's Parameter can name another one.
const ZIP = "@ZIP@";
const SITE = "@SITE@";
const CHECK_EVERY_MS = 6 * 3600 * 1000;

const fm = FileManager.local();
const dir = fm.joinPath(fm.libraryDirectory(), "weathadock");
if (!fm.fileExists(dir)) fm.createDirectory(dir, true);
const statePath = fm.joinPath(dir, "loader.json");

function readState() {
  try { return fm.fileExists(statePath) ? JSON.parse(fm.readString(statePath)) : {}; } catch (e) { return {}; }
}
function writeFile(path, text) {
  const tmp = path + ".tmp";
  fm.writeString(tmp, text);
  if (fm.fileExists(path)) fm.remove(path);
  fm.move(tmp, path);
}
function saveState(s) { writeFile(statePath, JSON.stringify(s)); }
function valid(code) { return typeof code === "string" && code.startsWith("/*WD-WIDGET*/") && code.includes("/*WD-WIDGET-END*/"); }

async function update(state) {
  const r = new Request(SITE + "widget/manifest.json?t=" + Date.now());
  r.timeoutInterval = 10;
  const m = await r.loadJSON();
  state.checkedAt = Date.now();
  if (!m || !/^widget\.[0-9a-f]+\.js$/.test(m.file || "")) return;
  if (m.rollback === true && state.previous) { state.bad = state.current; state.current = state.previous; return; }
  if (m.file === state.current && fm.fileExists(fm.joinPath(dir, m.file))) return;
  if (m.file === state.bad) return; // the version this phone went back from; wait for a newer one
  const d = new Request(SITE + "widget/" + m.file);
  d.timeoutInterval = 20;
  const code = await d.loadString();
  if (!valid(code)) return;
  writeFile(fm.joinPath(dir, m.file), code);
  if (state.current && state.current !== m.file) {
    if (state.previous && state.previous !== state.current) { try { fm.remove(fm.joinPath(dir, state.previous)); } catch (e) {} }
    state.previous = state.current;
  }
  state.current = m.file;
  state.kills = 0;
}

async function main() {
  const state = readState();
  // A run that never finished (iOS stopped it) leaves this mark; two bad runs in a row (stopped,
  // or an error in the widget code): go back one version, and skip that one from then on.
  if (state.running) state.kills = (state.kills || 0) + 1;
  if (state.kills >= 2 && state.previous) { state.bad = state.current; state.current = state.previous; state.previous = null; state.kills = 0; }
  state.running = false;
  const missing = !state.current || !fm.fileExists(fm.joinPath(dir, state.current));
  if (missing || config.runsInApp || !state.checkedAt || Date.now() - state.checkedAt > CHECK_EVERY_MS || Date.now() < state.checkedAt) {
    try { await update(state); } catch (e) { /* offline: keep what we have */ }
  }
  saveState(state);
  const path = state.current && fm.joinPath(dir, state.current);
  if (!path || !fm.fileExists(path)) {
    const w = new ListWidget();
    w.addText("WeathaDock").font = Font.semiboldSystemFont(12);
    w.addText("Couldn’t download the widget. Check your connection; it tries again shortly.").font = Font.systemFont(11);
    w.url = SITE;
    if (config.runsInWidget) Script.setWidget(w); else await w.presentSmall();
    Script.complete();
    return;
  }
  state.running = true;
  saveState(state);
  let failed = null;
  try {
    const widget = new Function(fm.readString(path))();
    await widget.run({ zip: ZIP, site: SITE, args, config, fm, dir });
  } catch (e) {
    failed = e;
  }
  const done = readState();
  done.running = false;
  done.kills = failed ? (done.kills || 0) + 1 : 0;
  saveState(done);
  if (failed) {
    const w = new ListWidget();
    w.addText("WeathaDock").font = Font.semiboldSystemFont(12);
    const t = w.addText("Something went wrong: " + (failed.message || failed));
    t.font = Font.systemFont(11);
    t.lineLimit = 4;
    w.url = SITE;
    if (config.runsInWidget) Script.setWidget(w); else await w.presentSmall();
    Script.complete();
  }
}

await main();
