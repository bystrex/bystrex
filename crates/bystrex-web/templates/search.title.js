(function () {
  "use strict";
  if (window.JCTitleSearch) return;
  // Migrated templates create the hint in `BX.ready(...)`.
  var bx = window.BX = window.BX || {};
  if (!bx.ready) {
    bx.ready = function (fn) {
      if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", fn);
      else fn();
    };
  }
  // The `bx:search.title` hint: the typed text is sent by a POST form to
  // the current page (`ajax_call=y`); the reply is a ready fragment of the `ajax` template.
  window.JCTitleSearch = function (options) {
    var o = options || {};
    var input = document.getElementById(o.INPUT_ID);
    if (!input) return;
    var holder = document.getElementById(o.CONTAINER_ID) || input.parentNode;
    var min = parseInt(o.MIN_QUERY_LEN, 10) || 2;
    var page = new URL(o.AJAX_PAGE || location.href, location.href);
    if (page.origin !== location.origin) return;
    page.hash = "";
    var box = document.createElement("div");
    box.className = "title-search-result";
    box.hidden = true;
    holder.appendChild(box);
    var timer = 0;
    var seq = 0;
    var hide = function () { box.hidden = true; };
    var run = function () {
      var q = input.value;
      if (q.trim().length < min) { hide(); return; }
      var n = ++seq;
      var body = new URLSearchParams({ ajax_call: "y", INPUT_ID: o.INPUT_ID, q: q, l: String(min) });
      fetch(page.href, { method: "POST", body: body, credentials: "same-origin" })
        .then(function (r) { return r.ok ? r.text() : ""; })
        .then(function (html) {
          if (n !== seq) return;
          box.innerHTML = html;
          box.hidden = html.trim() === "";
        })
        .catch(hide);
    };
    input.setAttribute("autocomplete", "off");
    input.addEventListener("input", function () {
      clearTimeout(timer);
      timer = setTimeout(run, 250);
    });
    input.addEventListener("focus", function () { if (box.innerHTML.trim()) box.hidden = false; });
    input.addEventListener("keydown", function (e) { if (e.key === "Escape") hide(); });
    document.addEventListener("click", function (e) {
      if (e.target !== input && !box.contains(e.target)) hide();
    });
  };
})();
