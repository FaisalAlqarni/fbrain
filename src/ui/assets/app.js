// fbrain ui: the only script. Every page works without it.
"use strict";

// A choice in a form that says data-autosubmit saves as soon as it changes; the Save button is
// still there for anyone without scripts.
document.querySelectorAll("form[data-autosubmit]").forEach(function (form) {
  form.addEventListener("change", function () {
    form.requestSubmit();
  });
});

// Keys. Only where nothing is being typed. Each key presses the control that says it (data-key),
// so the keys can do nothing the buttons and links cannot.
(function () {
  function typing(el) {
    return !!el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName));
  }
  function help() {
    return document.getElementById("help");
  }
  document.addEventListener("keydown", function (e) {
    if (e.ctrlKey || e.metaKey || e.altKey || e.defaultPrevented || typing(e.target)) return;
    var h = help();
    if (e.key === "Escape" && h && !h.hidden) {
      h.hidden = true;
      return;
    }
    if (e.key === "?" && h) {
      h.hidden = !h.hidden;
      e.preventDefault();
      return;
    }
    if (e.key.length !== 1) return;
    var k = e.key.toLowerCase();
    var el = document.querySelector('[data-key="' + k + '"]');
    if (el) {
      e.preventDefault();
      el.click();
      return;
    }
    // The inbox: j and k move between rows; Enter opens the one in focus.
    var rows = Array.prototype.slice.call(document.querySelectorAll("a.qrow"));
    if (rows.length && (k === "j" || k === "k")) {
      var i = rows.indexOf(document.activeElement);
      i = k === "j" ? Math.min(i + 1, rows.length - 1) : Math.max(i - 1, 0);
      rows[i].focus();
      e.preventDefault();
    }
  });
})();
