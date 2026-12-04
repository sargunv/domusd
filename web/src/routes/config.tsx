import { useQuery } from "@tanstack/react-query";
import { getRouteApi, Link } from "@tanstack/react-router";
import {
  AlignLeft,
  CheckCircle2,
  ChevronDown,
  CircleAlert,
  FileCode2,
  FilePlus2,
  FileText,
  History,
  LoaderCircle,
  Lock,
  Save,
  Sparkles,
  Undo2,
  X,
} from "lucide-react";
import { Tabs } from "radix-ui";
import { useEffect, useRef, useState } from "react";

import { CodeEditor } from "../components/code-editor";
import { ReloadButton } from "../components/config-actions";
import { ConfigHistoryTab } from "../components/config-history-tab";
import {
  errorMessage,
  type ConfigFileSummary,
  type WriteConfigOutcome,
} from "../lib/api";
import {
  clearConfigJump,
  requestConfigJump,
  setConfigDraft,
  useConfigDraftHint,
  useConfigDrafts,
  useConfigJump,
} from "../lib/config-drafts";
import {
  baseName,
  defaultConfigFile,
  formatBytes,
  groupConfigFiles,
} from "../lib/config-files";
import { formattableKind, formatConfigText } from "../lib/format";
import { useSuggestCommitMessage, useWriteConfigFile } from "../lib/mutations";
import {
  agentStatusQuery,
  authMeQuery,
  configFileQuery,
  configFilesQuery,
  healthQuery,
} from "../lib/queries";
import { toast } from "../lib/toast";
import { Button, buttonStyles } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Input } from "../ui/input";
import { Empty, ErrorState, Loading } from "../ui/state";
import { TabBar, TabBarItem } from "../ui/tabs";
import { switchConfigTab, type ConfigTab } from "./config-search";

const route = getRouteApi("/config");

/**
 * Why this person can't write config, or null when they can: only admins
 * may, and never when the config directory is mounted read-only.
 */
function useReadOnlyReason(): string | null {
  const me = useQuery(authMeQuery);
  const health = useQuery(healthQuery);
  if (health.data?.git_mode === "readonly") {
    return "This configuration is mounted read-only; domusd won't write to it.";
  }
  if (me.data !== undefined && me.data.role !== "admin") {
    return "Only admins can change the configuration. You can read it and its history.";
  }
  if (me.isError) {
    return "Sign in as an admin to change the configuration.";
  }
  return null;
}

function ReadOnlyBanner({ reason }: { reason: string }) {
  return (
    <div
      role="status"
      className="flex items-center gap-2 border-b border-line bg-bg px-3 py-2 text-[12.5px] text-ink-2 md:px-4"
    >
      <Lock className="size-3.5 shrink-0 text-steel" />
      <span className="min-w-0">
        <span className="font-medium text-ink">Read-only.</span> {reason}
      </span>
    </div>
  );
}

function FileTree({
  files,
  selected,
  dirty,
  onPick,
}: {
  files: readonly ConfigFileSummary[];
  selected: string | undefined;
  dirty: ReadonlySet<string>;
  onPick: (path: string) => void;
}) {
  const groups = groupConfigFiles(files);
  return (
    <nav
      aria-label="Config files"
      className="grid content-start gap-2.5 px-1.5 py-1.5 md:px-2 md:py-2"
    >
      {groups.map((group) => (
        <div key={group.key} className="grid gap-px">
          {group.title !== null && (
            <h2 className="px-1.5 pt-1 pb-1 font-mono text-[11.5px] font-medium text-ink-3 md:px-2">
              {group.title}
            </h2>
          )}
          {group.files.map((file) => {
            const active = file.path === selected;
            const star = file.path.endsWith(".star");
            return (
              <button
                key={file.path}
                type="button"
                onClick={() => onPick(file.path)}
                aria-current={active ? "true" : undefined}
                title={file.path}
                className={cx(
                  "flex h-8 items-center gap-2 rounded-[5px] px-1.5 text-left text-[13px] md:px-2 pointer-coarse:h-9",
                  active
                    ? "bg-subtle font-medium text-ink"
                    : "text-ink-2 hover:bg-subtle/60 hover:text-ink",
                  group.title !== null && "pl-2.5 md:pl-3",
                )}
              >
                {star ? (
                  <FileCode2 className="size-3.5 shrink-0 text-ink-3" />
                ) : (
                  <FileText className="size-3.5 shrink-0 text-ink-3" />
                )}
                <span className="min-w-0 flex-1 truncate font-mono text-[12.5px]">
                  {baseName(file.path)}
                </span>
                {dirty.has(file.path) ? (
                  <Dot tone="lit" size="sm" label="Unsaved changes" />
                ) : (
                  <span className="shrink-0 text-[11px] text-ink-3 tabular-nums">
                    {formatBytes(file.bytes)}
                  </span>
                )}
              </button>
            );
          })}
        </div>
      ))}
    </nav>
  );
}

function classifySaveError(message: string): string {
  const lower = message.toLowerCase();
  if (lower.includes("simulation")) {
    return "24-hour simulation failed";
  }
  if (lower.includes("starlark")) {
    return "Starlark validation failed";
  }
  if (lower.includes("validation") || lower.includes("unknown room")) {
    return "Configuration validation failed";
  }
  if (lower.includes("toml")) {
    return "TOML syntax error";
  }
  return "Save rejected";
}

function SaveError({
  message,
  onDismiss,
}: {
  message: string;
  onDismiss: () => void;
}) {
  return (
    <div
      role="alert"
      className="flex items-start gap-2.5 border-b border-fault/30 bg-fault/5 px-3 py-2.5 md:px-4"
    >
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-fault" />
      <div className="grid min-w-0 flex-1 gap-1">
        <p className="text-[13px] font-semibold text-ink">
          {classifySaveError(message)} — not saved; the running configuration is
          unchanged.
        </p>
        <pre className="max-h-48 overflow-auto font-mono text-[12px] leading-relaxed break-words whitespace-pre-wrap text-fault">
          {message}
        </pre>
      </div>
      <Button
        variant="ghost"
        size="icon"
        aria-label="Dismiss error"
        onClick={onDismiss}
      >
        <X className="size-3.5" />
      </Button>
    </div>
  );
}

function SaveProgress({ formatting }: { formatting: boolean }) {
  return (
    <div
      role="status"
      aria-live="polite"
      className="flex items-center gap-2.5 border-b border-line bg-bg px-3 py-2 text-[12.5px] text-ink-2 md:px-4"
    >
      <LoaderCircle className="size-3.5 shrink-0 animate-spin text-ink-3 motion-reduce:animate-none" />
      <span className="min-w-0">
        {formatting ? (
          <>
            <strong className="font-medium text-ink">Formatting</strong> file…
          </>
        ) : (
          <>
            <strong className="font-medium text-ink">Running checks:</strong>{" "}
            validate TOML &amp; Starlark → 24h replay simulation → commit &amp;
            reload…
          </>
        )}
      </span>
    </div>
  );
}

function SaveSuccess({
  outcome,
  onDismiss,
}: {
  outcome: WriteConfigOutcome;
  onDismiss: () => void;
}) {
  return (
    <div
      role="status"
      aria-live="polite"
      className="flex flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-ok/25 bg-ok/5 px-3 py-2 text-[12.5px] text-ink-2 md:px-4"
    >
      <CheckCircle2 className="size-4 shrink-0 text-ok" />
      <p className="min-w-0 flex-1">
        <strong className="font-medium text-ink">
          {outcome.applied
            ? `Saved ${outcome.path}`
            : `Checked ${outcome.path}`}
        </strong>
        {" — "}
        {outcome.summary}
        {outcome.commit_hash && (
          <>
            {" "}
            <span className="font-mono text-[12px] text-ink-3">
              ({outcome.commit_hash.slice(0, 7)})
            </span>
          </>
        )}
      </p>
      <div className="flex items-center gap-1.5">
        {outcome.commit_hash && (
          <Link
            to="/config"
            search={(prev) => ({
              ...prev,
              tab: "history",
              commit: outcome.commit_hash ?? undefined,
            })}
            className={buttonStyles({ variant: "subtle", size: "xs" })}
          >
            <History className="size-3.5" />
            View diff
          </Link>
        )}
        <Button
          variant="ghost"
          size="icon"
          aria-label="Dismiss save confirmation"
          onClick={onDismiss}
        >
          <X className="size-3.5" />
        </Button>
      </div>
    </div>
  );
}

function Editor({
  path,
  draft,
  readOnly,
  active,
  onDraft,
  onOpenLocation,
}: {
  path: string;
  draft: string | undefined;
  readOnly: string | null;
  active: boolean;
  onDraft: (path: string, text: string | undefined) => void;
  onOpenLocation: (path: string, line: number, character: number) => void;
}) {
  const file = useQuery(configFileQuery(path));
  const agent = useQuery(agentStatusQuery);
  const write = useWriteConfigFile();
  const suggest = useSuggestCommitMessage();
  const jump = useConfigJump(path);
  const draftHint = useConfigDraftHint(path);
  const [message, setMessage] = useState("");
  const [formatting, setFormatting] = useState(false);
  const [savedBanner, setSavedBanner] = useState<WriteConfigOutcome | null>(
    null,
  );
  const [formatSync, setFormatSync] = useState<
    { text: string; seq: number } | undefined
  >(undefined);
  const formatSeq = useRef(0);
  const suggestGen = useRef(0);

  const agentEnabled = agent.data?.enabled === true;
  const content = file.data?.content;
  const text = draft ?? content ?? "";
  const dirty =
    draft !== undefined && content !== undefined && draft !== content;
  const formattable = formattableKind(path) !== null;
  const busy = write.isPending || formatting;
  const canSave = readOnly === null && dirty && !busy;
  const canFormat =
    readOnly === null && formattable && content !== undefined && !busy;
  const canSuggest = dirty && agentEnabled && !suggest.isPending;

  const suggestMessage = () => {
    if (!canSuggest) {
      return;
    }
    const mine = ++suggestGen.current;
    suggest.mutate(
      { path, content: text },
      {
        onSuccess: (result) => {
          if (suggestGen.current === mine) {
            setMessage(result.message);
          }
        },
      },
    );
  };

  const formatBuffer = async () => {
    if (!canFormat) {
      return;
    }
    setFormatting(true);
    try {
      const outcome = await formatConfigText(path, text);
      if (outcome.status === "formatted" && outcome.changed) {
        const seq = ++formatSeq.current;
        setFormatSync({ text: outcome.text, seq });
        onDraft(path, outcome.text === content ? undefined : outcome.text);
      } else if (outcome.status === "error") {
        toast({
          tone: "fault",
          title: `Couldn't format ${baseName(path)}`,
          body: outcome.message,
        });
      }
    } finally {
      setFormatting(false);
    }
  };

  const save = async () => {
    if (!canSave) {
      return;
    }
    suggestGen.current++;
    let toSave = text;
    if (formattable) {
      setFormatting(true);
      try {
        const outcome = await formatConfigText(path, text);
        if (outcome.status === "formatted" && outcome.changed) {
          toSave = outcome.text;
          const seq = ++formatSeq.current;
          setFormatSync({ text: toSave, seq });
          onDraft(path, toSave === content ? undefined : toSave);
        }
      } finally {
        setFormatting(false);
      }
    }
    write.mutate(
      {
        path,
        content: toSave,
        commit_message: message.trim() === "" ? null : message.trim(),
      },
      {
        onSuccess: (outcome) => {
          setSavedBanner(outcome);
          if (outcome.applied) {
            onDraft(path, undefined);
            setMessage("");
          }
        },
      },
    );
  };
  const saveRef = useRef(save);
  const formatRef = useRef(formatBuffer);
  useEffect(() => {
    saveRef.current = save;
    formatRef.current = formatBuffer;
  });

  // Cmd/Ctrl+S anywhere on the Files tab saves, not only inside the editor.
  useEffect(() => {
    if (!active) {
      return;
    }
    const onKey = (event: KeyboardEvent) => {
      if (
        !event.defaultPrevented &&
        (event.metaKey || event.ctrlKey) &&
        event.key.toLowerCase() === "s"
      ) {
        event.preventDefault();
        void saveRef.current();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [active]);

  const outcome = write.data;
  const warnings =
    outcome !== undefined && outcome.path === path
      ? outcome.simulation_errors
      : [];
  let saveLabel = "Save & reload";
  if (formatting) {
    saveLabel = "Formatting…";
  } else if (write.isPending) {
    saveLabel = "Validating…";
  }

  return (
    <section
      aria-label={path}
      className="flex min-h-0 min-w-0 flex-1 flex-col bg-surface"
    >
      <div className="flex min-h-11 shrink-0 flex-wrap items-center gap-x-3 gap-y-2 border-b border-line px-3 py-1.5 md:px-4">
        <div className="flex min-w-0 flex-1 items-center gap-2">
          <h2 className="truncate font-mono text-[13px] font-medium text-ink">
            {path}
          </h2>
          {dirty && (
            <span className="inline-flex shrink-0 items-center gap-1.5 text-[12px] text-ink-2">
              <Dot tone="lit" size="sm" />
              Unsaved
            </span>
          )}
        </div>
        {readOnly === null && (
          <div className="flex w-full items-center gap-1.5 sm:w-auto pointer-coarse:gap-2.5">
            <div className="relative min-w-0 flex-1 sm:w-72 sm:flex-none">
              <label>
                <span className="sr-only">Commit message</span>
                <Input
                  size="sm"
                  surface="bg"
                  value={message}
                  onChange={(event) => setMessage(event.target.value)}
                  placeholder={`chore(config): edit ${baseName(path)}`}
                  className={cx(agentEnabled && "pr-8 pointer-coarse:pr-10")}
                />
              </label>
              {agentEnabled && (
                <button
                  type="button"
                  onClick={suggestMessage}
                  disabled={!canSuggest}
                  aria-label="Generate commit message"
                  title={
                    dirty
                      ? "Generate a commit message from this diff"
                      : "Edit the file to generate a commit message"
                  }
                  className="absolute inset-y-0 right-0.5 my-auto flex size-6 items-center justify-center rounded-[4px] text-ink-3 hover:bg-subtle hover:text-accent disabled:pointer-events-none disabled:opacity-40 pointer-coarse:size-8"
                >
                  <Sparkles
                    className={cx(
                      "size-3.5",
                      suggest.isPending &&
                        "animate-pulse text-accent motion-reduce:animate-none",
                    )}
                  />
                </button>
              )}
            </div>
            {formattable && (
              <Button
                variant="ghost"
                size="icon"
                disabled={!canFormat}
                aria-label="Format file"
                title="Format file (Shift+Alt+F, also runs on save)"
                onClick={() => void formatBuffer()}
              >
                <AlignLeft className="size-3.5" />
              </Button>
            )}
            {dirty && (
              <Button
                variant="ghost"
                size="icon"
                aria-label="Discard changes"
                title="Discard changes"
                onClick={() => {
                  suggestGen.current++;
                  onDraft(path, undefined);
                  setMessage("");
                  setSavedBanner(null);
                  write.reset();
                }}
              >
                <Undo2 className="size-3.5" />
              </Button>
            )}
            <Button
              variant="primary"
              disabled={!canSave}
              onClick={() => void save()}
              title="Format, validate, simulate the last 24 hours, commit and hot-reload (Cmd/Ctrl+S)"
            >
              {busy ? (
                <LoaderCircle className="size-3.5 animate-spin motion-reduce:animate-none" />
              ) : (
                <Save className="size-3.5" />
              )}
              {saveLabel}
              <kbd className="ml-0.5 hidden font-sans text-[11px] opacity-60 md:inline">
                ⌘S
              </kbd>
            </Button>
          </div>
        )}
      </div>
      {busy && <SaveProgress formatting={formatting} />}
      {!busy && write.isError && (
        <SaveError
          message={errorMessage(write.error)}
          onDismiss={() => write.reset()}
        />
      )}
      {!busy &&
        !write.isError &&
        savedBanner !== null &&
        (!dirty || !savedBanner.applied) && (
          <SaveSuccess
            outcome={savedBanner}
            onDismiss={() => setSavedBanner(null)}
          />
        )}
      {!busy && !write.isError && dirty && draftHint !== undefined && (
        <div
          role="status"
          className="flex items-center gap-2 border-b border-line bg-bg px-3 py-2 text-[12.5px] text-ink-2 md:px-4"
        >
          <FilePlus2 className="size-3.5 shrink-0 text-ink-3" />
          <span className="min-w-0 flex-1">{draftHint}</span>
        </div>
      )}
      {warnings.length > 0 && (
        <div className="border-b border-line bg-warn/5 px-3 py-2 text-[12.5px] text-warn md:px-4">
          {warnings.join("\n")}
        </div>
      )}
      {file.isPending && (
        <Loading rows={8} className="p-3 md:p-4" label="Loading file" />
      )}
      {file.isError && (
        <div className="p-3 md:p-4">
          <ErrorState
            error={file.error}
            title={`Couldn't open ${path}`}
            onRetry={() => void file.refetch()}
          />
        </div>
      )}
      {content !== undefined && (
        <CodeEditor
          docKey={path}
          path={path}
          value={text}
          syncValue={dirty ? undefined : content}
          formatSync={formatSync}
          originalValue={content}
          readOnly={readOnly !== null || busy}
          label={`Edit ${path}`}
          onChange={(next) => {
            if (savedBanner !== null) {
              setSavedBanner(null);
            }
            onDraft(path, next === content ? undefined : next);
          }}
          onSave={() => void saveRef.current()}
          onFormat={() => void formatRef.current()}
          onJumpToLocation={onOpenLocation}
          jumpTo={jump}
          onJumped={(seq) => clearConfigJump(path, seq)}
          className="flex-1 overflow-hidden"
        />
      )}
    </section>
  );
}

function FilesTab({
  file,
  readOnly,
  active,
  drafts,
  onDraft,
}: {
  file?: string;
  readOnly: string | null;
  active: boolean;
  drafts: Readonly<Record<string, string>>;
  onDraft: (path: string, text: string | undefined) => void;
}) {
  const navigate = route.useNavigate();
  const files = useQuery(configFilesQuery);
  const [pickerOpen, setPickerOpen] = useState(false);
  const list = files.data?.files ?? [];
  const selected =
    file !== undefined && list.some((item) => item.path === file)
      ? file
      : defaultConfigFile(list);

  if (files.isPending) {
    return <Loading rows={6} className="p-3 md:p-4" label="Loading files" />;
  }
  if (files.isError) {
    return (
      <div className="p-3 md:p-4">
        <ErrorState
          error={files.error}
          title="Couldn't list config files"
          onRetry={() => void files.refetch()}
        />
      </div>
    );
  }
  if (list.length === 0 || selected === undefined) {
    return (
      <Empty title="No config files" className="px-3 md:px-4">
        domusd found no declarative files in its config directory.
      </Empty>
    );
  }
  const dirtySet = new Set(Object.keys(drafts));
  const selectedStar = selected.endsWith(".star");
  return (
    <div className="flex min-h-0 flex-1 flex-col lg:grid lg:grid-cols-[260px_minmax(0,1fr)]">
      <div className="shrink-0 border-b border-line bg-surface lg:hidden">
        <button
          type="button"
          aria-expanded={pickerOpen}
          aria-controls="config-file-tree"
          onClick={() => setPickerOpen((open) => !open)}
          className="flex min-h-11 w-full items-center gap-2 px-3 py-2 text-left hover:bg-subtle/60"
        >
          {selectedStar ? (
            <FileCode2 className="size-3.5 shrink-0 text-ink-3" />
          ) : (
            <FileText className="size-3.5 shrink-0 text-ink-3" />
          )}
          <span className="min-w-0 flex-1 truncate font-mono text-[12.5px] font-medium text-ink">
            {selected}
          </span>
          {dirtySet.has(selected) && (
            <Dot tone="lit" size="sm" label="Unsaved changes" />
          )}
          <span className="shrink-0 text-[11.5px] text-ink-3 tabular-nums">
            {list.length} {list.length === 1 ? "file" : "files"}
          </span>
          <ChevronDown
            className={cx(
              "size-4 shrink-0 text-ink-3 transition-transform duration-150",
              pickerOpen && "rotate-180",
            )}
          />
        </button>
      </div>
      <aside
        id="config-file-tree"
        className={cx(
          "shrink-0 overflow-y-auto border-b border-line bg-surface lg:block lg:max-h-none lg:border-r lg:border-b-0",
          pickerOpen ? "max-h-64" : "hidden",
        )}
      >
        <FileTree
          files={list}
          selected={selected}
          dirty={dirtySet}
          onPick={(path) => {
            setPickerOpen(false);
            void navigate({
              search: (prev) => ({ ...prev, file: path }),
              replace: true,
            });
          }}
        />
      </aside>
      <Editor
        key={selected}
        path={selected}
        draft={drafts[selected]}
        readOnly={readOnly}
        active={active}
        onDraft={onDraft}
        onOpenLocation={(path, line, character) => {
          requestConfigJump(path, line, character);
          void navigate({
            search: (prev) => ({ ...prev, file: path }),
          });
        }}
      />
    </div>
  );
}

/**
 * The declarative configuration: edit TOML and Starlark with dprint
 * formatting, validation and a 24-hour simulation on every save, and read
 * each commit's diff.
 */
export function ConfigRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const readOnly = useReadOnlyReason();
  const tab: ConfigTab = search.tab ?? "files";
  const drafts = useConfigDrafts();
  const hasDrafts = Object.keys(drafts).length > 0;

  return (
    <Tabs.Root
      value={tab}
      onValueChange={(next) => {
        if (next === "files" || next === "history") {
          void navigate({
            search: (prev) => switchConfigTab(prev, next),
            replace: true,
          });
        }
      }}
      className="flex h-full min-h-0 flex-col"
    >
      <div className="flex shrink-0 items-stretch border-b border-line bg-surface pr-3 md:pr-4">
        <TabBar label="Config" className="flex-1 border-b-0">
          <TabBarItem value="files">
            <span className="inline-flex items-center gap-1.5">
              Files
              {hasDrafts && <Dot tone="lit" size="sm" label="Unsaved edits" />}
            </span>
          </TabBarItem>
          <TabBarItem value="history">History &amp; Diffs</TabBarItem>
        </TabBar>
        <div className="flex items-center">
          <ReloadButton size="xs" />
        </div>
      </div>
      {readOnly !== null && <ReadOnlyBanner reason={readOnly} />}
      <Tabs.Content
        value="files"
        forceMount
        className="flex min-h-0 flex-1 flex-col outline-none data-[state=inactive]:hidden"
      >
        <FilesTab
          file={search.file}
          readOnly={readOnly}
          active={tab === "files"}
          drafts={drafts}
          onDraft={setConfigDraft}
        />
      </Tabs.Content>
      <Tabs.Content
        value="history"
        className="flex min-h-0 flex-1 flex-col outline-none data-[state=inactive]:hidden"
      >
        <ConfigHistoryTab
          commit={search.commit}
          readOnly={readOnly}
          onSelectCommit={(hash) =>
            void navigate({
              search: (prev) => ({ ...prev, commit: hash }),
              replace: true,
            })
          }
        />
      </Tabs.Content>
    </Tabs.Root>
  );
}
