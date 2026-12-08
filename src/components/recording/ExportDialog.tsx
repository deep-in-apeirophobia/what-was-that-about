import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import { Braces, Captions, Check, Download, FileSpreadsheet, FileText, FileType, Hash, Images, NotebookPen, Presentation } from "lucide-react";
import { api } from "../../lib/api";
import { pluralize } from "../../lib/format";
import { errorMessage } from "../../lib/errors";
import { useAssetUrl } from "../../hooks/useAssetUrl";
import { mayHaveVideo } from "../../lib/platform";
import type {
  ExportBlock,
  ExportFormat,
  ExportOptions,
  ExportPreview,
  ExportRun,
  RecordingDetail,
  SlideExportFormat,
  SlideExportLayout,
} from "../../lib/types";
import { useApp } from "../../store/app";
import { useRecording } from "../../store/recording";
import { useSlides } from "../../store/slides";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Spinner } from "../ui/misc";
import { exportTranscript } from "./actions";
import { NoSlidesYet, SlideOptions, SlidePicker, exportSlides, slideExportCount } from "./SlideExport";

type OptionKey = keyof ExportOptions;

interface FormatInfo {
  format: ExportFormat;
  label: string;
  hint: string;
  icon: ReactNode;
  /** Options this format can carry. */
  options: OptionKey[];
}

const ALL: OptionKey[] = ["timestamps", "speakers", "analysis", "notes", "slides"];
/** Everything but slides, which only the documents can show. */
const NO_SLIDES: OptionKey[] = ["timestamps", "speakers", "analysis", "notes"];

const GROUPS: { title: string; formats: FormatInfo[] }[] = [
  {
    title: "Documents",
    formats: [
      { format: "pdf", label: "PDF", hint: "To print or share", icon: <FileType />, options: ALL },
      { format: "docx", label: "Word", hint: "To edit in Word or Google Docs", icon: <FileText />, options: ALL },
      { format: "md", label: "Markdown", hint: "For notes apps", icon: <Hash />, options: ALL },
      { format: "txt", label: "Plain text", hint: "One line per sentence", icon: <NotebookPen />, options: ["timestamps", "speakers"] },
    ],
  },
  {
    title: "Data",
    formats: [
      { format: "csv", label: "CSV", hint: "A row per sentence, for spreadsheets", icon: <FileSpreadsheet />, options: ["timestamps", "speakers"] },
      { format: "json", label: "JSON", hint: "Everything, with word timings", icon: <Braces />, options: NO_SLIDES },
    ],
  },
  {
    title: "Subtitles",
    formats: [
      { format: "srt", label: "SRT", hint: "For video players", icon: <Captions />, options: ["speakers"] },
      { format: "vtt", label: "WebVTT", hint: "For the web", icon: <Captions />, options: ["speakers"] },
    ],
  },
];

const FORMATS = GROUPS.flatMap((g) => g.formats);

/** Slides found in the video, for recordings that may have one. */
const SLIDE_FORMATS: { format: SlideExportFormat; label: string; ext: string; hint: string; icon: ReactNode }[] = [
  { format: "pdf", label: "Slides PDF", ext: "pdf", hint: "A page per slide", icon: <Presentation /> },
  { format: "images", label: "Slide images", ext: "zip", hint: "JPEGs, and when each was shown", icon: <Images /> },
  { format: "md", label: "Slides in Markdown", ext: "zip", hint: "With what was said, for notes apps", icon: <Hash /> },
];

/** A row of the format list: a transcript format ("t:pdf") or a slide one ("s:pdf"). */
type Choice = `t:${ExportFormat}` | `s:${SlideExportFormat}`;

const OPTION_LABELS: Record<OptionKey, string> = {
  timestamps: "Timestamps",
  speakers: "Speaker names",
  analysis: "AI summary",
  notes: "Your notes",
  slides: "Slides",
};

/** What each option adds, for its tooltip. */
const OPTION_HINTS: Record<OptionKey, string> = {
  timestamps: "The time of each sentence",
  speakers: "Who said each sentence",
  analysis: "The AI summary, key points, action items and chapter headings",
  notes: "Your notes, with their times",
  slides: "Each slide from the video, before what was said while it was shown",
};

/** Segments in the preview; the export itself has all of them. */
const PREVIEW_LIMIT = 150;

const STORAGE_KEY = "wwta.export";

interface Saved {
  format: ExportFormat;
  options: ExportOptions;
}

const DEFAULTS: Saved = { format: "pdf", options: { timestamps: true, speakers: true, analysis: true, notes: true, slides: true } };

function loadSaved(): Saved {
  try {
    const v = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? "null") as Partial<Saved> | null;
    if (!v) return DEFAULTS;
    return {
      format: FORMATS.some((f) => f.format === v.format) ? (v.format as ExportFormat) : DEFAULTS.format,
      options: { ...DEFAULTS.options, ...v.options },
    };
  } catch {
    return DEFAULTS;
  }
}

function save(v: Saved): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(v));
  } catch {
    // storage blocked: the dialog just starts from the defaults next time
  }
}

/** What the options depend on: the recording's speakers, analysis and notes, and how many
 *  slides it has that aren't hidden (undefined: it has no video). */
export type ExportContext = Pick<RecordingDetail, "speakers" | "analysis" | "notes"> & { slides?: number };

/** Why an option can't be switched for this format and recording, or null when it can. */
export function optionBlocker(key: OptionKey, format: ExportFormat, detail: ExportContext): string | null {
  if (key === "slides") {
    if (detail.slides === undefined) return "No video";
    if (!(["pdf", "docx", "md"] as ExportFormat[]).includes(format)) return "Only in PDF, Word and Markdown";
    if (!detail.slides) return "Find slides first";
    return null;
  }
  const info = FORMATS.find((f) => f.format === format);
  if (!info?.options.includes(key)) {
    if (key === "timestamps") return "Subtitles always have timings";
    return format === "srt" || format === "vtt" || format === "txt" || format === "csv"
      ? "Only in documents and JSON"
      : "Not in this format";
  }
  if (key === "speakers" && !detail.speakers.length) return "Detect speakers first";
  if (key === "analysis" && !detail.analysis) return "Analyze with AI first";
  if (key === "notes" && !detail.notes.length) return "No notes yet";
  return null;
}

/** The options actually sent: what the user chose, where it applies. */
export function effectiveOptions(format: ExportFormat, chosen: ExportOptions, detail: ExportContext): ExportOptions {
  const out = { ...chosen };
  for (const k of ALL) {
    // subtitles carry timings whatever the switch says
    if (k === "timestamps" && (format === "srt" || format === "vtt")) out[k] = true;
    else if (optionBlocker(k, format, detail)) out[k] = false;
  }
  return out;
}

const RTL_CHAR = /[֐-ࣿיִ-﷿ﹰ-ﻼ]/;
const STRONG_CHAR = /[\p{L}]/u;

/** Which way most of the words read (ties go to the first word), as the PDF and Word exports
 *  decide; null for no letters. */
export function textDir(text: string): "rtl" | "ltr" | null {
  const dirs: ("rtl" | "ltr")[] = [];
  for (const word of text.split(/\s+/)) {
    for (const ch of word) {
      if (RTL_CHAR.test(ch)) {
        dirs.push("rtl");
        break;
      }
      if (STRONG_CHAR.test(ch)) {
        dirs.push("ltr");
        break;
      }
    }
  }
  if (!dirs.length) return null;
  const rtl = dirs.filter((d) => d === "rtl").length;
  const ltr = dirs.length - rtl;
  return rtl === ltr ? dirs[0] : rtl > ltr ? "rtl" : "ltr";
}

function runsDir(runs: ExportRun[], fallback: "rtl" | "ltr"): "rtl" | "ltr" {
  const text = runs
    .filter((r) => r.style !== "muted")
    .map((r) => r.text)
    .join("");
  return textDir(text) ?? fallback;
}

export function ExportDialog({
  detail,
  open,
  onClose,
  slidesFirst = false,
}: {
  detail: RecordingDetail;
  open: boolean;
  onClose: () => void;
  /** Open on the slide formats (from the Slides tab). */
  slidesFirst?: boolean;
}) {
  const { recording } = detail;
  const hasTranscript = recording.status === "ready" && detail.segments.length > 0;
  const video = mayHaveVideo(recording.sourcePath);
  const slidesInfo = useSlides((s) => (video ? s.info[recording.id] : undefined));
  const slides = useMemo(() => slidesInfo?.slides ?? [], [slidesInfo]);
  // the Slides tab usually loaded them already, but not when the side panel is hidden
  useEffect(() => {
    if (open && video) void useSlides.getState().load(recording.id);
  }, [open, video, recording.id]);
  // a slide format, or null for the transcript ones
  const [slideFormat, setSlideFormat] = useState<SlideExportFormat | null>(null);
  const [layout, setLayout] = useState<SlideExportLayout>("unique");
  const [withSaid, setWithSaid] = useState(true);
  const [picked, setPicked] = useState<Set<string>>(new Set());
  // each opening starts on the slides when asked (or when there is no transcript)
  useEffect(() => {
    if (!open) return;
    if (slidesFirst || !hasTranscript) setSlideFormat((f) => f ?? "pdf");
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, slidesFirst]);
  // ...with the slides that aren't hidden chosen, once they're loaded
  const pickedOnOpen = useRef(false);
  useEffect(() => {
    if (!open) {
      pickedOnOpen.current = false;
      return;
    }
    if (pickedOnOpen.current || !slidesInfo) return;
    pickedOnOpen.current = true;
    setPicked(new Set(slidesInfo.slides.filter((x) => !x.hidden).map((x) => x.id)));
  }, [open, slidesInfo]);
  const chosenSlides = slides.filter((x) => picked.has(x.id));
  const context: ExportContext = useMemo(
    () => ({
      speakers: detail.speakers,
      analysis: detail.analysis,
      notes: detail.notes,
      slides: video ? slides.filter((x) => !x.hidden).length : undefined,
    }),
    [detail.speakers, detail.analysis, detail.notes, video, slides],
  );
  const [{ format: savedFormat, options }, setSaved] = useState<Saved>(loadSaved);
  // Whether PDF works for what a PDF with the chosen options would contain: asked from the
  // export itself, so the dialog never offers a PDF the export would refuse.
  const pdfOptionsKey = JSON.stringify(effectiveOptions("pdf", options, context));
  const [pdfBlocked, setPdfBlocked] = useState<string | null>(null);
  useEffect(() => {
    if (!open) return;
    let live = true;
    api
      .pdfUnsupported(recording.id, JSON.parse(pdfOptionsKey) as ExportOptions)
      .then((c) => live && setPdfBlocked(c ? "Can't show this language yet; use Word" : null))
      .catch(() => live && setPdfBlocked(null));
    return () => {
      live = false;
    };
  }, [open, recording.id, pdfOptionsKey, detail.segments, detail.speakers, detail.notes, detail.analysis]);
  // a saved PDF choice falls back to Word for a transcript PDF can't show (without changing it)
  const format: ExportFormat = savedFormat === "pdf" && pdfBlocked ? "docx" : savedFormat;
  const [preview, setPreview] = useState<ExportPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [exporting, setExporting] = useState(false);
  const effective = useMemo(() => effectiveOptions(format, options, context), [format, options, context]);
  const info = FORMATS.find((f) => f.format === format) ?? FORMATS[0];

  const update = (v: Partial<Saved>) =>
    setSaved((old) => {
      const next = { ...old, ...v, options: { ...old.options, ...v.options } };
      save(next);
      return next;
    });

  // Re-render the preview when the format, options or transcript change.
  const optionsKey = JSON.stringify(effective);
  const previewing = open && hasTranscript && !slideFormat;
  useEffect(() => {
    if (!previewing) return;
    let live = true;
    setLoading(true);
    const t = setTimeout(() => {
      api
        .previewExport(recording.id, format, JSON.parse(optionsKey) as ExportOptions, PREVIEW_LIMIT)
        .then((p) => {
          if (!live) return;
          setPreview(p);
          setPreviewError(null);
        })
        .catch((e: unknown) => live && setPreviewError(errorMessage(e)))
        .finally(() => live && setLoading(false));
    }, 120);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [previewing, recording.id, format, optionsKey, detail.segments, detail.speakers, detail.notes, detail.analysis, slides]);

  const choice: Choice = slideFormat ? `s:${slideFormat}` : `t:${format}`;
  const choose = (c: Choice) => {
    if (c.startsWith("s:")) setSlideFormat(c.slice(2) as SlideExportFormat);
    else {
      setSlideFormat(null);
      update({ format: c.slice(2) as ExportFormat });
    }
  };
  const transcriptBlocker = (f: ExportFormat) => (!hasTranscript ? "Transcribe first" : f === "pdf" ? pdfBlocked : null);
  const usable: Choice[] = [
    ...FORMATS.filter((f) => !transcriptBlocker(f.format)).map((f) => `t:${f.format}` as Choice),
    ...(video ? SLIDE_FORMATS.map((f) => `s:${f.format}` as Choice) : []),
  ];
  const slideInfo = SLIDE_FORMATS.find((f) => f.format === slideFormat);

  const onExport = async () => {
    setExporting(true);
    const done = slideFormat
      ? await exportSlides(recording, chosenSlides, {
          format: slideFormat,
          layout,
          includeTranscript: slideFormat === "md" && hasTranscript && withSaid,
        })
      : await exportTranscript(recording, format, effective);
    setExporting(false);
    if (done) onClose();
  };

  const findSlides = () => {
    onClose();
    useApp.getState().showPanel();
    useRecording.getState().setTab("slides");
  };

  const formatRow = (key: Choice, label: string, ext: string, hint: string, icon: ReactNode, blocker: string | null) => {
    const on = choice === key;
    return (
      <button
        key={key}
        type="button"
        role="radio"
        aria-checked={on}
        data-format={key}
        // only the selected format is in the tab order
        tabIndex={on ? 0 : -1}
        onClick={() => choose(key)}
        disabled={!!blocker}
        title={on || blocker ? undefined : hint}
        className={clsx(
          "flex items-center gap-2.5 rounded-lg px-2 py-1 text-start transition-colors disabled:opacity-50 [&_svg]:size-4 [&_svg]:shrink-0",
          on ? "bg-accent-soft py-1.5 text-fg ring-1 ring-accent/40" : "text-muted hover:bg-hover hover:text-fg",
        )}
      >
        <span className={on ? "text-accent" : "text-faint"}>{icon}</span>
        <span className="min-w-0 flex-1">
          <span className="flex items-baseline gap-1.5">
            <span className="text-[13px] font-medium text-fg">{label}</span>
            <span className="text-[11px] text-faint">.{ext}</span>
          </span>
          {(on || blocker) && <span className="block truncate text-[11.5px] text-muted">{blocker ?? hint}</span>}
        </span>
      </button>
    );
  };

  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="xl"
      title={slideFormat ? "Export slides" : "Export transcript"}
      description={<span dir="auto">{recording.title}</span>}
      footer={
        <>
          {slideFormat && chosenSlides.length > 0 && (
            <span className="me-auto self-center text-[12px] text-muted">{slideExportCount(chosenSlides, slideFormat, layout)}</span>
          )}
          <Button onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            icon={<Download className="size-3.5" />}
            loading={exporting}
            disabled={slideFormat ? !chosenSlides.length : !hasTranscript}
            onClick={() => void onExport()}
          >
            {slideFormat ? `Export ${slideInfo?.label ?? "slides"}…` : `Export ${info.label}…`}
          </Button>
        </>
      }
    >
      <div className="flex min-h-0 flex-col gap-4 md:h-[min(74vh,700px)] md:flex-row">
        <div className="flex shrink-0 flex-col gap-4 overflow-y-auto md:w-60">
          <div
            role="radiogroup"
            aria-label="Format"
            className="flex flex-col gap-2.5"
            onKeyDown={(e) => {
              // arrow keys move through the formats and select, as in any radio group
              const step = ({ ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 } as Record<string, number>)[e.key];
              if (!step) return;
              e.preventDefault();
              const i = usable.indexOf(choice);
              const next = usable[(i + step + usable.length) % usable.length];
              choose(next);
              e.currentTarget.querySelector<HTMLElement>(`[data-format="${next}"]`)?.focus();
            }}
          >
            {GROUPS.map((g) => (
              <div key={g.title}>
                <div className="mb-1 px-1 eyebrow">{g.title}</div>
                <div className="flex flex-col gap-0.5">
                  {g.formats.map((f) => formatRow(`t:${f.format}`, f.label, f.format, f.hint, f.icon, transcriptBlocker(f.format)))}
                </div>
              </div>
            ))}
            {video && (
              <div>
                <div className="mb-1 px-1 eyebrow">Slides</div>
                <div className="flex flex-col gap-0.5">
                  {SLIDE_FORMATS.map((f) => formatRow(`s:${f.format}`, f.label, f.ext, f.hint, f.icon, null))}
                </div>
              </div>
            )}
          </div>
        </div>

        {slideFormat ? (
          <section aria-label="Slides" className="relative flex min-h-[320px] min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-line bg-sunken">
            {!slidesInfo ? (
              <div className="grid flex-1 place-items-center">
                <Spinner />
              </div>
            ) : slides.length ? (
              <>
                <SlideOptions
                  format={slideFormat}
                  layout={layout}
                  onLayout={setLayout}
                  withTranscript={withSaid}
                  onWithTranscript={setWithSaid}
                  hasTranscript={hasTranscript}
                />
                <SlidePicker slides={slides} selected={picked} onChange={setPicked} />
              </>
            ) : (
              <NoSlidesYet onFind={findSlides} />
            )}
          </section>
        ) : (
          <section aria-label="Preview" className="relative flex min-h-[320px] min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-line bg-sunken">
            <IncludeBar format={format} chosen={options} effective={effective} context={context} onChange={(k, v) => update({ options: { ...options, [k]: v } })} />
            <div className="flex items-center gap-2 border-b border-line px-3 py-1.5 text-[11.5px] text-muted">
              <span className="font-medium text-fg">Preview</span>
              {preview && preview.shown < preview.total && (
                <span>
                  · first {preview.shown} of {pluralize(preview.total, "sentence")}
                </span>
              )}
              {loading && <Spinner className="ms-auto size-3.5" />}
            </div>
            <div className={clsx("min-h-0 flex-1 overflow-auto transition-opacity", loading && preview && "opacity-60")}>
              {previewError ? (
                <p className="p-4 text-[13px] text-danger">{previewError}</p>
              ) : !preview ? null : preview.kind === "text" ? (
                <pre
                  // each line takes its own direction, as in a text editor; a sans font, since
                  // Persian in monospace fonts is hard to read
                  style={{ unicodeBidi: "plaintext" }}
                  className="font-fa whitespace-pre-wrap break-words p-4 text-start text-[12.5px] leading-relaxed text-fg tabular-nums"
                >
                  {preview.text}
                  {preview.shown < preview.total && "\n…"}
                </pre>
              ) : (
                <DocPreview doc={preview.doc} format={format} more={preview.shown < preview.total} />
              )}
            </div>
          </section>
        )}
      </div>
    </Dialog>
  );
}

/** The options that apply to the chosen format, as toggles above the preview. One the
 *  recording can't have yet (no speakers, no notes…) is shown off, with the reason as its
 *  tooltip; one the format can't carry is left out. */
function IncludeBar({
  format,
  chosen,
  effective,
  context,
  onChange,
}: {
  format: ExportFormat;
  chosen: ExportOptions;
  effective: ExportOptions;
  context: ExportContext;
  onChange: (key: OptionKey, value: boolean) => void;
}) {
  const info = FORMATS.find((f) => f.format === format);
  // subtitles always have timings: nothing to choose
  const keys = ALL.filter((k) => info?.options.includes(k) && !(k === "timestamps" && (format === "srt" || format === "vtt")))
    // slides only for a recording with video
    .filter((k) => k !== "slides" || context.slides !== undefined);
  return (
    <div role="group" aria-label="Include" className="flex flex-wrap items-center gap-1.5 border-b border-line bg-surface px-3 py-2">
      <span className="me-1 text-[12.5px] text-muted">Include</span>
      {keys.map((k) => {
        const blocker = optionBlocker(k, format, context);
        const on = effective[k];
        return (
          <button
            key={k}
            type="button"
            role="checkbox"
            aria-checked={on}
            aria-label={blocker ? `${OPTION_LABELS[k]} (${blocker})` : OPTION_LABELS[k]}
            title={blocker ?? OPTION_HINTS[k]}
            disabled={!!blocker}
            onClick={() => onChange(k, !chosen[k])}
            className={clsx(
              "inline-flex h-7 items-center gap-1.5 rounded-full border px-2.5 text-[12.5px] font-medium transition-colors disabled:cursor-default disabled:opacity-50",
              on ? "border-accent/40 bg-accent-soft text-fg" : "border-line text-muted enabled:hover:bg-hover enabled:hover:text-fg",
            )}
          >
            <span
              className={clsx(
                "grid size-3.5 place-items-center rounded-[4px] border",
                on ? "border-accent-solid bg-accent-solid text-accent-fg" : "border-line-strong bg-surface",
              )}
            >
              {on && <Check className="size-2.5" strokeWidth={3} />}
            </span>
            {OPTION_LABELS[k]}
          </button>
        );
      })}
    </div>
  );
}

/** A slide in the document preview: the picture across the page, its caption under it. */
function SlideFigure({ block }: { block: Extract<ExportBlock, { kind: "slide" }> }) {
  const url = useAssetUrl(block.image);
  const ratio = block.width && block.height ? `${block.width} / ${block.height}` : "16 / 9";
  return (
    <figure className="my-4">
      <div className="overflow-hidden border border-[#e2e2e2] bg-[#f4f4f4]" style={{ aspectRatio: ratio }}>
        {url && <img src={url} alt={block.caption} className="size-full object-contain" draggable={false} />}
      </div>
      <figcaption dir="ltr" className="mt-1 text-center text-[10.5px] text-[#808080] tabular-nums">
        {block.caption}
      </figcaption>
    </figure>
  );
}

function Runs({ runs }: { runs: ExportRun[] }) {
  return (
    <>
      {runs.map((r, i) => (
        <span
          key={i}
          dir={r.style === "muted" ? "ltr" : undefined}
          className={clsx(r.style === "muted" && "text-[#808080] tabular-nums", r.style === "bold" && "font-bold")}
        >
          {r.text}
        </span>
      ))}
    </>
  );
}

/** A page-like rendering of the Word or PDF document. */
function DocPreview({ doc, format, more }: { doc: { title: string; meta: string; rtl: boolean; blocks: ExportBlock[] }; format: ExportFormat; more: boolean }) {
  const docDir = doc.rtl ? "rtl" : "ltr";
  const titleDir = textDir(doc.title) ?? docDir;
  return (
    <div className="p-4 md:p-6">
      <article
        className="mx-auto max-w-[640px] rounded-sm bg-white px-10 py-10 text-[#1f1f1f] shadow-md"
        style={{ fontFamily: format === "pdf" ? "Vazirmatn, sans-serif" : "Calibri, Tahoma, Vazirmatn, sans-serif" }}
      >
        <h1 dir={titleDir} className="text-[22px] font-bold leading-snug">
          {doc.title}
        </h1>
        {doc.meta && (
          <p dir={titleDir} className="mb-5 text-[11px] text-[#808080]">
            {doc.meta}
          </p>
        )}
        {doc.blocks.map((b, i) => {
          switch (b.kind) {
            case "heading":
              return b.level <= 2 ? (
                <h2 key={i} dir={docDir} className="mt-5 mb-1.5 text-[15.5px] font-bold">
                  {b.text}
                </h2>
              ) : (
                <h3 key={i} dir={docDir} className="mt-4 mb-1 text-[13px] font-bold">
                  {b.text}
                </h3>
              );
            case "speaker":
              return (
                <p key={i} dir={docDir} className="mt-3 text-[11.5px] font-bold text-[#2f6fc4]">
                  {b.name}
                </p>
              );
            case "para":
              return (
                <p key={i} dir={runsDir(b.runs, docDir)} className="mb-1 text-[12px] leading-[1.75]">
                  <Runs runs={b.runs} />
                </p>
              );
            case "item":
              return (
                <p key={i} dir={runsDir(b.runs, docDir)} className="mb-1 flex gap-2 text-[12px] leading-[1.75]">
                  <span className="text-[#808080]">{b.task && format !== "pdf" ? "☐" : "•"}</span>
                  <span className="min-w-0 whitespace-pre-line">
                    <Runs runs={b.runs} />
                  </span>
                </p>
              );
            case "slide":
              return <SlideFigure key={i} block={b} />;
          }
        })}
        {more && (
          <p dir={docDir} className="mt-3 text-center text-[12px] text-[#808080]">
            …
          </p>
        )}
      </article>
    </div>
  );
}
