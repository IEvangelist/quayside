import type { AskContext, AskSubject } from "./ai";
import { t } from "./i18n";

/** What Ask Quayside knows about the page a question is asked on (lib/ask.ts has the dock's state). Loaded with the dock. */

const PAGES: [RegExp, () => string][] = [
  [/^\/containers\/.+/, () => t("askContext.pages.container", "Container")],
  [/^\/containers/, () => t("askContext.pages.containers", "Containers")],
  [/^\/images\/.+/, () => t("askContext.pages.image", "Image")],
  [/^\/images/, () => t("askContext.pages.images", "Images")],
  [/^\/apps\/.+/, () => t("askContext.pages.app", "App")],
  [/^\/apps/, () => t("askContext.pages.apps", "Apps")],
  [/^\/builds\/.+/, () => t("askContext.pages.build", "Build")],
  [/^\/builds/, () => t("askContext.pages.builds", "Builds")],
  [/^\/volumes\/.+/, () => t("askContext.pages.volume", "Volume")],
  [/^\/volumes/, () => t("askContext.pages.volumes", "Volumes")],
  [/^\/networks\/.+/, () => t("askContext.pages.network", "Network")],
  [/^\/networks/, () => t("askContext.pages.networks", "Networks")],
  [/^\/storage/, () => t("askContext.pages.storage", "Storage")],
  [/^\/security/, () => t("askContext.pages.security", "Security")],
  [/^\/explore/, () => t("askContext.pages.explore", "Explore")],
  [/^\/tests\/.+/, () => t("askContext.pages.testSession", "Test session")],
  [/^\/tests/, () => t("askContext.pages.tests", "Tests")],
  [/^\/deploy/, () => t("askContext.pages.deploy", "Deploy")],
  [/^\/ai/, () => t("askContext.pages.ai", "AI")],
  [/^\/diagnostics/, () => t("askContext.pages.diagnostics", "Diagnostics")],
  [/^\/settings/, () => t("askContext.pages.settings", "Settings")],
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
  // i18n-ignore: product name
  const page = PAGES.find(([pattern]) => pattern.test(pathname))?.[1]() ?? "Quayside";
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
  return s
    ? t("askContext.contextLabel.subject", "{{page}} {{name}}", { page: context.page, name: s.name })
    : t("askContext.contextLabel.page", "{{page}} page", { page: context.page });
}

/** Whether a follow-up was asked somewhere else than the last question, so the model is told. */
export function sameContext(a: AskContext | null, b: AskContext): boolean {
  return !!a && a.page === b.page && a.subject?.kind === b.subject?.kind && a.subject?.id === b.subject?.id;
}

/** A follow-up as sent: the question, plus where it was asked when that changed. */
export function followUpText(question: string, context: AskContext, previous: AskContext | null): string {
  if (sameContext(previous, context)) return question;
  const s = context.subject;
  // i18n-ignore-start: what the model reads with a follow-up, never shown; the prompt around it (src-tauri/src/ai/context.rs) is English
  const where = s ? `the ${context.page} page for ${s.kind} ${s.name}${s.id !== s.name ? ` (ID ${s.id})` : ""}` : `the ${context.page} page`;
  return `${question}\n\n(Asked from ${where}, ${context.route}.)`;
  // i18n-ignore-end
}

/** Questions worth one click, for what's on screen. */
export function starterQuestions(context: AskContext): string[] {
  const s = context.subject;
  if (s) {
    const n = s.name;
    switch (s.kind) {
      case "container":
        return [
          t("askContext.starterQuestions.containerHealthy", "Is {{name}} healthy?", { name: n }),
          t("askContext.starterQuestions.containerSlow", "Why is {{name}} slow?", { name: n }),
          t("askContext.starterQuestions.containerReach", "Can {{name}} reach the services it needs?", { name: n }),
        ];
      case "app":
        return [
          t("askContext.starterQuestions.appRunning", "Why isn't everything in {{name}} running?", { name: n }),
          t("askContext.starterQuestions.appReady", "Is {{name}} ready for everyday use?", { name: n }),
          t("askContext.starterQuestions.appMemory", "Which service in {{name}} uses the most memory?", { name: n }),
        ];
      case "image":
        return [
          t("askContext.starterQuestions.imageSmaller", "How can I make {{name}} smaller?", { name: n }),
          t("askContext.starterQuestions.imageSafe", "Is {{name}} safe to run?", { name: n }),
          t("askContext.starterQuestions.imageUsers", "What uses {{name}}?", { name: n }),
        ];
      case "build":
        return [
          t("askContext.starterQuestions.buildSmaller", "How can I make this image smaller?"),
          t("askContext.starterQuestions.buildSlow", "Why did this build take so long?"),
          t("askContext.starterQuestions.buildFailed", "Why did this build fail?"),
        ];
      case "volume":
        return [
          t("askContext.starterQuestions.volumeDelete", "What uses {{name}}, and is it safe to delete?", { name: n }),
          t("askContext.starterQuestions.volumeSpace", "How much space does {{name}} take?", { name: n }),
        ];
      case "network":
        return [
          t("askContext.starterQuestions.networkContainers", "Which containers are on {{name}}?", { name: n }),
          t("askContext.starterQuestions.networkReach", "Can the containers on {{name}} reach each other?", { name: n }),
        ];
    }
  }
  // The page's name as askContext gave it, in the window's language.
  switch (context.page) {
    case t("askContext.pages.storage", "Storage"):
      return [
        t("askContext.starterQuestions.freeUp", "Free up 10 GB"),
        t("askContext.starterQuestions.storageMost", "What's taking the most space?"),
        t("askContext.starterQuestions.storageUnused", "Which images haven't been used in a while?"),
      ];
    case t("askContext.pages.containers", "Containers"):
      return [
        t("askContext.starterQuestions.containersMemory", "Which containers use the most memory?"),
        t("askContext.starterQuestions.containersRestarting", "Why do my containers keep restarting?"),
        t("askContext.starterQuestions.attention", "What needs my attention?"),
      ];
    case t("askContext.pages.images", "Images"):
      return [t("askContext.starterQuestions.imagesDelete", "Which images can I delete?"), t("askContext.starterQuestions.imagesLargest", "Which images are the largest, and why?")];
    case t("askContext.pages.apps", "Apps"):
      return [t("askContext.starterQuestions.appsRunning", "Which apps aren't fully running, and why?"), t("askContext.starterQuestions.webReachDb", "Why can't web reach db?")];
    case t("askContext.pages.security", "Security"):
      return [
        t("askContext.starterQuestions.securityFirst", "Which vulnerabilities should I fix first?"),
        t("askContext.starterQuestions.securityRisk", "Which running containers are most at risk?"),
      ];
    case t("askContext.pages.builds", "Builds"):
      return [t("askContext.starterQuestions.buildsFailed", "Why did my last build fail?"), t("askContext.starterQuestions.buildsFaster", "How can I make my builds faster?")];
    default:
      return [
        t("askContext.starterQuestions.attention", "What needs my attention?"),
        t("askContext.starterQuestions.freeUp", "Free up 10 GB"),
        t("askContext.starterQuestions.webReachDb", "Why can't web reach db?"),
      ];
  }
}
