import { useEffect, useState } from "react";
import clsx from "clsx";
import { ChevronDown, Users } from "lucide-react";
import { api } from "../lib/api";
import { joinNames, speakerColor, speakerLabel } from "../lib/speakers";
import type { SpeakerProfile, SpeakerScope } from "../lib/types";
import { useRecording } from "../store/recording";
import { Menu } from "./ui/Menu";

interface Option {
  key: number | string;
  label: string;
  color: string | null;
}

/** Limit Ask or Docs to some speakers: the recording's speakers, or saved voices for the
 *  library. Renders nothing when there's nobody to choose. */
export function SpeakerScopePicker({
  recordingId,
  value,
  onChange,
  className,
}: {
  /** null = the library (saved voices). */
  recordingId: string | null;
  value: SpeakerScope | null;
  onChange: (v: SpeakerScope | null) => void;
  className?: string;
}) {
  const speakers = useRecording((s) => (recordingId && s.detail?.recording.id === recordingId ? s.detail.speakers : null));
  const [profiles, setProfiles] = useState<SpeakerProfile[]>([]);
  useEffect(() => {
    if (recordingId !== null) return;
    let live = true;
    void api.listSpeakerProfiles().then(
      (p) => live && setProfiles(p.filter((x) => x.recordingCount > 0)),
      () => undefined,
    );
    return () => {
      live = false;
    };
  }, [recordingId]);

  const options: Option[] =
    recordingId !== null
      ? (speakers ?? []).filter((s) => s.segmentCount > 0).map((s) => ({ key: s.id, label: speakerLabel(s), color: speakerColor(s.id) }))
      : profiles.map((p) => ({ key: p.id, label: p.name, color: null }));
  if (!options.length) return null;

  const picked: (number | string)[] = recordingId !== null ? (value?.speakers ?? []) : (value?.profiles ?? []);
  const live = picked.filter((k) => options.some((o) => o.key === k));
  const toggle = (k: number | string) => {
    const next = live.includes(k) ? live.filter((x) => x !== k) : [...live, k];
    onChange(
      recordingId !== null ? { speakers: next as number[], profiles: [] } : { speakers: [], profiles: next as string[] },
    );
  };
  const names = options.filter((o) => live.includes(o.key)).map((o) => o.label);

  return (
    <Menu
      side="top"
      className={className}
      trigger={(p) => (
        <button
          type="button"
          {...p}
          title="Answer only from what some speakers said"
          className={clsx(
            "inline-flex h-6 max-w-full items-center gap-1 rounded-md px-1.5 text-[12px] transition-colors",
            live.length ? "bg-accent-soft text-accent" : "text-muted hover:bg-hover hover:text-fg",
          )}
        >
          <Users className="size-3.5 shrink-0" aria-hidden />
          <span dir="auto" className="truncate">
            {live.length ? `Only ${joinNames(names)}` : "All speakers"}
          </span>
          <ChevronDown className="size-3 shrink-0" aria-hidden />
        </button>
      )}
      items={[
        { heading: recordingId !== null ? "Only what these speakers said" : "Only what these people said" },
        ...options.map((o) => ({
          key: String(o.key),
          label: (
            <span className="flex items-center gap-2">
              {o.color && <span className="size-2 shrink-0 rounded-full" style={{ background: o.color }} aria-hidden />}
              <span dir="auto" className="truncate font-fa">
                {o.label}
              </span>
            </span>
          ),
          checked: live.includes(o.key),
          multi: true,
          keepOpen: true,
          onSelect: () => toggle(o.key),
        })),
        "separator",
        { key: "all", label: "All speakers", checked: !live.length, onSelect: () => onChange(null) },
      ]}
    />
  );
}
