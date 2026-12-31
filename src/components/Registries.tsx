import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, CircleCheck, Copy, ExternalLink, KeyRound, LoaderCircle, LogOut, RefreshCw, Settings, Terminal, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Button as AriaButton, FieldError, Input, Label, Link, Menu, MenuItem, MenuTrigger, Popover, Separator, Text, TextField, ToggleButton, ToggleButtonGroup, type Key } from "react-aria-components";
import { useNavigate } from "react-router";
import { api, engineNames, type EngineErrorPayload, type Registry } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { T, t, useT, type Translate } from "../lib/i18n";
import { useReducedMotion } from "../lib/preferences";
import { requestSignIn } from "../lib/registry";
import { GitHubMark } from "./art";
import { Banner, Button } from "./ui";
import { FormDialog } from "./pageControls";

// i18n-ignore-start: provider names
/** Registry families, for pickers. Fixed hosts fill the server in; the rest give an example to follow. */
export const REGISTRY_PROVIDERS = [
  { id: "hub", label: "Docker Hub", server: "docker.io", example: "" },
  { id: "github", label: "GitHub", server: "ghcr.io", example: "" },
  { id: "azure", label: "Azure", server: "", example: "myregistry.azurecr.io" },
  { id: "aws", label: "AWS", server: "", example: "123456789012.dkr.ecr.us-east-1.amazonaws.com" },
  { id: "google", label: "Google Cloud", server: "", example: "us-docker.pkg.dev" },
  { id: "quay", label: "Quay", server: "quay.io", example: "" },
  { id: "other", get label() { return t("registries.provider.otherLabel", "Other"); }, server: "", get example() { return t("registries.provider.otherExample", "registry.example.com or localhost:5000"); } },
] as const;
// i18n-ignore-end

export type RegistryProviderId = (typeof REGISTRY_PROVIDERS)[number]["id"];

/** A host as people type it (`https://ghcr.io/owner`), reduced to what engines sign in to. */
export function registryHost(input: string): string {
  return input.trim().replace(/^https?:\/\//, "").split("/")[0].toLowerCase();
}

export function providerOf(server: string): RegistryProviderId {
  const host = registryHost(server);
  if (!host || host === "docker.io" || host === "index.docker.io") return "hub";
  if (host === "ghcr.io") return "github";
  if (host === "quay.io") return "quay";
  const cli = signInCli(host);
  if (cli === SIGN_IN_CLIS.az) return "azure";
  if (cli === SIGN_IN_CLIS.aws) return "aws";
  if (cli === SIGN_IN_CLIS.gcloud) return "google";
  return "other";
}

/** Buttons for each registry family; picking one fills in or suggests the server. */
export function ProviderPicker({ value, onChange }: { value: RegistryProviderId; onChange: (provider: (typeof REGISTRY_PROVIDERS)[number]) => void }) {
  const t = useT();
  return (
    <ToggleButtonGroup
      className="provider-picker"
      aria-label={t("registries.provider.label", "Registry provider")}
      selectionMode="single"
      disallowEmptySelection
      selectedKeys={[value]}
      onSelectionChange={(keys) => {
        const picked = REGISTRY_PROVIDERS.find((p) => p.id === [...keys][0]);
        if (picked) onChange(picked);
      }}
    >
      {REGISTRY_PROVIDERS.map((p) => (
        <ToggleButton key={p.id} id={p.id} className="provider-option">
          {p.label}
        </ToggleButton>
      ))}
    </ToggleButtonGroup>
  );
}

/** How a sign-in was made, as its Settings row says it: "Signed in as ana with the GitHub CLI." */
export function signInHint(r: Registry): string {
  if (r.source === "docker-config") return t("registries.signInHint.dockerCli", "Signed in with the docker CLI.");
  const cli = r.source in SIGN_IN_CLIS ? SIGN_IN_CLIS[r.source as keyof typeof SIGN_IN_CLIS] : null;
  if (cli) {
    if (r.source === "gh" && r.username) return t("registries.signInHint.cliAs", "Signed in as {{username}} with the {{cli}}.", { username: r.username, cli: cli.name });
    return signInExpires(r)
      ? t("registries.signInHint.cliExpires", "Signed in with the {{cli}}. The token expires after a few hours; sign in again when pulls or pushes start failing.", { cli: cli.name })
      : t("registries.signInHint.cli", "Signed in with the {{cli}}.", { cli: cli.name });
  }
  return r.username ? t("registries.signInHint.as", "Signed in as {{username}}.", { username: r.username }) : t("registries.signInHint.plain", "Signed in.");
}

/** GitHub CLI tokens last until revoked; the cloud ones expire within hours. */
export const signInExpires = (r: Registry) => r.source in SIGN_IN_CLIS && r.source !== "gh";

/** A face for a sign-in: the GitHub avatar for GitHub accounts, otherwise initials. */
function AccountAvatar({ entry, size }: { entry: Registry; size: number }) {
  const [failed, setFailed] = useState(false);
  const github = entry.server === "ghcr.io" && /^[a-z\d](?:[a-z\d-]{0,38})$/i.test(entry.username);
  const human = entry.username && !/^(AWS|oauth2accesstoken|0{8}-)/.test(entry.username);
  const letter = (human ? entry.username : entry.server).replace(/[^a-z\d]/gi, "").charAt(0).toUpperCase() || "?";
  return (
    <span className="account-avatar" style={{ width: size, height: size, fontSize: size * 0.45 }} aria-hidden="true">
      {github && !failed ? <img src={`https://avatars.githubusercontent.com/${entry.username}?s=${size * 2}`} alt="" width={size} height={size} onError={() => setFailed(true)} /> : letter}
    </span>
  );
}

/** The active engine's sign-in to `server`: an avatar that opens the account's details and actions. */
export function RegistryAccount({ server }: { server: string }) {
  const t = useT();
  const { active } = useEngine();
  const registries = useRegistries();
  const signOut = useSignOut();
  const again = useSignInAgain(server);
  const navigate = useNavigate();
  if (!active || registries.isPending) return null;
  const entry = registries.data?.find((r) => r.server === server);
  if (!entry) {
    return (
      <Button size="sm" variant="primary" icon={KeyRound} onPress={() => requestSignIn(server)}>
        {t("registries.account.signIn", "Sign In…")}
      </Button>
    );
  }
  // i18n-ignore: a product name, shown without "the "
  const cli = entry.source in SIGN_IN_CLIS ? SIGN_IN_CLIS[entry.source as keyof typeof SIGN_IN_CLIS].name : entry.source === "docker-config" ? "the docker CLI" : null;
  const human = entry.username && !/^(AWS|oauth2accesstoken|0{8}-)/.test(entry.username);
  const name = human ? entry.username : server;
  const busy = again.isPending || (signOut.isPending && signOut.variables === server);
  return (
    <MenuTrigger>
      <AriaButton className="account-trigger" aria-label={human ? t("registries.account.triggerAs", "Signed in to {{server}} as {{username}}. Account", { server, username: entry.username }) : t("registries.account.trigger", "Signed in to {{server}}. Account", { server })}>
        <AccountAvatar entry={entry} size={28} />
        {busy && <LoaderCircle className="account-busy lamp-spin" size={12} aria-hidden="true" />}
      </AriaButton>
      <Popover className="popover account-popover" placement="bottom end" offset={6}>
        <div className="account-card">
          <AccountAvatar entry={entry} size={40} />
          <div className="account-card-text">
            <p className="account-card-name truncate">{name}</p>
            <p className="account-card-meta">
              <CircleCheck size={12} aria-hidden="true" /> <T id="registries.signedIn" message="Signed in to {{server}}" values={{ server: <span className="mono">{server}</span> }} />
            </p>
          </div>
        </div>
        <dl className="account-facts">
          {cli && (
            <div>
              <dt>{t("registries.account.signedInWith", "Signed in with")}</dt>
              <dd>{cli.replace(/^the /, "")}</dd>
            </div>
          )}
          <div>
            <dt>{t("registries.account.tokenKeptBy", "Token kept by")}</dt>
            <dd>{engineNames[active.kind]}</dd>
          </div>
          {signInExpires(entry) && (
            <div>
              <dt>{t("registries.account.expires", "Expires")}</dt>
              <dd>{t("registries.account.expiresSoon", "After a few hours")}</dd>
            </div>
          )}
        </dl>
        <Menu
          className="menu account-menu"
          aria-label={t("registries.account.menu", "{{server}} account", { server })}
          onAction={(key: Key) => {
            if (key === "again") again.mutate();
            else if (key === "settings") navigate("/settings?section=registries");
            else if (key === "signout") signOut.mutate(server);
          }}
        >
          {signInExpires(entry) && (
            <MenuItem id="again" className="menu-item" textValue={t("registries.signInAgain", "Sign In Again")}>
              <RefreshCw size={16} aria-hidden="true" />
              <span className="menu-item-label">{t("registries.signInAgain", "Sign In Again")}</span>
            </MenuItem>
          )}
          <MenuItem id="settings" className="menu-item" textValue={t("registries.account.settings", "Registry Settings")}>
            <Settings size={16} aria-hidden="true" />
            <span className="menu-item-label">{t("registries.account.settings", "Registry Settings")}</span>
          </MenuItem>
          <Separator className="menu-separator" />
          <MenuItem id="signout" className="menu-item" data-danger textValue={t("registries.signOut", "Sign Out")}>
            <LogOut size={16} aria-hidden="true" />
            <span className="menu-item-label">{t("registries.signOut", "Sign Out")}</span>
          </MenuItem>
        </Menu>
      </Popover>
    </MenuTrigger>
  );
}
export function useRegistries() {
  const engine = useActiveKind();
  const { active } = useEngine();
  return useQuery({ queryKey: [engine, "registries"], queryFn: () => api.registries(engine), enabled: !!active });
}

export function useSignOut() {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: (server: string) => api.registryLogout(engine, server),
    onSuccess: (_, server) => {
      void queryClient.invalidateQueries({ queryKey: [engine, "registries"] });
      notify({ tone: "ok", title: t("registries.signedOut", "Signed out of {{server}}", { server }) }, "success");
    },
    onError: (e: EngineErrorPayload, server) => notify({ tone: "danger", title: t("registries.signOutFailed", "Couldn't sign out of {{server}}", { server }), description: e.message }, "failure"),
  });
}

export function SignOutButton({ server }: { server: string }) {
  const t = useT();
  const signOut = useSignOut();
  return (
    <Button size="sm" variant="quiet" icon={LogOut} isPending={signOut.isPending && signOut.variables === server} onPress={() => signOut.mutate(server)}>
      {t("registries.signOut", "Sign Out")}
    </Button>
  );
}

// i18n-ignore-start: CLI names and the commands they sign in with
export const SIGN_IN_CLIS = {
  gh: { name: "GitHub CLI", command: "gh auth login -s write:packages" },
  az: { name: "Azure CLI", command: "az login" },
  aws: { name: "AWS CLI", command: "aws configure sso" },
  gcloud: { name: "Google Cloud CLI", command: "gcloud auth login" },
} as const;
// i18n-ignore-end

/** Registries whose provider CLI can sign in for you, mirroring `sign_in_cli` in registry.rs. */
export function signInCli(server: string): (typeof SIGN_IN_CLIS)[keyof typeof SIGN_IN_CLIS] | null {
  const host = server.split(":")[0];
  if (host === "ghcr.io") return SIGN_IN_CLIS.gh;
  if ([".azurecr.io", ".azurecr.cn", ".azurecr.us"].some((s) => host.endsWith(s))) return SIGN_IN_CLIS.az;
  if (host === "public.ecr.aws" || (host.includes(".dkr.ecr.") && (host.endsWith(".amazonaws.com") || host.endsWith(".amazonaws.com.cn")))) return SIGN_IN_CLIS.aws;
  if (host === "gcr.io" || host.endsWith(".gcr.io") || host.endsWith("-docker.pkg.dev")) return SIGN_IN_CLIS.gcloud;
  return null;
}

function useSignInAgain(server: string) {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: () => api.registryLoginWithCli(engine, server),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: [engine, "registries"] });
      void queryClient.invalidateQueries({ queryKey: ["explore"] });
      notify({ tone: "ok", title: t("registries.signedInAgain", "Signed in to {{server}} again", { server }) }, "success");
    },
    onError: (e: EngineErrorPayload) => notify({ tone: "danger", title: t("registries.signInAgainFailed", "Couldn't sign in to {{server}}", { server }), description: e.message }, "failure"),
  });
}

/** Cloud tokens from a CLI expire after hours; this gets a fresh one without opening the dialog. */
export function SignInAgainButton({ server }: { server: string }) {
  const t = useT();
  const again = useSignInAgain(server);
  return (
    <Button size="sm" variant="quiet" icon={RefreshCw} isPending={again.isPending} onPress={() => again.mutate()}>
      {t("registries.signInAgain", "Sign In Again")}
    </Button>
  );
}
const tokenPages = (t: Translate): Record<string, { label: string; url: string }> => ({
  "docker.io": { label: t("registries.token.hubPage", "Create a Docker Hub token"), url: "https://app.docker.com/settings/personal-access-tokens" },
  "ghcr.io": { label: t("registries.token.githubPage", "Create a GitHub token"), url: "https://github.com/settings/tokens/new?scopes=write:packages&description=Quayside" },
  "quay.io": { label: t("registries.token.quayPage", "Create a Quay robot account"), url: "https://quay.io/organization/" },
});

const tokenHints = (t: Translate): Record<string, string> => ({
  "docker.io": t("registries.token.hubHint", "A Docker Hub personal access token, or your password."),
  "ghcr.io": t("registries.token.githubHint", "A personal access token with the write:packages scope."),
});

type GithubProgress = { stage: "starting" } | { stage: "code"; code: string; url: string } | { stage: "approved" };

/** Registry sign-in. The token goes straight to the engine and is never kept by Quayside. */
export function SignInDialog({ isOpen, initialServer, onClose }: { isOpen: boolean; initialServer: string; onClose: () => void }) {
  const t = useT();
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [server, setServer] = useState("");
  const [provider, setProvider] = useState<RegistryProviderId>("hub");
  const [username, setUsername] = useState("");
  const [secret, setSecret] = useState("");
  const [manual, setManual] = useState(false);
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);
  const [submitted, setSubmitted] = useState(false);
  const [github, setGithub] = useState<GithubProgress | null>(null);
  const job = useRef<string | null>(null);

  useEffect(() => {
    if (!isOpen) return;
    setServer(initialServer);
    setProvider(providerOf(initialServer));
    setUsername("");
    setSecret("");
    setManual(false);
    setError(null);
    setSubmitted(false);
    setGithub(null);
  }, [isOpen, initialServer]);

  const fixed = REGISTRY_PROVIDERS.find((p) => p.id === provider);
  const example = fixed?.example;
  const needsServer = provider !== "hub" && !registryHost(server);
  const host = registryHost(server) || "docker.io";
  const cli = manual ? null : signInCli(host);
  const isGithub = cli === SIGN_IN_CLIS.gh;
  const tokenPage = tokenPages(t)[host];

  const close = () => {
    if (job.current) void api.cancelJob(job.current);
    job.current = null;
    setPending(false);
    onClose();
  };

  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(open) => !open && close()}
      title={t("registries.dialog.title", "Sign In to a Registry")}
      submitLabel={isGithub ? t("registries.dialog.continueGithub", "Continue with GitHub") : cli ? t("registries.dialog.signInWith", "Sign In with {{cli}}", { cli: cli.name }) : t("registries.dialog.signIn", "Sign In")}
      isPending={pending}
      hideSubmit={!!github && github.stage !== "starting"}
      onSubmit={async () => {
        setSubmitted(true);
        if (needsServer) return false;
        if (!cli && (!username.trim() || !secret)) return false;
        setPending(true);
        setError(null);
        const jobId = isGithub ? `github-sign-in-${Date.now()}` : null;
        job.current = jobId;
        try {
          let signedIn: string;
          if (jobId) {
            setGithub({ stage: "starting" });
            signedIn = await api.registryLoginGithub(engine, jobId, (s) => setGithub(s.step === "code" ? { stage: "code", code: s.code, url: s.url } : { stage: "approved" }));
          } else {
            signedIn = cli ? await api.registryLoginWithCli(engine, host) : await api.registryLogin(engine, host, username, secret);
          }
          if (job.current !== jobId) return false;
          setSecret("");
          void queryClient.invalidateQueries({ queryKey: [engine, "registries"] });
          void queryClient.invalidateQueries({ queryKey: ["explore"] });
          notify({ tone: "ok", title: t("registries.signedIn", "Signed in to {{server}}", { server: signedIn }) }, "success");
          job.current = null;
          onClose();
          return true;
        } catch (e) {
          if (job.current !== jobId) return false;
          const err = e as EngineErrorPayload;
          if (err.code !== "cancelled") setError(err);
          setGithub(null);
          return false;
        } finally {
          if (job.current === jobId) {
            job.current = null;
            setPending(false);
          }
        }
      }}
    >
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title={t("registries.dialog.failed", "Sign-in failed")}>
          {error.message}
        </Banner>
      )}
      {github && github.stage !== "starting" ? (
        <DeviceCode progress={github} />
      ) : (
        <>
          <ProviderPicker
            value={provider}
            onChange={(p) => {
              setProvider(p.id);
              setManual(false);
              setError(null);
              // Keep a typed host that already belongs to this provider; otherwise start from its own.
              if (p.server || providerOf(server) !== p.id) setServer(p.server);
            }}
          />
          {fixed?.server || provider === "hub" ? null : (
            <TextField className="field" value={server} onChange={setServer} name="registry" autoFocus isInvalid={submitted && needsServer}>
              <Label className="field-label">{t("registries.dialog.registry", "Registry")}</Label>
              <Input className="input mono" placeholder={example || "registry.example.com"} spellCheck={false} autoComplete="off" />
              <FieldError className="field-error">{t("registries.dialog.registryMissing", "Enter the registry's host.")}</FieldError>
            </TextField>
          )}
          {cli ? (
            <div className="signin-method">
              <span className="signin-method-icon" aria-hidden="true">
                {isGithub ? <GitHubMark size={20} /> : <Terminal size={20} />}
              </span>
              <div>
                <p className="signin-method-title">{isGithub ? t("registries.dialog.githubTitle", "Sign in with your GitHub account") : t("registries.dialog.cliTitle", "Use your {{cli}} sign-in", { cli: cli.name })}</p>
                <p className="signin-method-body">
                  {isGithub ? (
                    t("registries.dialog.githubBody", "If the GitHub CLI isn't signed in, or can't use packages yet, you'll approve Quayside on github.com with a one-time code.")
                  ) : (
                    <T id="registries.dialog.cliBody" message="Quayside gets a token from the account it's signed in to. Run {{command}} first if it isn't." values={{ command: <span className="mono">{cli.command}</span> }} />
                  )}
                </p>
              </div>
            </div>
          ) : (
            <>
              <TextField className="field" value={username} onChange={setUsername} name="username" isInvalid={submitted && !username.trim()} autoFocus={!!initialServer} isRequired>
                <Label className="field-label">{t("registries.dialog.username", "Username")}</Label>
                <Input className="input" spellCheck={false} autoComplete="username" />
                <FieldError className="field-error">{t("registries.dialog.usernameMissing", "Enter your username.")}</FieldError>
              </TextField>
              <TextField className="field" value={secret} onChange={setSecret} name="secret" type="password" isInvalid={submitted && !secret} isRequired>
                <Label className="field-label">{t("registries.dialog.secret", "Password or access token")}</Label>
                <Input className="input" autoComplete="current-password" />
                <Text slot="description" className="field-description">
                  {tokenHints(t)[host] ?? t("registries.dialog.secretHint", "A password or access token from your registry.")} {t("registries.dialog.secretKeptBy", "{{engine}} keeps it; Quayside doesn't.", { engine: engineNames[engine] })}{" "}
                  {tokenPage && (
                    <Link className="link" onPress={() => void openUrl(tokenPage.url)}>
                      {tokenPage.label}
                    </Link>
                  )}
                </Text>
                <FieldError className="field-error">{t("registries.dialog.secretMissing", "Enter a password or access token.")}</FieldError>
              </TextField>
            </>
          )}
          {signInCli(host) && (
            <Link className="link signin-switch" onPress={() => (setManual(!manual), setError(null))}>
              {manual ? t("registries.dialog.useCli", "Use the {{cli}} instead", { cli: signInCli(host)!.name }) : t("registries.dialog.useToken", "Use an access token instead")}
            </Link>
          )}
        </>
      )}
    </FormDialog>
  );
}

/** The one-time code to enter on GitHub while the GitHub CLI waits for you to approve it. */
function DeviceCode({ progress }: { progress: Exclude<GithubProgress, { stage: "starting" }> }) {
  const t = useT();
  const [copied, setCopied] = useState(false);
  if (progress.stage === "approved") {
    return (
      <p className="device-status">
        <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {t("registries.device.approved", "Approved. Signing in to ghcr.io…")}
      </p>
    );
  }
  const copy = () => {
    void navigator.clipboard.writeText(progress.code);
    setCopied(true);
  };
  return (
    <div className="device-code">
      <p className="device-code-label">{t("registries.device.label", "Enter this code on GitHub")}</p>
      <output className="device-code-value mono" aria-label={t("registries.device.code", "One-time code {{code}}", { code: progress.code.split("").join(" ") })}>
        <ScrambledCode code={progress.code} />
      </output>
      <div className="device-code-actions">
        <Button
          variant="primary"
          icon={ExternalLink}
          onPress={() => {
            copy();
            void openUrl(progress.url);
          }}
        >
          {t("registries.device.copyAndOpen", "Copy Code and Open GitHub")}
        </Button>
        <Button variant="quiet" icon={copied ? Check : Copy} onPress={copy}>
          {copied ? t("registries.device.copied", "Copied") : t("registries.device.copy", "Copy")}
        </Button>
      </div>
      <p className="device-status" role="status">
        <LoaderCircle size={14} className="lamp-spin" aria-hidden="true" /> {t("registries.device.waiting", "Waiting for you to approve Quayside in your browser…")}
      </p>
    </div>
  );
}
const SCRAMBLE = "ABCDEFGHJKLMNPQRSTUVWXYZ0123456789";

/** Reveals `code` left to right, each character flickering through random ones before it settles. */
function ScrambledCode({ code }: { code: string }) {
  const reduced = useReducedMotion();
  const [shown, setShown] = useState<{ text: string; settled: number }>({ text: code, settled: code.length });
  useEffect(() => {
    if (reduced) {
      setShown({ text: code, settled: code.length });
      return;
    }
    const start = performance.now();
    const lead = 180;
    const step = 55;
    let frame = 0;
    let last = 0;
    const tick = (now: number) => {
      const settled = Math.max(0, Math.min(code.length, Math.floor((now - start - lead) / step) + 1));
      if (now - last >= 45 || settled === code.length) {
        last = now;
        const text = [...code].map((c, i) => (i < settled || c === "-" ? c : SCRAMBLE[Math.floor(Math.random() * SCRAMBLE.length)])).join("");
        setShown({ text, settled });
      }
      if (settled < code.length) frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [code, reduced]);
  return (
    <span aria-hidden="true">
      {[...shown.text].map((c, i) => (
        <span key={i} className="device-code-char" data-settled={i < shown.settled || code[i] === "-" || undefined}>
          {c}
        </span>
      ))}
    </span>
  );
}
