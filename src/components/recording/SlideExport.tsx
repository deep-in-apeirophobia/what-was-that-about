import clsx from "clsx";
import { Check, Presentation } from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, pluralize } from "../../lib/format";
import { pickSlideExportPath } from "../../lib/platform";
import type { Recording, Slide, SlideExportFormat, SlideExportLayout, SlideExportOptions } from "../../lib/types";
import { attempt, toast } from "../../store/toasts";
import { Button } from "../ui/Button";
import { EmptyState, Segmented, Switch } from "../ui/misc";
import { SlideImage } from "./SlidesTab";

// The slide half of the export dialog: its options column and the slides to pick from.

/** Grid of slides to tick, with Select all. */
export function SlidePicker({
  slides,
  selected,
  onChange,
}: {
  slides: Slide[];
  selected: Set<string>;
  onChange: (next: Set<string>) => void;
}) {
  const toggle = (id: string) => {
    const next = new Set(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    onChange(next);
  };
  const all = slides.length > 0 && slides.every((s) => selected.has(s.id));
  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex items-center gap-2 border-b border-line px-3 py-1.5 text-[11.5px] text-muted">
        <span className="font-medium text-fg">Slides</span>
        <span>
          · {selected.size} of {slides.length} chosen
        </span>
        <button
          type="button"
          className="ms-auto rounded px-1 font-medium text-accent hover:underline"
          onClick={() => onChange(all ? new Set() : new Set(slides.map((s) => s.id)))}
        >
          {all ? "Select none" : "Select all"}
        </button>
      </div>
      <div className="grid min-h-0 flex-1 auto-rows-min grid-cols-2 gap-2 overflow-y-auto p-3 sm:grid-cols-3">
        {slides.map((s) => {
          const on = selected.has(s.id);
          return (
            <button
              key={s.id}
              type="button"
              role="checkbox"
              aria-checked={on}
              aria-label={`Slide ${s.idx + 1}${s.hidden ? " (hidden)" : ""}`}
              onClick={() => toggle(s.id)}
              className={clsx(
                "relative rounded-lg border bg-surface p-1.5 text-start transition",
                on ? "border-accent ring-1 ring-accent/40" : "border-line opacity-60 hover:opacity-100",
              )}
            >
              <SlideImage slide={s} />
              <span
                className={clsx(
                  "absolute end-3 top-3 grid size-5 place-items-center rounded-md border shadow-sm",
                  on ? "border-accent-solid bg-accent-solid text-accent-fg" : "border-line-strong bg-surface",
                )}
              >
                {on && <Check className="size-3.5" />}
              </span>
              <span className="mt-1 flex items-baseline gap-1.5 px-0.5 text-[11.5px]">
                <span className="font-medium text-fg">{s.idx + 1}</span>
                <span className="truncate text-muted tabular-nums" dir="ltr">
                  {s.appearances.map((a) => formatTime(a.start)).join(", ")}
                </span>
              </span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** What the right side shows when there are no slides to export yet. */
export function NoSlidesYet({ onFind }: { onFind: () => void }) {
  return (
    <EmptyState
      icon={<Presentation />}
      title="No slides yet"
      className="flex-1"
      action={
        <Button variant="primary" icon={<Presentation className="size-3.5" />} onClick={onFind}>
          Find slides
        </Button>
      }
    >
      Find the slides shown in the video first, then export the ones you want.
    </EmptyState>
  );
}

/** The slide export's options: a bar above the slides, so they stay in view. */
export function SlideOptions({
  format,
  layout,
  onLayout,
  withTranscript,
  onWithTranscript,
  hasTranscript,
}: {
  format: SlideExportFormat;
  layout: SlideExportLayout;
  onLayout: (v: SlideExportLayout) => void;
  withTranscript: boolean;
  onWithTranscript: (v: boolean) => void;
  hasTranscript: boolean;
}) {
  const saidBlocker = format !== "md" ? "Only in Markdown" : !hasTranscript ? "Transcribe first" : null;
  return (
    <div className="flex flex-wrap items-center gap-x-5 gap-y-2 border-b border-line bg-surface px-3 py-2">
      {/* a ZIP of images holds each slide once; its CSV lists every time it was shown */}
      {format !== "images" && (
      <div className="flex items-center gap-2">
        <span className="text-[12.5px] text-muted">Shown more than once</span>
        <Segmented
          size="sm"
          label="Slides shown more than once"
          value={layout}
          options={[
            { value: "unique", label: "Once" },
            { value: "timeline", label: "Each time" },
          ]}
          onChange={onLayout}
        />
      </div>
      )}
      <div className="flex items-center gap-2">
        <Switch
          id="export-slides-said"
          label="What was said"
          checked={withTranscript && !saidBlocker}
          disabled={!!saidBlocker}
          onChange={onWithTranscript}
        />
        <label
          htmlFor="export-slides-said"
          className={clsx("text-[12.5px]", saidBlocker ? "text-faint" : "cursor-pointer text-fg")}
        >
          What was said{saidBlocker && <span className="text-faint"> · {saidBlocker}</span>}
        </label>
      </div>
    </div>
  );
}

/** Pages (PDF) or images (a ZIP stores each slide's image once) the export will have. */
export function slideExportCount(chosen: Slide[], format: SlideExportFormat, layout: SlideExportLayout): string {
  if (format !== "pdf") return pluralize(chosen.length, "image");
  const n = layout === "unique" ? chosen.length : chosen.reduce((sum, s) => sum + s.appearances.length, 0);
  return pluralize(n, "page");
}

/** Ask where to save, then write the export. True when it was written. */
export async function exportSlides(recording: Recording, chosen: Slide[], options: SlideExportOptions): Promise<boolean> {
  const path = await attempt("Couldn't open the save dialog", () => pickSlideExportPath(recording.title, options.format));
  if (!path) return false;
  const ok = await attempt("Export failed", async () => {
    await api.exportSlides(
      recording.id,
      chosen.map((s) => s.id),
      options,
      path,
    );
    return true;
  });
  if (ok) toast.success(`${pluralize(chosen.length, "slide")} exported`, path);
  return !!ok;
}
