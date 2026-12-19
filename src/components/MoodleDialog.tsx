import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import clsx from "clsx";
import {
  ChevronLeft,
  CircleAlert,
  CirclePlay,
  ExternalLink,
  FileHeadphone,
  FileVideoCamera,
  GraduationCap,
  Link2,
  Lock,
  LogIn,
  Plus,
  Presentation,
  RefreshCw,
  Search,
  Trash2,
  TriangleAlert,
  Video,
  X,
} from "lucide-react";
import { api } from "../lib/api";
import { errorMessage } from "../lib/errors";
import { formatBytes, formatDuration } from "../lib/format";
import { openExternal } from "../lib/platform";
import type { MoodleCourse, MoodleCourseRecordings, MoodleItem, MoodleSite, MoodleSiteCheck } from "../lib/types";
import { useApp } from "../store/app";
import { useLibrary } from "../store/library";
import { selectableIds, useMoodle, type MoodleStep } from "../store/moodle";
import { toast } from "../store/toasts";
import { Button, IconButton } from "./ui/Button";
import { ConfirmDialog, Dialog } from "./ui/Dialog";
import { Badge, EmptyState, Spinner, inputClass } from "./ui/misc";

/** Import a Moodle course's recordings: connect a site, pick a course, pick lectures. */
export function MoodleDialog() {
  const open = useMoodle((s) => s.open);
  const step = useMoodle((s) => s.step);
  const close = useMoodle((s) => s.close);
  return (
    <Dialog
      open={open}
      onClose={close}
      size="lg"
      bare
      labelledBy="moodle-title"
      // lists keep one height while they load; forms take what they need
      className={step.name === "courses" || step.name === "recordings" ? "h-[min(680px,calc(100vh-48px))]" : undefined}
    >
      {open && <Step key={stepKey(step)} step={step} />}
    </Dialog>
  );
}

function stepKey(s: MoodleStep): string {
  return s.name === "recordings" ? `r-${s.siteId}-${s.courseId}` : s.name === "courses" ? `c-${s.siteId}` : s.name;
}

function Step({ step }: { step: MoodleStep }) {
  switch (step.name) {
    case "sites":
      return <SitesStep />;
    case "add":
      return <AddSiteStep address={step.address} username={step.username} />;
    case "courses":
      return <CoursesStep siteId={step.siteId} />;
    case "recordings":
      return <RecordingsStep siteId={step.siteId} courseId={step.courseId} courseName={step.courseName} />;
  }
}

// ------------------------------------------------------------------ layout

function Frame({
  title,
  subtitle,
  onBack,
  children,
  footer,
}: {
  title: ReactNode;
  subtitle?: ReactNode;
  onBack?: () => void;
  children: ReactNode;
  footer?: ReactNode;
}) {
  const close = useMoodle((s) => s.close);
  return (
    <div className="flex h-full min-h-0 flex-col">
      <div className="flex items-start gap-2 px-5 pt-4 pb-3">
        {onBack && (
          <IconButton label="Back" onClick={onBack} className="-ml-2 mt-[-3px]">
            <ChevronLeft className="size-4" />
          </IconButton>
        )}
        <div className="min-w-0 flex-1">
          <h2 id="moodle-title" className="truncate text-[15px] font-semibold">
            {title}
          </h2>
          {subtitle && <div className="mt-0.5 text-[13px] text-muted">{subtitle}</div>}
        </div>
        <IconButton label="Close" onClick={close} className="-mr-1.5 -mt-0.5">
          <X className="size-4" />
        </IconButton>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto px-5 pb-4">{children}</div>
      {footer && <div className="flex items-center justify-end gap-2 border-t border-line bg-sunken/50 px-5 py-3">{footer}</div>}
    </div>
  );
}

function Notice({ tone = "warn", children }: { tone?: "warn" | "danger"; children: ReactNode }) {
  return (
    <div
      role="status"
      className={clsx(
        "flex gap-2.5 rounded-lg border px-3 py-2.5 text-[12.5px] leading-relaxed",
        tone === "warn" ? "border-warn/30 bg-warn-soft" : "border-danger/30 bg-danger-soft",
      )}
    >
      {tone === "warn" ? <TriangleAlert className="mt-0.5 size-3.5 shrink-0 text-warn" /> : <CircleAlert className="mt-0.5 size-3.5 shrink-0 text-danger" />}
      <div className="min-w-0">{children}</div>
    </div>
  );
}

function Loading({ label }: { label: string }) {
  return (
    <div className="flex h-full min-h-40 items-center justify-center gap-2 text-[13px] text-muted">
      <Spinner />
      {label}
    </div>
  );
}

const hostOf = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};

// ------------------------------------------------------------------ sites

function SitesStep() {
  const sites = useMoodle((s) => s.sites);
  const go = useMoodle((s) => s.go);
  const [removing, setRemoving] = useState<MoodleSite | null>(null);
  const [busy, setBusy] = useState(false);

  const remove = async () => {
    if (!removing) return;
    setBusy(true);
    try {
      await useMoodle.getState().removeSite(removing.id);
      if (useMoodle.getState().sites.length === 0) go({ name: "add" });
    } catch (e) {
      toast.error("Couldn't remove the site", e);
    }
    setBusy(false);
    setRemoving(null);
  };

  return (
    <Frame
      title="Import from Moodle"
      subtitle="Pick a site to see your courses."
      footer={
        <Button icon={<Plus className="size-3.5" />} onClick={() => go({ name: "add" })}>
          Add a site
        </Button>
      }
    >
      <ul className="space-y-2">
        {sites.map((s) => (
          <li key={s.id} className="group flex items-center gap-3 rounded-xl border border-line bg-surface px-3.5 py-3 hover:border-line-strong">
            <button
              type="button"
              className="flex min-w-0 flex-1 items-center gap-3 text-left"
              onClick={() =>
                go(s.needsSignIn ? { name: "add", address: s.url, username: s.username } : { name: "courses", siteId: s.id })
              }
            >
              <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
                <GraduationCap className="size-[18px]" />
              </span>
              <span className="min-w-0 flex-1">
                <span className="block truncate text-[13.5px] font-medium">
                <bdi>{s.siteName}</bdi>
              </span>
                <span className="block truncate text-[12px] text-muted">
                  <span dir="ltr">{hostOf(s.url)}</span> · {s.username}
                </span>
              </span>
              {s.needsSignIn && (
                <Badge tone="warn">
                  <LogIn className="size-3" />
                  Sign in again
                </Badge>
              )}
            </button>
            <IconButton label={`Remove ${s.siteName}`} size="sm" variant="danger-ghost" onClick={() => setRemoving(s)} className="opacity-60 group-hover:opacity-100">
              <Trash2 className="size-3.5" />
            </IconButton>
          </li>
        ))}
      </ul>
      <ConfirmDialog
        open={removing != null}
        title="Remove this Moodle site?"
        message={
          <>
            The app forgets its sign-in for <bdi>{removing?.siteName}</bdi>. Recordings you imported from it stay in your
            library.
          </>
        }
        confirmLabel="Remove"
        danger
        busy={busy}
        onConfirm={() => void remove()}
        onCancel={() => setRemoving(null)}
      />
    </Frame>
  );
}

// ------------------------------------------------------------------ add a site

function AddSiteStep({ address: initialAddress, username: initialUser }: { address?: string; username?: string }) {
  const go = useMoodle((s) => s.go);
  const hasSites = useMoodle((s) => s.sites.length > 0);
  const [address, setAddress] = useState(initialAddress ?? "");
  const [check, setCheck] = useState<MoodleSiteCheck | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const [username, setUsername] = useState(initialUser ?? "");
  const [password, setPassword] = useState("");
  const [signingIn, setSigningIn] = useState(false);
  const [signInError, setSignInError] = useState<string | null>(null);
  const passwordRef = useRef<HTMLInputElement>(null);

  const runCheck = async (value = address) => {
    if (!value.trim() || checking) return;
    setChecking(true);
    setCheckError(null);
    setCheck(null);
    try {
      const c = await api.moodleCheckSite(value);
      setCheck(c);
      if (!c.problem) requestAnimationFrame(() => (initialUser ? passwordRef.current?.focus() : document.getElementById("moodle-username")?.focus()));
    } catch (e) {
      setCheckError(errorMessage(e));
    }
    setChecking(false);
  };

  // "sign in again" arrives with the address filled in
  useEffect(() => {
    if (initialAddress) void runCheck(initialAddress);
  }, []);

  const signIn = async () => {
    if (!check || check.problem || !username.trim() || !password || signingIn) return;
    setSigningIn(true);
    setSignInError(null);
    try {
      const site = await api.moodleAddSite(check.url, username, password);
      setPassword("");
      useMoodle.getState().siteAdded(site);
      toast.success("Connected to Moodle", site.siteName);
      // a pasted course address goes straight to that course
      go(check.courseId ? { name: "recordings", siteId: site.id, courseId: check.courseId, courseName: "" } : { name: "courses", siteId: site.id });
    } catch (e) {
      setSignInError(errorMessage(e));
      setSigningIn(false);
    }
  };

  const ready = check && !check.problem;

  return (
    <Frame
      title={initialAddress ? "Sign in again" : "Add a Moodle site"}
      subtitle="Sign in the way the Moodle app does. The app keeps the sign-in Moodle gives it, never your password."
      onBack={hasSites ? () => go({ name: "sites" }) : undefined}
      footer={
        ready ? (
          <Button variant="primary" icon={<LogIn className="size-3.5" />} loading={signingIn} disabled={!username.trim() || !password} onClick={() => void signIn()}>
            Sign in
          </Button>
        ) : (
          <Button variant="primary" loading={checking} disabled={!address.trim() || !!check?.problem} onClick={() => void runCheck()}>
            Continue
          </Button>
        )
      }
    >
      <form
        className="space-y-4"
        onSubmit={(e) => {
          e.preventDefault();
          if (ready) void signIn();
          else void runCheck();
        }}
      >
        <label className="block">
          <span className="mb-1.5 block text-[12.5px] font-medium">Site address</span>
          <input
            value={address}
            onChange={(e) => {
              setAddress(e.target.value);
              if (check || checkError) {
                setCheck(null);
                setCheckError(null);
              }
            }}
            placeholder="moodle.example.edu"
            dir="ltr"
            spellCheck={false}
            autoCapitalize="off"
            autoCorrect="off"
            inputMode="url"
            className={inputClass}
          />
          <span className="mt-1.5 block text-[12px] text-muted">The address you open Moodle at. Any page of the site works, such as a course page.</span>
        </label>

        {checkError && <Notice tone="danger">{checkError}</Notice>}

        {check && (
          <div className="flex items-center gap-3 rounded-xl border border-line bg-surface px-3.5 py-3">
            <span className="flex size-9 shrink-0 items-center justify-center rounded-lg bg-accent-soft text-accent">
              <GraduationCap className="size-[18px]" />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-[13.5px] font-medium">
                <bdi>{check.siteName || hostOf(check.url)}</bdi>
              </span>
              <span className="flex items-center gap-1 truncate text-[12px] text-muted">
                {check.https && <Lock className="size-3 shrink-0" aria-label="Encrypted (https)" />}
                <span dir="ltr">{check.url.replace(/^https?:\/\//, "")}</span>
              </span>
            </span>
          </div>
        )}
        {check?.problem && <Notice tone="danger">{check.problem}</Notice>}
        {check?.warning && !check.problem && <Notice>{check.warning}</Notice>}

        {ready && (
          <div className="space-y-3">
            <label className="block">
              <span className="mb-1.5 block text-[12.5px] font-medium">{check.loginViaEmail ? "Username or email" : "Username"}</span>
              <input
                id="moodle-username"
                value={username}
                onChange={(e) => setUsername(e.target.value)}
                autoComplete="username"
                dir="ltr"
                spellCheck={false}
                autoCapitalize="off"
                autoCorrect="off"
                className={inputClass}
              />
            </label>
            <label className="block">
              <span className="mb-1.5 block text-[12.5px] font-medium">Password</span>
              <input
                ref={passwordRef}
                type="password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
                dir="ltr"
                className={inputClass}
              />
            </label>
            {signInError && <Notice tone="danger">{signInError}</Notice>}
            {/* lets Enter submit; the footer button does the same */}
            <button type="submit" hidden />
          </div>
        )}
      </form>
    </Frame>
  );
}

// ------------------------------------------------------------------ courses

const relativeDays = (unix: number) => {
  const days = Math.floor((Date.now() / 1000 - unix) / 86_400);
  if (days <= 0) return "today";
  if (days === 1) return "yesterday";
  if (days < 30) return `${days} days ago`;
  return new Date(unix * 1000).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
};

function CoursesStep({ siteId }: { siteId: string }) {
  const site = useMoodle((s) => s.sites.find((x) => x.id === siteId));
  const sitesCount = useMoodle((s) => s.sites.length);
  const go = useMoodle((s) => s.go);
  const [courses, setCourses] = useState<MoodleCourse[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [filter, setFilter] = useState("");

  const load = async () => {
    setError(null);
    setCourses(null);
    try {
      setCourses(await api.moodleListCourses(siteId));
    } catch (e) {
      setError(errorMessage(e));
      void useMoodle.getState().loadSites();
    }
  };
  useEffect(() => {
    void load();
  }, [siteId]);

  const shown = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return (courses ?? []).filter((c) => !q || c.name.toLowerCase().includes(q) || c.shortName.toLowerCase().includes(q));
  }, [courses, filter]);
  const active = shown.filter((c) => !c.hidden);
  const hidden = shown.filter((c) => c.hidden);

  const row = (c: MoodleCourse) => (
    <li key={c.id}>
      <button
        type="button"
        onClick={() => go({ name: "recordings", siteId, courseId: c.id, courseName: c.name })}
        className={clsx(
          "flex w-full items-center gap-3 rounded-lg px-3 py-2.5 text-left transition-colors hover:bg-hover",
          c.hidden && "text-muted",
        )}
      >
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[13.5px] font-medium">
                <bdi>{c.name}</bdi>
              </span>
          <span className="block truncate text-[12px] text-muted">
            <bdi>{c.shortName}</bdi>
            {c.lastAccess ? ` · Opened ${relativeDays(c.lastAccess)}` : ""}
          </span>
        </span>
        <ChevronLeft className="size-4 shrink-0 rotate-180 text-faint" />
      </button>
    </li>
  );

  return (
    <Frame
      title={site ? <bdi>{site.siteName}</bdi> : "Courses"}
      subtitle={site ? `Signed in as ${site.fullName || site.username}` : undefined}
      onBack={sitesCount > 1 || error ? () => go({ name: "sites" }) : undefined}
      footer={
        sitesCount <= 1 && !error ? (
          <Button size="sm" variant="ghost" icon={<Plus className="size-3.5" />} onClick={() => go({ name: "sites" })}>
            Other sites
          </Button>
        ) : undefined
      }
    >
      {error ? (
        <div className="space-y-3">
          <Notice tone="danger">{error}</Notice>
          <div className="flex gap-2">
            {site?.needsSignIn ? (
              <Button variant="primary" icon={<LogIn className="size-3.5" />} onClick={() => go({ name: "add", address: site.url, username: site.username })}>
                Sign in again
              </Button>
            ) : (
              <Button icon={<RefreshCw className="size-3.5" />} onClick={() => void load()}>
                Try again
              </Button>
            )}
          </div>
        </div>
      ) : !courses ? (
        <Loading label="Loading your courses…" />
      ) : courses.length === 0 ? (
        <EmptyState icon={<GraduationCap />} title="No courses">
          This account isn't enrolled in any course on the site.
        </EmptyState>
      ) : (
        <>
          {courses.length > 6 && (
            <div className="relative mb-2">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-faint" />
              <input value={filter} onChange={(e) => setFilter(e.target.value)} placeholder="Filter courses" dir="auto" className={clsx(inputClass, "pl-8")} />
            </div>
          )}
          <ul className="-mx-2 space-y-px">{active.map(row)}</ul>
          {hidden.length > 0 && (
            <>
              <div className="eyebrow mt-4 mb-1 px-1">Hidden or past courses</div>
              <ul className="-mx-2 space-y-px">{hidden.map(row)}</ul>
            </>
          )}
          {shown.length === 0 && <div className="py-8 text-center text-[13px] text-muted">No course matches “{filter}”.</div>}
        </>
      )}
    </Frame>
  );
}

// ------------------------------------------------------------------ recordings

const KIND: Record<MoodleItem["kind"], { label: string; icon: ReactNode }> = {
  file: { label: "File", icon: <FileVideoCamera /> },
  mediaLink: { label: "Link to a media file", icon: <Link2 /> },
  youTube: { label: "YouTube", icon: <CirclePlay /> },
  aparat: { label: "Aparat", icon: <CirclePlay /> },
  bigBlueButton: { label: "BigBlueButton recording", icon: <Video /> },
  adobeConnect: { label: "Adobe Connect recording", icon: <Presentation /> },
};

function kindOf(item: MoodleItem): { label: string; icon: ReactNode } {
  if (item.kind === "file") {
    if (item.mimeType?.startsWith("audio/")) return { label: "Audio file", icon: <FileHeadphone /> };
    if (item.mimeType?.startsWith("video/")) return { label: "Video file", icon: <FileVideoCamera /> };
  }
  return KIND[item.kind];
}

const day = (unix: number) =>
  new Date(unix * 1000).toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric", year: "numeric" });

function RecordingsStep({ siteId, courseId, courseName }: { siteId: string; courseId: number; courseName: string }) {
  const site = useMoodle((s) => s.sites.find((x) => x.id === siteId));
  const go = useMoodle((s) => s.go);
  const recordings = useLibrary((s) => s.recordings);
  const [list, setList] = useState<MoodleCourseRecordings | null>(null);
  const [name, setName] = useState(courseName);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [errors, setErrors] = useState<Record<string, string>>({});
  const [importing, setImporting] = useState(false);

  const load = async () => {
    setError(null);
    setList(null);
    try {
      const l = await api.moodleListRecordings(siteId, courseId);
      setList(l);
      if (!name) {
        // arrived from a pasted course address: find the course's name
        const c = (await api.moodleListCourses(siteId).catch(() => [])).find((x) => x.id === courseId);
        if (c) setName(c.name);
      }
    } catch (e) {
      setError(errorMessage(e));
      void useMoodle.getState().loadSites();
    }
  };
  useEffect(() => {
    void load();
  }, [siteId, courseId]);

  const statusOf = useMemo(() => new Map(recordings.map((r) => [r.id, r.status])), [recordings]);
  const failed = (rid: string) => statusOf.get(rid) === "error";
  const selectable = useMemo(() => (list ? selectableIds(list, failed) : []), [list, statusOf]);
  const allOn = selectable.length > 0 && selectable.every((id) => selected.has(id));
  const total = list?.sections.reduce((n, s) => n + s.items.length, 0) ?? 0;
  const inLibrary = list?.sections.reduce((n, s) => n + s.items.filter((i) => i.recordingId && !failed(i.recordingId)).length, 0) ?? 0;

  const toggle = (ids: string[], on: boolean) =>
    setSelected((prev) => {
      const next = new Set(prev);
      for (const id of ids) {
        if (on) next.add(id);
        else next.delete(id);
      }
      return next;
    });

  const runImport = async () => {
    if (!list || !selected.size || importing) return;
    setImporting(true);
    const ids = selectable.filter((id) => selected.has(id));
    try {
      const results = await useMoodle.getState().importItems(siteId, courseId, ids);
      const ok = results.filter((r) => r.recording);
      const bad = results.filter((r) => r.error);
      const byItem = new Map(ok.map((r) => [r.itemId, r.recording!.id]));
      setList((l) =>
        l && {
          ...l,
          sections: l.sections.map((s) => ({ ...s, items: s.items.map((i) => (byItem.has(i.id) ? { ...i, recordingId: byItem.get(i.id)! } : i)) })),
        },
      );
      setErrors(Object.fromEntries(bad.map((r) => [r.itemId, r.error!])));
      setSelected(new Set(bad.map((r) => r.itemId)));
      if (ok.length) {
        toast.success(
          ok.length === 1 ? "Downloading 1 recording…" : `Downloading ${ok.length} recordings…`,
          "They will be transcribed when the downloads finish.",
          ok.length === 1
            ? { label: "Open", onClick: () => useApp.getState().openRecording(ok[0].recording!.id) }
            : { label: "Library", onClick: () => useApp.getState().navigate({ name: "library" }) },
        );
      }
      if (!bad.length) useMoodle.getState().close();
    } catch (e) {
      toast.error("Couldn't import from Moodle", e);
    }
    setImporting(false);
  };

  const count = selectable.filter((id) => selected.has(id)).length;

  return (
    <Frame
      title={name ? <bdi>{name}</bdi> : "Course recordings"}
      subtitle={
        list
          ? total === 0
            ? "No recordings found"
            : `${total} recording${total === 1 ? "" : "s"}${inLibrary ? ` · ${inLibrary} already in your library` : ""}`
          : site && <bdi>{site.siteName}</bdi>
      }
      onBack={() => go({ name: "courses", siteId })}
      footer={
        list && total > 0 ? (
          <>
            <label className={clsx("mr-auto flex items-center gap-2 text-[12.5px]", !selectable.length && "opacity-50")}>
              <input
                type="checkbox"
                className="size-3.5 accent-accent-solid"
                checked={allOn}
                disabled={!selectable.length}
                onChange={(e) => toggle(selectable, e.target.checked)}
              />
              {inLibrary ? `Select all new (${selectable.length})` : `Select all (${selectable.length})`}
            </label>
            <Button variant="primary" loading={importing} disabled={!count} onClick={() => void runImport()}>
              {count ? `Import ${count}` : "Import"}
            </Button>
          </>
        ) : undefined
      }
    >
      {error ? (
        <div className="space-y-3">
          <Notice tone="danger">{error}</Notice>
          {site?.needsSignIn ? (
            <Button variant="primary" icon={<LogIn className="size-3.5" />} onClick={() => go({ name: "add", address: site.url, username: site.username })}>
              Sign in again
            </Button>
          ) : (
            <Button icon={<RefreshCw className="size-3.5" />} onClick={() => void load()}>
              Try again
            </Button>
          )}
        </div>
      ) : !list ? (
        <Loading label="Looking for recordings in the course…" />
      ) : (
        <div className="space-y-4">
          {list.notices.map((n) => (
            <Notice key={n}>{n}</Notice>
          ))}
          {total === 0 && (
            <EmptyState icon={<Video />} title="No recordings in this course">
              The app looks for audio and video files, links to them, and BigBlueButton and Adobe Connect recordings.
            </EmptyState>
          )}
          {list.sections.map((s) => {
            const ids = s.items.map((i) => i.id).filter((id) => selectable.includes(id));
            const on = ids.length > 0 && ids.every((id) => selected.has(id));
            return (
              <section key={s.id} aria-label={s.name}>
                <div className="sticky top-0 z-10 -mx-1 flex items-center gap-2 bg-surface px-1 py-1.5">
                  <input
                    type="checkbox"
                    aria-label={`Select ${s.name}`}
                    className="size-3.5 accent-accent-solid disabled:opacity-40"
                    checked={on}
                    disabled={!ids.length}
                    onChange={(e) => toggle(ids, e.target.checked)}
                  />
                  <h3 className="min-w-0 flex-1 truncate text-[12.5px] font-semibold text-muted">
                    <bdi>{s.name}</bdi>
                  </h3>
                </div>
                <ul className="space-y-px">
                  {s.items.map((item) => (
                    <ItemRow
                      key={item.id}
                      item={item}
                      selectable={selectable.includes(item.id)}
                      selected={selected.has(item.id)}
                      failedBefore={!!item.recordingId && failed(item.recordingId)}
                      error={errors[item.id]}
                      onToggle={(on) => toggle([item.id], on)}
                    />
                  ))}
                </ul>
              </section>
            );
          })}
        </div>
      )}
    </Frame>
  );
}

function ItemRow({
  item,
  selectable,
  selected,
  failedBefore,
  error,
  onToggle,
}: {
  item: MoodleItem;
  selectable: boolean;
  selected: boolean;
  failedBefore: boolean;
  error?: string;
  onToggle: (on: boolean) => void;
}) {
  const kind = kindOf(item);
  const meta = [
    kind.label,
    item.date ? day(item.date) : null,
    item.durationSec ? formatDuration(item.durationSec) : null,
    item.size ? formatBytes(item.size) : null,
  ].filter(Boolean);
  const inLibrary = !!item.recordingId && !failedBefore;
  return (
    <li>
      <label
        className={clsx(
          "flex items-start gap-2.5 rounded-lg px-1 py-2 transition-colors",
          selectable ? "cursor-pointer hover:bg-hover" : "cursor-default",
          !item.importable && "opacity-70",
        )}
      >
        <input
          type="checkbox"
          className="mt-[3px] size-3.5 shrink-0 accent-accent-solid disabled:opacity-30"
          checked={selected || inLibrary}
          disabled={!selectable}
          onChange={(e) => onToggle(e.target.checked)}
          aria-label={item.title}
        />
        <span className="mt-px shrink-0 text-muted [&>svg]:size-4">{kind.icon}</span>
        <span className="min-w-0 flex-1">
          <span className="block truncate text-[13px] font-medium">
                <bdi>{item.title}</bdi>
              </span>
          <span className="block truncate text-[12px] text-muted">{meta.join(" · ")}</span>
          {!item.importable && item.note && <span className="mt-0.5 block text-[12px] text-muted">{item.note}</span>}
          {error && <span className="mt-0.5 block text-[12px] text-danger">{error}</span>}
        </span>
        <span className="flex shrink-0 items-center gap-1">
          {inLibrary && (
            <button
              type="button"
              onClick={(e) => {
                e.preventDefault();
                useMoodle.getState().close();
                useApp.getState().openRecording(item.recordingId!);
              }}
              title="Open the recording"
            >
              <Badge tone="ok">In library</Badge>
            </button>
          )}
          {failedBefore && <Badge tone="danger">Import failed</Badge>}
          {item.webUrl && !item.importable && (
            <IconButton
              label="Open in Moodle"
              size="xs"
              onClick={(e) => {
                e.preventDefault();
                void openExternal(item.webUrl!).catch((err) => toast.error("Couldn't open the link", err));
              }}
            >
              <ExternalLink className="size-3.5" />
            </IconButton>
          )}
        </span>
      </label>
    </li>
  );
}
