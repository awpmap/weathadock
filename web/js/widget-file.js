/* The Scriptable script the Places sheet hands over: the small self-updating loader with this
   place's ZIP code in it. Made on the phone, so the ZIP never leaves it. */
(function (G) {
  'use strict';
  var WD = G.WD = G.WD || {};
  var LOADER = /*@LOADER@*/"";
  WD.widgetFile = function (zip, site) {
    var script = LOADER.replace('"@ZIP@"', JSON.stringify(String(zip))).replace('"@SITE@"', JSON.stringify(String(site)));
    var scriptable = JSON.stringify({
      always_run_in_app: false,
      icon: { color: 'deep-blue', glyph: 'cloud-sun' },
      name: 'WeathaDock',
      script: script,
      share_sheet_inputs: []
    });
    return { script: script, scriptable: scriptable };
  };
})(typeof globalThis !== 'undefined' ? globalThis : this);
