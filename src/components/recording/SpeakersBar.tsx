import { useEffect, useState } from "react";
import clsx from "clsx";
import {
  ChevronDown,
  Copy,
  Eye,
  Link,
  Merge,
  Network,
  MoreHorizontal,
  Pencil,
  Play,
  RefreshCw,
  Sparkles,
  Split,
  StickyNote,
  Trash2,
  Undo2,
  UserRound,
  Users,
  X,
} from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, pluralize } from "../../lib/format";
import { type SpeakerFilter, speakerColor, speakerLabel } from "../../lib/speakers";
import type { Segment, Speaker } from "../../lib/types";
import { useApp } from "../../store/app";
import { useLibrary } from "../../store/library";
import { useModels } from "../../store/models";
import { useRecording } from "../../store/recording";
import { hasApiKey, useSettings } from "../../store/settings";
import { toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { ConfirmDialog, Dialog } from "../ui/Dialog";
import { Menu, type MenuEntry } from "../ui/Menu";
import { Segmented, Spinner, Switch, inputClass } from "../ui/misc";
import type { SegmentHandlers } from "./SegmentRow";
import { cancelSpeakers, changeSpeakers, detectSpeakers } from "./actions";

const STAGE_LABEL: Record<string, string> = {
  queued: "Waiting…",
  decoding: "Reading audio…",
  loadingModel: "Loading model…",
  embedding: "Listening for voices",
  clustering: "Grouping voices…",
};

/** Is a speaker model installed? */
export function useSpeakerModelReady(): boolean {
  return useModels((s) => s.speakerModels.some((m) => m.status === "ready"));
}

// ---- automatic detection

const LS_REMOVED = "wwta.speakersRemoved";
/** Recordings whose speakers the user removed: never detected again on their own. */
function removedIds(): string[] {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(LS_REMOVED) ?? "[]");
    return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string") : [];
  } catch {
    return [];
  }
}
function markRemoved(id: string, removed: boolean) {
  const ids = removedIds().filter((x) => x !== id);
  if (removed) ids.push(id);
  try {
    localStorage.setItem(LS_REMOVED, JSON.stringify(ids.slice(-500)));
  } catch {
    /* ignore */
  }
}
/** Tried this session, so a failing detection doesn't restart on every visit. */
const autoTried = new Set<string>();

/** Find the speakers of a transcribed recording without being asked, when the speaker model
 *  is installed and automatic detection is on. Covers recordings transcribed before the
 *  model was installed; new transcriptions get speakers in the same job. */
export function useAutoDetectSpeakers(recordingId: string, ready: boolean, hasSpeakers: boolean) {
  const auto = useSettings((s) => s.settings?.detectSpeakers ?? false);
  const modelReady = useSpeakerModelReady();
  const running = useLibrary((s) => !!s.speakerProgress[recordingId]);
  useEffect(() => {
    if (!auto || !modelReady || !ready || hasSpeakers || running || autoTried.has(recordingId)) return;
    if (removedIds().includes(recordingId)) return;
    autoTried.add(recordingId);
    void api.detectSpeakers(recordingId).catch(() => {});
  }, [auto, modelReady, ready, hasSpeakers, running, recordingId]);
}

// ---- toolbar

/** "Speakers" in the transcript toolbar: opens the speakers panel; shows detection progress. */
export function SpeakersToggle({ recordingId, count }: { recordingId: string; count: number }) {
  const open = useRecording((s) => s.speakersPanel);
  const setOpen = useRecording((s) => s.setSpeakersPanel);
  const running = useLibrary((s) => !!s.speakerProgress[recordingId]);
  return (
    <button
      type="button"
      aria-pressed={open}
      onClick={() => setOpen(!open)}
      title={open ? "Hide speakers" : running ? "Finding who speaks when…" : count ? "Show speakers" : "Speakers"}
      className={clsx(
        "inline-flex h-7 items-center gap-1 rounded-md px-1.5 text-[12px] transition-colors",
        open ? "bg-accent-soft text-accent" : "text-muted hover:bg-hover hover:text-fg",
      )}
    >
      {running ? <Spinner className="size-3.5" /> : <Users className="size-3.5" />}
      {count > 0 && <span className="tabular-nums">{count}</span>}
    </button>
  );
}

/** Start detection, or say how to get the model. */
export function startDetection(recordingId: string, ready: boolean) {
  if (ready) {
    markRemoved(recordingId, false);
    void detectSpeakers(recordingId);
  } else
    toast.info("Speaker detection needs a speaker model", "Install it from Settings → Speech models (about 30 MB, works offline).", {
      label: "Open Models",
      onClick: () => useApp.getState().navigate({ name: "models" }),
    });
}

/** Detection progress with a stop button. */
function DetectionProgress({ recordingId }: { recordingId: string }) {
  const progress = useLibrary((s) => s.speakerProgress[recordingId]);
  if (!progress) return null;
  const pct = progress.stage === "embedding" ? ` ${Math.round(progress.progress * 100)}%` : "";
  return (
    <span className="flex items-center gap-1 text-[12px] text-muted" aria-live="polite">
      <Spinner className="size-3.5" />
      <span className="tabular-nums">
        {STAGE_LABEL[progress.stage] ?? "Detecting speakers…"}
        {pct}
      </span>
      <IconButton label="Stop speaker detection" size="xs" onClick={() => void cancelSpeakers(recordingId)}>
        <X className="size-3.5" />
      </IconButton>
    </span>
  );
}

// ---- naming

export async function nameSpeakersWithAi(recordingId: string): Promise<void> {
  const before = useRecording.getState().detail?.speakers ?? [];
  const ok = await changeSpeakers(recordingId, "Couldn't name the speakers", () => api.nameSpeakers(recordingId));
  if (!ok) return;
  const after = useRecording.getState().detail?.speakers ?? before;
  const named = after.filter((s) => s.aiNamed).length;
  if (named) toast.success(`Named ${pluralize(named, "speaker")}`, "From what's said in the recording. Click a name above the transcript to rename it.");
  else toast.info("No names found", "Nobody is clearly named in the recording.");
}

/** Rename a speaker; optionally remember the voice across the library. */
export function RenameSpeakerDialog({ recordingId, speaker, onClose }: { recordingId: string; speaker: Speaker | null; onClose: () => void }) {
  const [name, setName] = useState("");
  const [remember, setRemember] = useState(true);
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    if (speaker) {
      setName(speaker.name);
      setRemember(true);
    }
  }, [speaker]);
  if (!speaker) return null;
  const save = async () => {
    setBusy(true);
    const ok = await changeSpeakers(recordingId, "Couldn't rename the speaker", () =>
      api.renameSpeaker(recordingId, speaker.id, name.trim(), remember),
    );
    setBusy(false);
    if (ok) onClose();
  };
  return (
    <Dialog
      open
      onClose={onClose}
      size="sm"
      title={`Name ${speakerLabel(speaker)}`}
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            Cancel
          </Button>
          <Button variant="primary" loading={busy} onClick={() => void save()}>
            Save
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void save();
        }}
        className="space-y-3"
      >
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder={`Speaker ${speaker.id + 1}`}
          aria-label="Speaker name"
          dir="auto"
          maxLength={80}
          className={clsx(inputClass, "font-fa")}
        />
        <label className="flex items-start gap-2.5 text-[12.5px] text-muted">
          <Switch checked={remember && !!name.trim()} disabled={!name.trim()} onChange={setRemember} label="Remember this voice" />
          <span>
            <span className="font-medium text-fg">Remember this voice</span>
            <br />
            Recognize {name.trim() || "this speaker"} in your other recordings, and ask the library about what they said. The voice
            print stays on this computer.
          </span>
        </label>
        {speaker.autoNamed && (
          <p className="text-[12px] text-faint">Named automatically because the voice matches a saved one. Clear the name if it's wrong.</p>
        )}
        {speaker.aiNamed && (
          <p className="flex gap-1.5 text-[12px] text-faint">
            <Sparkles className="mt-0.5 size-3.5 shrink-0" aria-hidden />
            <span dir="auto">
              Named by the AI from the conversation{speaker.nameReason ? `: ${speaker.nameReason}` : "."} Save to keep it, or type the
              right name.
            </span>
          </p>
        )}
      </form>
    </Dialog>
  );
}

// ---- the panel

function SpeakerChip({
  recordingId,
  speaker,
  speakers,
  selected,
  onToggle,
  onRename,
}: {
  recordingId: string;
  speaker: Speaker;
  speakers: Speaker[];
  selected: boolean;
  onToggle: () => void;
  onRename: () => void;
}) {
  const label = speakerLabel(speaker);
  const others = speakers.filter((s) => s.id !== speaker.id);
  return (
    <div
      className={clsx(
        "inline-flex h-7 shrink-0 items-center rounded-full border text-[12.5px] transition-colors",
        selected ? "border-accent bg-accent-soft" : "border-line bg-surface hover:bg-hover",
      )}
    >
      <button
        type="button"
        aria-pressed={selected}
        onClick={onToggle}
        title={
          speaker.aiNamed
            ? `Named by the AI${speaker.nameReason ? `: ${speaker.nameReason}` : ""}`
            : `${selected ? "Show everyone" : `Show only ${label}`}`
        }
        className="flex h-full items-center gap-1.5 rounded-s-full ps-2.5 pe-1.5"
      >
        <span className="size-2.5 shrink-0 rounded-full" style={{ background: speakerColor(speaker.id) }} aria-hidden />
        <span dir="auto" className={clsx("max-w-[11rem] truncate font-fa", selected && "font-medium")}>
          {label}
        </span>
        {speaker.aiNamed && <Sparkles className="size-3 shrink-0 text-faint" aria-label="named by the AI" />}
        <span className="text-[11px] text-faint tabular-nums">{formatTime(speaker.speechSec)}</span>
      </button>
      <Menu
        align="start"
        trigger={(p) => (
          <button
            type="button"
            {...p}
            aria-label={`${label}: actions`}
            className="flex h-full items-center rounded-e-full pe-1.5 ps-0.5 text-faint hover:text-fg"
          >
            <ChevronDown className="size-3.5" />
          </button>
        )}
        items={[
          { key: "rename", label: "Rename…", icon: <Pencil />, onSelect: onRename },
          {
            key: "split",
            label: "Split in two",
            icon: <Split />,
            disabled: speaker.segmentCount < 2,
            onSelect: () => void changeSpeakers(recordingId, "Couldn't split the speaker", () => api.splitSpeaker(recordingId, speaker.id)),
          },
          ...(others.length ? [{ heading: "Same person as" } as const] : []),
          ...others.map((o) => ({
            key: `merge-${o.id}`,
            label: speakerLabel(o),
            icon: <Merge />,
            onSelect: () =>
              void changeSpeakers(recordingId, "Couldn't merge the speakers", () => api.mergeSpeakers(recordingId, speaker.id, o.id)),
          })),
        ]}
      />
    </div>
  );
}

/** The speakers panel (opened from the toolbar): chips, count, detect again, AI names. */
/** Speaker counts chosen per recording (saved on this computer); the backend reclusters but doesn't keep the choice. */
const COUNTS_KEY = "wwta.speakerCounts";
const chosenCounts = {
  all(): Record<string, number> {
    try {
      return JSON.parse(localStorage.getItem(COUNTS_KEY) ?? "{}") as Record<string, number>;
    } catch {
      return {};
    }
  },
  get(id: string): number | null {
    return chosenCounts.all()[id] ?? null;
  },
  set(id: string, n: number | null): void {
    const all = chosenCounts.all();
    if (n == null) delete all[id];
    else all[id] = n;
    try {
      localStorage.setItem(COUNTS_KEY, JSON.stringify(all));
    } catch {
      /* storage unavailable: the choice lasts until the panel closes */
    }
  },
};

export function SpeakersPanel({ recordingId, speakers }: { recordingId: string; speakers: Speaker[] }) {
  const filter = useRecording((s) => s.speakerFilter);
  const setFilter = useRecording((s) => s.setSpeakerFilter);
  const running = useLibrary((s) => !!s.speakerProgress[recordingId]);
  const modelReady = useSpeakerModelReady();
  const aiReady = useSettings((s) => hasApiKey(s.settings));
  const [renaming, setRenaming] = useState<Speaker | null>(null);
  const [naming, setNaming] = useState(false);
  const visible = speakers.filter((s) => s.segmentCount > 0);
  const ids = filter?.ids ?? [];

  // a chip click shows only that speaker; more chips add to it
  const toggle = (id: number) => {
    const next = ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id];
    setFilter({ mode: filter?.mode ?? "only", ids: next });
  };
  // the count the user picked for this recording; null = found automatically
  const [countChoice, setCountChoice] = useState<number | null>(() => chosenCounts.get(recordingId));
  useEffect(() => setCountChoice(chosenCounts.get(recordingId)), [recordingId]);
  const setChosenCount = ({ id, n }: { id: string; n: number | null }) => {
    chosenCounts.set(id, n);
    if (id === recordingId) setCountChoice(n);
  };
  const [confirmClear, setConfirmClear] = useState(false);
  const setCount = (count: number | null) =>
    void changeSpeakers(recordingId, "Couldn't change the number of speakers", () => api.setSpeakerCount(recordingId, count)).then(
      (ok) => ok && setChosenCount({ id: recordingId, n: count }),
    );
  const clearSpeakers = () => {
    setConfirmClear(false);
    void changeSpeakers(recordingId, "Couldn't remove the speakers", () => api.clearSpeakers(recordingId)).then(
      (ok) => {
        if (!ok) return;
        chosenCounts.set(recordingId, null);
        setCountChoice(null);
        markRemoved(recordingId, true);
      },
    );
  };
  const nameWithAi = async () => {
    setNaming(true);
    await nameSpeakersWithAi(recordingId);
    setNaming(false);
  };

  if (!visible.length)
    return (
      <div className="flex flex-wrap items-center gap-2 border-b border-line bg-surface px-4 py-2 text-[12.5px] text-muted">
        <Users className="size-3.5 shrink-0 text-faint" aria-hidden />
        {running ? (
          <DetectionProgress recordingId={recordingId} />
        ) : modelReady ? (
          <>
            <span>Find out who speaks when. It runs on this computer and takes a few seconds.</span>
            <Button size="sm" variant="ghost" className="ms-auto" onClick={() => startDetection(recordingId, true)}>
              Detect speakers
            </Button>
          </>
        ) : (
          <>
            <span>Telling speakers apart needs the speaker model (about 30 MB, works offline).</span>
            <Button size="sm" variant="ghost" className="ms-auto" onClick={() => useApp.getState().navigate({ name: "models" })}>
              Open Models
            </Button>
          </>
        )}
      </div>
    );

  return (
    <div className="border-b border-line bg-surface px-4 py-2">
      {/* wraps instead of scrolling: a scroll container would clip the chips' menus */}
      <div className="flex flex-wrap items-center gap-1.5">
        {visible.map((s) => (
          <SpeakerChip
            key={s.id}
            recordingId={recordingId}
            speaker={s}
            speakers={visible}
            selected={ids.includes(s.id)}
            onToggle={() => toggle(s.id)}
            onRename={() => setRenaming(s)}
          />
        ))}
        <div className="ms-auto flex shrink-0 items-center gap-1 ps-2">
          {running ? (
            <DetectionProgress recordingId={recordingId} />
          ) : (
            <Menu
              align="end"
              trigger={(p) => (
                <Button {...p} size="sm" variant="ghost" title="How many people speak">
                  {pluralize(visible.length, "speaker")} <ChevronDown className="ms-0.5 size-3.5" />
                </Button>
              )}
              items={[
                { heading: "Number of speakers" },
                {
                  key: "auto",
                  label: "Find automatically",
                  hint: countChoice == null ? `found ${visible.length}` : undefined,
                  checked: countChoice == null,
                  onSelect: () => setCount(null),
                },
                ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => ({
                  key: `n${n}`,
                  label: pluralize(n, "speaker"),
                  checked: countChoice === n,
                  onSelect: () => setCount(n),
                })),
              ]}
            />
          )}
          <Menu
            align="end"
            trigger={(p) => (
              <IconButton {...p} label="More speaker actions" size="sm">
                {naming ? <Spinner className="size-3.5" /> : <MoreHorizontal className="size-4" />}
              </IconButton>
            )}
            items={[
              {
                key: "name",
                label: "Name speakers with AI",
                hint: aiReady ? undefined : "needs AI set up",
                icon: <Sparkles />,
                disabled: running || naming || !aiReady,
                onSelect: () => void nameWithAi(),
              },
              {
                key: "detect",
                label: "Detect again",
                hint: "keeps names",
                icon: <RefreshCw />,
                disabled: running,
                onSelect: () => {
                  // detection finds the count again
                  setChosenCount({ id: recordingId, n: null });
                  startDetection(recordingId, modelReady);
                },
              },
              {
                key: "clear",
                label: "Remove speakers…",
                icon: <Trash2 />,
                danger: true,
                disabled: running,
                onSelect: () => setConfirmClear(true),
              },
            ]}
          />
        </div>
      </div>
      <RenameSpeakerDialog recordingId={recordingId} speaker={renaming} onClose={() => setRenaming(null)} />
      <ConfirmDialog
        open={confirmClear}
        title="Remove the speakers?"
        message="The transcript keeps its text but loses who said what, including the names you gave. You can detect speakers again later."
        confirmLabel="Remove speakers"
        danger
        onConfirm={clearSpeakers}
        onCancel={() => setConfirmClear(false)}
      />
    </div>
  );
}

/** What the speaker filter does, shown whenever it's on (also with the panel closed). */
export function SpeakerFilterBar({ speakers }: { speakers: Speaker[] }) {
  const filter = useRecording((s) => s.speakerFilter);
  const setFilter = useRecording((s) => s.setSpeakerFilter);
  const skipHidden = useRecording((s) => s.skipHidden);
  const setSkipHidden = useRecording((s) => s.setSkipHidden);
  if (!filter) return null;
  const names = filter.ids.map((id) => speakers.find((s) => s.id === id)).filter((s): s is Speaker => !!s);
  return (
    <div className="flex flex-wrap items-center gap-2 border-b border-line bg-accent-soft/40 px-4 py-1.5 text-[12px] text-muted">
      <Segmented
        size="sm"
        label="Filter"
        value={filter.mode}
        onChange={(m) => setFilter({ mode: m, ids: filter.ids })}
        options={[
          { value: "only", label: "Only" },
          { value: "hide", label: "Hiding" },
        ]}
      />
      <span className="flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1">
        {names.map((s) => (
          <span key={s.id} className="inline-flex items-center gap-1">
            <span className="size-2 shrink-0 rounded-full" style={{ background: speakerColor(s.id) }} aria-hidden />
            <span dir="auto" className="font-fa text-fg">
              {speakerLabel(s)}
            </span>
          </span>
        ))}
      </span>
      <label className="ms-auto flex items-center gap-1.5">
        <Switch checked={skipHidden} onChange={setSkipHidden} label="Play only the sentences shown" />
        Play only what's shown
      </label>
      <button type="button" onClick={() => setFilter(null)} className="rounded px-1.5 py-0.5 hover:bg-hover hover:text-fg">
        Show everyone
      </button>
    </div>
  );
}

// ---- right-click on a sentence

interface SentenceMenuArgs {
  seg: Segment;
  speakers: Speaker[];
  filter: SpeakerFilter | null;
  handlers: SegmentHandlers;
  edit: () => void;
  /** Swap the menu for the list of speakers to give the sentence to. */
  reassign: () => void;
  detect: (() => void) | null;
}

/** The menu of a sentence (right-click, "⋯", Shift+F10): its actions, a filter shortcut,
 *  then who said it. */
export function sentenceMenu({ seg, speakers, filter, handlers, edit, reassign, detect }: SentenceMenuArgs): MenuEntry[] {
  const setFilter = useRecording.getState().setSpeakerFilter;
  const items: MenuEntry[] = [
    { key: "play", label: "Play from here", icon: <Play />, onSelect: () => handlers.play(seg) },
    { key: "note", label: "Add note", icon: <StickyNote />, hint: "N", onSelect: () => handlers.addNote(seg) },
    { key: "related", label: "Find related moments", icon: <Network />, onSelect: () => handlers.related(seg) },
    "separator",
    { key: "copy", label: "Copy sentence", icon: <Copy />, onSelect: () => handlers.copy(seg) },
    { key: "link", label: "Copy link to this moment", icon: <Link />, onSelect: () => handlers.copyLink(seg) },
    "separator",
    { key: "edit", label: "Edit text", icon: <Pencil />, onSelect: edit },
  ];
  if (seg.originalText != null)
    items.push({ key: "restore", label: "Undo the AI fix", icon: <Undo2 />, onSelect: () => handlers.restoreOriginal(seg) });
  // One filter shortcut; hiding and renaming live on the speaker chips and the name above a turn.
  const speaker = seg.speaker != null ? speakers.find((s) => s.id === seg.speaker) : undefined;
  const who: MenuEntry[] = [];
  if (filter) who.push({ key: "everyone", label: "Show everyone", icon: <Users />, onSelect: () => setFilter(null) });
  else if (speaker && speakers.length > 1)
    who.push({ key: "only", label: `Show only ${speakerLabel(speaker)}`, icon: <Eye />, onSelect: () => setFilter({ mode: "only", ids: [speaker.id] }) });
  // the list of speakers opens in place of this menu, which keeps this one short
  if (speakers.length)
    who.push({ key: "speaker", label: "Change speaker…", hint: speaker ? speakerLabel(speaker) : undefined, icon: <UserRound />, onSelect: reassign });
  if (who.length) items.push("separator", ...who);
  else if (detect) items.push("separator", { key: "detect", label: "Detect speakers", icon: <Users />, onSelect: detect });
  return items;
}
