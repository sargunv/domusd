import { useQuery } from "@tanstack/react-query";
import { getRouteApi } from "@tanstack/react-router";
import {
  CircleAlert,
  FileCode2,
  FileText,
  Lock,
  Save,
  Undo2,
} from "lucide-react";
import { Tabs } from "radix-ui";
import { useEffect, useRef, useState } from "react";

import { CodeEditor } from "../components/code-editor";
import { ReloadButton, RollbackButton } from "../components/config-actions";
import {
  ConfigDiff,
  DiffLayoutToggle,
  useDiffLayout,
} from "../components/config-diff";
import { errorMessage, type ConfigFileSummary } from "../lib/api";
import {
  baseName,
  defaultConfigFile,
  formatBytes,
  groupConfigFiles,
} from "../lib/config-files";
import { useWriteConfigFile } from "../lib/mutations";
import {
  authMeQuery,
  configFileQuery,
  configFilesQuery,
  configHistoryQuery,
  healthQuery,
} from "../lib/queries";
import { formatRelative, formatTimestamp, useNow } from "../lib/time";
import { Badge } from "../ui/badge";
import { Button } from "../ui/button";
import { cx } from "../ui/cx";
import { Dot } from "../ui/dot";
import { Empty, ErrorState, Loading } from "../ui/state";
import { TabBar, TabBarItem } from "../ui/tabs";
import type { ConfigTab } from "./config-search";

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

/* ---------------------------------------------------------------------------
 * Files
 * ------------------------------------------------------------------------- */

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
    <nav aria-label="Config files" className="grid content-start gap-3 p-2">
      {groups.map((group) => (
        <div key={group.key} className="grid gap-px">
          {group.title !== null && (
            <h2 className="px-2 pt-1 pb-1 font-mono text-[11.5px] font-medium text-ink-3">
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
                  "flex h-8 items-center gap-2 rounded-[5px] px-2 text-left text-[13px] pointer-coarse:h-10",
                  active
                    ? "bg-subtle font-medium text-ink"
                    : "text-ink-2 hover:bg-subtle/60 hover:text-ink",
                  group.title !== null && "pl-3",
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

function SaveError({ message }: { message: string }) {
  return (
    <div
      role="alert"
      className="flex items-start gap-2.5 border-b border-fault/30 bg-fault/5 px-3 py-2.5 md:px-4"
    >
      <CircleAlert className="mt-0.5 size-4 shrink-0 text-fault" />
      <div className="grid min-w-0 flex-1 gap-1">
        <p className="text-[13px] font-semibold text-ink">
          Not saved. The kernel rejected this change, and the running
          configuration is unchanged.
        </p>
        <pre className="max-h-48 overflow-auto font-mono text-[12px] leading-relaxed break-words whitespace-pre-wrap text-fault">
          {message}
        </pre>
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
}: {
  path: string;
  draft: string | undefined;
  readOnly: string | null;
  active: boolean;
  onDraft: (path: string, text: string | undefined) => void;
}) {
  const file = useQuery(configFileQuery(path));
  const write = useWriteConfigFile();
  const [message, setMessage] = useState("");
  const content = file.data?.content;
  const text = draft ?? content ?? "";
  const dirty =
    draft !== undefined && content !== undefined && draft !== content;
  const canSave = readOnly === null && dirty && !write.isPending;

  const save = () => {
    if (!canSave) {
      return;
    }
    write.mutate(
      {
        path,
        content: text,
        commit_message: message.trim() === "" ? null : message.trim(),
      },
      {
        onSuccess: (outcome) => {
          if (outcome.applied) {
            onDraft(path, undefined);
            setMessage("");
          }
        },
      },
    );
  };
  const saveRef = useRef(save);
  useEffect(() => {
    saveRef.current = save;
  });

  // Cmd/Ctrl+S anywhere on the Files tab saves, not only inside the editor.
  // Skip events already handled by CodeMirror's Mod-s keymap, and ignore the
  // shortcut while this tab is hidden behind History & Diffs.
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
        saveRef.current();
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

  return (
    <section
      aria-label={path}
      className="flex min-h-[60vh] min-w-0 flex-col bg-surface lg:min-h-0"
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
          <div className="flex w-full items-center gap-1.5 sm:w-auto">
            <label className="min-w-0 flex-1 sm:w-64 sm:flex-none">
              <span className="sr-only">Commit message</span>
              <input
                value={message}
                onChange={(event) => setMessage(event.target.value)}
                placeholder={`chore(config): edit ${baseName(path)}`}
                className="h-7 w-full rounded-[5px] border border-line bg-bg px-2 text-[12.5px] text-ink outline-none placeholder:text-ink-3 focus:border-focus pointer-coarse:h-10"
              />
            </label>
            {dirty && (
              <Button
                variant="ghost"
                size="icon"
                aria-label="Discard changes"
                title="Discard changes"
                onClick={() => {
                  onDraft(path, undefined);
                  write.reset();
                }}
              >
                <Undo2 className="size-3.5" />
              </Button>
            )}
            <Button
              variant="primary"
              disabled={!canSave}
              onClick={save}
              title="Validate, simulate the last 24 hours, commit and hot-reload (Cmd/Ctrl+S)"
            >
              <Save className="size-3.5" />
              {write.isPending ? "Checking" : "Save & reload"}
              <kbd className="ml-0.5 hidden font-sans text-[11px] opacity-60 md:inline">
                ⌘S
              </kbd>
            </Button>
          </div>
        )}
      </div>
      {write.isError && <SaveError message={errorMessage(write.error)} />}
      {warnings.length > 0 && (
        <div className="border-b border-line bg-warn/5 px-3 py-2 text-[12.5px] text-warn md:px-4">
          {warnings.join("\n")}
        </div>
      )}
      {file.isPending && (
        <Loading rows={8} className="p-4" label="Loading file" />
      )}
      {file.isError && (
        <div className="p-4">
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
          readOnly={readOnly !== null || write.isPending}
          label={`Edit ${path}`}
          onChange={(next) =>
            onDraft(path, next === content ? undefined : next)
          }
          onSave={save}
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
  drafts: Record<string, string>;
  onDraft: (path: string, text: string | undefined) => void;
}) {
  const navigate = route.useNavigate();
  const files = useQuery(configFilesQuery);
  const list = files.data?.files ?? [];
  const selected =
    file !== undefined && list.some((item) => item.path === file)
      ? file
      : defaultConfigFile(list);

  if (files.isPending) {
    return <Loading rows={6} className="p-4" label="Loading files" />;
  }
  if (files.isError) {
    return (
      <div className="p-4">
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
      <Empty title="No config files" className="px-4">
        domusd found no declarative files in its config directory.
      </Empty>
    );
  }
  return (
    <div className="grid min-h-0 flex-1 lg:grid-cols-[260px_minmax(0,1fr)]">
      <aside className="max-h-56 overflow-y-auto border-b border-line bg-surface lg:max-h-none lg:border-r lg:border-b-0">
        <FileTree
          files={list}
          selected={selected}
          dirty={new Set(Object.keys(drafts))}
          onPick={(path) =>
            void navigate({
              search: (prev) => ({ ...prev, file: path }),
              replace: true,
            })
          }
        />
      </aside>
      <Editor
        key={selected}
        path={selected}
        draft={drafts[selected]}
        readOnly={readOnly}
        active={active}
        onDraft={onDraft}
      />
    </div>
  );
}

/* ---------------------------------------------------------------------------
 * History & diffs
 * ------------------------------------------------------------------------- */

function HistoryTab({
  commit,
  readOnly,
}: {
  commit?: string;
  readOnly: string | null;
}) {
  const navigate = route.useNavigate();
  const history = useQuery(configHistoryQuery);
  const now = useNow(30_000);
  const [layout, setLayout] = useDiffLayout();
  const commits = history.data?.commits ?? [];
  const latest = commits[0];
  const selected = commit ?? latest?.hash;

  if (history.isPending) {
    return <Loading rows={6} className="p-4" label="Loading history" />;
  }
  if (history.isError) {
    return (
      <div className="p-4">
        <ErrorState
          error={history.error}
          title="Couldn't load configuration history"
          onRetry={() => void history.refetch()}
        />
      </div>
    );
  }
  if (commits.length === 0 || selected === undefined) {
    return (
      <Empty title="No history" className="px-4">
        {history.data.mode === "readonly"
          ? "Read-only configuration has no commit history."
          : "Save a change to your configuration to see it here."}
      </Empty>
    );
  }
  return (
    <div className="grid min-h-0 flex-1 lg:grid-cols-[320px_minmax(0,1fr)]">
      <aside className="max-h-64 overflow-y-auto border-b border-line bg-surface lg:max-h-none lg:border-r lg:border-b-0">
        <ol className="grid gap-px p-2">
          {commits.map((item, index) => {
            const active = item.hash === selected;
            return (
              <li key={item.hash}>
                <button
                  type="button"
                  aria-current={active ? "true" : undefined}
                  onClick={() =>
                    void navigate({
                      search: (prev) => ({ ...prev, commit: item.hash }),
                      replace: true,
                    })
                  }
                  className={cx(
                    "grid w-full gap-0.5 rounded-[5px] px-2 py-1.5 text-left",
                    active ? "bg-subtle" : "hover:bg-subtle/60",
                  )}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <span
                      className={cx(
                        "min-w-0 flex-1 truncate text-[13px]",
                        active ? "font-medium text-ink" : "text-ink-2",
                      )}
                    >
                      {item.message}
                    </span>
                    {index === 0 && <Badge tone="ok">Running</Badge>}
                  </span>
                  <span className="flex items-center gap-2 text-[11.5px] text-ink-3">
                    <span className="font-mono">{item.hash.slice(0, 7)}</span>
                    <span className="min-w-0 truncate">{item.author}</span>
                    <time
                      dateTime={item.timestamp}
                      title={formatTimestamp(item.timestamp)}
                      className="ml-auto shrink-0"
                    >
                      {formatRelative(item.timestamp, now)}
                    </time>
                  </span>
                </button>
              </li>
            );
          })}
        </ol>
      </aside>
      <section aria-label="Diff" className="min-w-0 overflow-y-auto bg-bg">
        <div className="flex min-h-11 flex-wrap items-center gap-2 border-b border-line bg-surface px-3 py-1.5 md:px-4">
          <DiffLayoutToggle value={layout} onChange={setLayout} />
          <span className="ml-auto" />
          {readOnly === null && (
            <RollbackButton
              disabled={latest === undefined}
              title={`Revert "${latest?.message ?? "the latest commit"}" and reload`}
            />
          )}
        </div>
        <ConfigDiff hash={selected} layout={layout} className="p-3 md:p-4" />
      </section>
    </div>
  );
}

/* ---------------------------------------------------------------------------
 * The page
 * ------------------------------------------------------------------------- */

/**
 * The declarative configuration: edit TOML and Starlark with validation
 * and a 24-hour simulation on every save, and read each commit's diff.
 */
export function ConfigRoute() {
  const search = route.useSearch();
  const navigate = route.useNavigate();
  const readOnly = useReadOnlyReason();
  const tab: ConfigTab = search.tab ?? "files";
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const hasDrafts = Object.keys(drafts).length > 0;

  const setDraft = (path: string, text: string | undefined) =>
    setDrafts((current) => {
      if (text === undefined) {
        if (!(path in current)) {
          return current;
        }
        const next = { ...current };
        delete next[path];
        return next;
      }
      return current[path] === text ? current : { ...current, [path]: text };
    });

  useEffect(() => {
    if (!hasDrafts) {
      return;
    }
    const onBeforeUnload = (event: BeforeUnloadEvent) => {
      event.preventDefault();
    };
    window.addEventListener("beforeunload", onBeforeUnload);
    return () => window.removeEventListener("beforeunload", onBeforeUnload);
  }, [hasDrafts]);

  return (
    <Tabs.Root
      value={tab}
      onValueChange={(next) => {
        if (next === "files" || next === "history") {
          void navigate({
            search: (prev) => ({
              ...prev,
              tab: next === "files" ? undefined : next,
            }),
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
          onDraft={setDraft}
        />
      </Tabs.Content>
      <Tabs.Content
        value="history"
        className="flex min-h-0 flex-1 flex-col outline-none data-[state=inactive]:hidden"
      >
        <HistoryTab commit={search.commit} readOnly={readOnly} />
      </Tabs.Content>
    </Tabs.Root>
  );
}
