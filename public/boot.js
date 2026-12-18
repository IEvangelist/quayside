// Quayside was called Berth. Its saved state comes along once, under the new key names.
try {
  var legacy = [];
  for (var i = 0; i < localStorage.length; i++) {
    var key = localStorage.key(i);
    if (key && key.indexOf("berth.") === 0) legacy.push(key);
  }
  legacy.forEach(function (key) {
    var renamed = "quayside." + key.slice("berth.".length);
    if (localStorage.getItem(renamed) === null) localStorage.setItem(renamed, localStorage.getItem(key));
    localStorage.removeItem(key);
  });
} catch (e) {}
// Applies saved appearance before the first paint, so the window opens in the right theme,
// palette, accent, density, text size, fonts and sidebar width instead of correcting itself once
// the app loads. Mirrors applyAppearance in src/lib/preferences.tsx.
try {
  var p = JSON.parse(localStorage.getItem("quayside.preferences.v1") || "{}");
  var root = document.documentElement;
  ["theme", "palette", "accent", "density", "motion"].forEach(function (key) {
    if (typeof p[key] === "string") root.dataset[key] = p[key];
  });
  if (typeof p.textScale === "number") root.dataset.scale = String(p.textScale);
  if (!root.dataset.accent) root.dataset.accent = "pinkink";
  root.dataset.reach = typeof p.accentReach === "string" ? p.accentReach : "tinted";
  var stack = function (role, family) {
    var generic = role === "mono" ? "ui-monospace, monospace" : role === "prose" && /georgia|charter|cambria|serif|merriweather|literata|palatino|iowan/i.test(family) ? "serif" : "system-ui, sans-serif";
    return '"' + String(family).replace(/"/g, "") + '", ' + generic;
  };
  if (p.fontUi) {
    root.style.setProperty("--font-ui", stack("ui", p.fontUi));
    root.style.setProperty("--font-display", stack("ui", p.fontUi));
  }
  if (p.fontMono) {
    root.style.setProperty("--font-mono", stack("mono", p.fontMono));
    root.style.setProperty("--mono-weight", "400");
  }
  if (p.fontProse) root.style.setProperty("--font-prose", stack("prose", p.fontProse));
  // The window's first color, before any stylesheet loads.
  var canvas = { harbor: ["#ebeff5", "#141b25"], graphite: ["#f0f0f0", "#1c1c1c"], linen: ["#f2efe9", "#201c18"], sage: ["#edf1ec", "#191e1a"], dusk: ["#f0eef5", "#1c1922"], ink: ["#edf2f7", "#0c090e"], mondrian: ["#f0f0f6", "#17172a"], midnight: ["#f5f6f8", "#0f1114"], contrast: ["#ffffff", "#000000"] }[p.palette];
  if (canvas) root.style.background = "light-dark(" + canvas[0] + ", " + canvas[1] + ")";
  var narrow = window.matchMedia("(max-width: 860px)").matches;
  root.dataset.sidebar = narrow || p.sidebarCollapsed ? "rail" : "full";
} catch (e) {}
