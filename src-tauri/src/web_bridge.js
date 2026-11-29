// Bima bridge, injected into HTML presentations played by Bima (see web.rs).
// Bima says "next" / "back"; the bridge presses whatever key this presentation answers to
// (learned on the first press), and reports whether anything moved. Nothing moved = the
// presentation is at its end, and Bima moves on to the next item in the run-of-show.
(function () {
  if (window.__bima || window.parent === window) return;
  window.__bima = 1;
  var parent = window.parent;
  function post(m) {
    m.bima = 1;
    try {
      parent.postMessage(m, "*");
    } catch (e) {}
  }

  /* ---------------- what changed after a key */
  var changes = 0;
  var styleSeen = new WeakMap(); // element → last time its style changed (to ignore ongoing animations)
  var stepStart = 0;
  var mo = new MutationObserver(function (rs) {
    var now = performance.now();
    for (var i = 0; i < rs.length; i++) {
      var r = rs[i];
      if (r.type === "attributes" && r.attributeName === "style") {
        var last = styleSeen.get(r.target) || -1e9;
        styleSeen.set(r.target, now);
        // an element that was already animating before the press doesn't count
        if (last > stepStart - 400) continue;
      }
      // a counter re-set to the same text ("31 / 31" at the end) isn't movement
      if (r.type === "childList" && sameText(r)) continue;
      changes++;
    }
  });
  function textOf(nodes) {
    var t = "";
    for (var i = 0; i < nodes.length; i++) {
      if (nodes[i].nodeType !== 3) return null;
      t += nodes[i].data;
    }
    return t;
  }
  function sameText(r) {
    var a = textOf(r.addedNodes),
      b = textOf(r.removedNodes);
    return a !== null && a === b;
  }
  function observe() {
    mo.observe(document.documentElement, { subtree: true, attributes: true, childList: true });
  }
  if (document.documentElement) observe();

  function scroller() {
    var best = document.scrollingElement || document.documentElement;
    var bestH = best.scrollHeight - best.clientHeight;
    var all = document.body ? document.body.querySelectorAll("*") : [];
    for (var i = 0; i < all.length && i < 4000; i++) {
      var el = all[i];
      var room = el.scrollHeight - el.clientHeight;
      if (room > 20 && room > bestH && el.clientHeight > window.innerHeight * 0.5) {
        var o = getComputedStyle(el).overflowY;
        if (o === "auto" || o === "scroll") {
          best = el;
          bestH = room;
        }
      }
    }
    return best;
  }
  function snap() {
    var s = scroller();
    return { c: changes, h: location.hash, y: s.scrollTop, x: s.scrollLeft, wy: window.scrollY };
  }
  function moved(b) {
    var s = scroller();
    return changes !== b.c || location.hash !== b.h || Math.abs(s.scrollTop - b.y) > 2 || Math.abs(s.scrollLeft - b.x) > 2 || Math.abs(window.scrollY - b.wy) > 2;
  }
  function wait(ms) {
    return new Promise(function (r) {
      setTimeout(r, ms);
    });
  }

  /* ---------------- keys */
  var CODE = { PageDown: 34, PageUp: 33, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, " ": 32 };
  var OPPOSITE = { PageDown: "PageUp", PageUp: "PageDown", ArrowLeft: "ArrowRight", ArrowRight: "ArrowLeft", ArrowDown: "ArrowUp", ArrowUp: "ArrowDown", " ": "ArrowUp", scroll: "scroll" };
  var learned = { 1: null, "-1": null };
  function rtl() {
    var d = document.documentElement;
    var dir = (d.getAttribute("dir") || (document.body && document.body.getAttribute("dir")) || "").toLowerCase();
    return dir === "rtl" || /^(he|iw|ar|fa|ur)\b/i.test(d.lang || "");
  }
  function candidates(dir) {
    var fwd = rtl() ? "ArrowLeft" : "ArrowRight";
    // only keys that mean this direction: trying the other arrow at the first slide would
    // move the page forward and teach the wrong key
    var list = dir > 0 ? ["PageDown", fwd, "ArrowDown", " "] : ["PageUp", OPPOSITE[fwd], "ArrowUp"];
    // the opposite of what "the other way" turned out to be goes first
    var other = learned[-dir];
    if (other && OPPOSITE[other]) list.unshift(OPPOSITE[other]);
    return list.filter(function (k, i) {
      return list.indexOf(k) === i;
    });
  }
  function codeOf(k) {
    return k === " " ? "Space" : k;
  }
  function press(k) {
    var target = document.activeElement && document.activeElement !== document.body ? document.activeElement : document.body || document;
    ["keydown", "keyup"].forEach(function (type) {
      var ev = new KeyboardEvent(type, { key: k, code: codeOf(k), bubbles: true, cancelable: true, composed: true });
      try {
        Object.defineProperty(ev, "keyCode", { get: function () { return CODE[k]; } });
        Object.defineProperty(ev, "which", { get: function () { return CODE[k]; } });
      } catch (e) {}
      target.dispatchEvent(ev);
    });
  }
  function scrollStep(dir) {
    var s = scroller();
    var page = s === document.scrollingElement || s === document.documentElement ? window.innerHeight : s.clientHeight;
    if (s === document.scrollingElement || s === document.documentElement) window.scrollBy({ top: dir * page * 0.9, behavior: "instant" });
    else s.scrollBy({ top: dir * page * 0.9, behavior: "instant" });
  }

  function attempt(k, dir) {
    var b = snap();
    stepStart = performance.now();
    if (k === "scroll") scrollStep(dir);
    else press(k);
    return wait(160).then(function () {
      return moved(b);
    });
  }

  function viaKeys(dir) {
    var known = learned[dir];
    if (known) return attempt(known, dir); // it worked before: no answer now = the end
    var list = candidates(dir).concat(["scroll"]);
    var i = 0;
    function next() {
      if (i >= list.length) return Promise.resolve(false);
      var k = list[i++];
      return attempt(k, dir).then(function (ok) {
        if (ok) {
          learned[dir] = k;
          return true;
        }
        return next();
      });
    }
    return next();
  }

  /* ---------------- known frameworks first */
  function viaReveal(dir) {
    var R = window.Reveal;
    if (!R || typeof R.next !== "function" || typeof R.isLastSlide !== "function") return null;
    var f = typeof R.availableFragments === "function" ? R.availableFragments() : { next: false, prev: false };
    if (dir > 0) {
      if (R.isLastSlide() && !f.next) return Promise.resolve(false);
      R.next();
    } else {
      if (R.isFirstSlide() && !f.prev) return Promise.resolve(false);
      R.prev();
    }
    return Promise.resolve(true);
  }

  /* ---------------- where are we: slide n of total, when the page makes it clear */
  function position() {
    var R = window.Reveal;
    if (R && typeof R.getTotalSlides === "function") {
      try {
        return { index: R.getSlidePastCount() + 1, total: R.getTotalSlides() };
      } catch (e) {}
    }
    var els = document.querySelectorAll("section, .slide, [data-slide]");
    var groups = new Map();
    for (var i = 0; i < els.length; i++) {
      var p = els[i].parentElement;
      if (!groups.has(p)) groups.set(p, []);
      groups.get(p).push(els[i]);
    }
    var best = null;
    groups.forEach(function (g) {
      if (!best || g.length > best.length) best = g;
    });
    if (!best || best.length < 2) return null;
    // the page's own marker first (class "active" / "current" / "present", aria-current)
    for (var k = 0; k < best.length; k++) {
      var el = best[k];
      if (/(^|\s)(active|current|present|is-active|is-current)(\s|$)/.test(el.className || "") || el.getAttribute("aria-current")) {
        return { index: k + 1, total: best.length };
      }
    }
    // else: the one that fills most of the screen
    var vw = window.innerWidth,
      vh = window.innerHeight,
      at = -1,
      area = 0;
    best.forEach(function (el, i) {
      var r = el.getBoundingClientRect();
      var cs = getComputedStyle(el);
      if (cs.display === "none" || cs.visibility === "hidden" || Number(cs.opacity) < 0.05) return;
      var w = Math.max(0, Math.min(r.right, vw) - Math.max(r.left, 0));
      var h = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0));
      if (w * h > area + 1) {
        area = w * h;
        at = i;
      }
    });
    return at < 0 ? null : { index: at + 1, total: best.length };
  }
  var lastPos = "";
  function report(force) {
    var p = position();
    var key = p ? p.index + "/" + p.total : "";
    if (!force && key === lastPos) return;
    lastPos = key;
    post({ type: "pos", index: p ? p.index : 0, total: p ? p.total : 0 });
  }
  window.addEventListener("hashchange", function () {
    report(false);
  });

  /* ---------------- quiet copies (the operator's monitor, thumbnails) */
  var quiet = false;
  function hush(root) {
    var media = (root || document).querySelectorAll("video, audio");
    for (var i = 0; i < media.length; i++) media[i].muted = true;
  }
  new MutationObserver(function () {
    if (quiet) hush();
  }).observe(document.documentElement, { subtree: true, childList: true });

  /* ---------------- Bima → page */
  var queue = Promise.resolve();
  window.addEventListener("message", function (e) {
    if (e.source !== parent) return;
    var m = e.data;
    if (!m || m.bima !== 1) return;
    if (m.type === "step") {
      queue = queue.then(function () {
        return (viaReveal(m.dir) || viaKeys(m.dir)).then(function (ok) {
          post({ type: "result", seq: m.seq, moved: ok });
          report(true);
          setTimeout(function () {
            report(false); // after the page's own transition
          }, 450);
        });
      });
    } else if (m.type === "quiet") {
      quiet = true;
      hush();
    } else if (m.type === "pos") report(true);
  });

  /* ---------------- page → Bima: the presenter's own keys (clicker, keyboard) go through
   * Bima, so the operator's copy and the watch stay in step */
  var BIMA_KEYS = ["PageDown", "PageUp", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Space", "Enter", "NumpadEnter", "Backspace", "Period", "Comma", "NumpadDecimal", "KeyB", "KeyW", "Escape", "F5", "Home", "End"];
  window.addEventListener(
    "keydown",
    function (e) {
      if (!e.isTrusted || e.ctrlKey || e.altKey || e.metaKey) return;
      var t = e.target;
      if (t && (t.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(t.tagName))) return;
      if (BIMA_KEYS.indexOf(e.code) < 0 && !(e.shiftKey && /^Digit[1-8]$/.test(e.code))) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      post({ type: "key", key: e.key, code: e.code, shift: e.shiftKey });
    },
    true,
  );

  function ready() {
    post({ type: "ready" });
    setTimeout(function () {
      report(true);
    }, 300);
  }
  if (document.readyState === "complete") ready();
  else window.addEventListener("load", ready);
})();
