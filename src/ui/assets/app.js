// fbrain ui: the only script. Every page works without it.
"use strict";

// A choice in a form that says data-autosubmit saves as soon as it changes; the Save button is
// still there for anyone without scripts.
document.querySelectorAll("form[data-autosubmit]").forEach(function (form) {
  form.addEventListener("change", function () {
    form.requestSubmit();
  });
});
