// Pages the accessibility audit's focus check has to judge right, each with one control to Tab to.
// `node e2e/a11y-demo.mjs --self-test` runs them, and the audit runs them before any Tab walk, so a
// focus check that stops catching a ring cut off by its parent fails the run rather than passing it.

/** The ring each page's control draws when focused, as Quayside's `:focus-visible` rule draws it. */
export const FOCUS_STYLE = `
  body { margin: 0; padding: 40px; font: 14px system-ui; }
  :focus { outline: 2px solid #c2185b; outline-offset: 2px; }
  a { display: block; }
  pre { margin: 0; }
`;

/**
 * `visible`: whether the check should find the control's ring showing. `cutBy`: for one that doesn't
 * show, what the check should name as having cut it off (null when there's no ring to cut).
 */
export const focusCases = [
  { id: "ring-around-a-button", html: `<button>Save</button>`, visible: true },
  { id: "no-ring", html: `<button style="outline: none">Save</button>`, visible: false, cutBy: null },
  // The sidebar's links in 0.12 (B15): each in a box of its own size that clips what overflows it.
  { id: "ring-cut-by-a-clip", html: `<div class="fold" style="overflow: clip; width: 200px"><a href="#images">Images</a></div>`, visible: false, cutBy: /div\.fold/ },
  { id: "ring-drawn-inside-a-clip", html: `<div style="overflow: clip; width: 200px"><a href="#images" style="outline-offset: -2px">Images</a></div>`, visible: true },
  { id: "clip-margin-with-room", html: `<div style="overflow: clip; overflow-clip-margin: 4px; width: 200px"><a href="#images">Images</a></div>`, visible: true },
  { id: "shadow-ring-cut-by-a-clip", html: `<div class="fold" style="overflow: clip; width: 200px"><a href="#images" style="outline: none; box-shadow: 0 0 0 2px #c2185b">Images</a></div>`, visible: false, cutBy: /div\.fold/ },
  // Deploy's code blocks in 0.12 (B19): the block takes focus inside the scroller that holds it.
  { id: "ring-cut-by-a-scroller", html: `<span class="code" style="display: block; width: 200px; overflow-x: auto"><pre tabindex="0">aspire deploy --environment production</pre></span>`, visible: false, cutBy: /span\.code/ },
  { id: "scroller-takes-focus", html: `<span tabindex="0" style="display: block; width: 200px; overflow-x: auto"><pre>aspire deploy --environment production</pre></span>`, visible: true },
  { id: "one-side-cut", html: `<div style="overflow: hidden; padding: 10px 0"><button>Save</button></div>`, visible: true },
  { id: "escapes-to-its-containing-block", html: `<div style="position: relative; height: 80px"><div style="overflow: hidden; height: 10px"><button style="position: absolute; top: 30px; left: 20px">Save</button></div></div>`, visible: true },
];
