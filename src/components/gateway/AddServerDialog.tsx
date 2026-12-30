/**
 * Add Server (docs: mcp-gateway): search the MCP Registry or pick a recommended server, then review
 * what adding it does before anything is saved: where it runs, what it can reach, and the settings
 * and secrets it takes. Nothing runs until an agent first calls one of its tools.
 */
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import { useInfiniteQuery, useQuery, useQueryClient } from "@tanstack/react-query";
import { ArrowLeft, Ban, Cloud, Cpu, ExternalLink, FolderOpen, Globe, KeyRound, Play, Plus, Send, ShieldCheck, Sparkles, TriangleExclamationPoint, type LucideIcon } from "lucide-react";
import { useEffect, useId, useMemo, useState } from "react";
import { Button as AriaButton, Dialog, FieldError, Heading, Input, Label, Modal, ModalOverlay, Radio, RadioGroup, Text, TextField } from "react-aria-components";
import { useNavigate } from "react-router";
import { useActivity } from "../../lib/activity";
import type { EngineErrorPayload } from "../../lib/api";
import {
  addSentences,
  askedSettings,
  defaultWay,
  GATEWAY_KEY,
  gatewayApi,
  missingValues,
  nameProblem,
  sourceKind,
  sourceLabelOf,
  supportedWays,
  type AddLineKind,
  type CatalogEntry,
  type Preview,
  type Setting,
  type Way,
} from "../../lib/gateway";
import { T, useT } from "../../lib/i18n";
import { hostProblem, parseHosts } from "../../lib/sandboxes";
import { NoResults } from "../NoResults";
import { Banner, Button, DialogBody, SearchFilter, SkeletonRows } from "../ui";

function useDebounced<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const t = window.setTimeout(() => setSettled(value), ms);
    return () => window.clearTimeout(t);
  }, [value, ms]);
  return settled;
}

/** The registry's answers are cached for 5 minutes here and in the backend, so typing doesn't repeat searches. */
const REGISTRY_STALE = 5 * 60_000;

function CatalogRow({ entry, onPick }: { entry: CatalogEntry; onPick: () => void }) {
  const t = useT();
  const kinds = [...new Set(entry.ways.map((w) => sourceKind(w.source)))];
  const runnable = supportedWays(entry).length > 0;
  const title = entry.title || entry.name;
  const id = useId();
  // The button is the title, so its name is short and is the text you see; the rest of the row
  // describes it, and the button's target stretches over the whole row.
  return (
    <li className="mcp-catalog-item">
      <span className="mcp-catalog-line">
        <AriaButton className="mcp-catalog-name" onPress={onPick} aria-describedby={`${id}-about ${id}-ways${entry.description ? ` ${id}-description` : ""}`}>
          {title}
        </AriaButton>
        {entry.recommended && <Sparkles size={14} aria-hidden="true" className="mcp-catalog-pick" />}
        <span className="mcp-catalog-meta" id={`${id}-about`}>
          <span translate="no">{entry.publisher}</span> · {entry.version}
        </span>
      </span>
      {entry.description && (
        <span className="mcp-catalog-description" id={`${id}-description`}>
          {entry.description}
        </span>
      )}
      <span className="mcp-catalog-ways" id={`${id}-ways`}>
        {kinds.map((k) => (
          <span key={k} className="mcp-way-chip">
            {k}
          </span>
        ))}
        {entry.added && (
          <span className="mcp-way-chip" data-tone="ok">
            {t("gateway.add.catalog.added", "Added as {{name}}", { name: entry.added })}
          </span>
        )}
        {!runnable && (
          <span className="mcp-way-chip" data-tone="warn">
            {t("gateway.add.catalog.cantRun", "Can't run here")}
          </span>
        )}
      </span>
    </li>
  );
}

function Browse({ onPick, onClose }: { onPick: (entry: CatalogEntry) => void; onClose: () => void }) {
  const t = useT();
  const [draft, setDraft] = useState("");
  const query = useDebounced(draft.trim(), 300);
  const catalog = useInfiniteQuery({
    queryKey: ["mcp-registry", query],
    queryFn: ({ pageParam }) => gatewayApi.catalog(query, pageParam),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next ?? undefined,
    staleTime: REGISTRY_STALE,
    retry: false,
  });
  const entries = catalog.data?.pages.flatMap((p) => p.servers) ?? [];
  const recommended = catalog.data?.pages[0]?.recommended ?? !query;
  const searching = draft.trim() !== query || catalog.isPending;
  return (
    <>
      <Heading slot="title" className="dialog-title">
        {t("gateway.add.browse.title", "Add an MCP Server")}
      </Heading>
      <DialogBody className="mcp-add-body">
        <p className="muted">
          {t(
            "gateway.add.browse.intro",
            "Servers from the MCP Registry. Pick one to see what adding it does: nothing is saved or run until you add it, and it starts only when an agent first calls one of its tools.",
          )}
        </p>
        <SearchFilter
          label={t("gateway.add.browse.search", "Search the MCP Registry")}
          value={draft}
          onChange={setDraft}
          placeholder={t("gateway.add.browse.searchPlaceholder", "Search servers, such as github or postgres…")}
          autoFocus
        />
        <h3 className="stencil mcp-catalog-heading">
          {recommended && !query ? t("gateway.add.browse.recommended", "Recommended") : t("gateway.add.browse.matching", "Servers matching {{query}}", { query })}
        </h3>
        {searching && entries.length === 0 ? (
          <SkeletonRows rows={3} label={t("gateway.add.browse.searching", "Searching the MCP Registry")} />
        ) : catalog.error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("gateway.add.browse.error", "Couldn't reach the MCP Registry")}
            actions={
              <Button size="sm" isPending={catalog.isRefetching} onPress={() => void catalog.refetch()}>
                {t("gateway.add.retry", "Try Again")}
              </Button>
            }
          >
            {(catalog.error as unknown as EngineErrorPayload).message}
          </Banner>
        ) : entries.length === 0 ? (
          <NoResults
            // i18n-ignore: with a fact, `what` only picks the quip
            what="servers in the MCP Registry"
            fact={
              query ? (
                <T id="gateway.add.browse.noResults.query" message="No servers in the MCP Registry match “{{query}}”." values={{ query: <span className="no-results-query">{query}</span> }} />
              ) : (
                t("gateway.add.browse.noResults.filters", "No servers in the MCP Registry match these filters.")
              )
            }
            query={query}
            onClear={() => setDraft("")}
            clearLabel={t("gateway.add.browse.clear", "Clear Search")}
          >
            {t("gateway.add.browse.noResults.hint", "Try a shorter word, or the name of the service the server works with.")}
          </NoResults>
        ) : (
          <ul
            className="mcp-catalog"
            aria-label={recommended && !query ? t("gateway.add.browse.recommendedList", "Recommended servers") : t("gateway.add.browse.foundList", "Servers found")}
            data-stale={searching || undefined}
          >
            {entries.map((e) => (
              <CatalogRow key={`${e.name}@${e.version}`} entry={e} onPick={() => onPick(e)} />
            ))}
          </ul>
        )}
        {catalog.hasNextPage && (
          <Button size="sm" variant="quiet" isPending={catalog.isFetchingNextPage} onPress={() => void catalog.fetchNextPage()}>
            {t("gateway.add.browse.more", "More Results")}
          </Button>
        )}
      </DialogBody>
      <div className="dialog-actions">
        <Button onPress={onClose}>{t("gateway.add.cancel", "Cancel")}</Button>
      </div>
    </>
  );
}

/** One setting's field: secrets are masked and go to the credential store, folders get Choose. */
function SettingField({ setting: s, value, onChange }: { setting: Setting; value: string; onChange: (v: string) => void }) {
  const t = useT();
  const choose = async () => {
    const picked = await openDialog({ directory: true, multiple: false, title: t("gateway.add.setting.chooseFolder", "Choose the folder for {{setting}}", { setting: s.label }) });
    if (typeof picked === "string") onChange(picked);
  };
  const hint = [
    s.description,
    s.secret ? t("gateway.add.setting.secretHint", "Kept in your credential store, and given to this server only.") : null,
    s.folder ? t("gateway.add.setting.folderHint", "Shared with its sandbox, readable and writable.") : null,
  ]
    .filter(Boolean)
    .join(" ");
  if (s.choices && s.choices.length > 0 && s.choices.length <= 6) {
    return (
      <RadioGroup className="field mcp-setting" value={value || s.default || null} onChange={onChange} orientation="horizontal" isRequired={s.required}>
        <Label className="field-label">{s.label}</Label>
        <div className="models-pull-choices">
          {s.choices.map((c) => (
            <Radio key={c} value={c} className="radio-chip">
              {c}
            </Radio>
          ))}
        </div>
        {hint && (
          <Text slot="description" className="field-description">
            {hint}
          </Text>
        )}
      </RadioGroup>
    );
  }
  return (
    <TextField className="field mcp-setting" value={value} onChange={onChange} type={s.secret ? "password" : "text"} isRequired={s.required} name={s.key}>
      <Label className="field-label">
        {s.label}
        {!s.required && <span className="subtle"> {t("gateway.add.setting.optional", "(optional)")}</span>}
      </Label>
      <span className="mcp-setting-input">
        <Input className="input mono" placeholder={s.default ?? undefined} spellCheck={false} autoComplete="off" />
        {s.folder && (
          <Button size="sm" icon={FolderOpen} onPress={() => void choose()}>
            {t("gateway.add.setting.choose", "Choose…")}
          </Button>
        )}
      </span>
      {hint && (
        <Text slot="description" className="field-description">
          {hint}
        </Text>
      )}
    </TextField>
  );
}

const LINE_ICONS: Record<AddLineKind, LucideIcon> = { kernel: Cpu, network: Globe, starts: Play, remote: Cloud, leaves: Send, secrets: KeyRound, asks: ShieldCheck };

function Review({ entry, taken, onBack, onClose }: { entry: CatalogEntry; taken: string[]; onBack: () => void; onClose: () => void }) {
  const t = useT();
  const client = useQueryClient();
  const navigate = useNavigate();
  const { notify } = useActivity();
  const preview = useQuery({ queryKey: ["mcp-registry", "preview", entry.name], queryFn: () => gatewayApi.preview(entry.name), staleTime: REGISTRY_STALE, retry: false });
  const ways = useMemo(() => (preview.data ? supportedWays(preview.data) : []), [preview.data]);
  const [wayIndex, setWayIndex] = useState<number | null>(null);
  const [name, setName] = useState<string | null>(null);
  const [values, setValues] = useState<Record<string, string>>({});
  const [secrets, setSecrets] = useState<Record<string, string>>({});
  const [hostsText, setHostsText] = useState<string | null>(null);
  const [tried, setTried] = useState(false);
  const [saving, setSaving] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const nameId = useId();

  const data: Preview | undefined = preview.data;
  const way: Way | null = (data && (ways.find((w) => w.index === wayIndex) ?? defaultWay(data))) || null;
  const toolset = name ?? data?.toolset ?? "";
  const hosts = hostsText === null ? (way?.hosts ?? []) : parseHosts(hostsText);
  const local = way ? way.source.kind !== "remote" : false;
  const asked = way ? askedSettings(way.settings) : [];
  const missing = way ? missingValues(way.settings, values, secrets) : [];
  const problem = nameProblem(toolset, taken);
  const hostIssue = local ? hosts.map(hostProblem).find(Boolean) ?? null : null;
  const secretEnv = local && !!way && way.settings.some((s) => s.secret && s.target.kind === "env");
  const blocked = (local && data?.isolating?.unsupported) || (secretEnv && data?.isolating?.secrets) || null;
  const ready = !!way && !problem && missing.length === 0 && !hostIssue && !blocked;

  const add = async () => {
    setTried(true);
    if (!way || !ready || !data) return;
    setSaving(true);
    setFailure(null);
    try {
      const filled = Object.fromEntries(Object.entries(values).filter(([, v]) => v.trim()));
      const given = Object.fromEntries(Object.entries(secrets).filter(([, v]) => v.trim()));
      const added = await gatewayApi.add({ registry: data.name, way: way.index, name: toolset.trim(), values: filled, secrets: given, hosts: local ? hosts : [] });
      void client.invalidateQueries({ queryKey: GATEWAY_KEY });
      notify(
        {
          tone: "ok",
          title: t("gateway.add.review.added", "Added {{name}}", { name: added.name }),
          description: t("gateway.add.review.addedDescription", "Agents connected with {{command}} can load it as {{name}}. It starts on its first call.", {
            // i18n-ignore: a command typed as it is
            command: "quayside mcp --gateway",
            name: added.name,
          }),
        },
        "success",
      );
      onClose();
      navigate(`/ai/mcp/${encodeURIComponent(added.id)}`);
    } catch (e) {
      setFailure((e as EngineErrorPayload).message);
    } finally {
      setSaving(false);
    }
  };

  const title = entry.title || entry.name;
  return (
    <form
      className="mcp-add-review"
      noValidate
      onSubmit={(e) => {
        e.preventDefault();
        void add();
      }}
    >
      <Heading slot="title" className="dialog-title">
        {t("gateway.add.review.title", "Add {{title}}", { title })}
      </Heading>
      <DialogBody className="mcp-add-body">
        <div className="mcp-review-about">
          <p className="mcp-review-who">
            <T
              id="gateway.add.review.publisher"
              message="Published by {{publisher}}, version {{version}}."
              values={{ publisher: <strong translate="no">{entry.publisher}</strong>, version: entry.version }}
            />{" "}
            <span className="subtle">{t("gateway.add.review.verified", "The MCP Registry checked that the publisher owns this name.")}</span>
          </p>
          {entry.description && <p className="muted">{entry.description}</p>}
          {entry.repository && (
            <Button size="sm" variant="quiet" icon={ExternalLink} onPress={() => void openUrl(entry.repository!)}>
              {t("gateway.add.review.repository", "Open Its Repository")}
            </Button>
          )}
        </div>
        {preview.isPending ? (
          <SkeletonRows rows={3} label={t("gateway.add.review.loading", "Reading {{title}}'s entry", { title })} />
        ) : preview.error ? (
          <Banner
            tone="danger"
            icon={TriangleExclamationPoint}
            title={t("gateway.add.review.error", "Couldn't read the server's entry")}
            actions={
              <Button size="sm" isPending={preview.isRefetching} onPress={() => void preview.refetch()}>
                {t("gateway.add.retry", "Try Again")}
              </Button>
            }
          >
            {(preview.error as unknown as EngineErrorPayload).message}
          </Banner>
        ) : !way ? (
          <Banner tone="warn" icon={Ban} title={t("gateway.add.review.unsupported", "Quayside can't run {{title}}", { title })}>
            <ul className="mcp-unsupported">
              {data!.ways.map((w) => (
                <li key={w.index}>
                  <span className="mono">{sourceLabelOf(w.source)}</span>: {w.unsupported}
                </li>
              ))}
            </ul>
          </Banner>
        ) : (
          <>
            {ways.length > 1 && (
              <RadioGroup className="field" value={String(way.index)} onChange={(v) => setWayIndex(Number(v))} orientation="horizontal">
                <Label className="field-label">{t("gateway.add.review.way", "How it runs")}</Label>
                <div className="models-pull-choices">
                  {ways.map((w) => (
                    <Radio key={w.index} value={String(w.index)} className="radio-chip">
                      {w.source.kind === "remote"
                        ? t("gateway.add.review.wayRemote", "Remote")
                        : t(
                            "gateway.add.review.waySandbox",
                            { npm: "npm in a sandbox", pypi: "PyPI in a sandbox", oci: "Image in a sandbox", other: "Other in a sandbox" },
                            { select: w.source.kind },
                          )}
                    </Radio>
                  ))}
                </div>
              </RadioGroup>
            )}
            <TextField className="field" value={toolset} onChange={setName} isInvalid={tried && !!problem} isRequired name="toolset" id={nameId}>
              <Label className="field-label">{t("gateway.add.review.toolset", "Toolset name")}</Label>
              <Input className="input mono" spellCheck={false} autoComplete="off" />
              <Text slot="description" className="field-description">
                <T
                  id="gateway.add.review.toolsetHint"
                  message="Agents load it by this name and call its tools as {{call}}."
                  // i18n-ignore: the call as agents write it, toolset.tool
                  values={{ call: <span className="mono">{toolset || "name"}.tool</span> }}
                />
              </Text>
              <FieldError className="field-error">{problem}</FieldError>
            </TextField>
            {asked.map((s) => (
              <SettingField
                key={s.key}
                setting={s}
                value={(s.secret ? secrets[s.key] : values[s.key]) ?? ""}
                onChange={(v) => (s.secret ? setSecrets((m) => ({ ...m, [s.key]: v })) : setValues((m) => ({ ...m, [s.key]: v })))}
              />
            ))}
            {local && (
              <TextField className="field" value={hostsText ?? hosts.join(", ")} onChange={setHostsText} isInvalid={!!hostIssue} name="hosts">
                <Label className="field-label">{t("gateway.add.review.hosts", "Hosts it can reach")}</Label>
                <Input className="input mono" spellCheck={false} autoComplete="off" placeholder={t("gateway.add.review.hostsPlaceholder", "None: no network")} />
                <Text slot="description" className="field-description">
                  {t("gateway.add.review.hostsHint", "From its entry: where its package comes from and the services it works with. Its sandbox reaches nothing else.")}
                </Text>
                <FieldError className="field-error">{hostIssue}</FieldError>
              </TextField>
            )}
            <section className="mcp-review-changes" aria-labelledby={`${nameId}-changes`}>
              <h3 className="stencil" id={`${nameId}-changes`}>
                {t("gateway.add.review.changes", "What adding it does")}
              </h3>
              <ul className="sandbox-reach">
                {addSentences(data!, way, toolset, hosts).map((line) => {
                  const Icon = LINE_ICONS[line.kind];
                  return (
                    <li key={line.text} data-kind={line.kind}>
                      <Icon size={16} aria-hidden="true" className="subtle" />
                      <span>{line.text}</span>
                    </li>
                  );
                })}
              </ul>
              {data!.isolating?.plain && local && (
                <p className="mcp-review-plain" data-tone="warn">
                  {t("gateway.add.review.sharedKernel", "It shares the engine's kernel. Its network and folders are limited as above, but a flaw in the kernel would reach past them.")}
                </p>
              )}
              {way.ignored.length > 0 && (
                <details className="ai-disclosure">
                  <summary>{t("gateway.add.review.ignored", "What Quayside leaves out of its entry")}</summary>
                  <ul className="mcp-unsupported">
                    {way.ignored.map((line) => (
                      <li key={line}>{line}</li>
                    ))}
                  </ul>
                </details>
              )}
            </section>
            {blocked && (
              <Banner tone="warn" icon={Ban} title={t("gateway.add.review.blocked", "This engine can't run it")}>
                {blocked}
              </Banner>
            )}
            {tried && missing.length > 0 && (
              <p className="field-error" role="alert">
                {t("gateway.add.review.missing", "Fill in {{settings}} first.", { settings: missing.join(", ") })}
              </p>
            )}
            {failure && (
              <Banner tone="danger" icon={TriangleExclamationPoint} title={t("gateway.add.review.failed", "Couldn't add it")}>
                {failure}
              </Banner>
            )}
          </>
        )}
      </DialogBody>
      <div className="dialog-actions">
        <Button icon={ArrowLeft} onPress={onBack}>
          {t("gateway.add.review.back", "Back")}
        </Button>
        <span className="toolbar-spacer" />
        <Button onPress={onClose}>{t("gateway.add.cancel", "Cancel")}</Button>
        <Button type="submit" variant="primary" icon={Plus} isPending={saving} isDisabled={!way || !!blocked}>
          {t("gateway.add.review.submit", "Add Server")}
        </Button>
      </div>
    </form>
  );
}

export default function AddServerDialog({ taken, onClose }: { taken: string[]; onClose: () => void }) {
  const [picked, setPicked] = useState<CatalogEntry | null>(null);
  return (
    <ModalOverlay className="modal-overlay" isOpen onOpenChange={(open) => !open && onClose()} isDismissable>
      <Modal className="modal modal-wide">
        <Dialog className="dialog mcp-add-dialog">
          {picked ? <Review entry={picked} taken={taken} onBack={() => setPicked(null)} onClose={onClose} /> : <Browse onPick={setPicked} onClose={onClose} />}
        </Dialog>
      </Modal>
    </ModalOverlay>
  );
}
