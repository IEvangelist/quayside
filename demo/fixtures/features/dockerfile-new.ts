/**
 * New Dockerfile (docs/specs/dockerfile-editor.md, "New Dockerfile"): the Save dialog answers
 * C:\src\landing\Dockerfile, or `Dockerfile` in the folder it was offered, and Create writes an empty
 * file to the demo's Dockerfile store, where the workbench reads it back.
 */
import type { EngineErrorPayload } from "../../../src/lib/api";
import type { Created } from "../../../src/lib/newDockerfile";
import { demoCheck } from "../craft";
import { demoDockerfiles } from "../dockerfileStore";
import { saveAnswers, type Handler } from "../plumbing";
import { scenario } from "../world";

export const scenarios = {
  "dockerfile-new-existing": "C:\\src\\landing has a Dockerfile already, so New Dockerfile opens it instead of writing over it.",
  "dockerfile-new-error": "Writing the folder fails: the drive it's on went away.",
};

const LANDING = "C:\\src\\landing";
if (scenario === "dockerfile-new-existing") demoDockerfiles.set(`${LANDING}\\Dockerfile`, "FROM nginx:1.29-alpine\nCOPY public/ /usr/share/nginx/html/\n");

saveAnswers.push((options) => (options.title === "Save the new Dockerfile" ? `${LANDING}\\Dockerfile` : undefined));

function create(folder: string, name: string): Created {
  if (scenario === "dockerfile-new-error") throw { code: "io", message: `Quayside couldn't create ${name}: the device is not ready.`, detail: null } satisfies EngineErrorPayload;
  const path = `${folder.replace(/[\\/]+$/, "")}\\${name}`;
  const there = [...demoDockerfiles.keys()].find((p) => p.toLowerCase() === path.toLowerCase());
  if (there) return { kind: "exists", path: there };
  demoDockerfiles.set(path, "");
  return { kind: "created", check: demoCheck(path, "") };
}

export const handlers: Record<string, Handler> = {
  craft_dockerfile_create: (a) => create(String(a.folder), String(a.name)),
};
