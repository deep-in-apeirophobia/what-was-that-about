import { useEffect, useRef, useState } from "react";
import clsx from "clsx";
import { ChevronDown, Headphones, Merge, Pencil, Plus, Trash2, UserPlus, Users, X } from "lucide-react";
import { api } from "../../lib/api";
import { formatDuration } from "../../lib/format";
import { speakerColor, speakerLabel } from "../../lib/speakers";
import type { Recording, Segment, Speaker } from "../../lib/types";
import { useApp } from "../../store/app";
import { useLibrary } from "../../store/library";
import { useModels } from "../../store/models";
import { useRecording } from "../../store/recording";
import { attempt, toast } from "../../store/toasts";
import { Button, IconButton } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Menu } from "../ui/Menu";
import { Spinner, inputClass } from "../ui/misc";

/** A small colored dot for a speaker. */
export function SpeakerDot({ id, className }: { id: number | null | undefined; className?: string }) {
  return <span aria-hidden className={clsx("inline-block size-2 shrink-0 rounded-full", className)} style={{ background: speakerColor(id) }} />;
}

const STAGE_LABEL: Record<string, string> = {
  queued: "Waiting…",
  decoding: "Decoding audio…",
  loading: "Loading models…",
  detecting: "Detecting speakers",
  saving: "Saving…",
};

/** "Detect speakers" with an optional expected count, or progress with a cancel button. */
export function DetectSpeakers({ recording, again }: { recording: Recording; again?: boolean }) {
  const job = useLibrary((s) => s.speakerJobs[recording.id]);
  const installed = useModels((s) => s.speakerModel?.status === "ready");
  const [open, setOpen] = useState(false);
  const [count, setCount] = useState("");

  if (job) {
    const pct = job.stage === "detecting" && job.progress > 0 ? ` ${Math.round(job.progress * 100)}%` : "";
    return (
      <span className="flex items-center gap-1 text-[12px] text-muted" aria-live="polite">
        <Spinner className="size-3.5" />
        <span className="tabular-nums">
          {STAGE_LABEL[job.stage] ?? "Detecting speakers"}
          {pct}
        </span>
        <IconButton label="Stop speaker detection" size="xs" onClick={() => void api.cancelSpeakerDetection(recording.id)}>
          <X className="size-3.5" />
        </IconButton>
      </span>
    );
  }

  const start = async () => {
    const n = Number.parseInt(count, 10);
    setOpen(false);
    await attempt("Couldn't start speaker detection", () => api.detectSpeakers(recording.id, Number.isFinite(n) && n > 0 ? n : null));
  };

  return (
    <>
      <Button
        size="sm"
        variant="ghost"
        icon={<Users className="size-3.5" />}
        disabled={recording.status !== "ready"}
        title={installed ? "Find who speaks when (runs on this computer)" : "Install Speaker detection on the Models page first"}
        onClick={() => (installed ? setOpen(true) : useApp.getState().navigate({ name: "models" }))}
      >
        {again ? "Detect again" : "Detect speakers"}
      </Button>
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Detect speakers"
        description="Finds who speaks when, on this computer. The transcript isn't redone. A 30-minute recording takes about a minute or two."
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setOpen(false)}>
              Cancel
            </Button>
            <Button variant="primary" onClick={() => void start()}>
              Detect
            </Button>
          </>
        }
      >
        <label className="block text-[13px]">
          <span className="mb-1 block font-medium">How many people speak?</span>
          <input
            type="number"
            min={1}
            max={20}
            value={count}
            placeholder="Find out automatically"
            onChange={(e) => setCount(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") void start();
            }}
            className={inputClass}
          />
          <span className="mt-1 block text-[12px] text-muted">Giving the number makes the result more reliable.</span>
        </label>
        {again && (
          <p className="mt-3 text-[12px] text-muted">
            Speakers that are found again keep the names you gave them. Sentences you reassigned by hand are detected again.
          </p>
        )}
      </Dialog>
    </>
  );
}

/** One speaker in the bar: toggles the filter; its menu renames or merges. */
function SpeakerChip({
  recordingId,
  speaker,
  speakers,
  selected,
  onToggle,
}: {
  recordingId: string;
  speaker: Speaker;
  speakers: Speaker[];
  selected: boolean;
  onToggle: () => void;
}) {
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(speaker.name);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (renaming) ref.current?.select();
  }, [renaming]);

  const commit = async () => {
    setRenaming(false);
    if (name.trim() === speaker.name.trim()) return;
    const list = await attempt("Couldn't rename the speaker", () => api.renameSpeaker(recordingId, speaker.id, name));
    if (list) useRecording.getState().setSpeakers(recordingId, list);
    else setName(speaker.name);
  };

  const merge = async (into: Speaker) => {
    const edit = await attempt("Couldn't merge the speakers", () => api.mergeSpeakers(recordingId, speaker.id, into.id));
    if (!edit) return;
    useRecording.getState().applySpeakerEdit(recordingId, edit);
    toast.success(`Merged into ${speakerLabel(into)}`);
  };

  if (renaming) {
    return (
      <span className="inline-flex items-center gap-1.5 rounded-full border border-accent bg-surface ps-2 pe-1">
        <SpeakerDot id={speaker.id} />
        <input
          ref={ref}
          value={name}
          dir="auto"
          aria-label="Speaker name"
          placeholder={`Speaker ${speaker.id}`}
          onChange={(e) => setName(e.target.value)}
          onBlur={() => void commit()}
          onKeyDown={(e) => {
            if (e.key === "Enter") void commit();
            else if (e.key === "Escape") {
              e.stopPropagation();
              setName(speaker.name);
              setRenaming(false);
            }
          }}
          className="h-6 w-28 bg-transparent font-fa text-[12.5px] outline-none"
        />
      </span>
    );
  }

  const others = speakers.filter((s) => s.id !== speaker.id);
  return (
    <span
      className={clsx(
        "inline-flex items-center rounded-full border text-[12.5px] transition-colors",
        selected ? "border-accent bg-accent-soft" : "border-line bg-surface hover:bg-hover",
      )}
    >
      <button
        type="button"
        aria-pressed={selected}
        onClick={onToggle}
        title={`${selected ? "Hide" : "Show only"} ${speakerLabel(speaker)} · ${formatDuration(speaker.talkSec)} of speech`}
        className="inline-flex h-6 items-center gap-1.5 ps-2 pe-1"
      >
        <SpeakerDot id={speaker.id} />
        <span dir="auto" className="max-w-36 truncate font-fa">
          {speakerLabel(speaker)}
        </span>
        <span className="text-[11px] text-faint tabular-nums">{formatDuration(speaker.talkSec)}</span>
      </button>
      <Menu
        items={[
          { key: "rename", label: "Rename…", icon: <Pencil />, onSelect: () => setRenaming(true) },
          ...(others.length ? [{ heading: "Same person as" } as const] : []),
          ...others.map((o) => ({
            key: `merge-${o.id}`,
            label: <span dir="auto">{speakerLabel(o)}</span>,
            icon: <Merge />,
            onSelect: () => void merge(o),
          })),
        ]}
        trigger={(p) => (
          <button {...p} type="button" aria-label={`${speakerLabel(speaker)} options`} className="inline-flex h-6 items-center rounded-e-full pe-1.5 text-faint hover:text-fg">
            <ChevronDown className="size-3" />
          </button>
        )}
      />
    </span>
  );
}

/** Speakers of the recording: filter (multi-select), rename, merge, play only the selected. */
export function SpeakerBar({ recording, speakers }: { recording: Recording; speakers: Speaker[] }) {
  const filter = useRecording((s) => s.speakerFilter);
  const playFiltered = useRecording((s) => s.playFiltered);
  const { setSpeakerFilter, setPlayFiltered } = useRecording.getState();
  const [confirmClear, setConfirmClear] = useState(false);
  const toggle = (id: number) => setSpeakerFilter(filter.includes(id) ? filter.filter((x) => x !== id) : [...filter, id]);

  return (
    <div className="flex flex-wrap items-center gap-1.5 border-b border-line px-4 py-1.5">
      <Users className="size-3.5 shrink-0 text-faint" aria-hidden />
      <span className="me-1 text-[12px] text-muted">{filter.length ? "Showing" : "Speakers"}</span>
      {speakers.map((s) => (
        <SpeakerChip
          key={s.id}
          recordingId={recording.id}
          speaker={s}
          speakers={speakers}
          selected={filter.includes(s.id)}
          onToggle={() => toggle(s.id)}
        />
      ))}
      {filter.length > 0 && (
        <>
          <IconButton
            label={playFiltered ? "Play everyone" : "Play only the selected speakers"}
            size="xs"
            active={playFiltered}
            onClick={() => setPlayFiltered(!playFiltered)}
          >
            <Headphones className="size-3.5" />
          </IconButton>
          <Button size="sm" variant="ghost" onClick={() => setSpeakerFilter([])}>
            Show everyone
          </Button>
        </>
      )}
      <div className="ms-auto flex items-center gap-0.5">
        <DetectSpeakers recording={recording} again />
        <IconButton label="Remove speakers" size="xs" onClick={() => setConfirmClear(true)}>
          <Trash2 className="size-3.5" />
        </IconButton>
      </div>
      <Dialog
        open={confirmClear}
        onClose={() => setConfirmClear(false)}
        title="Remove the speakers?"
        description="The transcript stays; only who-said-what and the speaker names are removed."
        size="sm"
        footer={
          <>
            <Button variant="ghost" onClick={() => setConfirmClear(false)}>
              Cancel
            </Button>
            <Button
              variant="danger"
              onClick={async () => {
                setConfirmClear(false);
                const ok = await attempt("Couldn't remove the speakers", async () => {
                  await api.clearSpeakers(recording.id);
                  return true;
                });
                if (ok) void useRecording.getState().reload();
              }}
            >
              Remove
            </Button>
          </>
        }
      />
    </div>
  );
}

/** The speaker label on a transcript row; its menu gives the sentence to another speaker. */
export function SegmentSpeaker({ seg, speakers, showName }: { seg: Segment; speakers: Speaker[]; showName: boolean }) {
  const current = speakers.find((s) => s.id === seg.speaker);
  const assign = async (speaker: number | null) => {
    const id = useRecording.getState().id;
    if (!id) return;
    const edit = await attempt("Couldn't change the speaker", () => api.setSegmentSpeaker(id, seg.id, speaker));
    if (edit) useRecording.getState().applySpeakerEdit(id, edit);
  };
  return (
    <Menu
      items={[
        { heading: "Who says this?" },
        ...speakers.map((s) => ({
          key: `s-${s.id}`,
          label: (
            <span className="inline-flex items-center gap-2" dir="auto">
              <SpeakerDot id={s.id} />
              {speakerLabel(s)}
            </span>
          ),
          checked: s.id === seg.speaker,
          onSelect: () => void assign(s.id),
        })),
        "separator",
        { key: "new", label: "A new speaker", icon: <UserPlus />, onSelect: () => void assign(null) },
      ]}
      trigger={(p) => (
        <button
          {...p}
          type="button"
          title={`${current ? speakerLabel(current) : "Unknown speaker"} · change`}
          aria-label={`Speaker: ${current ? speakerLabel(current) : "unknown"}. Change`}
          className={clsx(
            "inline-flex max-w-full items-center gap-1 rounded px-0.5 text-[10.5px] font-medium leading-4 hover:bg-hover",
            !showName && "opacity-0 group-hover:opacity-100 focus-visible:opacity-100",
          )}
          style={{ color: speakerColor(seg.speaker) }}
        >
          {current ? <SpeakerDot id={seg.speaker} /> : <Plus className="size-2.5" />}
          <span dir="auto" className="truncate font-fa">
            {current ? speakerLabel(current) : "?"}
          </span>
        </button>
      )}
    />
  );
}

/** Ask/Docs: limit the AI to what some speakers said (empty = everyone). */
export function SpeakerScopePicker({
  speakers,
  value,
  onChange,
  disabled,
}: {
  speakers: Speaker[];
  value: number[];
  onChange: (ids: number[]) => void;
  disabled?: boolean;
}) {
  if (!speakers.length) return null;
  const names = speakers.filter((s) => value.includes(s.id)).map(speakerLabel);
  const label = names.length ? names.join(", ") : "Everyone";
  return (
    <Menu
      side="top"
      items={[
        { heading: "Only what these people said" },
        ...speakers.map((s) => ({
          key: `scope-${s.id}`,
          label: (
            <span className="inline-flex items-center gap-2" dir="auto">
              <SpeakerDot id={s.id} />
              {speakerLabel(s)}
            </span>
          ),
          checked: value.includes(s.id),
          onSelect: () => onChange(value.includes(s.id) ? value.filter((x) => x !== s.id) : [...value, s.id]),
        })),
        "separator",
        { key: "everyone", label: "Everyone", checked: !value.length, onSelect: () => onChange([]) },
      ]}
      trigger={(p) => (
        <button
          {...p}
          type="button"
          disabled={disabled}
          title="Limit the AI to what some speakers said; it can't read the others"
          className={clsx(
            "inline-flex h-7 max-w-56 items-center gap-1.5 rounded-lg border px-2 text-[12px] disabled:opacity-50",
            value.length ? "border-accent bg-accent-soft text-fg" : "border-line text-muted hover:bg-hover",
          )}
        >
          <Users className="size-3.5 shrink-0" />
          <span dir="auto" className="truncate font-fa">
            {label}
          </span>
          <ChevronDown className="size-3 shrink-0" />
        </button>
      )}
    />
  );
}
