import { useEffect, useLayoutEffect, useRef, useState } from "react";
import clsx from "clsx";
import {
  ArrowLeft,
  ArrowRight,
  AudioLines,
  Check,
  ChevronDown,
  CircleAlert,
  Film,
  Globe,
  LogOut,
  MonitorPlay,
  RotateCw,
  Radio,
} from "lucide-react";
import { Button, IconButton } from "../components/ui/Button";
import { inputClass, Spinner } from "../components/ui/misc";
import { errorMessage } from "../lib/errors";
import { browserApi, kindLabel, onBrowserState, type BrowserState, type FoundItem } from "./api";

const EMPTY: BrowserState = { url: "", title: "", loading: false, items: [] };

/** The sign-in window's toolbar: address bar, and the recordings found on the page below it.
 *  It sits above the site in the same window and tells the app how tall it is. */
export function BrowserBar() {
  const [state, setState] = useState<BrowserState>(EMPTY);
  const [address, setAddress] = useState("");
  const [editing, setEditing] = useState(false);
  const [open, setOpen] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    let off: (() => void) | undefined;
    void onBrowserState(setState).then((u) => (off = u));
    void browserApi.state().then(setState, () => undefined);
    void browserApi.settings().then(
      (s) => {
        const mq = window.matchMedia("(prefers-color-scheme: dark)");
        const dark = s.theme === "dark" || (s.theme === "system" && mq.matches);
        document.documentElement.classList.toggle("dark", dark);
      },
      () => undefined,
    );
    return () => off?.();
  }, []);

  // The address bar follows the page unless the user is typing in it.
  useEffect(() => {
    if (!editing) setAddress(state.url);
  }, [state.url, editing]);

  // Tell the app how much room the toolbar needs.
  useLayoutEffect(() => {
    const el = rootRef.current;
    if (!el) return;
    const report = () => void browserApi.setBar(Math.ceil(el.getBoundingClientRect().height)).catch(() => undefined);
    report();
    const ro = new ResizeObserver(report);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  const go = async () => {
    setError(null);
    try {
      await browserApi.navigate(address);
      setEditing(false);
      (document.activeElement as HTMLElement | null)?.blur();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const clear = async () => {
    setConfirmClear(false);
    setError(null);
    try {
      await browserApi.clear();
    } catch (e) {
      setError(errorMessage(e));
    }
  };

  const items = state.items;
  const importable = items.filter((i) => i.importable).length;

  return (
    <div ref={rootRef} className="border-b border-line bg-canvas">
      <div className="flex h-12 items-center gap-1 px-2">
        <IconButton label="Back" size="md" onClick={() => void browserApi.go("back")}>
          <ArrowLeft className="size-4" />
        </IconButton>
        <IconButton label="Forward" size="md" onClick={() => void browserApi.go("forward")}>
          <ArrowRight className="size-4" />
        </IconButton>
        <IconButton label="Reload" size="md" onClick={() => void browserApi.go("reload")}>
          {state.loading ? <Spinner /> : <RotateCw className="size-4" />}
        </IconButton>
        <form
          className="relative mx-1 min-w-0 flex-1"
          onSubmit={(e) => {
            e.preventDefault();
            void go();
          }}
        >
          <Globe className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-faint" aria-hidden />
          <input
            value={address}
            onChange={(e) => setAddress(e.target.value)}
            onFocus={(e) => {
              setEditing(true);
              e.currentTarget.select();
            }}
            onBlur={() => setEditing(false)}
            onKeyDown={(e) => {
              if (e.key === "Escape") {
                setAddress(state.url);
                e.currentTarget.blur();
              }
            }}
            placeholder="Type your university's address, such as moodle.example.edu"
            aria-label="Address"
            dir="ltr"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            className={clsx(inputClass, "pl-8")}
          />
        </form>
        {confirmClear ? (
          <div className="flex items-center gap-1">
            <span className="px-1 text-[12.5px] text-muted">Sign out of every site?</span>
            <Button size="sm" variant="danger" onClick={() => void clear()}>
              Clear
            </Button>
            <Button size="sm" variant="ghost" onClick={() => setConfirmClear(false)}>
              Cancel
            </Button>
          </div>
        ) : (
          <Button size="md" variant="ghost" icon={<LogOut className="size-3.5" />} onClick={() => setConfirmClear(true)}>
            Clear sign-ins
          </Button>
        )}
      </div>

      <div className="flex min-h-9 items-center gap-2 px-3 pb-2 text-[12.5px]">
        {error ? (
          <span className="flex items-center gap-1.5 text-danger">
            <CircleAlert className="size-3.5" aria-hidden />
            {error}
          </span>
        ) : items.length === 0 ? (
          <span className="text-muted">
            {state.url
              ? state.loading
                ? "Looking for recordings…"
                : "No recordings on this page yet. Open the page that plays or links to the lecture."
              : "Sign in, then open the page that plays or links to the lecture. Recordings found there appear here."}
          </span>
        ) : (
          <button
            type="button"
            onClick={() => setOpen((o) => !o)}
            aria-expanded={open}
            className="flex items-center gap-1.5 rounded-md px-1 py-0.5 font-semibold text-fg hover:bg-hover"
          >
            <ChevronDown className={clsx("size-3.5 transition-transform", !open && "-rotate-90")} aria-hidden />
            {items.length === 1 ? "1 item on this page" : `${items.length} items on this page`}
            {importable !== items.length && <span className="font-normal text-muted">· {importable} can be imported</span>}
          </button>
        )}
      </div>

      {open && items.length > 0 && (
        <ul className="max-h-[208px] overflow-y-auto px-2 pb-2" aria-label="Recordings found on this page">
          {items.map((item) => (
            <FoundRow key={item.key} item={item} />
          ))}
        </ul>
      )}
    </div>
  );
}

function KindIcon({ item }: { item: FoundItem }) {
  const cls = "size-4 shrink-0";
  if (item.kind === "media") return item.ext && /^(mp3|m4a|aac|wav|flac|ogg|oga|opus|f4a|wma)$/.test(item.ext) ? <AudioLines className={cls} /> : <Film className={cls} />;
  if (item.kind === "stream") return <Radio className={cls} />;
  return <MonitorPlay className={cls} />;
}

function FoundRow({ item }: { item: FoundItem }) {
  const [busy, setBusy] = useState(false);
  const st = item.import;
  const run = async () => {
    setBusy(true);
    try {
      await browserApi.importItem(item.key);
    } catch {
      // the row shows the error from the app's state
    } finally {
      setBusy(false);
    }
  };
  return (
    <li className="flex h-[52px] items-center gap-3 rounded-lg px-2 hover:bg-hover">
      <span className={clsx("grid size-8 shrink-0 place-items-center rounded-lg", item.importable ? "bg-accent-soft text-accent" : "bg-sunken text-faint")}>
        <KindIcon item={item} />
      </span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-[13px] font-medium text-fg" dir="auto" title={item.name}>
          {item.name}
        </span>
        <span className="block truncate text-[12px] text-muted" title={item.url}>
          {kindLabel(item)} · {item.host}
        </span>
      </span>
      {!item.importable ? null : st?.state === "started" ? (
        <span className="flex items-center gap-1 text-[12.5px] font-medium text-ok">
          <Check className="size-3.5" aria-hidden />
          Added to your library
        </span>
      ) : (
        <span className="flex max-w-[45%] items-center gap-2">
          {st?.state === "failed" && (
            <span className="truncate text-[12px] text-danger" title={st.message}>
              {st.message}
            </span>
          )}
          <Button size="sm" variant="primary" loading={busy || st?.state === "starting"} onClick={() => void run()}>
            {st?.state === "failed" ? "Try again" : "Import"}
          </Button>
        </span>
      )}
    </li>
  );
}
