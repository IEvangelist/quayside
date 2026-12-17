import { useQuery } from "@tanstack/react-query";
import { BadgeCheck, Download, Star, TriangleExclamationPoint } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Dialog, FieldError, Heading, Input, Label, ListBox, ListBoxItem, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { api } from "../lib/api";
import { formatBytes, formatRelative } from "../lib/format";
import { registryOf } from "../lib/registry";
import { validateReference } from "../lib/ui";
import { Banner, Button } from "./ui";

const compact = new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 });

function useDebounced<T>(value: T, ms: number) {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const id = window.setTimeout(() => setDebounced(value), ms);
    return () => window.clearTimeout(id);
  }, [value, ms]);
  return debounced;
}

/** The repository part of a reference, without tag or digest. */
function repositoryOf(reference: string) {
  const at = reference.indexOf("@");
  const base = at === -1 ? reference : reference.slice(0, at);
  const colon = base.lastIndexOf(":");
  return colon > base.lastIndexOf("/") ? base.slice(0, colon) : base;
}

export function PullDialog({ isOpen, initial, onClose, onPull }: { isOpen: boolean; initial: string; onClose: () => void; onPull: (reference: string) => void }) {
  const [reference, setReference] = useState("");
  const [repository, setRepository] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const results = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!isOpen) return;
    setReference(initial);
    setRepository(initial ? repositoryOf(initial) : null);
    setError(null);
  }, [isOpen, initial]);

  const term = reference.trim();
  const onHub = registryOf(term || "x") === "docker.io";
  const searchTerm = useDebounced(onHub && !term.includes(":") && term.length >= 2 && term !== repository ? term : "", 300);
  const search = useQuery({ queryKey: ["hub", "search", searchTerm], queryFn: () => api.hubSearch(searchTerm), enabled: isOpen && searchTerm.length >= 2, staleTime: 60_000 });
  const tags = useQuery({ queryKey: ["hub", "tags", repository], queryFn: () => api.hubTags(repository!), enabled: isOpen && !!repository && onHub, staleTime: 60_000 });
  const selectedTag = term.includes(":") && repository && term.startsWith(`${repository}:`) ? term.slice(repository.length + 1) : null;

  const choose = (name: string) => {
    setRepository(name);
    setReference(name);
    setError(null);
  };

  const submit = () => {
    const problem = validateReference(reference);
    setError(problem);
    if (problem) return;
    onPull(reference.trim());
    onClose();
  };

  const showResults = searchTerm.length >= 2 && term !== repository;

  return (
    <ModalOverlay className="modal-overlay" isOpen={isOpen} onOpenChange={(o) => !o && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog">
          <form
            className="run-form pull-form"
            onSubmit={(e) => {
              e.preventDefault();
              submit();
            }}
          >
            <Heading slot="title" className="dialog-title">
              Pull an Image
            </Heading>

            <TextField
              className="field"
              value={reference}
              onChange={(v) => {
                setReference(v);
                setError(null);
                if (repository && repositoryOf(v.trim()) !== repository) setRepository(null);
              }}
              isInvalid={!!error}
              autoFocus
              name="image-reference"
              onKeyDown={(e) => {
                if (e.key === "ArrowDown" && showResults) {
                  e.preventDefault();
                  results.current?.querySelector<HTMLElement>("[role=option]")?.focus();
                }
              }}
            >
              <Label className="field-label">Image</Label>
              <Input className="input mono" placeholder="Search Docker Hub, or type redis:8, ghcr.io/org/app:1.2…" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                Leave off the tag to pull <span className="mono">latest</span>. Images from other registries pull by their full name.
              </Text>
              <FieldError className="field-error">{error}</FieldError>
            </TextField>

            {showResults && (
              <div ref={results} className="hub-results" aria-live="polite">
                {search.isFetching && !search.data ? (
                  <p className="summary-empty">Searching Docker Hub…</p>
                ) : search.error ? (
                  <Banner tone="warn" icon={TriangleExclamationPoint} title="Search isn't available">
                    {search.error.message}
                  </Banner>
                ) : search.data && search.data.length === 0 ? (
                  <p className="summary-empty">Nothing on Docker Hub matches “{searchTerm}”.</p>
                ) : (
                  <ListBox aria-label="Docker Hub results" className="hub-list" items={search.data ?? []} onAction={(key) => choose(String(key))} selectionMode="none">
                    {(r) => (
                      <ListBoxItem id={r.name} className="hub-item" textValue={r.name}>
                        <span className="hub-item-head">
                          <span className="mono hub-item-name">{r.name}</span>
                          {r.official && (
                            <span className="tag hub-official">
                              <BadgeCheck size={12} aria-hidden="true" />
                              Official
                            </span>
                          )}
                          <span className="toolbar-spacer" />
                          <span className="subtle num hub-item-stats">
                            <Star size={12} aria-hidden="true" /> {compact.format(r.stars)}
                            <span aria-hidden="true"> · </span>
                            <Download size={12} aria-hidden="true" /> {compact.format(r.pulls)}
                            <span className="visually-hidden"> stars and pulls</span>
                          </span>
                        </span>
                        {r.description && <span className="hub-item-desc">{r.description}</span>}
                      </ListBoxItem>
                    )}
                  </ListBox>
                )}
              </div>
            )}

            {repository && onHub && (
              <div className="field">
                <span className="field-label" id="hub-tags-label">
                  Tags for <span className="mono">{repository}</span>
                </span>
                {tags.isPending ? (
                  <p className="summary-empty">Loading tags…</p>
                ) : tags.error ? (
                  <p className="summary-empty">{tags.error.message}</p>
                ) : (tags.data ?? []).length === 0 ? (
                  <p className="summary-empty">No tags found. It may be private or on another registry.</p>
                ) : (
                  <RadioGroup
                    className="tag-picker"
                    aria-labelledby="hub-tags-label"
                    orientation="horizontal"
                    value={selectedTag ?? ""}
                    onChange={(tag) => setReference(`${repository}:${tag}`)}
                  >
                    {(tags.data ?? []).map((t) => (
                      <Radio
                        key={t.name}
                        value={t.name}
                        className="radio-chip tag-option"
                        aria-label={`${t.name}${t.platforms.length ? `, ${t.platforms.join(", ")}` : ""}`}
                      >
                        <span className="mono">{t.name}</span>
                        <span className="tag-option-meta">
                          {[t.sizeBytes ? formatBytes(t.sizeBytes) : null, t.updated ? formatRelative(Date.parse(t.updated) / 1000) : null].filter(Boolean).join(" · ")}
                        </span>
                      </Radio>
                    ))}
                  </RadioGroup>
                )}
              </div>
            )}

            <div className="dialog-actions">
              <Button onPress={onClose}>Cancel</Button>
              <Button type="submit" variant="primary" icon={Download} isDisabled={!term}>
                {term ? `Pull ${term.includes(":") || term.includes("@") ? term : `${term}:latest`}` : "Pull"}
              </Button>
            </div>
          </form>
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
