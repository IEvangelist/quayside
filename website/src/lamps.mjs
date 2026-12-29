// Status lamps for engine support, shared by the markdown plugin (static HTML) and the React site.
// The shape carries the meaning as well as the color (DESIGN.md, The Lamp Rule).
export const lampIcons = {
  yes: '<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>',
  built:
    '<path d="M10.1 2.182a10 10 0 0 1 3.8 0"/><path d="M13.9 21.818a10 10 0 0 1-3.8 0"/><path d="M17.609 3.721a10 10 0 0 1 2.69 2.7"/><path d="M2.182 13.9a10 10 0 0 1 0-3.8"/><path d="M20.279 17.609a10 10 0 0 1-2.7 2.69"/><path d="M21.818 10.1a10 10 0 0 1 0 3.8"/><path d="M3.721 6.391a10 10 0 0 1 2.7-2.69"/><path d="M6.391 20.279a10 10 0 0 1-2.69-2.7"/><circle cx="12" cy="12" r="2.5" fill="currentColor" stroke="none"/>',
  unverified: '<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>',
  no: '<circle cx="12" cy="12" r="10"/><path d="m15 9-6 6"/><path d="m9 9 6 6"/>',
  planned: '<circle cx="12" cy="12" r="10"/>',
};

export const lampTone = { yes: "ok", built: "info", unverified: "warn", no: "danger", planned: "idle" };

export const engines = [
  { kind: "wslc", name: "WSL Containers", short: "WSL", logo: "brands/wsl.png" },
  { kind: "docker", name: "Docker Engine", short: "Docker", logo: null },
  { kind: "podman", name: "Podman", short: "Podman", logo: null },
  { kind: "apple", name: "Apple Containers", short: "Apple", logo: "brands/apple-container.png" },
];

// The compatibility matrix's columns: the engines above, then Windows containers, which run Windows images beside them.
export const matrixEngines = [...engines, { kind: "windows", name: "Windows Containers", short: "Windows", logo: null }];


export function lampSvg(status, size = 16) {
  return `<svg class="lamp-icon" width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${lampIcons[status] ?? lampIcons.planned}</svg>`;
}
