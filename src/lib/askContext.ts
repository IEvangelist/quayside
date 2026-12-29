import type { AskContext, AskSubject } from "./ai";

/** What Ask Quayside knows about the page a question is asked on (lib/ask.ts has the dock's state). Loaded with the dock. */

const PAGES: [RegExp, string][] = [
  [/^\/containers\/.+/, "Container"],
  [/^\/containers/, "Containers"],
  [/^\/images\/.+/, "Image"],
  [/^\/images/, "Images"],
  [/^\/apps\/.+/, "App"],
  [/^\/apps/, "Apps"],
  [/^\/builds\/.+/, "Build"],
  [/^\/builds/, "Builds"],
  [/^\/volumes\/.+/, "Volume"],
  [/^\/volumes/, "Volumes"],
  [/^\/networks\/.+/, "Network"],
  [/^\/networks/, "Networks"],
  [/^\/storage/, "Storage"],
  [/^\/security/, "Security"],
  [/^\/explore/, "Explore"],
  [/^\/tests\/.+/, "Test session"],
  [/^\/tests/, "Tests"],
  [/^\/deploy/, "Deploy"],
  [/^\/ai/, "AI"],
  [/^\/diagnostics/, "Diagnostics"],
  [/^\/settings/, "Settings"],
];

const SUBJECTS: Record<string, AskSubject["kind"]> = {
  containers: "container",
  apps: "app",
  images: "image",
  volumes: "volume",
  networks: "network",
  builds: "build",
};

/**
 * The page a question is asked on and the object in view, from the route. `name` turns an ID
 * into the name people see (a container's ID into its name); without it the ID stands in.
 */
export function askContext(pathname: string, search = "", name?: (kind: AskSubject["kind"], id: string) => string | undefined): AskContext {
  const page = PAGES.find(([pattern]) => pattern.test(pathname))?.[1] ?? "Quayside";
  const [section, raw] = pathname.split("/").filter(Boolean);
  const kind = section ? SUBJECTS[section] : undefined;
  let id: string | null = null;
  if (kind && raw) {
    try {
      id = decodeURIComponent(raw);
    } catch {
      id = raw;
    }
  }
  const subject: AskSubject | null = kind && id ? { kind, id, name: name?.(kind, id) || id } : null;
  return { page, route: `${pathname}${search}`, subject };
}

/** "Container api", or the page: what the dock says a question will be about. */
export function contextLabel(context: AskContext): string {
  const s = context.subject;
  return s ? `${context.page} ${s.name}` : `${context.page} page`;
}

/** Whether a follow-up was asked somewhere else than the last question, so the model is told. */
export function sameContext(a: AskContext | null, b: AskContext): boolean {
  return !!a && a.page === b.page && a.subject?.kind === b.subject?.kind && a.subject?.id === b.subject?.id;
}

/** A follow-up as sent: the question, plus where it was asked when that changed. */
export function followUpText(question: string, context: AskContext, previous: AskContext | null): string {
  if (sameContext(previous, context)) return question;
  const s = context.subject;
  const where = s ? `the ${context.page} page for ${s.kind} ${s.name}${s.id !== s.name ? ` (ID ${s.id})` : ""}` : `the ${context.page} page`;
  return `${question}\n\n(Asked from ${where}, ${context.route}.)`;
}

/** Questions worth one click, for what's on screen. */
export function starterQuestions(context: AskContext): string[] {
  const s = context.subject;
  if (s) {
    const n = s.name;
    switch (s.kind) {
      case "container":
        return [`Is ${n} healthy?`, `Why is ${n} slow?`, `Can ${n} reach the services it needs?`];
      case "app":
        return [`Why isn't everything in ${n} running?`, `Is ${n} ready for everyday use?`, `Which service in ${n} uses the most memory?`];
      case "image":
        return [`How can I make ${n} smaller?`, `Is ${n} safe to run?`, `What uses ${n}?`];
      case "build":
        return ["How can I make this image smaller?", "Why did this build take so long?", "Why did this build fail?"];
      case "volume":
        return [`What uses ${n}, and is it safe to delete?`, `How much space does ${n} take?`];
      case "network":
        return [`Which containers are on ${n}?`, `Can the containers on ${n} reach each other?`];
    }
  }
  switch (context.page) {
    case "Storage":
      return ["Free up 10 GB", "What's taking the most space?", "Which images haven't been used in a while?"];
    case "Containers":
      return ["Which containers use the most memory?", "Why do my containers keep restarting?", "What needs my attention?"];
    case "Images":
      return ["Which images can I delete?", "Which images are the largest, and why?"];
    case "Apps":
      return ["Which apps aren't fully running, and why?", "Why can't web reach db?"];
    case "Security":
      return ["Which vulnerabilities should I fix first?", "Which running containers are most at risk?"];
    case "Builds":
      return ["Why did my last build fail?", "How can I make my builds faster?"];
    default:
      return ["What needs my attention?", "Free up 10 GB", "Why can't web reach db?"];
  }
}
