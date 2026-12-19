import { useState, type ReactNode } from "react";
import clsx from "clsx";
import {
  BookA,
  BrainCircuit,
  ClipboardList,
  FileCode2,
  GalleryVerticalEnd,
  GraduationCap,
  ListChecks,
  Wand2,
} from "lucide-react";
import { api } from "../../lib/api";
import { formatDate } from "../../lib/format";
import { newRequestId } from "../../lib/platform";
import { joinNames, speakerName } from "../../lib/speakers";
import type { Doc, SpeakerScope } from "../../lib/types";
import { isCancellation, stopLlm } from "../../store/chat";
import { useRecording } from "../../store/recording";
import { hasApiKey, useSettings } from "../../store/settings";
import { useStreams } from "../../store/streams";
import { toast } from "../../store/toasts";
import { Button } from "../ui/Button";
import { ProgressBar, textareaClass } from "../ui/misc";
import { NoKeyCta, PanelSection } from "./AiCta";
import { DocViewer } from "./DocViewer";
import { SpeakerScopePicker } from "../SpeakerScopePicker";

/** `key` is also the name of the template's design guide (crates/wwta-core/src/agent/skills). */
const TEMPLATES: { key: string; label: string; icon: ReactNode; prompt: string }[] = [
  {
    key: "mindmap",
    label: "Mind map",
    icon: <BrainCircuit />,
    prompt:
      "Create an interactive mind map of the main topics and how they connect. Clicking a node plays the moment where it is discussed.",
  },
  {
    key: "timeline",
    label: "Timeline",
    icon: <GalleryVerticalEnd />,
    prompt:
      "Create an interactive timeline of the chapters and key moments. Clicking an item plays it, and the current item is highlighted while the audio plays.",
  },
  {
    key: "flashcards",
    label: "Flashcards",
    icon: <GraduationCap />,
    prompt:
      "Create flip-able flashcards (question on the front, answer on the back) covering the key facts, each with a button that plays the moment it comes from.",
  },
  {
    key: "quiz",
    label: "Quiz",
    icon: <ListChecks />,
    prompt:
      "Create a short multiple-choice quiz (about 8 questions) with instant feedback, a final score, and a “hear the answer” button that plays the relevant moment.",
  },
  {
    key: "minutes",
    label: "Meeting minutes",
    icon: <ClipboardList />,
    prompt:
      "Write clean meeting minutes: participants mentioned, decisions, open questions and action items with owners and deadlines — each linked to the moment it was said.",
  },
  {
    key: "glossary",
    label: "Glossary",
    icon: <BookA />,
    prompt:
      "Build a searchable glossary of names, terms and jargon used, with short definitions and links to where each one first appears.",
  },
];

function GeneratingCard({ requestId, prompt }: { requestId: string; prompt: string }) {
  const status = useStreams((s) => s.streams[requestId]?.status ?? null);
  return (
    <div className="rounded-xl border border-accent/25 bg-accent-soft/30 p-3">
      <div className="flex items-center gap-2 text-[13px] font-medium">
        <Wand2 className="size-3.5 shrink-0 animate-pulse text-accent" />
        Generating…
      </div>
      <p className="mt-1 text-[11.5px] text-faint" dir="auto">
        {status ?? "Thinking…"}
      </p>
      <p className="mt-1 line-clamp-2 text-[12px] text-muted" dir="auto">
        {prompt}
      </p>
      <ProgressBar className="mt-2.5" label="Generating doc" />
      <div className="mt-2 flex justify-end">
        <Button size="sm" onClick={() => stopLlm(requestId)}>
          Stop
        </Button>
      </div>
    </div>
  );
}

export function DocsTab() {
  const detail = useRecording((s) => s.detail)!;
  const pending = useRecording((s) => s.pendingDoc);
  const settings = useSettings((s) => s.settings);
  const [prompt, setPrompt] = useState("");
  /** Picked template; the text box then adds optional instructions to it. */
  const [template, setTemplate] = useState<string | null>(null);
  const [openDoc, setOpenDoc] = useState<string | null>(null);
  const [scope, setScope] = useState<SpeakerScope | null>(null);
  const { recording, docs, segments, speakers } = detail;
  const keyOk = hasApiKey(settings);
  const canGenerate = keyOk && segments.length > 0 && recording.status === "ready" && !pending;
  const viewing = docs.find((d) => d.id === openDoc) ?? null;

  /** `skill` is the template's design guide; custom prompts let the model pick one. */
  const generate = async (text: string, skill: string | null = null) => {
    const p = text.trim();
    if (!p || !canGenerate) return;
    const id = recording.id;
    const requestId = newRequestId();
    useStreams.getState().start(requestId);
    useRecording.getState().setPendingDoc({ requestId, prompt: p });
    try {
      const doc: Doc = await api.generateDoc(id, p, skill, requestId, scope?.speakers ?? []);
      const rec = useRecording.getState();
      if (rec.id === id) {
        rec.upsertDoc(doc);
        setPrompt("");
        setTemplate(null);
        setOpenDoc(doc.id);
      }
      toast.success("Doc ready", doc.title);
    } catch (e) {
      if (isCancellation(e)) toast.info("Generation stopped");
      else toast.error("Couldn't generate the doc", e);
    } finally {
      useStreams.getState().clear(requestId);
      if (useRecording.getState().pendingDoc?.requestId === requestId) useRecording.getState().setPendingDoc(null);
    }
  };

  const picked = TEMPLATES.find((t) => t.key === template) ?? null;
  const ready = canGenerate && (picked != null || prompt.trim().length > 0);
  const submit = () => {
    if (!ready) return;
    if (picked) {
      void api.trackUi("doc template used", { template: picked.key });
      const extra = prompt.trim();
      void generate(extra ? `${picked.prompt}\n\nAlso: ${extra}` : picked.prompt, picked.key);
    } else void generate(prompt);
  };

  const docList = (pending || docs.length > 0) && (
    <PanelSection title={`Your docs${docs.length ? ` · ${docs.length}` : ""}`}>
      <div className="space-y-2">
        {pending && <GeneratingCard requestId={pending.requestId} prompt={pending.prompt} />}
        {docs.map((d) => (
          <button
            key={d.id}
            type="button"
            onClick={() => setOpenDoc(d.id)}
            className="flex w-full items-start gap-3 rounded-xl border border-line bg-surface p-3 text-left transition-colors hover:border-line-strong hover:bg-hover/40"
          >
            <div className="flex size-8 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
              <FileCode2 className="size-4" />
            </div>
            <div className="min-w-0 flex-1">
              <div className="truncate text-[13px] font-medium" dir="auto">
                {d.title}
              </div>
              <div className="mt-0.5 line-clamp-2 text-[12px] text-muted" dir="auto">
                {d.prompt}
              </div>
              <div className="mt-1 text-[11px] text-faint" title={`Made with ${d.model}`}>
                {formatDate(d.updatedAt)}
                {d.speakers?.length ? ` · only ${joinNames(d.speakers.map((id) => speakerName(speakers, id)))}` : ""}
              </div>
            </div>
          </button>
        ))}
      </div>
    </PanelSection>
  );

  return (
    <div>
      {docList}
      <PanelSection title="Create an interactive doc">
        {!keyOk ? (
          <NoKeyCta what="generate interactive docs" compact />
        ) : (
          <>
            <div className="grid grid-cols-2 gap-1.5">
              {TEMPLATES.map((t) => (
                <button
                  key={t.key}
                  type="button"
                  aria-pressed={template === t.key}
                  disabled={!canGenerate}
                  onClick={() => setTemplate(template === t.key ? null : t.key)}
                  title={t.prompt}
                  className={clsx(
                    "flex items-center gap-2 rounded-lg border px-2.5 py-2 text-left text-[12.5px] font-medium transition-colors disabled:pointer-events-none disabled:opacity-50 [&>svg]:size-4 [&>svg]:shrink-0 [&>svg]:text-accent",
                    template === t.key ? "border-accent bg-accent-soft text-accent" : "border-line bg-surface hover:border-line-strong hover:bg-hover/40",
                  )}
                >
                  {t.icon}
                  {t.label}
                </button>
              ))}
            </div>
            <form
              className="mt-3"
              onSubmit={(e) => {
                e.preventDefault();
                submit();
              }}
            >
              <textarea
                value={prompt}
                onChange={(e) => setPrompt(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                    e.preventDefault();
                    submit();
                  }
                }}
                rows={3}
                dir="auto"
                placeholder={
                  picked
                    ? `Anything to add to the ${picked.label.toLowerCase()}? (optional)`
                    : "Pick a format above, or describe your own… e.g. “a table of every number mentioned, with what it refers to”"
                }
                aria-label={picked ? "Extra instructions (optional)" : "Describe the doc"}
                className={textareaClass}
              />
              <div className="mt-2 flex items-center justify-between gap-2">
                {speakers.length > 0 ? (
                  <SpeakerScopePicker recordingId={recording.id} value={scope} onChange={setScope} className="min-w-0" />
                ) : (
                  <span className="text-[11.5px] text-faint">
                    Creating a doc uses {settings?.aiProvider === "agent" ? "your local agent" : "OpenRouter"}. Saved docs work offline and can play this
                    recording.
                  </span>
                )}
                <Button type="submit" size="sm" variant="primary" icon={<Wand2 className="size-3.5" />} disabled={!ready}>
                  {picked ? `Generate ${picked.label.toLowerCase()}` : "Generate"}
                </Button>
              </div>
            </form>
            {segments.length === 0 && <p className="mt-2 text-[12px] text-muted">Docs can be generated once the transcript is ready.</p>}
          </>
        )}
      </PanelSection>

      {viewing && <DocViewer doc={viewing} onClose={() => setOpenDoc(null)} />}
    </div>
  );
}
