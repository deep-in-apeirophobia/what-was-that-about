// Runs in every page and frame of the sign-in window's site view, before the page's own
// scripts. It lists recordings on the page: <video>/<audio>/<source> sources, links to media
// files, BigBlueButton and Adobe Connect recordings, and media requests made by players.
//
// It has no way to send anything: the app asks the top frame for the list (see browser.rs)
// and checks every item again, because the page can change this script's results at will.
// Frames post their lists to the top frame. Nothing here is trusted.
(function () {
  "use strict";
  var KEY = "__wwtaFinder";
  if (window[KEY]) return;
  var MAX = 200;
  // Keep in step with page_media::MAX_REPORT_BYTES (counted in UTF-16 units here, so a
  // report this accepts can still be refused there; that only drops one poll).
  var MAX_BYTES = 512 * 1024;
  var stringify = JSON.stringify;
  var MEDIA_EXTS = __MEDIA_EXTS__;
  var isTop = window === window.top;
  var page = Math.random().toString(36).slice(2, 12) + Date.now().toString(36);
  var found = new Map(); // key -> {u, k, n, t}
  var seq = 0;
  var timer = 0;

  var origFetch = window.fetch;
  var xhrOpen = XMLHttpRequest.prototype.open;
  var xhrSend = XMLHttpRequest.prototype.send;
  var createObjectURL = URL.createObjectURL;
  var msUrls = new Set();

  function abs(u) {
    try {
      return new URL(String(u), document.baseURI).href;
    } catch (_) {
      return null;
    }
  }

  function text(s, max) {
    return String(s || "").replace(/\s+/g, " ").trim().slice(0, max || 160);
  }

  function extOf(href) {
    try {
      var p = new URL(href).pathname.toLowerCase();
      var m = /\.([a-z0-9]+)\/?$/.exec(p);
      return m ? m[1] : "";
    } catch (_) {
      return "";
    }
  }

  // A rough first pass; the app decides for itself.
  function interesting(href) {
    if (!/^https?:/i.test(href)) return false;
    var ext = extOf(href);
    if (ext === "m3u8" || ext === "mpd") return true;
    if (MEDIA_EXTS.indexOf(ext) >= 0) return true;
    if (/\/playback\/(presentation|video)\//.test(href)) return true;
    if (/\/mod\/bigbluebuttonbn\/bbb_view\.php\?.*\bhref=/.test(href)) return true;
    if (/^https?:\/\/[^/]+\/p[a-z0-9]{6,40}\/?(\?|$)/i.test(href) && /\d/.test(href.split("/")[3] || "")) return true;
    return false;
  }

  function add(u, kind, name, ctype) {
    if (!u || u.length > 4096 || found.size >= MAX) return;
    var key = kind + " " + u.split("#")[0];
    if (found.has(key)) return;
    found.set(key, { u: u, k: kind, n: text(name, 160), t: text(ctype, 100) });
    changed();
  }

  function changed() {
    seq++;
    if (!isTop && !timer) {
      timer = setTimeout(function () {
        timer = 0;
        try {
          window.top.postMessage({ wwtaFinder: 1, items: Array.from(found.values()) }, "*");
        } catch (_) {}
      }, 300);
    }
  }

  function mediaName(el) {
    return (
      el.getAttribute("title") ||
      el.getAttribute("aria-label") ||
      (el.closest("figure") && el.closest("figure").querySelector("figcaption")
        ? el.closest("figure").querySelector("figcaption").textContent
        : "") ||
      document.title
    );
  }

  function scanMedia(el) {
    var srcs = [];
    if (el.currentSrc) srcs.push(el.currentSrc);
    if (el.getAttribute("src")) srcs.push(abs(el.getAttribute("src")));
    var sources = el.querySelectorAll("source[src]");
    for (var i = 0; i < sources.length; i++) {
      srcs.push(abs(sources[i].getAttribute("src")) + "\u0000" + (sources[i].getAttribute("type") || ""));
    }
    var any = false;
    srcs.forEach(function (s) {
      if (!s) return;
      var parts = s.split("\u0000");
      var u = parts[0];
      if (/^blob:/i.test(u) || msUrls.has(u)) {
        add(location.href, "player", mediaName(el), "");
        any = true;
      } else if (/^https?:/i.test(u)) {
        add(u, "element", mediaName(el), parts[1] || "");
        any = true;
      }
    });
    if (!any && el.srcObject) add(location.href, "player", mediaName(el), "");
  }

  function scan() {
    try {
      if (interesting(location.href)) add(location.href, "link", document.title, "");
      var media = document.querySelectorAll("video, audio");
      for (var i = 0; i < media.length && found.size < MAX; i++) scanMedia(media[i]);
      var links = document.querySelectorAll("a[href], area[href], iframe[src], embed[src], object[data]");
      for (var j = 0; j < links.length && found.size < MAX; j++) {
        var el = links[j];
        var href = abs(el.getAttribute("href") || el.getAttribute("src") || el.getAttribute("data"));
        if (href && interesting(href)) {
          add(href, "link", el.textContent || el.getAttribute("title") || el.getAttribute("aria-label") || "", "");
        }
      }
    } catch (_) {}
  }

  var scanTimer = 0;
  function scanSoon() {
    if (scanTimer) return;
    scanTimer = setTimeout(function () {
      scanTimer = 0;
      scan();
    }, 600);
  }

  function noteRequest(url, ctype) {
    var u = abs(url);
    if (!u || !/^https?:/i.test(u)) return;
    var t = String(ctype || "").toLowerCase();
    if (/^(audio|video)\//.test(t) || /mpegurl|dash\+xml/.test(t)) add(u, "media", document.title, t);
    else if (interesting(u)) add(u, "link", document.title, "");
  }

  // Media requests made by players through fetch and XHR.
  if (typeof origFetch === "function") {
    window.fetch = function (input, init) {
      var url = typeof input === "string" ? input : input && input.url;
      var p = origFetch.apply(this, arguments);
      try {
        p.then(
          function (r) {
            try {
              noteRequest(r.url || url, r.headers.get("content-type"));
            } catch (_) {}
          },
          function () {},
        );
      } catch (_) {}
      return p;
    };
  }
  XMLHttpRequest.prototype.open = function (method, url) {
    try {
      this.__wwtaUrl = url;
    } catch (_) {}
    return xhrOpen.apply(this, arguments);
  };
  XMLHttpRequest.prototype.send = function () {
    var x = this;
    try {
      x.addEventListener("readystatechange", function () {
        if (x.readyState === 2) {
          try {
            noteRequest(x.responseURL || x.__wwtaUrl, x.getResponseHeader("content-type"));
          } catch (_) {}
        }
      });
    } catch (_) {}
    return xhrSend.apply(this, arguments);
  };
  // blob: URLs made from a MediaSource stream in pieces; nothing to download.
  URL.createObjectURL = function (obj) {
    var u = createObjectURL.apply(URL, arguments);
    try {
      if (typeof MediaSource !== "undefined" && obj instanceof MediaSource) msUrls.add(u);
    } catch (_) {}
    return u;
  };
  // Requests by the page and its media elements, including ones made before this frame's
  // DOM existed.
  try {
    var po = new PerformanceObserver(function (list) {
      list.getEntries().forEach(function (e) {
        if (interesting(e.name)) add(e.name, "link", document.title, "");
      });
    });
    po.observe({ type: "resource", buffered: true });
  } catch (_) {}

  // Players set their source late; media events don't bubble, so listen in the capture phase.
  document.addEventListener("loadstart", scanSoon, true);
  document.addEventListener("DOMContentLoaded", scan);
  window.addEventListener("load", scanSoon);
  function observe() {
    try {
      new MutationObserver(scanSoon).observe(document.documentElement, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ["src", "href", "data"],
      });
    } catch (_) {}
  }
  if (document.documentElement) observe();
  else document.addEventListener("readystatechange", observe, { once: true });

  if (isTop) {
    // Lists from frames, merged in. They are as untrusted as the page itself.
    window.addEventListener("message", function (e) {
      var d = e.data;
      if (!d || d.wwtaFinder !== 1 || !Array.isArray(d.items)) return;
      for (var i = 0; i < d.items.length && i < MAX; i++) {
        var it = d.items[i];
        if (it && typeof it.u === "string" && typeof it.k === "string") add(it.u, it.k, it.n, it.t);
      }
    });
    // The app calls this with the last `seq` it saw and the page id it saw it on. Items are
    // sent when the list changed, or when this is a page the app hasn't read yet. The answer
    // is a JSON string, serialized with the `JSON.stringify` captured before any page script
    // ran and refused here if it's too big: page scripts can patch the built-ins this reads,
    // but not a string's length, so a hostile page can't push more than the cap into the app.
    Object.defineProperty(window, KEY, {
      value: function (since, knownPage) {
        var s;
        try {
          s = stringify({
            page: page,
            seq: seq,
            title: text(document.title, 160),
            items: seq > since || knownPage !== page ? Array.from(found.values()) : null,
          });
        } catch (_) {
          return null;
        }
        return typeof s === "string" && s.length <= MAX_BYTES ? s : null;
      },
      writable: false,
      configurable: false,
    });
  } else {
    Object.defineProperty(window, KEY, { value: true, writable: false, configurable: false });
  }
})();
