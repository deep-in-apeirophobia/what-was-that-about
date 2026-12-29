import { useState } from "react";
import clsx from "clsx";
import { DisclosureChevron } from "./ui/Disclosure";
import {
  AlertCircle,
  CheckCircle2,
  Download,
  ExternalLink,
  FolderInput,
  Gauge,
  Star,
  Target,
  Trash2,
  X,
} from "lucide-react";
import type { ModelEstimate, ModelInfo, ModelLanguage, ModelProgress } from "../lib/types";
import { ESTIMATE_MARGIN, RETIRED_MODELS, formatPerHour, formatSpeed, type RankedModel } from "../lib/modelRanking";
import { languageName } from "../lib/languages";
import { formatByteProgress, formatBytes } from "../lib/format";
import { openExternal, pickModelFiles } from "../lib/platform";
import { useModels } from "../store/models";
import { attempt, toast } from "../store/toasts";
import { Button } from "./ui/Button";
import { ConfirmDialog } from "./ui/Dialog";
import { Badge, ProgressBar } from "./ui/misc";
import { Markdown } from "./ui/Markdown";

export function progressText(p: ModelProgress): string {
  const bytes = p.totalBytes > 0 ? ` ${formatByteProgress(p.doneBytes, p.totalBytes)}` : "";
  switch (p.stage) {
    case "downloading":
      return `Downloading ${p.file ?? "files"}…${bytes}`;
    case "converting":
      return p.message ?? `Converting${p.file ? ` ${p.file}` : ""}…`;
    case "verifying":
      return p.message ?? "Verifying files…";
    default:
      return p.message ?? "";
  }
}

export function ModelProgressView({ progress }: { progress: ModelProgress | undefined }) {
  const value =
    progress && progress.totalBytes > 0 && progress.stage !== "verifying" ? progress.doneBytes / progress.totalBytes : null;
  return (
    <div className="space-y-1.5">
      <ProgressBar value={value} label="Install progress" />
      <div className="flex items-center justify-between gap-3 text-[12px] text-muted">
        <span className="truncate">{progress ? progressText(progress) : "Starting…"}</span>
        {value != null && <span className="shrink-0 tabular-nums">{Math.round(value * 100)}%</span>}
      </div>
    </div>
  );
}

export function ManualInstall({ model }: { model: ModelInfo }) {
  const importFiles = useModels((s) => s.importFiles);
  const busy = model.status === "downloading" || model.status === "converting";
  const onImport = async () => {
    const paths = await attempt("Couldn't open the file picker", () => pickModelFiles());
    if (paths?.length) await importFiles(model.id, paths);
  };
  return (
    <div className="space-y-3 rounded-lg border border-line bg-sunken/50 p-3.5">
      {model.manualInstructions && <Markdown content={model.manualInstructions} className="text-[13px] text-muted" />}
      <ul className="divide-y divide-line overflow-hidden rounded-lg border border-line bg-surface">
        {model.manualFiles.map((f) => (
          <li key={f.name} className="flex items-center gap-3 px-3 py-2 text-[12.5px]">
            <span className="min-w-0 flex-1 truncate font-mono text-[12px]">{f.name}</span>
            {!f.required && <Badge>optional</Badge>}
            <span className="shrink-0 text-faint tabular-nums">{formatBytes(f.sizeBytes)}</span>
            <button
              type="button"
              onClick={() => openExternal(f.url).catch((e) => toast.error("Couldn't open the link", e))}
              className="inline-flex shrink-0 items-center gap-1 rounded-md px-1.5 py-0.5 font-medium text-accent hover:bg-accent-soft"
            >
              Download <ExternalLink className="size-3" />
            </button>
          </li>
        ))}
      </ul>
      <div className="flex items-center justify-between gap-3">
        <span className="text-[12px] text-faint">Select all the files at once — the app checks and copies them.</span>
        <Button size="sm" icon={<FolderInput className="size-3.5" />} onClick={() => void onImport()} disabled={busy}>
          Import files…
        </Button>
      </div>
    </div>
  );
}

const FIT_TONE = { fast: "ok", good: "ok", slow: "warn", tooBig: "danger", unavailable: "danger" } as const;

/** An estimate just above real time: too close to count on (see `ESTIMATE_MARGIN`). */
const borderline = (e: ModelEstimate) => !e.measured && e.fit === "good" && e.speed < ESTIMATE_MARGIN;

/** How fast the model runs on this computer, in words. */
/** `plain`: just the time it takes, for first-run choices; the full line adds where it runs and the speed factor. */
export function estimateText(e: ModelEstimate, plain = false): string {
  switch (e.fit) {
    case "unavailable":
      return e.note ?? "Can't run on this computer";
    case "tooBig":
      return e.note ?? "Needs more memory than this computer has";
    default: {
      const where = e.device === "gpu" ? "on the GPU" : "on the CPU";
      const verdict =
        e.fit === "slow"
          ? "Slower than real time"
          : borderline(e)
            ? "About real time, may be slower"
            : e.fit === "fast"
              ? "Fast"
              : "Faster than real time";
      if (plain) {
        const time = formatPerHour(e.speed);
        return e.fit === "slow" || borderline(e) ? `${verdict}: ${time}` : time[0].toUpperCase() + time.slice(1);
      }
      return `${verdict} ${where}: ${formatPerHour(e.speed)} (${formatSpeed(e.speed)})`;
    }
  }
}

export function EstimateLine({ estimate, plain = false }: { estimate: ModelEstimate | null; plain?: boolean }) {
  if (!estimate) return null;
  const tone = borderline(estimate) ? "warn" : FIT_TONE[estimate.fit];
  // only a speed that's a problem gets a color; "fast" is the normal case
  return (
    <div className={clsx("flex items-start gap-1.5 text-[12.5px]", { ok: "text-muted", warn: "text-warn", danger: "text-danger" }[tone])}>
      <Gauge className="mt-0.5 size-3.5 shrink-0" />
      <span>
        {estimateText(estimate, plain)}
        {/* estimates are explained once, in the page intro; a measurement is worth saying */}
        {!plain && estimate.measured && estimate.fit !== "unavailable" && estimate.fit !== "tooBig" && (
          <span className="text-faint"> · measured on this computer</span>
        )}
        {!plain && estimate.note && estimate.fit !== "unavailable" && estimate.fit !== "tooBig" && <span className="text-faint"> · {estimate.note}</span>}
      </span>
    </div>
  );
}

export function AccuracyLine({ score, language }: { score: ModelLanguage | null; language: string }) {
  if (language === "auto") return null;
  const isChar = language === "zh" || language === "ja" || language === "yue";
  return (
    <div className="flex items-start gap-1.5 text-[12.5px] text-muted">
      <Target className="mt-0.5 size-3.5 shrink-0 text-faint" />
      {score?.errorRate != null ? (
        <span title={`${score.benchmark}. Lower is better.`}>
          {score.errorRate.toFixed(1)}% {isChar ? "character" : "word"} error rate in {languageName(language)}
        </span>
      ) : (
        <span>Supports {languageName(language)}; no comparable published accuracy</span>
      )}
    </div>
  );
}

function Disclosure({ open, onToggle, children }: { open: boolean; onToggle: () => void; children: React.ReactNode }) {
  return (
    <button
      type="button"
      onClick={onToggle}
      aria-expanded={open}
      className="flex items-center gap-1 text-[12px] font-medium text-muted hover:text-fg"
    >
      <DisclosureChevron open={open} />
      {children}
    </button>
  );
}

export function ModelCard({
  model,
  ranked,
  language,
  isDefault,
  onMakeDefault,
}: {
  model: ModelInfo;
  /** Ranking for the selected language (accuracy, estimate, recommendation). */
  ranked?: RankedModel;
  language?: string;
  isDefault?: boolean;
  onMakeDefault?: () => void;
}) {
  const recommended = ranked?.recommended;
  const progress = useModels((s) => s.progress[model.id]);
  const install = useModels((s) => s.install);
  const cancel = useModels((s) => s.cancel);
  const remove = useModels((s) => s.remove);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const installing = model.status === "downloading" || model.status === "converting" || !!progress;
  const ready = model.status === "ready" && !installing;

  return (
    <article
      className={clsx(
        "rounded-xl border bg-surface p-5 shadow-card transition-colors",
        ready ? "border-ok/40" : "border-line",
      )}
    >
      <div className="flex items-start gap-4">
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-2">
            <h3 className="text-[15px] font-semibold">{model.name}</h3>
            <Badge>{model.recommendedFor}</Badge>
            {recommended && <Badge tone="accent">Recommended for this computer</Badge>}
            {isDefault && ready && (
              <Badge tone="accent">
                <Star className="size-3" /> Default
              </Badge>
            )}
          </div>
          <p className="mt-1 text-[13px] leading-relaxed text-muted">{model.description}</p>
          {(ranked || language) && (
            <div className="mt-2 space-y-1">
              {language && <AccuracyLine score={ranked?.score ?? null} language={language} />}
              <EstimateLine estimate={ranked?.estimate ?? null} />
            </div>
          )}
          {/* Size, then specs and manual install folded away, for the few who need them. */}
          <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-faint">
            <span>
              {formatBytes(model.downloadBytes)} download
              {model.diskBytes !== model.downloadBytes && <> · {formatBytes(model.diskBytes)} on disk</>}
            </span>
            <Disclosure open={detailsOpen} onToggle={() => setDetailsOpen((o) => !o)}>
              {ready ? "Details" : "Details and manual install"}
            </Disclosure>
          </div>
        </div>
        <div className="flex shrink-0 items-center gap-2">
          {ready && (
            <>
              <span className="flex items-center gap-1 text-[12.5px] font-medium text-ok">
                <CheckCircle2 className="size-4" /> Installed
              </span>
              {!isDefault && onMakeDefault && (
                <Button size="sm" icon={<Star className="size-3.5" />} onClick={onMakeDefault}>
                  Use by default
                </Button>
              )}
              <Button size="sm" variant="danger-ghost" icon={<Trash2 className="size-3.5" />} onClick={() => setConfirmDelete(true)}>
                Delete
              </Button>
            </>
          )}
          {installing && (
            <Button size="sm" icon={<X className="size-3.5" />} onClick={() => void cancel(model.id)}>
              Cancel
            </Button>
          )}
          {!ready && !installing && (
            // one filled Install on the page: the recommended model's (or a card shown on its own)
            <Button variant={recommended || !ranked ? "primary" : "secondary"} icon={<Download className="size-3.5" />} onClick={() => void install(model.id)}>
              {model.status === "error" ? "Retry install" : "Install"}
            </Button>
          )}
        </div>
      </div>

      {installing && (
        <div className="mt-4">
          <ModelProgressView progress={progress} />
        </div>
      )}

      {model.status === "error" && model.error && !installing && (
        <div className="mt-4 flex items-start gap-2 rounded-lg bg-danger-soft px-3 py-2 text-[12.5px] text-danger">
          <AlertCircle className="mt-0.5 size-3.5 shrink-0" />
          <span className="break-words">{model.error}</span>
        </div>
      )}

      {ready && model.installDir && (
        <div className="mt-3 truncate font-mono text-[11.5px] text-faint" title={model.installDir}>
          {model.installDir}
        </div>
      )}

      <div>
          {detailsOpen && (
            <div className="mt-3 space-y-2 border-t border-line pt-3">
              <dl className="flex flex-wrap gap-x-5 gap-y-1 text-[12px] text-faint">
                <div>
                  <dt className="inline">Engine: </dt>
                  <dd className="inline text-muted">
                    {model.engine === "whisper" ? "whisper.cpp (GPU or CPU)" : model.engine === "speakers" ? "sherpa-onnx speaker embeddings" : model.engine === "tinyAsr" ? "TinyASR (CPU)" : "ONNX (CPU)"}
                  </dd>
                </div>
                {model.params && (
                  <div>
                    <dt className="inline">Size: </dt>
                    <dd className="inline text-muted">{model.params} parameters</dd>
                  </div>
                )}
                <div>
                  <dt className="inline">License: </dt>
                  <dd className="inline text-muted">{model.license}</dd>
                </div>
                {model.homepage && (
                  <button
                    type="button"
                    onClick={() => openExternal(model.homepage).catch((e) => toast.error("Couldn't open the link", e))}
                    className="inline-flex items-center gap-1 text-accent hover:underline"
                  >
                    Model page <ExternalLink className="size-3" />
                  </button>
                )}
              </dl>
              {model.licenseNote && <p className="text-[11.5px] leading-relaxed text-faint">{model.licenseNote}</p>}
            </div>
          )}
        {!ready && detailsOpen && (
          <div className="mt-4">
            <div className="eyebrow mb-1.5">Manual install — I downloaded the files myself</div>
            <ManualInstall model={model} />
          </div>
        )}
      </div>

      <ConfirmDialog
        open={confirmDelete}
        title={`Delete ${model.name}?`}
        message={`This frees ${formatBytes(model.diskBytes)}. Existing transcripts are kept; ${model.id in RETIRED_MODELS ? "a newer model has replaced this one, so you can't reinstall it" : "you can reinstall the model any time"}.`}
        confirmLabel="Delete model"
        danger
        onCancel={() => setConfirmDelete(false)}
        onConfirm={() => {
          setConfirmDelete(false);
          void remove(model.id);
        }}
      />
    </article>
  );
}
