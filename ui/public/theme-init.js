// Applies the saved appearance before first paint so light mode never flashes dark.
(function () {
  try {
    var key = "pertisk-kcni-appearance";
    var q = new URLSearchParams(location.search).get("theme");
    if (q === "light" || q === "dark") localStorage.setItem(key, q);
    if (localStorage.getItem(key) === "light") {
      var r = document.documentElement;
      r.classList.remove("dark");
      r.classList.add("light");
    }
  } catch (e) {
    /* storage disabled */
  }
})();
