// Bystrex: admin behavior without third-party libraries.
(function () {
  "use strict";
  document.addEventListener("click", function (e) {
    var t = e.target;
    if (!(t instanceof Element)) return;
    var all = t.closest("[data-check-all]");
    if (all) {
      var form = all.closest("form");
      form.querySelectorAll('input[name="ID"]').forEach(function (c) { c.checked = all.checked; });
      return;
    }
    var confirmEl = t.closest("[data-confirm]");
    if (confirmEl && !window.confirm(confirmEl.getAttribute("data-confirm"))) {
      e.preventDefault();
      return;
    }
    var group = t.closest("[data-confirm-group]");
    if (group) {
      var f = group.closest("form");
      var action = f.querySelector('select[name="action"]');
      if (!action || !action.value) { e.preventDefault(); return; }
      if ((action.value === "delete" || action.value === "code") && !window.confirm(group.getAttribute("data-confirm-group"))) e.preventDefault();
      return;
    }
    var tab = t.closest("[data-tab]");
    if (tab) { showTab(tab.closest("form"), tab.getAttribute("data-tab")); return; }
    var add = t.closest("[data-add-value]");
    if (add) {
      var box = add.parentElement;
      var last = add.previousElementSibling;
      if (last) { var copy = last.cloneNode(false); copy.value = ""; box.insertBefore(copy, add); copy.focus(); }
      return;
    }
    var toggle = t.closest("[data-toggle]");
    if (toggle) { document.getElementById(toggle.getAttribute("data-toggle")).classList.toggle("open"); }
  });

  document.addEventListener("dblclick", function (e) {
    var t = e.target;
    if (!(t instanceof Element) || t.closest("a,button,input,select,textarea,details")) return;
    var row = t.closest("tr[data-edit]");
    if (row) window.location.href = row.getAttribute("data-edit");
  });

  function showTab(form, id) {
    if (!form) return;
    var tabs = form.querySelectorAll("[data-tab]");
    var known = Array.prototype.some.call(tabs, function (b) { return b.getAttribute("data-tab") === id; });
    if (!known && tabs.length) id = tabs[0].getAttribute("data-tab");
    tabs.forEach(function (b) { b.classList.toggle("active", b.getAttribute("data-tab") === id); });
    form.querySelectorAll("[data-pane]").forEach(function (p) { p.hidden = p.getAttribute("data-pane") !== id; });
    var input = form.querySelector('input[name="active_tab"]');
    if (input) input.value = id;
  }

  document.querySelectorAll("form[data-tabs]").forEach(function (form) {
    var input = form.querySelector('input[name="active_tab"]');
    showTab(form, input ? input.value : "");
  });
})();
