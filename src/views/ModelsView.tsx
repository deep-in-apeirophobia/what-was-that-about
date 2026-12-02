import { useEffect, useMemo, useState } from "react";
import clsx from "clsx";
import { ChevronDown, ChevronRight, Cpu, Folder, Gpu, HardDrive, MemoryStick, RefreshCw } from "lucide-react";
import { formatBytes } from "../lib/format";
import { languageName } from "../lib/languages";
import { rankModels, resolveDefaultModel } from "../lib/modelRanking";
import { useHardware } from "../store/hardware";
import { useModels } from "../store/models";
import { useApp } from "../store/app";
import { useSettings } from "../store/settings";
import { Button } from "../components/ui/Button";
import { Badge, Spinner } from "../components/ui/misc";
import { ModelCard } from "../components/ModelCard";
import { LanguageSelect } from "../components/LanguageSelect";

function SystemPanel() {
  const system = useSettings((s) => s.system);
  const loadSystem = useSettings((s) => s.loadSystem);
  const hardware = useHardware((s) => s.report?.hardware);
  if (!system) {
    return (
      <div className="flex justify-center py-6">
        <Spinner />
      </div>
    );
  }
  const osName = { windows: "Windows", linux: "Linux", macos: "macOS" }[system.os] ?? system.os;
  return (
    <section className="rounded-xl border border-line bg-surface p-5 shadow-card">
      <div className="mb-3 flex items-center justify-between">
        <h2 className="text-[14px] font-semibold">This computer</h2>
        <Button size="sm" variant="ghost" icon={<RefreshCw className="size-3" />} onClick={() => void loadSystem()}>
          Refresh
        </Button>
      </div>
      <dl className="grid gap-x-6 gap-y-3 text-[13px] sm:grid-cols-2">
        <div className="flex items-start gap-2.5">
          <HardDrive className="mt-0.5 size-4 text-faint" />
          <div>
            <dt className="text-[12px] text-faint">System</dt>
            <dd>
              {osName} · {system.arch}
            </dd>
          </div>
        </div>
        <div className="flex items-start gap-2.5">
          <Cpu className="mt-0.5 size-4 text-faint" />
          <div>
            <dt className="text-[12px] text-faint">CPU</dt>
            <dd>
              {hardware?.cpuName ? `${hardware.cpuName} · ` : ""}
              {system.cpuCores} threads
            </dd>
          </div>
        </div>
        <div className="flex items-start gap-2.5">
          <MemoryStick className="mt-0.5 size-4 text-faint" />
          <div>
            <dt className="text-[12px] text-faint">Memory</dt>
            <dd>{formatBytes(system.totalMemoryBytes)}</dd>
          </div>
        </div>
        <div className="flex items-start gap-2.5">
          <Gpu className="mt-0.5 size-4 text-faint" />
          <div className="min-w-0">
            <dt className="text-[12px] text-faint">GPU acceleration</dt>
            <dd className="flex flex-wrap items-center gap-1.5">
              <span className="capitalize">{system.gpuBackend === "none" ? "Not compiled in" : system.gpuBackend}</span>
              {system.gpuBackend !== "none" &&
                (system.gpuAvailable ? <Badge tone="ok">Available</Badge> : <Badge tone="warn">Unavailable</Badge>)}
            </dd>
            {system.gpuDevices.length > 0 ? (
              <ul className="mt-1 space-y-0.5 text-[12px] text-muted">
                {system.gpuDevices.map((d) => (
                  <li key={d.name}>
                    {d.name}
                    {d.memoryBytes ? ` · ${formatBytes(d.memoryBytes)}` : ""}
                    {d.description ? <span className="text-faint"> — {d.description}</span> : null}
                  </li>
                ))}
              </ul>
            ) : (
              system.gpuBackend !== "none" &&
              !system.gpuAvailable && (
                <p className="mt-1 text-[12px] text-muted">
                  No usable GPU was found (is the {system.gpuBackend === "vulkan" ? "Vulkan loader" : "GPU driver"} installed?). Transcription
                  will use the CPU.
                </p>
              )
            )}
          </div>
        </div>
        <div className="flex items-start gap-2.5 sm:col-span-2">
          <Folder className="mt-0.5 size-4 text-faint" />
          <div className="min-w-0">
            <dt className="text-[12px] text-faint">Data folder</dt>
            <dd className="truncate font-mono text-[12px]" title={system.dataDir}>
              {system.dataDir}
            </dd>
          </div>
        </div>
      </dl>
      <div className="mt-4 border-t border-line pt-3 text-[11.5px] text-faint">
        Version {system.appVersion} · Engines: whisper.cpp {system.engines.whisper ? "✓" : "✗"} · ONNX {system.engines.onnx ? "✓" : "✗"}
      </div>
    </section>
  );
}

export function ModelsView() {
  const navigate = useApp((s) => s.navigate);
  const models = useModels((s) => s.models);
  const speakerModels = useModels((s) => s.speakerModels);
  const loaded = useModels((s) => s.loaded);
  const refresh = useModels((s) => s.refresh);
  const settings = useSettings((s) => s.settings);
  const patch = useSettings((s) => s.patch);
  const report = useHardware((s) => s.report);
  const hardwareFailed = useHardware((s) => s.failed);
  const loadHardware = useHardware((s) => s.load);
  const [othersOpen, setOthersOpen] = useState(false);
  const language = settings?.transcriptionLanguage ?? "en";

  useEffect(() => {
    void refresh();
    void loadHardware();
  }, [refresh, loadHardware]);

  const ranked = useMemo(() => rankModels(models, language, report?.estimates ?? null), [models, language, report]);
  const others = models.filter((m) => !ranked.some((r) => r.model.id === m.id));
  const defaultModel = resolveDefaultModel(models, settings, report?.estimates ?? null);
  const realtimeCount = ranked.filter((r) => r.realtime).length;

  return (
    <div className="flex h-full flex-col">
      <header className="flex flex-wrap items-end gap-3 border-b border-line px-6 py-3.5">
        <div className="mr-auto">
          <nav aria-label="Breadcrumb" className="mb-0.5 flex items-center gap-1 text-[12px] text-faint">
            <button type="button" onClick={() => navigate({ name: "settings" })} className="hover:text-fg">
              Settings
            </button>
            <ChevronRight className="size-3" />
          </nav>
          <h1 className="text-[17px] font-semibold">Speech models</h1>
          <p className="text-[12.5px] text-muted">Models run on this computer, so recordings never leave it to be transcribed.</p>
        </div>
        <div className="flex items-center gap-2">
          <label htmlFor="models-language" className="text-[12.5px] text-muted">
            I transcribe in
          </label>
          <LanguageSelect id="models-language" />
        </div>
      </header>
      <div className="min-h-0 flex-1 overflow-y-auto">
        <div className="mx-auto max-w-4xl space-y-4 p-6">
          {!loaded ? (
            <div className="flex justify-center py-10">
              <Spinner />
            </div>
          ) : (
            <>
              <p className="text-[12.5px] leading-relaxed text-muted">
                {ranked.length} {ranked.length === 1 ? "model handles" : "models handle"} {languageName(language)}, ranked by accuracy
                {report ? " and by what runs well on this computer" : ""}.{" "}
                {report &&
                  (realtimeCount > 0
                    ? realtimeCount === ranked.length
                      ? `All of them can transcribe a recording in less time than it lasts here.`
                      : `${realtimeCount} of them can transcribe a recording in less time than it lasts here.`
                    : "None of them can keep up with real time on this computer, so transcriptions will take longer than the recordings.")}{" "}
                {!report && !hardwareFailed && <Spinner className="inline size-3" />}
                {!report && hardwareFailed && (
                  <span className="text-faint">
                    Couldn't analyze this computer, so there are no time estimates.{" "}
                    <button type="button" className="text-accent hover:underline" onClick={() => void loadHardware()}>
                      Try again
                    </button>
                  </span>
                )}
                {report && <span className="text-faint">Speeds are estimated until you transcribe with a model; then they're measured.</span>}
              </p>
              {ranked.map((r) => (
                <ModelCard
                  key={r.model.id}
                  model={r.model}
                  ranked={r}
                  language={language}
                  isDefault={defaultModel?.id === r.model.id}
                  onMakeDefault={() => void patch({ defaultModelId: r.model.id })}
                />
              ))}
              {others.length > 0 && (
                <section>
                  <button
                    type="button"
                    onClick={() => setOthersOpen((o) => !o)}
                    aria-expanded={othersOpen}
                    className="flex items-center gap-1.5 py-1 text-[13px] font-medium text-muted hover:text-fg"
                  >
                    <ChevronDown className={clsx("size-3.5 transition-transform", othersOpen && "rotate-180")} />
                    Models for other languages ({others.length}
                    {others.some((m) => m.status === "ready") ? `, ${others.filter((m) => m.status === "ready").length} installed` : ""})
                  </button>
                  {othersOpen && (
                    <div className="mt-3 space-y-4">
                      <p className="text-[12.5px] text-muted">
                        These don't handle {languageName(language)}. To transcribe with one, switch the language at the top of this page.
                      </p>
                      {others.map((m) => (
                        <ModelCard
                          key={m.id}
                          model={m}
                          ranked={{ model: m, score: null, estimate: report?.estimates.find((e) => e.modelId === m.id) ?? null, recommended: false, realtime: null }}
                          isDefault={defaultModel?.id === m.id}
                        />
                      ))}
                    </div>
                  )}
                </section>
              )}
            </>
          )}
          {loaded && speakerModels.length > 0 && (
            <>
              <div className="pt-4">
                <h2 className="text-[14px] font-semibold">Speaker detection</h2>
                <p className="text-[12.5px] text-muted">
                  Optional. Tells voices apart so transcripts show who speaks when, and recognizes people you name in other
                  recordings. Runs on the CPU after transcription.
                </p>
              </div>
              {speakerModels.map((m) => (
                <ModelCard key={m.id} model={m} />
              ))}
            </>
          )}
          <SystemPanel />
          {report && <p className="text-[11.5px] text-faint">Catalog speeds were measured on {report.reference} and scaled to this computer.</p>}
        </div>
      </div>
    </div>
  );
}
