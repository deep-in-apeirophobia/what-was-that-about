import { useCallback, useEffect, useRef, useState } from "react";
import clsx from "clsx";
import {
  AlertCircle,

  Pause,
  Play,
  RotateCcw,
  RotateCw,
  SkipBack,
  SkipForward,
  Video,
  VideoOff,
  Volume1,
  Volume2,
  VolumeX,
} from "lucide-react";
import { api } from "../../lib/api";
import { errorMessage } from "../../lib/errors";
import { formatTime } from "../../lib/format";
import { ASSET_NEEDS_BLOB, isVideoFile, mediaUrl, playableUrl } from "../../lib/platform";
import { nextSegmentTime, previousSegmentTime } from "../../lib/segments";
import type { Chapter, Note, Recording, Segment, Speaker, SpeakerTurn, Waveform as WaveformData } from "../../lib/types";
import { RATES, usePlayer } from "../../store/player";
import { IconButton } from "../ui/Button";
import { Menu } from "../ui/Menu";
import { Spinner } from "../ui/misc";
import { VideoWindow, useVideoWindow } from "./VideoWindow";
import { Waveform } from "./Waveform";

/** How often the playback time is refreshed while playing, in ms. */
const TICK_MS = 50;

type Source = { url: string | null; kind: "original" | "fallback"; error: string | null; preparing: boolean };

/** Owns the single media element (<audio>, or <video> for a video) and keeps the player store
 *  in sync with it. */
export function useMediaElement(recording: Recording, video: boolean) {
  const ref = useRef<HTMLMediaElement | null>(null);
  const [el, setEl] = useState<HTMLMediaElement | null>(null);
  const [source, setSource] = useState<Source>(() => ({
    url: ASSET_NEEDS_BLOB ? null : mediaUrl(recording.audioPath),
    kind: "original",
    error: null,
    preparing: ASSET_NEEDS_BLOB,
  }));
  const resumeAt = useRef<number | null>(null);
  const sourceRef = useRef(source);
  sourceRef.current = source;
  // Also visible at once to `tryFallback`, which may run before the next render.
  const update = useCallback((next: Source) => {
    sourceRef.current = next;
    setSource(next);
  }, []);

  const tryFallback = useCallback(async () => {
    if (sourceRef.current.kind === "fallback" || sourceRef.current.preparing) {
      const { current } = sourceRef;
      update({ ...current, preparing: false, error: current.error ?? "This audio format can't be played in the app." });
      return;
    }
    resumeAt.current = usePlayer.getState().time;
    update({ ...sourceRef.current, preparing: true });
    try {
      const path = await api.preparePlaybackWav(recording.id);
      const url = await playableUrl(path);
      update({ url, kind: "fallback", error: null, preparing: false });
    } catch (e) {
      update({ url: null, kind: "fallback", error: errorMessage(e), preparing: false });
    }
  }, [recording.id, update]);

  // New file (e.g. after in-browser decoding) → start over with the original source.
  useEffect(() => {
    let cancelled = false;
    if (!ASSET_NEEDS_BLOB) {
      const url = mediaUrl(recording.audioPath);
      update({ url, kind: "original", error: null, preparing: false });
      if (!url) void tryFallback();
      return;
    }
    update({ url: null, kind: "original", error: null, preparing: true });
    playableUrl(recording.audioPath).then(
      (url) => {
        if (!cancelled) update({ url, kind: "original", error: null, preparing: false });
        else if (url.startsWith("blob:")) URL.revokeObjectURL(url);
      },
      () => {
        if (!cancelled) {
          update({ ...sourceRef.current, preparing: false });
          void tryFallback();
        }
      },
    );
    return () => {
      cancelled = true;
    };
  }, [recording.audioPath, tryFallback, update]);

  // Release blob URLs when the source changes or the player unmounts.
  useEffect(() => {
    const url = source.url;
    return () => {
      if (url?.startsWith("blob:")) URL.revokeObjectURL(url);
    };
  }, [source.url]);

  useEffect(() => {
    const audio = ref.current;
    if (!audio) return;
    setEl(audio);
    const store = usePlayer.getState();
    store.attach(audio);
    store.reset();
    const sync = () => usePlayer.setState({ time: audio.currentTime });
    const onMeta = () => {
      if (Number.isFinite(audio.duration)) usePlayer.setState({ duration: audio.duration });
      if (resumeAt.current != null) {
        audio.currentTime = resumeAt.current;
        resumeAt.current = null;
      }
    };
    const onPlay = () => usePlayer.setState({ playing: true });
    const onPause = () => usePlayer.setState({ playing: false, time: audio.currentTime });
    const onRate = () => usePlayer.setState({ rate: audio.playbackRate });
    const onVolume = () => usePlayer.setState({ volume: audio.volume, muted: audio.muted });
    const onError = () => {
      if (!audio.getAttribute("src")) return;
      void tryFallback();
    };
    audio.addEventListener("timeupdate", sync);
    audio.addEventListener("seeked", sync);
    audio.addEventListener("loadedmetadata", onMeta);
    audio.addEventListener("durationchange", onMeta);
    audio.addEventListener("play", onPlay);
    audio.addEventListener("pause", onPause);
    audio.addEventListener("ended", onPause);
    audio.addEventListener("ratechange", onRate);
    audio.addEventListener("volumechange", onVolume);
    audio.addEventListener("error", onError);
    return () => {
      audio.pause();
      audio.removeEventListener("timeupdate", sync);
      audio.removeEventListener("seeked", sync);
      audio.removeEventListener("loadedmetadata", onMeta);
      audio.removeEventListener("durationchange", onMeta);
      audio.removeEventListener("play", onPlay);
      audio.removeEventListener("pause", onPause);
      audio.removeEventListener("ended", onPause);
      audio.removeEventListener("ratechange", onRate);
      audio.removeEventListener("volumechange", onVolume);
      audio.removeEventListener("error", onError);
      if (usePlayer.getState().el === audio) usePlayer.getState().attach(null);
      usePlayer.getState().reset();
      // Gone from the page: release its decoder now. A detached element keeps its media
      // pipeline (and, for a video, GPU decoder memory) until it is garbage-collected.
      if (!audio.isConnected) {
        audio.removeAttribute("src");
        audio.load();
      }
    };
    // a new element when the recording switches between audio and video (a relinked file)
  }, [tryFallback, video]);

  // Finer time updates while playing (timeupdate only fires ~4×/s; the spoken-word highlight
  // needs more). A timer, not requestAnimationFrame: a frame callback makes the webview render
  // every frame of the display for as long as it plays, even when nothing on screen moved.
  // Components select what they show from the time (the sentence, the word, the second), so a
  // tick only repaints when one of those changes.
  const playing = usePlayer((s) => s.playing);
  useEffect(() => {
    const audio = ref.current;
    if (!playing || !audio) return;
    const id = window.setInterval(() => usePlayer.setState({ time: audio.currentTime }), TICK_MS);
    return () => window.clearInterval(id);
  }, [playing, video]);

  return { ref, el, source };
}

function TimeDisplay({ total }: { total: number }) {
  const current = usePlayer((s) => formatTime(s.time, total >= 3600));
  return (
    <span className="text-[12px] text-muted tabular-nums">
      <span className="text-fg">{current}</span>
      <span className="mx-1 text-faint">/</span>
      {formatTime(total)}
    </span>
  );
}

function VolumeControl() {
  const volume = usePlayer((s) => s.volume);
  const muted = usePlayer((s) => s.muted);
  const setVolume = usePlayer((s) => s.setVolume);
  const toggleMute = usePlayer((s) => s.toggleMute);
  const Icon = muted || volume === 0 ? VolumeX : volume < 0.5 ? Volume1 : Volume2;
  return (
    <div className="group flex items-center gap-1">
      <IconButton label={muted ? "Unmute" : "Mute"} onClick={toggleMute}>
        <Icon className="size-4" />
      </IconButton>
      <input
        type="range"
        min={0}
        max={1}
        step={0.05}
        value={muted ? 0 : volume}
        onChange={(e) => setVolume(Number(e.target.value))}
        aria-label="Volume"
        className="h-1 w-20 cursor-pointer accent-[var(--accent)]"
      />
    </div>
  );
}

export function PlayerBar({
  recording,
  segments,
  waveform,
  waveformError,
  chapters,
  notes,
  speakers,
  turns,
}: {
  recording: Recording;
  segments: readonly Segment[];
  waveform: WaveformData | null;
  waveformError: string | null;
  chapters: readonly Chapter[];
  notes: readonly Note[];
  speakers: Speaker[];
  turns: readonly SpeakerTurn[];
}) {
  // a video file plays in the floating window; its fallback (a WAV) has sound only
  const video = isVideoFile(recording.sourcePath);
  const { ref, el, source } = useMediaElement(recording, video);
  const videoHidden = useVideoWindow((s) => s.hidden);
  const playing = usePlayer((s) => s.playing);
  const duration = usePlayer((s) => s.duration);
  const rate = usePlayer((s) => s.rate);
  const { toggle, skip, seek, setRate } = usePlayer.getState();
  const total = duration || recording.durationSec || waveform?.durationSec || 0;

  const prevSentence = () => seek(previousSegmentTime(segments, usePlayer.getState().time));
  const nextSentence = () => {
    const t = nextSegmentTime(segments, usePlayer.getState().time);
    if (t != null) seek(t);
  };

  return (
    <div className="shrink-0 border-t border-line bg-surface px-5 pt-2.5 pb-3">
      {video ? (
        <VideoWindow ref={ref as React.RefObject<HTMLVideoElement>} src={source.url ?? undefined} title={recording.title} />
      ) : (
        <audio ref={ref as React.RefObject<HTMLAudioElement>} src={source.url ?? undefined} preload="metadata" />
      )}
      <div className="relative min-h-[44px]">
        {waveform && el ? (
          <Waveform media={el} data={waveform} chapters={chapters} notes={notes} speakers={speakers} turns={turns} />
        ) : (
          <div className="flex h-[44px] items-center justify-center text-[12px] text-faint">
            {waveformError ? "Waveform unavailable" : recording.status === "needsDecode" ? "Waveform appears after decoding" : <Spinner className="size-3.5" />}
          </div>
        )}
      </div>

      <div className="mt-2 flex items-center gap-3">
        <div className="flex flex-1 items-center gap-2 min-w-0">
          <TimeDisplay total={total} />
          {recording.status === "needsDecode" && !source.url ? (
            <span className="truncate text-[12px] text-faint">Playback starts working once the file is decoded.</span>
          ) : (
            (source.error || source.preparing) && (
              <span
                className={clsx("flex min-w-0 items-center gap-1 text-[12px]", source.error ? "text-danger" : "text-muted")}
                role={source.error ? "alert" : "status"}
                title={source.error ?? undefined}
              >
                {source.error ? <AlertCircle className="size-3.5 shrink-0" /> : <Spinner className="size-3.5" />}
                <span className="truncate">{source.error ? `Can't play audio: ${source.error}` : "Preparing a playable copy…"}</span>
              </span>
            )
          )}
        </div>

        <div className="flex items-center gap-1">
          <IconButton label="Previous sentence (Shift+←)" onClick={prevSentence} disabled={!segments.length}>
            <SkipBack className="size-4" />
          </IconButton>
          <IconButton label="Back 5 seconds (←)" onClick={() => skip(-5)}>
            <RotateCcw className="size-4" />
          </IconButton>
          <IconButton label={playing ? "Pause (Space)" : "Play (Space)"} onClick={toggle} variant="primary" size="lg" disabled={!source.url} data-player-keys>
            {playing ? <Pause className="size-4.5" fill="currentColor" /> : <Play className="size-4.5 translate-x-px" fill="currentColor" />}
          </IconButton>
          <IconButton label="Forward 5 seconds (→)" onClick={() => skip(5)}>
            <RotateCw className="size-4" />
          </IconButton>
          <IconButton label="Next sentence (Shift+→)" onClick={nextSentence} disabled={!segments.length}>
            <SkipForward className="size-4" />
          </IconButton>
        </div>

        <div className="flex flex-1 items-center justify-end gap-2">
          {video && (
            <IconButton
              label={videoHidden ? "Show video" : "Hide video"}
              aria-pressed={!videoHidden}
              onClick={() => useVideoWindow.getState().setHidden(!videoHidden)}
            >
              {videoHidden ? <VideoOff className="size-4" /> : <Video className="size-4" />}
            </IconButton>
          )}
          <Menu
            side="top"
            align="end"
            items={RATES.map((r) => ({ key: String(r), label: `${r}×`, checked: r === rate, onSelect: () => setRate(r) }))}
            trigger={(p) => (
              <button
                {...p}
                type="button"
                aria-label={`Playback speed ${rate}×`}
                title="Playback speed"
                className="h-7 min-w-11 rounded-md px-2 text-[12px] font-semibold text-muted tabular-nums hover:bg-hover hover:text-fg"
              >
                {rate}×
              </button>
            )}
          />
          <VolumeControl />
        </div>
      </div>
    </div>
  );
}
