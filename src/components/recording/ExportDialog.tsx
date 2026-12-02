import { useEffect, useMemo, useState, type ReactNode } from "react";
import clsx from "clsx";
import { Braces, Captions, Download, FileSpreadsheet, FileText, FileType, Hash, NotebookPen } from "lucide-react";
import { api } from "../../lib/api";
import { pluralize } from "../../lib/format";
import { errorMessage } from "../../lib/errors";
import type { ExportBlock, ExportFormat, ExportOptions, ExportPreview, ExportRun, RecordingDetail } from "../../lib/types";
import { Button } from "../ui/Button";
import { Dialog } from "../ui/Dialog";
import { Spinner, Switch } from "../ui/misc";
import { exportTranscript } from "./actions";

type OptionKey = keyof ExportOptions;

interface FormatInfo {
  format: ExportFormat;
  label: string;
  hint: string;
  icon: ReactNode;
  /** Options this format can carry. */
  options: OptionKey[];
}

const ALL: OptionKey[] = ["timestamps", "speakers", "analysis", "notes"];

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
      { format: "json", label: "JSON", hint: "Everything, with word timings", icon: <Braces />, options: ALL },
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

const OPTION_LABELS: Record<OptionKey, string> = {
  timestamps: "Timestamps",
  speakers: "Speaker names",
  analysis: "AI summary and chapters",
  notes: "Your notes",
};

/** Segments in the preview; the export itself has all of them. */
const PREVIEW_LIMIT = 150;

const STORAGE_KEY = "wwta.export";

interface Saved {
  format: ExportFormat;
  options: ExportOptions;
}

const DEFAULTS: Saved = { format: "pdf", options: { timestamps: true, speakers: true, analysis: true, notes: true } };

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

/** Why an option can't be switched for this format and recording, or null when it can. */
export function optionBlocker(key: OptionKey, format: ExportFormat, detail: Pick<RecordingDetail, "speakers" | "analysis" | "notes">): string | null {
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
export function effectiveOptions(
  format: ExportFormat,
  chosen: ExportOptions,
  detail: Pick<RecordingDetail, "speakers" | "analysis" | "notes">,
): ExportOptions {
  const out = { ...chosen };
  for (const k of ALL) {
    // subtitles carry timings whatever the switch says
    if (k === "timestamps" && (format === "srt" || format === "vtt")) out[k] = true;
    else if (optionBlocker(k, format, detail)) out[k] = false;
  }
  return out;
}

/** Scripts the PDF's font (Vazirmatn: Persian, Arabic, Latin) lacks entirely; the export refuses
 *  them too. Keep in sync with `unsupported_script` in crates/wwta-core/src/export/pdf.rs. */
const PDF_UNSUPPORTED = /[\u0370-\u03ff\u0400-\u04ff\u0530-\u05ff\u0900-\u0dff\u10a0-\u10ff\u0e00-\u0eff\u0f00-\u0fff\u1000-\u109f\u1200-\u137f\u1780-\u17ff\u1100-\u11ff\u3040-\u30ff\u3400-\u4dbf\u4e00-\u9fff\uac00-\ud7af\uf900-\ufaff]/;

const LETTER = /\p{L}/u;

/**
 * Why `format` can't be used for a document with these `texts`, if it can't: a PDF when more
 * than 5% of the letters are in scripts its font lacks (a transcript in that script; a stray
 * "π" or foreign name prints as boxes). Same rule as `unsupported_char` in export/pdf.rs.
 */
export function formatBlocker(format: ExportFormat, texts: readonly string[]): string | null {
  if (format !== "pdf") return null;
  let letters = 0;
  let missing = 0;
  for (const t of texts) {
    for (const ch of t) {
      if (!LETTER.test(ch)) continue;
      letters++;
      if (PDF_UNSUPPORTED.test(ch)) missing++;
    }
  }
  return missing * 20 > letters ? "Not for this script yet; use Word" : null;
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

export function ExportDialog({ detail, open, onClose }: { detail: RecordingDetail; open: boolean; onClose: () => void }) {
  const { recording } = detail;
  const [{ format: savedFormat, options }, setSaved] = useState<Saved>(loadSaved);
  // what a PDF would contain with the chosen options: title, transcript, and the speaker names,
  // notes and AI analysis only when included
  const pdfBlocked = useMemo(() => {
    const inc = effectiveOptions("pdf", options, detail);
    return formatBlocker("pdf", [
      recording.title,
      ...detail.segments.map((s) => s.text),
      inc.speakers ? JSON.stringify(detail.speakers) : "",
      inc.notes ? JSON.stringify(detail.notes) : "",
      inc.analysis ? JSON.stringify(detail.analysis) : "",
    ]);
  }, [recording.title, options, detail]);
  // a saved PDF choice falls back to Word for a transcript PDF can't show (without changing it)
  const format: ExportFormat = savedFormat === "pdf" && pdfBlocked ? "docx" : savedFormat;
  const [preview, setPreview] = useState<ExportPreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [exporting, setExporting] = useState(false);
  const effective = useMemo(() => effectiveOptions(format, options, detail), [format, options, detail]);
  const info = FORMATS.find((f) => f.format === format) ?? FORMATS[0];

  const update = (v: Partial<Saved>) =>
    setSaved((old) => {
      const next = { ...old, ...v, options: { ...old.options, ...v.options } };
      save(next);
      return next;
    });

  // Re-render the preview when the format, options or transcript change.
  const optionsKey = JSON.stringify(effective);
  useEffect(() => {
    if (!open) return;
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
  }, [open, recording.id, format, optionsKey, detail.segments, detail.speakers, detail.notes, detail.analysis]);

  const onExport = async () => {
    setExporting(true);
    const done = await exportTranscript(recording, format, effective);
    setExporting(false);
    if (done) onClose();
  };

  return (
    <Dialog
      open={open}
      onClose={onClose}
      size="xl"
      title="Export transcript"
      description={<span dir="auto">{recording.title}</span>}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" icon={<Download className="size-3.5" />} loading={exporting} onClick={() => void onExport()}>
            Export {info.label}…
          </Button>
        </>
      }
    >
      <div className="flex min-h-0 flex-col gap-4 md:h-[min(74vh,700px)] md:flex-row">
        <div className="flex shrink-0 flex-col gap-4 overflow-y-auto md:w-60">
          <div
            role="radiogroup"
            aria-label="Format"
            className="flex flex-col gap-3"
            onKeyDown={(e) => {
              // arrow keys move through the formats and select, as in any radio group
              const step = ({ ArrowDown: 1, ArrowRight: 1, ArrowUp: -1, ArrowLeft: -1 } as Record<string, number>)[e.key];
              if (!step) return;
              e.preventDefault();
              const usable = FORMATS.filter((f) => !(f.format === "pdf" && pdfBlocked));
              const i = usable.findIndex((f) => f.format === format);
              const next = usable[(i + step + usable.length) % usable.length].format;
              update({ format: next });
              e.currentTarget.querySelector<HTMLElement>(`[data-format="${next}"]`)?.focus();
            }}
          >
            {GROUPS.map((g) => (
              <div key={g.title}>
                <div className="mb-1 px-1 text-[11px] font-medium uppercase tracking-wide text-faint">{g.title}</div>
                <div className="flex flex-col gap-0.5">
                  {g.formats.map((f) => (
                    <button
                      key={f.format}
                      type="button"
                      role="radio"
                      aria-checked={format === f.format}
                      data-format={f.format}
                      // only the selected format is in the tab order
                      tabIndex={format === f.format ? 0 : -1}
                      onClick={() => update({ format: f.format })}
                      disabled={f.format === "pdf" && !!pdfBlocked}
                      className={clsx(
                        "flex items-center gap-2.5 rounded-lg px-2 py-1.5 text-start transition-colors disabled:opacity-50 [&_svg]:size-4 [&_svg]:shrink-0",
                        format === f.format ? "bg-accent/10 text-fg ring-1 ring-accent/40" : "text-muted hover:bg-hover hover:text-fg",
                      )}
                    >
                      <span className={format === f.format ? "text-accent" : "text-faint"}>{f.icon}</span>
                      <span className="min-w-0 flex-1">
                        <span className="flex items-baseline gap-1.5">
                          <span className="text-[13px] font-medium text-fg">{f.label}</span>
                          <span className="text-[11px] text-faint">.{f.format}</span>
                        </span>
                        <span className="block truncate text-[11.5px] text-muted">
                          {f.format === "pdf" && pdfBlocked ? pdfBlocked : f.hint}
                        </span>
                      </span>
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>

          <div>
            <div className="mb-1.5 px-1 text-[11px] font-medium uppercase tracking-wide text-faint">Include</div>
            <div className="flex flex-col gap-2 px-1">
              {ALL.map((k) => {
                const blocker = optionBlocker(k, format, detail);
                const id = `export-opt-${k}`;
                return (
                  <div key={k} className="flex items-start gap-2.5">
                    <Switch
                      id={id}
                      label={OPTION_LABELS[k]}
                      checked={effective[k]}
                      disabled={!!blocker}
                      onChange={(v) => update({ options: { ...options, [k]: v } })}
                    />
                    <label htmlFor={id} className={clsx("min-w-0 text-[13px] leading-5", blocker ? "text-faint" : "cursor-pointer text-fg")}>
                      {OPTION_LABELS[k]}
                      {blocker && <span className="block text-[11.5px] leading-4 text-faint">{blocker}</span>}
                    </label>
                  </div>
                );
              })}
            </div>
          </div>
        </div>

        <section aria-label="Preview" className="relative flex min-h-[320px] min-w-0 flex-1 flex-col overflow-hidden rounded-lg border border-line bg-sunken">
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
      </div>
    </Dialog>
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
