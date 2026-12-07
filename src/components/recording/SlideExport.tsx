import { useEffect, useMemo, useState } from "react";
import clsx from "clsx";
import { Check, Download } from "lucide-react";
import { api } from "../../lib/api";
import { formatTime, pluralize } from "../../lib/format";
import { pickSlideExportPath } from "../../lib/platform";
import type { Slide, SlideExportFormat, SlideExportLayout, SlideExportOptions } from "../../lib/types";
import { useRecording } from "../../store/recording";
import { useSlides } from "../../store/slides";
import { attempt, toast } from "../../store/toasts";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Segmented, Switch } from "../ui/misc";
import { SlideImage } from "./SlidesTab";

/** Grid of slides with checkboxes. Shared by the slide export dialog and the export modal. */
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
    <div>
      <div className="mb-2 flex items-center gap-2 text-[12.5px]">
        <span className="text-muted">
          {selected.size} of {pluralize(slides.length, "slide")} selected
        </span>
        <button
          type="button"
          className="ml-auto font-medium text-accent hover:underline"
          onClick={() => onChange(all ? new Set() : new Set(slides.map((s) => s.id)))}
        >
          {all ? "Select none" : "Select all"}
        </button>
      </div>
      <div className="grid max-h-[46vh] grid-cols-3 gap-2 overflow-y-auto pr-1 sm:grid-cols-4">
        {slides.map((s) => {
          const on = selected.has(s.id);
          return (
            <button
              key={s.id}
              type="button"
              role="checkbox"
              aria-checked={on}
              onClick={() => toggle(s.id)}
              className={clsx(
                "relative rounded-lg border-2 p-1 text-left transition-colors",
                on ? "border-accent" : "border-transparent opacity-60 hover:opacity-90",
              )}
            >
              <SlideImage slide={s} />
              <span
                className={clsx(
                  "absolute top-2 left-2 grid size-5 place-items-center rounded-md border shadow-sm",
                  on ? "border-accent bg-accent text-accent-fg" : "border-line-strong bg-surface",
                )}
              >
                {on && <Check className="size-3.5" />}
              </span>
              <div className="mt-1 flex items-baseline gap-1 px-0.5 text-[11.5px]">
                <span className="font-medium">{s.idx + 1}</span>
                <span className="truncate text-muted tabular-nums">
                  {s.appearances.map((a) => formatTime(a.start)).join(", ")}
                </span>
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}

const FORMATS: { value: SlideExportFormat; label: string; hint: string }[] = [
  { value: "pdf", label: "PDF", hint: "One slide per page, with the times it was on screen." },
  { value: "images", label: "Images", hint: "A ZIP of JPEG images and a CSV of when each was shown." },
  { value: "md", label: "Markdown", hint: "A ZIP with a Markdown file and the images, ready for notes apps." },
];

export function SlideExportDialog() {
  const recordingId = useSlides((s) => s.exportFor);
  const info = useSlides((s) => (recordingId ? s.info[recordingId] : undefined));
  const title = useRecording((s) => s.detail?.recording.title ?? "slides");
  const hasTranscript = useRecording((s) => (s.detail?.segments.length ?? 0) > 0);
  const slides = useMemo(() => info?.slides ?? [], [info]);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [format, setFormat] = useState<SlideExportFormat>("pdf");
  const [layout, setLayout] = useState<SlideExportLayout>("unique");
  const [withTranscript, setWithTranscript] = useState(true);
  const [busy, setBusy] = useState(false);

  // a fresh selection (everything not hidden) each time the dialog opens
  useEffect(() => {
    if (recordingId) setSelected(new Set(slides.filter((s) => !s.hidden).map((s) => s.id)));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [recordingId]);

  const close = () => useSlides.getState().closeExport();
  const chosen = slides.filter((s) => selected.has(s.id));
  const pages = layout === "unique" ? chosen.length : chosen.reduce((n, s) => n + s.appearances.length, 0);

  const run = async () => {
    if (!recordingId) return;
    const path = await attempt("Couldn't open the save dialog", () => pickSlideExportPath(title, format));
    if (!path) return;
    const options: SlideExportOptions = { format, layout, includeTranscript: format === "md" && withTranscript };
    setBusy(true);
    const ok = await attempt("Export failed", async () => {
      await api.exportSlides(recordingId, chosen.map((s) => s.id), options, path);
      return true;
    });
    setBusy(false);
    if (ok) {
      toast.success(`Exported ${pluralize(chosen.length, "slide")}`, path);
      close();
    }
  };

  return (
    <Dialog
      open={!!recordingId}
      onClose={close}
      size="lg"
      title="Export slides"
      description={FORMATS.find((f) => f.value === format)?.hint}
      footer={
        <>
          <span className="mr-auto text-[12px] text-muted">
            {format === "pdf" ? pluralize(pages, "page") : pluralize(chosen.length, "image")}
          </span>
          <Button variant="ghost" onClick={close}>
            Cancel
          </Button>
          <Button variant="primary" icon={<Download className="size-3.5" />} loading={busy} disabled={!chosen.length} onClick={() => void run()}>
            Export
          </Button>
        </>
      }
    >
      <div className="space-y-4">
        <div className="flex flex-wrap items-center gap-x-6 gap-y-3">
          <div className="space-y-1">
            <div className="text-[12px] font-medium text-muted">Format</div>
            <Segmented label="Format" value={format} options={FORMATS.map((f) => ({ value: f.value, label: f.label }))} onChange={setFormat} />
          </div>
          <div className="space-y-1">
            <div className="text-[12px] font-medium text-muted">Slides shown more than once</div>
            <Segmented
              label="Slides shown more than once"
              value={layout}
              options={[
                { value: "unique", label: "Once" },
                { value: "timeline", label: "Each time, in order" },
              ]}
              onChange={setLayout}
            />
          </div>
          {format === "md" && (
            <label className={clsx("flex items-center gap-2 text-[13px]", !hasTranscript && "opacity-50")}>
              <Switch checked={withTranscript && hasTranscript} disabled={!hasTranscript} onChange={setWithTranscript} label="Include what was said" />
              Include what was said
            </label>
          )}
        </div>
        <SlidePicker slides={slides} selected={selected} onChange={setSelected} />
      </div>
    </Dialog>
  );
}
