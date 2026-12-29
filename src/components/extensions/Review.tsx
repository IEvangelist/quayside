import { Bell, Blocks, Bot, Command, Eye, FolderCode, Globe, House, Package, Play, Puzzle, Server, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useCallback, useState, type ReactNode } from "react";
import { Dialog, Heading, Modal, ModalOverlay } from "react-aria-components";
import type { ExtensionPermissions } from "../../lib/extensions";
import { digestGroups, trustLamp } from "../../lib/imageUpdates";
import { contributionSummary, type PermissionKind, type Review } from "../../lib/quaysideExtensions";
import { Lamp } from "../status";
import { Button } from "../ui";

/**
 * What installing an extension gives it, before it gets anything: where it's from (and for an
 * image, who signed it), each permission in plain words with what's new since the copy installed
 * now, what its backend runs, and what it adds. Cancel has focus, as in every confirmation.
 */

const KIND_ICON: Record<PermissionKind, LucideIcon> = {
  read: Eye,
  act: Play,
  network: Globe,
  local: House,
  agents: Bot,
  palette: Command,
  notify: Bell,
};

const KIND_LABEL: Record<PermissionKind, string> = {
  read: "Reads",
  act: "Acts",
  network: "Network",
  local: "This computer",
  agents: "Agents",
  palette: "Palette",
  notify: "Notifications",
};

/** What a backend's compose file asks of the engine, one line each. */
export function backendLines(p: ExtensionPermissions): string[] {
  const out = [p.images.length ? `Runs ${p.images.join(", ")} with Docker Compose` : "Runs containers with Docker Compose"];
  if (p.dockerSocket) out.push("Mounts the engine's Docker socket, so it can control every container");
  if (p.privileged) out.push("Runs privileged");
  for (const access of p.hostAccess) out.push(`Reaches the host: ${access}`);
  if (p.ports.length) out.push(`Publishes ${p.ports.join(", ")}`);
  if (p.needsDockerCli) out.push("Needs the docker CLI and Compose, which Quayside downloads first");
  return out;
}

function verb(review: Review): { title: string; action: string } {
  const m = review.manifest;
  if (review.replaces && review.more.length) return { title: `Allow what ${m.name} ${m.version} asks for?`, action: "Allow and Update" };
  if (review.replaces) return { title: `Update ${m.name} to ${m.version}?`, action: "Update" };
  return { title: `Install ${m.name} ${m.version}?`, action: "Install" };
}

function SourceFacts({ review }: { review: Review }) {
  const source = review.source;
  if (source.kind === "folder") {
    return (
      <div className="qext-review-source">
        <FolderCode size={16} aria-hidden="true" className="subtle" />
        <span className="mono truncate" translate="no" title={source.path}>
          {source.path}
        </span>
        <span className="labs-chip stencil qext-chip" data-tone="dev">
          Dev
        </span>
      </div>
    );
  }
  const digest = source.digest ? digestGroups(source.digest, 12) : null;
  return (
    <>
      <div className="qext-review-source">
        <Package size={16} aria-hidden="true" className="subtle" />
        <span className="mono truncate" translate="no" title={source.image}>
          {source.image}
        </span>
        {digest && (
          <span className="code subtle qext-digest" translate="no" title={source.digest}>
            <span className="visually-hidden">Digest {source.digest}</span>
            {digest.groups.map((g, i) => (
              <span key={i} className="code-group" aria-hidden="true">
                {g}
              </span>
            ))}
          </span>
        )}
      </div>
      <div className="qext-review-signature">
        <Lamp spec={trustLamp(review.signature, false)} />
        <span className="muted">{review.signature?.summary ?? "Quayside couldn't check who signed it."}</span>
      </div>
    </>
  );
}

function ReviewBody({ review }: { review: Review }) {
  const m = review.manifest;
  return (
    <div className="dialog-body qext-review">
      <p className="qext-review-who">
        {m.description ? `${m.description} ` : ""}From {m.publisher}
        {review.replaces ? `, replacing ${review.replaces}` : ""}.
      </p>
      <SourceFacts review={review} />
      <section className="qext-review-section" aria-labelledby="qext-review-can">
        <h3 id="qext-review-can" className="qext-review-heading">
          {review.permissions.length ? "It can" : "It asks for nothing"}
        </h3>
        {review.permissions.length ? (
          <ul className="qext-perms">
            {review.permissions.map((p) => {
              const Icon = KIND_ICON[p.kind] ?? Eye;
              return (
                <li key={p.permission} className="qext-perm" data-kind={p.kind} data-new={p.new || undefined}>
                  <span className="qext-perm-icon" aria-hidden="true">
                    <Icon size={14} />
                  </span>
                  <span className="qext-perm-text">
                    <span className="visually-hidden">{KIND_LABEL[p.kind]}: </span>
                    {p.text}
                  </span>
                  {p.new && <span className="labs-chip stencil qext-chip" data-tone="new">New</span>}
                </li>
              );
            })}
          </ul>
        ) : (
          <p className="muted">It can show its pages and nothing else: no containers, no network, no tools.</p>
        )}
      </section>
      {review.backend && (
        <section className="qext-review-section" aria-labelledby="qext-review-backend">
          <h3 id="qext-review-backend" className="qext-review-heading">
            Its backend
          </h3>
          <ul className="qext-perms">
            {backendLines(review.backend).map((line) => (
              <li key={line} className="qext-perm" data-kind="backend">
                <span className="qext-perm-icon" aria-hidden="true">
                  <Server size={14} />
                </span>
                <span className="qext-perm-text">{line}</span>
              </li>
            ))}
          </ul>
        </section>
      )}
      <p className="qext-review-adds subtle">
        <Blocks size={14} aria-hidden="true" />
        <span>
          {contributionSummary(m)}
          {review.toolBytes > 0 ? `. Its tools take ${review.toolBytes.toLocaleString()} bytes of an agent's context` : ""}.
        </span>
      </p>
      {review.signature?.verdict === "failed" && (
        <p className="qext-review-warning" role="note">
          <TriangleExclamationPoint size={14} aria-hidden="true" />
          <span>{review.signature.reason ?? "Its signature didn't verify. Install it only if you trust where it came from."}</span>
        </p>
      )}
    </div>
  );
}

export function ReviewDialog({ review, onClose }: { review: Review | null; onClose: (ok: boolean) => void }) {
  const words = review ? verb(review) : null;
  return (
    <ModalOverlay className="modal-overlay" isOpen={!!review} onOpenChange={(open) => !open && onClose(false)} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog" role="alertdialog" aria-label={words?.title}>
          {review && words && (
            <>
              <div className="qext-review-head">
                <span className="qext-review-icon" aria-hidden="true">
                  <Puzzle size={20} />
                </span>
                <Heading slot="title" className="dialog-title">
                  {words.title}
                </Heading>
              </div>
              <ReviewBody review={review} />
              <div className="dialog-actions">
                <span className="subtle qext-review-later">You can turn it off or remove it in Extensions at any time.</span>
                <Button autoFocus onPress={() => onClose(false)}>
                  Cancel
                </Button>
                <Button variant="primary" onPress={() => onClose(true)}>
                  {words.action}
                </Button>
              </div>
            </>
          )}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}

/** The review dialog, and a way to ask it: resolves true when the user allows it. */
export function useReviewDialog(): [ReactNode, (review: Review) => Promise<boolean>] {
  const [asking, setAsking] = useState<{ review: Review; resolve: (ok: boolean) => void } | null>(null);
  const ask = useCallback((review: Review) => new Promise<boolean>((resolve) => setAsking({ review, resolve })), []);
  const element = (
    <ReviewDialog
      review={asking?.review ?? null}
      onClose={(ok) => {
        asking?.resolve(ok);
        setAsking(null);
      }}
    />
  );
  return [element, ask];
}
