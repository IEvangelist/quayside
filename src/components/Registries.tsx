import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { KeyRound, LogOut, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useState } from "react";
import { FieldError, Input, Label, Text, TextField } from "react-aria-components";
import { api, engineCli, engineNames, type EngineErrorPayload } from "../lib/api";
import { useActivity } from "../lib/activity";
import { useActiveKind, useEngine } from "../lib/engine";
import { Banner, Button, FormDialog } from "./ui";


export function useRegistries() {
  const engine = useActiveKind();
  const { active } = useEngine();
  return useQuery({ queryKey: [engine, "registries"], queryFn: () => api.registries(engine), enabled: !!active });
}

export function useSignOut() {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  return useMutation({
    mutationFn: (server: string) => api.registryLogout(engine, server),
    onSuccess: (_, server) => {
      void queryClient.invalidateQueries({ queryKey: [engine, "registries"] });
      notify({ tone: "ok", title: `Signed out of ${server}` }, "success");
    },
    onError: (e: EngineErrorPayload, server) => notify({ tone: "danger", title: `Couldn't sign out of ${server}`, description: e.message }, "failure"),
  });
}

export function SignOutButton({ server }: { server: string }) {
  const signOut = useSignOut();
  return (
    <Button size="sm" variant="quiet" icon={LogOut} isPending={signOut.isPending && signOut.variables === server} onPress={() => signOut.mutate(server)}>
      Sign Out
    </Button>
  );
}

/** Registry sign-in. The token goes straight to the engine and is never kept by Quayside. */
export function SignInDialog({ isOpen, initialServer, onClose }: { isOpen: boolean; initialServer: string; onClose: () => void }) {
  const engine = useActiveKind();
  const queryClient = useQueryClient();
  const { notify } = useActivity();
  const [server, setServer] = useState("");
  const [username, setUsername] = useState("");
  const [secret, setSecret] = useState("");
  const [error, setError] = useState<EngineErrorPayload | null>(null);
  const [pending, setPending] = useState(false);
  const [submitted, setSubmitted] = useState(false);

  useEffect(() => {
    if (!isOpen) return;
    setServer(initialServer);
    setUsername("");
    setSecret("");
    setError(null);
    setSubmitted(false);
  }, [isOpen, initialServer]);

  const host = server.trim() || "docker.io";
  const hint =
    host === "ghcr.io"
      ? "Use a GitHub personal access token with the read:packages scope (and write:packages to push)."
      : host === "docker.io"
        ? "Use a Docker Hub personal access token. Your account password works too, but tokens are safer."
        : host.endsWith(".azurecr.io")
          ? "Use an admin user or a repository-scoped token from the registry's Access keys."
          : "Use a password or access token from your registry.";

  return (
    <FormDialog
      isOpen={isOpen}
      onOpenChange={(open) => !open && !pending && onClose()}
      title="Sign In to a Registry"
      submitLabel="Sign In"
      isPending={pending}
      onSubmit={async () => {
        setSubmitted(true);
        if (!username.trim() || !secret) return false;
        setPending(true);
        setError(null);
        try {
          const signedIn = await api.registryLogin(engine, host, username, secret);
          setSecret("");
          void queryClient.invalidateQueries({ queryKey: [engine, "registries"] });
          notify({ tone: "ok", title: `Signed in to ${signedIn}` }, "success");
          onClose();
          return true;
        } catch (e) {
          setError(e as EngineErrorPayload);
          return false;
        } finally {
          setPending(false);
        }
      }}
    >
      {error && (
        <Banner tone="danger" icon={TriangleExclamationPoint} title="Sign-in failed">
          {error.message}
        </Banner>
      )}
      <TextField className="field" value={server} onChange={setServer} name="registry" autoFocus={!initialServer}>
        <Label className="field-label">Registry</Label>
        <Input className="input mono" placeholder="docker.io, ghcr.io, myregistry.azurecr.io…" spellCheck={false} autoComplete="off" />
        <Text slot="description" className="field-description">
          Leave empty for Docker Hub.
        </Text>
      </TextField>
      <TextField className="field" value={username} onChange={setUsername} name="username" isInvalid={submitted && !username.trim()} autoFocus={!!initialServer} isRequired>
        <Label className="field-label">Username</Label>
        <Input className="input" spellCheck={false} autoComplete="username" />
        <FieldError className="field-error">Enter your username.</FieldError>
      </TextField>
      <TextField className="field" value={secret} onChange={setSecret} name="secret" type="password" isInvalid={submitted && !secret} isRequired>
        <Label className="field-label">Password or access token</Label>
        <Input className="input" autoComplete="current-password" />
        <Text slot="description" className="field-description">
          {hint} {engineNames[engine]} stores it; Quayside passes it on once and doesn't keep it.
        </Text>
        <FieldError className="field-error">Enter a password or access token.</FieldError>
      </TextField>
      <p className="subtle" style={{ fontSize: "var(--text-xs)", margin: 0 }}>
        <KeyRound size={12} aria-hidden="true" style={{ verticalAlign: "calc(-1 * var(--hairline))", marginRight: "var(--s1)" }} />
        Same as <span className="mono">{engineCli[engine]} {engine === "wslc" ? "registry login" : "login"}</span>.
      </p>
    </FormDialog>
  );
}
