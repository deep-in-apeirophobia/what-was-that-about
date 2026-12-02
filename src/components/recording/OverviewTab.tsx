import clsx from "clsx";
import { CheckSquare, RefreshCw, Sparkles } from "lucide-react";
import { formatTime } from "../../lib/format";
import { findActiveIndex } from "../../lib/segments";
import type { Chapter, Tag } from "../../lib/types";
import { usePlayer } from "../../store/player";
import { useLibrary } from "../../store/library";
import { useRecording } from "../../store/recording";
import { hasApiKey, useSettings } from "../../store/settings";
import { Button } from "../ui/Button";
import { Markdown } from "../ui/Markdown";
import { NoKeyCta, PanelSection } from "./AiCta";
import { analyzeRecording } from "./actions";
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

export function OverviewTab() {
  const detail = useRecording((s) => s.detail)!;
  const settings = useSettings((s) => s.settings);
  const busy = useLibrary((s) => !!s.analyzing[detail.recording.id]);
  const fixing = useLibrary((s) => !!s.fixing[detail.recording.id]);
  const { analysis, recording, segments } = detail;
  const keyOk = hasApiKey(settings);
  const canAnalyze = recording.status === "ready" && segments.length > 0;

  const run = () => void analyzeRecording(recording.id, { fixFirst: shouldFixFirst(detail) });

  if (!analysis) {
    if (!keyOk) return <NoKeyCta what="get a summary, chapters and topics" />;
    return (
      <div className="mx-4 my-6 rounded-xl border border-dashed border-line-strong p-5 text-center">
        <div className="mx-auto flex size-10 items-center justify-center rounded-xl bg-accent-soft text-accent">
          <Sparkles className="size-5" />
        </div>
        <div className="mt-3 text-[13.5px] font-semibold">No AI overview yet</div>
        <p className="mx-auto mt-1 max-w-xs text-[12.5px] text-muted">
          {canAnalyze
            ? "Get a summary, key points, action items, chapters and topics for this recording."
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
          keyOk && canAnalyze ? (
            <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3" />} loading={busy} disabled={fixing} onClick={run}>
              Refresh
            </Button>
          ) : undefined
        }
      >
        {analysis.title && (
          <div className="mb-1.5 text-[14px] font-semibold" dir="auto">
            {analysis.title}
          </div>
        )}
        <Markdown content={analysis.summary} className="font-fa text-[13px] text-fg/90" />
      </PanelSection>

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

      {analysis.actionItems.length > 0 && (
        <PanelSection title="Action items">
          <ul className="space-y-1.5">
            {analysis.actionItems.map((p, i) => (
              <li key={i} className="flex gap-2 font-fa text-[13px] leading-relaxed" dir="auto">
                <CheckSquare className="mt-0.5 size-3.5 shrink-0 text-ok" />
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
