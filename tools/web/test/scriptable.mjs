// A stand-in for the Scriptable app's API, enough to run the WeathaDock widget and its loader in
// Node: it records what the widget draws (a tree of stacks, texts and images), the notifications
// it schedules, the files it writes and the requests it makes. It also turns a drawn widget
// into HTML so a browser can show it at its real size.
import vm from "node:vm";

/** Widget sizes in points on a 6.3-inch iPhone (iPhone 17). */
export const SIZES = {
  small: [170, 170], medium: [364, 170], large: [364, 382], extraLarge: [364, 382],
  accessoryCircular: [72, 72], accessoryRectangular: [172, 76], accessoryInline: [257, 26],
};

export function scriptable({ now, get, family = "medium", parameter = null, runsInApp = false, files = new Map() }) {
  const log = { requests: [], notifications: [], alerts: [], widget: null, completed: 0, presented: null };
  class Color { constructor(hex, alpha = 1) { this.hex = hex; this.alpha = alpha; } }
  class Size { constructor(w, h) { this.width = w; this.height = h; } }
  class Rect { constructor(x, y, w, h) { Object.assign(this, { x, y, width: w, height: h }); } }
  class Point { constructor(x, y) { this.x = x; this.y = y; } }
  const Font = {};
  for (const k of ["systemFont", "boldSystemFont", "semiboldSystemFont", "mediumSystemFont", "lightSystemFont", "regularSystemFont", "heavySystemFont"]) {
    Font[k] = (size) => { if (!(size > 0)) throw new Error(`Font.${k}(${size})`); return { kind: k, size }; };
  }
  class Image { constructor(desc) { this.desc = desc; this.size = new Size(0, 0); } }
  const SYMBOLS = /^[a-z0-9.]+$/;
  const SFSymbol = { named(n) { if (!SYMBOLS.test(n)) throw new Error("bad symbol " + n); return { name: n, image: new Image({ symbol: n }), applyFont() {} }; } };
  class Path { constructor() { this.shapes = []; } addRoundedRect(r) { this.shapes.push(r); } addRect(r) { this.shapes.push(r); } move() {} addLine() {} addLines() {} }
  class DrawContext {
    constructor() { this.ops = []; this.size = new Size(0, 0); }
    addPath(p) { this.path = p; } setFillColor(c) { this.fill = c; }
    fillPath() { for (const r of this.path.shapes) { for (const v of [r.x, r.y, r.width, r.height]) if (!Number.isFinite(v)) throw new Error("NaN in a drawing"); this.ops.push({ r, c: this.fill }); } }
    getImage() { if (!(this.size.width > 0 && this.size.height > 0)) throw new Error("empty DrawContext"); return new Image({ drawing: this.ops.slice(), size: this.size }); }
  }
  class LinearGradient { constructor() { this.colors = []; this.locations = []; } }
  class Element { constructor(type) { this.type = type; } }
  class Stack extends Element {
    constructor(type = "stack") { super(type); this.children = []; this.layout = "h"; this.size = null; }
    addText(t) { if (typeof t !== "string") throw new Error("addText needs a string"); const e = new Element("text"); e.text = t; e.font = Font.systemFont(17); e.lineLimit = 0; e.rightAlignText = () => (e.align = "right"); e.centerAlignText = () => (e.align = "center"); e.leftAlignText = () => (e.align = "left"); this.children.push(e); return e; }
    addImage(img) { if (!(img instanceof Image)) throw new Error("addImage needs an Image"); const e = new Element("image"); e.image = img; this.children.push(e); return e; }
    addSpacer(n) { const e = new Element("spacer"); e.length = n == null ? null : n; this.children.push(e); return e; }
    addStack() { const s = new Stack(); this.children.push(s); return s; }
    layoutVertically() { this.layout = "v"; } layoutHorizontally() { this.layout = "h"; }
    centerAlignContent() { this.align = "center"; } topAlignContent() { this.align = "top"; } bottomAlignContent() { this.align = "bottom"; }
    setPadding(t, l, b, r) { this.padding = [t, l, b, r]; }
  }
  class ListWidget extends Stack {
    constructor() { super("widget"); this.layout = "v"; }
    presentSmall() { log.presented = "small"; return Promise.resolve(); }
    presentMedium() { log.presented = "medium"; return Promise.resolve(); }
    presentLarge() { log.presented = "large"; return Promise.resolve(); }
  }
  class Notification {
    schedule() {
      for (const k of ["identifier", "title", "body"]) if (!this[k]) throw new Error("notification without " + k);
      log.notifications.push({ ...this });
      return Promise.resolve();
    }
  }
  class Alert {
    constructor() { this.actions = []; }
    addAction(a) { this.actions.push(a); } addCancelAction(a) { this.actions.push(a); }
    presentAlert() { log.alerts.push({ title: this.title, message: this.message }); return Promise.resolve(0); }
  }
  const t = { now };
  class Request {
    constructor(url) { this.url = url; this.headers = {}; this.timeoutInterval = 60; }
    async loadString() {
      log.requests.push(this.url);
      const r = await get(this.url, this.timeoutInterval);
      if (r === "network") throw new Error("The Internet connection appears to be offline.");
      this.response = { statusCode: r.status };
      return r.text != null ? r.text : r.json == null ? "" : JSON.stringify(r.json);
    }
    async loadJSON() { return JSON.parse(await this.loadString()); }
  }
  const fm = {
    joinPath: (a, b) => a.replace(/\/$/, "") + "/" + b,
    libraryDirectory: () => "/lib", documentsDirectory: () => "/docs",
    fileExists: (p) => files.has(p) || [...files.keys()].some((k) => k.startsWith(p + "/")) || p === "/lib",
    createDirectory() {},
    readString: (p) => { if (!files.has(p)) throw new Error("no file " + p); return files.get(p); },
    writeString: (p, s) => { if (typeof s !== "string") throw new Error("writeString needs a string"); files.set(p, s); },
    remove: (p) => files.delete(p),
    move: (a, b) => { if (files.has(b)) throw new Error("move onto an existing file"); files.set(b, files.get(a)); files.delete(a); },
  };
  const FileManager = { local: () => fm, iCloud: () => fm };
  const timers = [];
  const Timer = { schedule(ms, repeats, f) { const x = { at: t.now + ms, f }; timers.push(x); return { invalidate() { x.f = null; } }; } };
  const Script = { setWidget(w) { log.widget = w; }, complete() { log.completed++; }, name: () => "WeathaDock" };
  const config = { widgetFamily: runsInApp ? undefined : family, runsInWidget: !runsInApp, runsInApp, runsWithSiri: false };
  const args = { widgetParameter: parameter, queryParameters: {}, notification: null };
  /* JavaScriptCore as Scriptable has it: no fetch, timers, TextEncoder or WebAssembly */
  const ctx = vm.createContext({
    Intl, console, Color, Size, Rect, Point, Font, SFSymbol, Path, DrawContext, LinearGradient, ListWidget,
    Notification, Alert, Request, FileManager, Timer, Script, config, args, Image,
    Date: makeDate(t),
  });
  vm.runInContext("globalThis.globalThis = globalThis;", ctx);
  return {
    ctx, log, files, fm, clock: t,
    /** let pretend time pass, firing the widget's Timer sleeps */
    async advance(ms) {
      const end = t.now + ms;
      for (;;) {
        timers.sort((a, b) => a.at - b.at);
        const x = timers[0];
        if (!x || x.at > end) break;
        timers.shift(); t.now = x.at; if (x.f) x.f();
        for (let i = 0; i < 30; i++) await Promise.resolve();
      }
      t.now = end;
    },
  };
}

/** A Date whose "now" is the test's clock. */
function makeDate(t) {
  const D = Date;
  function FakeDate(...a) { if (!new.target) return new D(t.now).toString(); return a.length ? new D(...a) : new D(t.now); }
  FakeDate.prototype = D.prototype;
  FakeDate.now = () => t.now; FakeDate.parse = D.parse; FakeDate.UTC = D.UTC;
  return FakeDate;
}

/** Every text a widget shows, in order. */
export function texts(node, out = []) {
  if (!node) return out;
  if (node.type === "text") out.push(node.text);
  for (const c of node.children || []) texts(c, out);
  return out;
}

/** The widget as HTML at its real size (fonts, colours, stacks and spacers as Scriptable lays them out). */
export function toHtml(w, family) {
  const [W, H] = SIZES[family];
  const css = (c) => (c ? `rgba(${parseInt(c.hex.slice(1, 3), 16)},${parseInt(c.hex.slice(3, 5), 16)},${parseInt(c.hex.slice(5, 7), 16)},${c.alpha})` : "");
  const weight = { boldSystemFont: 700, semiboldSystemFont: 600, mediumSystemFont: 500, lightSystemFont: 300, systemFont: 400, regularSystemFont: 400, heavySystemFont: 800 };
  const esc = (s) => String(s).replace(/[&<>]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;" })[c]);
  function node(n, parentLayout) {
    if (n.type === "spacer") return n.length == null ? `<div style="flex:1 1 0"></div>` : `<div style="flex:none;${parentLayout === "h" ? "width" : "height"}:${n.length}px"></div>`;
    if (n.type === "text") {
      const lines = n.lineLimit || 99;
      return `<div class="t" data-min="${n.minimumScaleFactor || 1}" data-lines="${lines}" style="font-size:${n.font.size}px;font-weight:${weight[n.font.kind]};color:${css(n.textColor) || "#fff"};text-align:${n.align || "left"};-webkit-line-clamp:${lines};line-height:1.2;max-height:${lines * 1.2 * n.font.size + 1}px">${esc(n.text)}</div>`;
    }
    if (n.type === "image") {
      const s = n.imageSize || new (n.image.size.constructor)(20, 20);
      if (n.image.desc.drawing) {
        const sz = n.image.desc.size;
        const rects = n.image.desc.drawing.map((o) => `<rect x="${o.r.x}" y="${o.r.y}" width="${o.r.width}" height="${o.r.height}" rx="1.5" fill="${css(o.c)}"/>`).join("");
        return `<svg width="${s.width}" height="${s.height}" viewBox="0 0 ${sz.width} ${sz.height}" style="flex:none">${rects}</svg>`;
      }
      return `<div class="sym" title="${n.image.desc.symbol}" style="flex:none;width:${s.width}px;height:${s.height}px;border-radius:30%;background:${css(n.tintColor) || "#fff"};opacity:.9;font-size:${Math.max(6, s.width / 4)}px;color:#000;display:grid;place-items:center;overflow:hidden">${n.image.desc.symbol.split(".")[0]}</div>`;
    }
    const pad = n.padding ? n.padding.map((v) => v + "px").join(" ").replace(/^(\S+) (\S+) (\S+) (\S+)$/, "$1 $4 $3 $2") : "0";
    const align = n.align === "center" ? "center" : n.align === "bottom" ? "flex-end" : "flex-start";
    const size = n.size ? `${n.size.width ? `width:${n.size.width}px;` : ""}${n.size.height ? `height:${n.size.height}px;` : ""}flex:none;` : "";
    return `<div class="s" style="display:flex;flex-direction:${n.layout === "v" ? "column" : "row"};align-items:${n.layout === "v" ? (n.align === "center" ? "center" : "stretch") : align};padding:${pad};${size}${n.backgroundColor ? `background:${css(n.backgroundColor)};` : ""}${n.cornerRadius ? `border-radius:${n.cornerRadius}px;` : ""}min-width:0">${n.children.map((c) => node(c, n.layout)).join("")}</div>`;
  }
  const bg = w.backgroundGradient ? `linear-gradient(180deg, ${w.backgroundGradient.colors.map(css).join(",")})` : w.backgroundColor ? css(w.backgroundColor) : family.startsWith("accessory") ? "#333" : "#000";
  const pad = w.padding ? w.padding : family.startsWith("accessory") ? [0, 0, 0, 0] : [16, 16, 16, 16];
  const round = family === "accessoryCircular" ? "50%" : family === "accessoryInline" ? "0" : family === "accessoryRectangular" ? "10px" : "22px";
  return `<div class="w" data-family="${family}" style="box-sizing:border-box;width:${W}px;height:${H}px;border-radius:${round};background:${bg};padding:${pad[0]}px ${pad[3]}px ${pad[2]}px ${pad[1]}px;display:flex;flex-direction:column;justify-content:${family.startsWith("accessory") ? "center" : "flex-start"};overflow:hidden;font-family:-apple-system,system-ui,'Segoe UI',Roboto,sans-serif;color:#fff">${w.children.map((c) => node(c, "v")).join("")}</div>`;
}
