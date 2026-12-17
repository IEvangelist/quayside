// Applies saved appearance before the first paint, so the window opens in the right theme,
// accent, density and sidebar width instead of correcting itself once the app loads.
try {
  var p = JSON.parse(localStorage.getItem("berth.preferences.v1") || "{}");
  var root = document.documentElement;
  ["theme", "accent", "density", "motion"].forEach(function (key) {
    if (typeof p[key] === "string") root.dataset[key] = p[key];
  });
  var narrow = window.matchMedia("(max-width: 860px)").matches;
  root.dataset.sidebar = narrow || p.sidebarCollapsed ? "rail" : "full";
} catch (e) {}
