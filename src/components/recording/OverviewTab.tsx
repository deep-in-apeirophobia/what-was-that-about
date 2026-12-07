import { useMemo, useState } from "react";
import clsx from "clsx";
import { Check, ChevronRight, ListPlus, Plus, Sparkles, User } from "lucide-react";
import { formatTime, pluralize } from "../../lib/format";
import { findActiveIndex } from "../../lib/segments";
import { addedKeys, categoryLabel, itemKey } from "../../lib/tasks";
import { detectDirection } from "../../lib/text";
import type { ActionItem, Chapter, Tag } from "../../lib/types";
import { useApp } from "../../store/app";
import { useTasks } from "../../store/tasks";
import { toast } from "../../store/toasts";
import { DueChip } from "../tasks/TaskParts";
import { Button } from "../ui/Button";
import { usePlayer } from "../../store/player";
import { useRecording } from "../../store/recording";
import { hasApiKey, useSettings } from "../../store/settings";
import { Markdown } from "../ui/Markdown";
import { Spinner, timePillClass } from "../ui/misc";
import { NoKeyCta, PanelSection } from "./AiCta";
import { seekToSegment } from "./actions";
import { AnalyzeButton, shouldFixFirst } from "./AnalyzeButton";

function ChapterList({ chapters }: { chapters: Chapter[] }) {
  const active = usePlayer((s) => findActiveIndex(chapters, s.time));
  return (
    <ol className="space-y-px">
      {chapters.map((c, i) => (
        <li key={`${c.startSegment}-${i}`}>
          <button
            type="button"
            onClick={() => usePlayer.getState().seek(c.start, true)}
            className={clsx(
              "flex w-full items-start gap-2.5 rounded-lg px-2 py-1.5 text-start transition-colors",
              i === active ? "bg-active-row" : "hover:bg-hover",
            )}
          >
            <span className={clsx("mt-px w-10 shrink-0 text-[12px] tabular-nums", i === active ? "font-medium text-accent" : "text-faint")}>
              {formatTime(c.start)}
            </span>
            <span className="min-w-0 flex-1">
              <span className="block text-[13px] font-medium" dir="auto">
                {c.title}
              </span>
              {c.summary && (
                <span className="mt-0.5 line-clamp-2 block text-[12px] text-muted" dir="auto">
                  {c.summary}
                </span>
              )}
            </span>
          </button>
        </li>
      ))}
    </ol>
  );
}

function TopicChips({ tags }: { tags: Tag[] }) {
  const selectedTag = useRecording((s) => s.selectedTag);
  const selectTag = useRecording((s) => s.selectTag);
  const sorted = [...tags].sort((a, b) => b.segments.length - a.segments.length);
  return (
    <>
      <div className="flex flex-wrap gap-1.5">
        {sorted.map((t) => {
          const on = t.name === selectedTag;
          return (
            <button
              key={t.name}
              type="button"
              aria-pressed={on}
              onClick={() => selectTag(on ? null : t.name)}
              title={t.description}
              className={clsx(
                "inline-flex items-center gap-1.5 rounded-full border px-2.5 py-1 text-[12.5px] transition-colors",
                on ? "border-ok bg-ok-soft text-ok" : "border-line bg-surface text-muted hover:border-line-strong hover:text-fg",
              )}
            >
              <span dir="auto">{t.name}</span>
              <span className={clsx("text-[11px] tabular-nums", on ? "text-ok" : "text-faint")}>{t.segments.length}</span>
            </button>
          );
        })}
      </div>
      <p className="mt-2.5 text-[12px] text-faint">Pick a topic to highlight where it comes up in the transcript.</p>
    </>
  );
}

const goToTasks = (focus?: string) => useApp.getState().navigate({ name: "tasks", focus });

function ActionItems({ recordingId, items }: { recordingId: string; items: ActionItem[] }) {
  const tasks = useTasks((s) => s.tasks);
  const added = useMemo(() => addedKeys(tasks, recordingId), [tasks, recordingId]);
  // "Added" opens that very task on the Tasks page, not just the list
  const taskFor = (text: string) =>
    tasks.find((t) => t.recordingId === recordingId && itemKey(t.sourceText ?? t.title) === itemKey(text));
  // each pending add on its own ("all" too), so one finishing doesn't clear another's spinner
  const [pending, setPending] = useState<ReadonlySet<string>>(new Set());
  const busy = (key: string) => pending.has(key);
  const missing = items.filter((i) => !added.has(itemKey(i.text)));

  const add = async (texts: string[] | null, key: string) => {
    setPending((p) => new Set(p).add(key));
    const n = await useTasks.getState().addFromRecording(recordingId, texts);
    setPending((p) => {
      const next = new Set(p);
      next.delete(key);
      return next;
    });
    if (n) toast.success(n === 1 ? "Added to your tasks" : `${pluralize(n, "task")} added`, undefined, { label: "Open tasks", onClick: goToTasks });
  };

  return (
    <PanelSection
      title="Action items"
      action={
        missing.length > 1 ? (
          // "all" only when none is added yet: otherwise say how many it adds
          <Button size="sm" variant="ghost" icon={<ListPlus className="size-3.5" />} loading={busy("all")} disabled={pending.size > 0 && !busy("all")} onClick={() => void add(null, "all")}>
            {missing.length === items.length ? "Add all to tasks" : `Add the other ${missing.length}`}
          </Button>
        ) : missing.length === 0 ? (
          <Button size="sm" variant="ghost" icon={<Check className="size-3.5" />} onClick={() => goToTasks()}>
            In your tasks
          </Button>
        ) : undefined
      }
    >
      <ul className="space-y-1">
        {items.map((it) => {
          const isAdded = added.has(itemKey(it.text));
          // once added, show the task as it is now (rescheduled, reprioritized), not as suggested
          const t = isAdded ? taskFor(it.text) : undefined;
          const due = t ? t.due : it.due;
          const dueText = t ? t.dueText : it.dueText;
          const category = t?.category ?? it.category;
          const priority = t?.priority ?? it.priority;
          return (
            // no row hover: only its buttons do anything (as on the Tasks page)
            <li key={it.text} className="flex gap-2 rounded-lg px-1.5 py-1.5">
              <div className="min-w-0 flex-1" dir={detectDirection(it.text)}>
                <div className="font-fa text-[13px] leading-relaxed" dir="auto">
                  {it.text}
                </div>
                {it.details && (
                  <div className="font-fa text-[12px] text-muted" dir="auto">
                    {it.details}
                  </div>
                )}
                {/* a narrow panel: the moment first (the app's time pill), the deadline as a chip,
                    the rest as plain text so the line rarely wraps */}
                <div className="mt-1 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[11.5px] text-faint">
                  {it.start != null && it.segments.length > 0 && (
                    <button type="button" onClick={() => seekToSegment(it.segments[0], true)} title="Play where it was said" className={timePillClass}>
                      {formatTime(it.start)}
                    </button>
                  )}
                  <DueChip due={due} dueText={dueText} done={t?.done} />
                  <span>
                    {categoryLabel(category)}
                    {/* plain text, but High still stands out (as on the Tasks page) */}
                    {!t?.done && priority === "high" && <span className="font-medium text-fg"> · High</span>}
                    {!t?.done && priority === "low" && " · Low"}
                    {t?.done && " · Done"}
                  </span>
                  {it.owner && (
                    // the same owner mark as on the Tasks page
                    <span className="inline-flex items-center gap-1" title="Who should do it">
                      <User className="size-3 shrink-0" />
                      <span dir="auto">{it.owner}</span>
                    </span>
                  )}
                </div>
              </div>
              {isAdded ? (
                // words, not a green check: on the Tasks page a check means "done"
                <button
                  type="button"
                  onClick={() => goToTasks(taskFor(it.text)?.id)}
                  title="It's on your task list: show it there"
                  aria-label={`View task: ${it.text}`}
                  // muted: the accent stays on what's left to add
                  className="flex h-7 shrink-0 items-center gap-0.5 rounded-md ps-1.5 pe-1 text-[12px] font-medium text-muted hover:bg-hover hover:text-fg"
                >
                  {/* a verb and a chevron: it goes somewhere (it's already added) */}
                  View task
                  <ChevronRight className="size-3.5" />
                </button>
              ) : (
                // a worded action, like "View task" beside it
                <button
                  type="button"
                  // only this one waits (with a spinner); the others stay as they are
                  disabled={busy(it.text) || busy("all")}
                  aria-busy={busy(it.text)}
                  onClick={() => void add([it.text], it.text)}
                  title="Add to your task list"
                  aria-label={`Add to tasks: ${it.text}`}
                  className="flex h-7 shrink-0 items-center gap-1 rounded-md px-1.5 text-[12px] font-medium text-accent hover:bg-accent-soft disabled:opacity-50"
                >
                  {busy(it.text) ? <Spinner className="size-3.5" /> : <Plus className="size-3.5" />}
                  Add
                </button>
              )}
            </li>
          );
        })}
      </ul>
    </PanelSection>
  );
}

export function OverviewTab() {
  const detail = useRecording((s) => s.detail)!;
  const settings = useSettings((s) => s.settings);
  const { analysis, recording, segments } = detail;
  const keyOk = hasApiKey(settings);
  const canAnalyze = recording.status === "ready" && segments.length > 0;


  if (!analysis) {
    if (!keyOk) return <NoKeyCta what="get a summary, chapters and topics" />;
    return (
      <div className="mx-4 my-6 rounded-xl border border-dashed border-line-strong p-5 text-center">
        <div className="mx-auto flex size-10 items-center justify-center rounded-xl bg-accent-soft text-accent">
          <Sparkles className="size-5" />
        </div>
        <div className="mt-3 text-[13.5px] font-semibold">No summary yet</div>
        <p className="mx-auto mt-1 max-w-xs text-[12.5px] text-muted">
          {canAnalyze
            ? `Get a summary, key points, action items, chapters and topics for this recording.${
                shouldFixFirst(detail) ? " Speech recognition errors in the transcript are corrected first; you can undo that." : ""
              }`
            : "Once the transcript is ready you can get a summary, chapters and topics."}
        </p>
        <div className="mt-4">
          <AnalyzeButton detail={detail} variant="primary" />
        </div>
      </div>
    );
  }

  return (
    <div>
      <PanelSection
        title="Summary"
        action={
          keyOk && canAnalyze ? <AnalyzeButton detail={detail} size="sm" variant="secondary" /> : undefined
        }
      >
        {analysis.title && (
          <div className="mb-1.5 text-[14px] font-semibold" dir="auto">
            {analysis.title}
          </div>
        )}
        <Markdown content={analysis.summary} className="font-fa text-[13px] text-fg/90" />
      </PanelSection>

      {/* what to do first: it's what the Tasks page is fed from */}
      {analysis.actionItems.length > 0 && <ActionItems recordingId={recording.id} items={analysis.actionItems} />}

      {analysis.keyPoints.length > 0 && (
        <PanelSection title="Key points">
          <ul className="space-y-1.5">
            {analysis.keyPoints.map((p, i) => (
              <li key={i} className="flex gap-2 font-fa text-[13px] leading-relaxed" dir="auto">
                <span className="mt-[0.6em] size-1 shrink-0 rounded-full bg-accent" />
                <span>{p}</span>
              </li>
            ))}
          </ul>
        </PanelSection>
      )}


      {analysis.chapters.length > 0 && (
        <PanelSection title="Chapters">
          <ChapterList chapters={analysis.chapters} />
        </PanelSection>
      )}

      {analysis.tags.length > 0 && (
        <PanelSection title="Topics">
          <TopicChips tags={analysis.tags} />
        </PanelSection>
      )}

      <div className="px-4 py-3 text-[11px] text-faint">
        Generated by {analysis.model} · {new Date(analysis.createdAt).toLocaleDateString()}
      </div>
    </div>
  );
}
