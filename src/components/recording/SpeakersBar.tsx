import { useEffect, useState } from "react";
import clsx from "clsx";
import { ChevronDown, EyeOff, Merge, MoreHorizontal, Pencil, RefreshCw, Split, Trash2, Users, X } from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, pluralize } from "../../lib/format";
import { speakerColor, speakerLabel } from "../../lib/speakers";
import type { Speaker } from "../../lib/types";
import { useApp } from "../../store/app";
import { useLibrary } from "../../store/library";
import { useModels } from "../../store/models";
import { useRecording } from "../../store/recording";
import { toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Menu } from "../ui/Menu";
import { Segmented, Spinner, Switch, inputClass } from "../ui/misc";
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

/** "Detect speakers" for a transcript without them, or the detection's progress. */
export function DetectSpeakersButton({ recordingId, label = "Detect speakers" }: { recordingId: string; label?: string }) {
  const progress = useLibrary((s) => s.speakerProgress[recordingId]);
  const ready = useSpeakerModelReady();
  if (progress) {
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
  return (
    <Button
      size="sm"
      variant="ghost"
      icon={<Users className="size-3.5" />}
      title={ready ? "Find who speaks when, on this computer (the transcript stays as it is)" : "Install a speaker model first"}
      onClick={() => {
        if (ready) void detectSpeakers(recordingId);
        else
          toast.info("Speaker detection needs a speaker model", "Install one from the Models page (about 25 MB, works offline).", {
            label: "Open Models",
            onClick: () => useApp.getState().navigate({ name: "models" }),
          });
      }}
    >
      {label}
    </Button>
  );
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
      </form>
    </Dialog>
  );
}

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
        title={`${selected ? "Unselect" : "Select"} ${label} for the filter`}
        className="flex h-full items-center gap-1.5 rounded-s-full ps-2.5 pe-1.5"
      >
        <span className="size-2.5 shrink-0 rounded-full" style={{ background: speakerColor(speaker.id) }} aria-hidden />
        <span dir="auto" className={clsx("max-w-[11rem] truncate font-fa", selected && "font-medium")}>
          {label}
        </span>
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
          ...(others.length ? [{ heading: "Merge into" } as const] : []),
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

/** Speakers of the open recording: filter chips, count, rename/merge/split. */
export function SpeakersBar({ recordingId, speakers }: { recordingId: string; speakers: Speaker[] }) {
  const filter = useRecording((s) => s.speakerFilter);
  const setFilter = useRecording((s) => s.setSpeakerFilter);
  const skipHidden = useRecording((s) => s.skipHidden);
  const setSkipHidden = useRecording((s) => s.setSkipHidden);
  const running = useLibrary((s) => !!s.speakerProgress[recordingId]);
  const [renaming, setRenaming] = useState<Speaker | null>(null);
  const visible = speakers.filter((s) => s.segmentCount > 0);
  const ids = filter?.ids ?? [];
  const mode = filter?.mode ?? "only";

  const toggle = (id: number) => {
    const next = ids.includes(id) ? ids.filter((x) => x !== id) : [...ids, id];
    setFilter({ mode, ids: next });
  };
  const setCount = (count: number | null) =>
    void changeSpeakers(recordingId, "Couldn't change the number of speakers", () => api.setSpeakerCount(recordingId, count));

  return (
    <div className="border-b border-line bg-surface px-4 py-2">
      {/* wraps instead of scrolling: a scroll container would clip the chips' menus */}
      <div className="flex flex-wrap items-center gap-1.5">
        <Users className="size-3.5 shrink-0 text-faint" aria-hidden />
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
            <DetectSpeakersButton recordingId={recordingId} />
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
                { key: "auto", label: "Find automatically", onSelect: () => setCount(null) },
                ...[1, 2, 3, 4, 5, 6, 7, 8].map((n) => ({
                  key: `n${n}`,
                  label: pluralize(n, "speaker"),
                  checked: visible.length === n,
                  onSelect: () => setCount(n),
                })),
              ]}
            />
          )}
          <Menu
            align="end"
            trigger={(p) => (
              <IconButton {...p} label="More speaker actions" size="sm">
                <MoreHorizontal className="size-4" />
              </IconButton>
            )}
            items={[
              {
                key: "detect",
                label: "Detect again",
                hint: "keeps names",
                icon: <RefreshCw />,
                disabled: running,
                onSelect: () => void detectSpeakers(recordingId),
              },
              {
                key: "clear",
                label: "Remove speakers",
                icon: <Trash2 />,
                danger: true,
                disabled: running,
                onSelect: () => void changeSpeakers(recordingId, "Couldn't remove the speakers", () => api.clearSpeakers(recordingId)),
              },
            ]}
          />
        </div>
      </div>
      {ids.length > 0 && (
        <div className="mt-2 flex flex-wrap items-center gap-2 text-[12px] text-muted">
          <Segmented
            size="sm"
            label="Filter"
            value={mode}
            onChange={(m) => setFilter({ mode: m, ids })}
            options={[
              { value: "only", label: "Show only these" },
              { value: "hide", label: <span className="inline-flex items-center gap-1"><EyeOff className="size-3" /> Hide these</span> },
            ]}
          />
          <label className="flex items-center gap-1.5">
            <Switch checked={skipHidden} onChange={setSkipHidden} label="Play only the sentences shown" />
            Play only what's shown
          </label>
          <button type="button" onClick={() => setFilter(null)} className="ms-auto rounded px-1.5 py-0.5 hover:bg-hover hover:text-fg">
            Show everyone
          </button>
        </div>
      )}
      <RenameSpeakerDialog recordingId={recordingId} speaker={renaming} onClose={() => setRenaming(null)} />
    </div>
  );
}
