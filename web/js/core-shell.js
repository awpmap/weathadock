/* WeathaDock's weather rules (crates/core, the same code as the Windows app), compiled to plain
   JavaScript. WD.core.call(fn, args) runs one of crates/web's functions and returns its answer,
   or throws. No WebAssembly, TextEncoder or timers are needed, so it runs the same in every Safari and in the Node tests. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var x = null;
  function load() {
    /* eslint-disable */
    var make = function () {
/*@WASM2JS@*/
    };
    return make();
  }
  function utf8(s) {
    if (typeof TextEncoder !== 'undefined') return new TextEncoder().encode(s);
    var out = [], i, c;
    for (i = 0; i < s.length; i++) {
      c = s.charCodeAt(i);
      if (c >= 0xd800 && c < 0xdc00 && i + 1 < s.length) {
        var d = s.charCodeAt(i + 1);
        if (d >= 0xdc00 && d < 0xe000) { c = 0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00); i++; }
        else c = 0xfffd;
      } else if (c >= 0xd800 && c < 0xe000) c = 0xfffd;
      if (c < 0x80) out.push(c);
      else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63));
      else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
      else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
    }
    return out;
  }
  function text(bytes) {
    if (typeof TextDecoder !== 'undefined') return new TextDecoder().decode(bytes);
    var s = '', i = 0, c;
    while (i < bytes.length) {
      c = bytes[i++];
      if (c >= 0xf0) c = ((c & 7) << 18) | ((bytes[i++] & 63) << 12) | ((bytes[i++] & 63) << 6) | (bytes[i++] & 63);
      else if (c >= 0xe0) c = ((c & 15) << 12) | ((bytes[i++] & 63) << 6) | (bytes[i++] & 63);
      else if (c >= 0xc0) c = ((c & 31) << 6) | (bytes[i++] & 63);
      if (c >= 0x10000) { c -= 0x10000; s += String.fromCharCode(0xd800 + (c >> 10), 0xdc00 + (c & 1023)); }
      else s += String.fromCharCode(c);
    }
    return s;
  }
  /* one request (JSON text) -> the reply (JSON text), exactly as the compiled core writes it */
  function raw(json) {
    var bytes = utf8(json);
    if (!x) x = load();
    var p = x.alloc(bytes.length) >>> 0;
    new Uint8Array(x.memory.buffer, p, bytes.length).set(bytes);
    var n = x.call(p, bytes.length) >>> 0;
    /* memory can grow during the call: read the buffer afresh */
    return text(new Uint8Array(x.memory.buffer, x.out_ptr() >>> 0, n));
  }
  function call(fn, args) {
    var req = {}, k;
    if (args) for (k in args) if (Object.prototype.hasOwnProperty.call(args, k)) req[k] = args[k];
    req.fn = fn;
    var reply;
    try {
      reply = JSON.parse(raw(JSON.stringify(req)));
    } catch (e) {
      x = null; /* a trap leaves the instance unusable; the next call starts a fresh one */
      throw new Error('WeathaDock core failed in ' + fn + ': ' + (e && e.message || e));
    }
    if (reply && Object.prototype.hasOwnProperty.call(reply, 'err')) throw new Error('WeathaDock core: ' + reply.err);
    return reply.ok;
  }
  WD.core = { call: call, raw: raw };
})(typeof globalThis !== 'undefined' ? globalThis : this);
