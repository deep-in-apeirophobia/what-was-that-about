import clsx from "clsx";
import { useEffect, useRef, useState } from "react";
import { ChevronDown, ChevronRight, Cpu, Sparkles, WandSparkles } from "lucide-react";
import { formatPrice } from "../../lib/format";
import type { RecordingDetail } from "../../lib/types";
import { useLibrary } from "../../store/library";
import { EFFORTS, llmModelName, useLlmModels } from "../../store/llmModels";
import { goToSettings } from "../../store/app";
import { hasApiKey, useSettings } from "../../store/settings";
import { presetName } from "../settings/AgentSection";
import { LlmModelSearch } from "../LlmModelSearch";
import { Button } from "../ui/Button";
import { ITEM_SELECTOR, MenuHeading, MenuRow, MenuSeparator, focusOnPointer, menuRowClass } from "../ui/Menu";
import { Segmented } from "../ui/misc";
import { Popover, navigateWithArrows } from "../ui/Popover";
import { analyzeRecording, fixTranscript } from "./actions";

/** Whether "Analyze" should correct recognition errors first: only while the transcript has no AI fixes. */
export function shouldFixFirst(detail: RecordingDetail): boolean {
  return !detail.segments.some((s) => s.originalText != null);
}

/**
 * "Analyze with AI": fixes recognition errors, then analyzes. A transcript that already has
 * AI fixes is analyzed as it is. The attached dropdown picks the AI model and reasoning
 * effort, and runs the fix (or the analysis) on its own.
 */
export function AnalyzeButton({
  detail,
  variant,
  size = "md",
}: {
  detail: RecordingDetail;
  variant?: "primary" | "secondary";
  size?: "sm" | "md" | "lg";
}) {
  const { recording, analysis, segments } = detail;
  const id = recording.id;
  const analyzing = useLibrary((s) => !!s.analyzing[id]);
  const fixing = useLibrary((s) => s.fixing[id]);
  const keyOk = useSettings((s) => hasApiKey(s.settings));
  const canRun = keyOk && recording.status === "ready" && segments.length > 0;
  const busy = analyzing || !!fixing;
  const fixFirst = shouldFixFirst(detail);
  // Only the first analysis fixes the transcript as well; after that the button does just what it says.
  const fixOnRun = fixFirst && !analysis;
  const v = variant ?? (analysis ? "secondary" : "primary");
  const [view, setView] = useState<"main" | "models">("main");

  const label =
    analyzing && fixing
      ? `Fixing transcript${fixing.total ? ` ${fixing.done}/${fixing.total}` : "…"}`
      : analyzing
        ? "Analyzing…"
        : analysis
          ? "Re-analyze"
          : // Fixing rewrites the transcript (it can be undone), so the button says so.
            fixOnRun
            ? "Fix transcript & analyze"
            : "Analyze with AI";

  return (
    <div className="inline-flex">
      <Button
        size={size}
        variant={v}
        icon={<Sparkles className="size-3.5" />}
        loading={analyzing}
        disabled={!canRun || busy}
        className="rounded-r-none"
        title={
          !keyOk
            ? "Set up AI in Settings first: an OpenRouter key or a local agent"
            : fixOnRun
              ? "Correct speech recognition errors, then get a summary, chapters and topics"
              : "Summary, chapters and topics"
        }
        onClick={() => void analyzeRecording(id, { fixFirst: fixOnRun })}
      >
        {label}
      </Button>
      <Popover
        label="Analysis options"
        align="end"
        panelClassName="w-80"
        onOpenChange={(open) => {
          if (open) {
            setView("main");
            // a local agent has its own models: don't ask OpenRouter for its list
            if (useSettings.getState().settings?.aiProvider !== "agent") useLlmModels.getState().load();
          }
        }}
        onEscape={() => {
          if (view !== "models") return false;
          setView("main");
          return true;
        }}
        onKeyDown={(e) => view === "main" && navigateWithArrows(e, e.currentTarget as HTMLElement, ITEM_SELECTOR)}
        trigger={(p) => (
          <Button
            {...p}
            size={size}
            variant={v}
            disabled={!canRun}
            aria-label="Analysis options"
            title="Model, effort and more"
            className="rounded-l-none border-l border-l-black/10 px-1.5 dark:border-l-white/10"
          >
            <ChevronDown className="size-3.5" />
          </Button>
        )}
      >
        {(close) =>
          view === "models" ? (
            <ModelView onDone={() => setView("main")} />
          ) : (
            <MainView
              busy={busy}
              fixFirst={fixFirst}
              fixOnRun={fixOnRun}
              onModels={() => setView("models")}
              onAgent={() => {
                close();
                goToSettings("agent-preset", false, true);
              }}
              onFix={() => {
                close();
                void fixTranscript(id);
              }}
              onAnalyze={() => {
                close();
                void analyzeRecording(id);
              }}
            />
          )
        }
      </Popover>
    </div>
  );
}

function MainView({
  busy,
  fixFirst,
  fixOnRun,
  onModels,
  onAgent,
  onFix,
  onAnalyze,
}: {
  busy: boolean;
  /** the transcript has no AI fixes yet */
  fixFirst: boolean;
  /** the main button fixes too */
  fixOnRun: boolean;
  onModels: () => void;
  /** with a local agent: open its settings (its model is chosen there) */
  onAgent: () => void;
  onFix: () => void;
  onAnalyze: () => void;
}) {
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const models = useLlmModels((s) => s.models);
  const modelRow = useRef<HTMLButtonElement>(null);
  // Also lands here when coming back from the model search.
  useEffect(() => modelRow.current?.focus(), []);
  if (!settings) return null;
  const agent = settings.aiProvider === "agent";
  const info = agent ? undefined : models?.find((m) => m.id === settings.llmModel);
  // Unknown models (not in the list, or the list isn't loaded) may take an effort; an agent
  // uses it when it offers the choice.
  const showEffort = !info || info.reasoning !== false;

  return (
    <>
      <MenuHeading>AI model</MenuHeading>
      {agent ? (
        <button
          ref={modelRow}
          type="button"
          role="menuitem"
          onClick={onAgent}
          title="A local agent runs every AI feature. Its model is chosen in Settings."
          onMouseMove={focusOnPointer}
          className={clsx(menuRowClass, "text-fg focus:bg-hover")}
        >
          <Cpu className="size-4 shrink-0 text-muted" />
          <span className="min-w-0 flex-1 truncate font-medium">
            {presetName(settings.agent.preset)}
            <span className="font-normal text-muted"> · {settings.agent.model || "agent default"}</span>
          </span>
          <ChevronRight className="size-3.5 shrink-0 text-faint" />
        </button>
      ) : (
      <button
        ref={modelRow}
        type="button"
        role="menuitem"
        aria-haspopup="listbox"
        onClick={onModels}
        title={`${settings.llmModel} — used by every AI feature. Click to change.`}
        onMouseMove={focusOnPointer}
        className={clsx(menuRowClass, "text-fg focus:bg-hover")}
      >
        <Cpu className="size-4 shrink-0 text-muted" />
        <span className="min-w-0 flex-1 truncate font-medium">{llmModelName(models, settings.llmModel)}</span>
        {info && <span className="shrink-0 text-[11.5px] text-faint">{formatPrice(info.promptPrice)} in</span>}
        <ChevronRight className="size-3.5 shrink-0 text-faint" />
      </button>
      )}
      {showEffort && (
        <>
          <MenuHeading>Reasoning effort</MenuHeading>
          <div className="px-2 pb-1.5">
            <Segmented
              size="sm"
              label="Reasoning effort"
              value={settings.llmEffort}
              onChange={(llmEffort) => void patch({ llmEffort })}
              options={EFFORTS}
            />
          </div>
        </>
      )}
      {/* these are app settings, not options of this one run */}
      <p className="px-2.5 pb-1.5 text-[11.5px] text-faint">Model and effort apply to every AI feature.</p>
      <MenuSeparator />
      <MenuRow item={{ label: fixOnRun ? "Fix transcript only" : fixFirst ? "Fix transcript" : "Fix transcript again", icon: <WandSparkles />, disabled: busy }} onSelect={onFix} />
      {fixOnRun && <MenuRow item={{ label: "Analyze without fixing", icon: <Sparkles />, disabled: busy }} onSelect={onAnalyze} />}
    </>
  );
}

function ModelView({ onDone }: { onDone: () => void }) {
  const value = useSettings((s) => s.settings?.llmModel ?? "");
  const patch = useSettings((s) => s.patch);
  return (
    <LlmModelSearch
      value={value}
      onBack={onDone}
      onPick={(llmModel) => {
        if (llmModel !== value) void patch({ llmModel });
        onDone();
      }}
    />
  );
}
