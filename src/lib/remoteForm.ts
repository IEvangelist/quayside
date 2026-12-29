/**
 * Add Remote Engine's form: what someone typed, checked in the backend's words, and what the test
 * depends on. Loaded with the dialog, not at startup.
 */
import { t } from "./i18n";
import type { Draft, Identity, RemoteKind, RemoteView, SshHost } from "./remoteEngines";
/** `build-box`, `dev@build-box`, `ssh://dev@build-box:2222`, `[::1]:2222`: the parts, as the backend reads them. */
export function parseTyped(raw: string): { user: string | null; host: string; port: number | null } {
  let text = raw.trim().replace(/^ssh:\/\//i, "");
  text = text.split("/")[0] ?? "";
  const at = text.lastIndexOf("@");
  const user = at >= 0 ? text.slice(0, at) : null;
  const rest = at >= 0 ? text.slice(at + 1) : text;
  const v6 = rest.match(/^\[([^\]]+)\](?::(\d+))?$/);
  if (v6) return { user: user || null, host: v6[1], port: v6[2] ? Number(v6[2]) : null };
  const colons = (rest.match(/:/g) ?? []).length;
  if (colons === 1) {
    const [host, port] = rest.split(":");
    return { user: user || null, host, port: /^\d+$/.test(port) ? Number(port) : null };
  }
  return { user: user || null, host: rest, port: null };
}

/** A name for an engine on `host`: its first label, or the whole of an IPv4 address, in the letters names take. */
export function defaultName(host: string): string {
  const bare = host.trim().replace(/^\[|\]$/g, "");
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(bare)) return bare;
  if (bare.includes(":")) return "remote";
  const first = bare.split(/[.%]/)[0] ?? "";
  const cleaned = first.replace(/[^A-Za-z0-9_.-]/g, "-").replace(/^[^A-Za-z0-9]+/, "").slice(0, 40);
  return cleaned || "remote";
}

/** Why a name won't do, in the backend's words. */
export function nameProblem(name: string, taken: string[]): string | null {
  const n = name.trim();
  if (!n) return t("remoteForm.name.missing", "Give the engine a name, like {{example}}.", { example: "build-box" });
  if (n.length > 40) return t("remoteForm.name.tooLong", "Keep the name to 40 characters.");
  if (!/^[A-Za-z0-9][A-Za-z0-9_.-]*$/.test(n)) return t("remoteForm.name.invalid", "Names use letters, digits, -, _ and ., and start with a letter or digit.");
  if (taken.some((other) => other.toLowerCase() === n.toLowerCase())) return t("remoteForm.name.taken", "There's already a remote engine called {{name}}. Choose another name.", { name: n });
  return null;
}

/** Why a host won't do, in the backend's words. */
export function hostProblem(host: string): string | null {
  const h = host.trim();
  if (!h) return t("remoteForm.host.missing", "Enter the host's name or address.");
  if (h.startsWith("-")) return t("remoteForm.host.hyphen", "A host can't start with a hyphen.");
  const bare = h.replace(/^\[(.*)\]$/, "$1");
  if (bare.includes(":")) return /^[0-9A-Fa-f:.]+(%[A-Za-z0-9_.-]+)?$/.test(bare) ? null : t("remoteForm.host.notIpv6", "\"{{host}}\" isn't an IPv6 address.", { host: h });
  if (!/^[A-Za-z0-9_.-]+$/.test(bare)) return t("remoteForm.host.invalid", "\"{{host}}\" isn't a host name. Use letters, digits, -, _ and dots, or an address.", { host: h });
  return null;
}

/** Why a user name won't do. */
export function userProblem(user: string): string | null {
  const u = user.trim();
  if (!u) return null;
  if (u.length > 64 || u.startsWith("-") || !/^[A-Za-z0-9_.-]+$/.test(u)) return t("remoteForm.user.invalid", "User names use letters, digits, -, _ and ., and can't start with a hyphen.");
  return null;
}

/** Why a port won't do. */
export function portProblem(port: string): string | null {
  const p = port.trim();
  if (!p) return null;
  if (!/^\d+$/.test(p) || Number(p) < 1 || Number(p) > 65535) return t("remoteForm.port.outOfRange", "Ports run from 1 to 65535.");
  return null;
}

/** A fingerprint split for reading aloud and comparing by eye: `SHA256:` then blocks of eight. */
export function fingerprintGroups(fingerprint: string): string[] {
  const [scheme, body] = fingerprint.includes(":") ? [fingerprint.slice(0, fingerprint.indexOf(":") + 1), fingerprint.slice(fingerprint.indexOf(":") + 1)] : ["", fingerprint];
  return [scheme, ...(body.match(/.{1,8}/g) ?? [])].filter(Boolean);
}

/** Where sshd keeps its host key of this type, for comparing fingerprints on the host itself. */
export function hostKeyFile(keyType: string): string {
  if (keyType === "RSA") return "/etc/ssh/ssh_host_rsa_key.pub";
  if (keyType === "ECDSA") return "/etc/ssh/ssh_host_ecdsa_key.pub";
  return "/etc/ssh/ssh_host_ed25519_key.pub";
}

// ───────────── The form ─────────────

export interface RemoteForm {
  kind: RemoteKind;
  host: string;
  user: string;
  port: string;
  auth: Identity["kind"];
  key: string;
  name: string;
  /** Whether the name was typed, so choosing another host doesn't replace it. */
  named: boolean;
}

export function formFor(edit: RemoteView | null): RemoteForm {
  if (!edit) return { kind: "docker", host: "", user: "", port: "", auth: "agent", key: "", name: "", named: false };
  return {
    kind: edit.kind,
    host: edit.host,
    user: edit.user ?? "",
    port: edit.port == null ? "" : String(edit.port),
    auth: edit.identity.kind,
    key: edit.identity.kind === "key" ? edit.identity.path : "",
    name: edit.name,
    named: true,
  };
}

/** The name the engine gets: the one typed, else one from the host. */
export function nameOf(form: RemoteForm): string {
  return form.named ? form.name.trim() : defaultName(form.host);
}

export function draftOf(form: RemoteForm): Draft {
  const port = form.port.trim();
  return {
    name: nameOf(form),
    kind: form.kind,
    host: form.host.trim(),
    user: form.user.trim() || null,
    port: port ? Number(port) : null,
    identity: form.auth === "key" ? { kind: "key", path: form.key.trim() } : { kind: "agent" },
  };
}

/** What a test's result depends on: everything but the name. */
export function connectionOf(form: RemoteForm): string {
  const d = draftOf(form);
  return JSON.stringify([d.kind, d.host.toLowerCase(), d.user, d.port, d.identity]);
}

export type FormField = "host" | "user" | "port" | "key" | "name";

/** What's wrong with each field, in the order the form shows them. */
export function formProblems(form: RemoteForm, taken: string[]): Partial<Record<FormField, string>> {
  const found: Partial<Record<FormField, string>> = {
    host: hostProblem(form.host) ?? undefined,
    user: userProblem(form.user) ?? undefined,
    port: portProblem(form.port) ?? undefined,
    key: form.auth === "key" && !form.key.trim() ? t("remoteForm.key.missing", "Choose the key file, or use the SSH agent.") : undefined,
    name: form.host.trim() || form.named ? (nameProblem(nameOf(form), taken) ?? undefined) : undefined,
  };
  return Object.fromEntries(Object.entries(found).filter(([, v]) => v)) as Partial<Record<FormField, string>>;
}

/** Fills the form from what a pasted or typed host holds: `ssh://dev@build-box:2222` sets the user and port too. */
export function withTypedHost(form: RemoteForm, typed: string): RemoteForm {
  const parsed = parseTyped(typed);
  return {
    ...form,
    host: parsed.host,
    user: parsed.user ?? form.user,
    port: parsed.port == null ? form.port : String(parsed.port),
  };
}

/** Whether a host as typed carries more than the host: a user, a port or a scheme. */
export function typedHasParts(typed: string): boolean {
  const t = typed.trim();
  if (/^ssh:\/\//i.test(t) || t.includes("@")) return true;
  return /^\[[^\]]+\]:\d+$/.test(t) || /^[^:\s]+:\d+$/.test(t);
}

/** What `~/.ssh/config` says for an alias, in a sentence, for the Host field. */
export function aliasSentence(host: SshHost): string | null {
  const parts = [
    host.hostName && host.hostName !== host.alias ? t("remoteForm.alias.hostName", "goes to {{host}}", { host: host.hostName }) : null,
    host.user ? t("remoteForm.alias.user", "as {{user}}", { user: host.user }) : null,
    host.port ? t("remoteForm.alias.port", "on port {{port}}", { port: String(host.port) }) : null,
    host.identityFile ? t("remoteForm.alias.identityFile", "with {{file}}", { file: host.identityFile }) : null,
    host.proxyJump ? t("remoteForm.alias.proxyJump", "through {{jump}}", { jump: host.proxyJump }) : null,
  ].filter(Boolean);
  return parts.length ? t("remoteForm.alias.sentence", "From your SSH config: {{alias}} {{details}}.", { alias: host.alias, details: parts.join(", ") }) : null;
}
