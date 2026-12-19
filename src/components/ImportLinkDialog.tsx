import { useState } from "react";
import { Link2 } from "lucide-react";
import { linkKind, type LinkKind } from "../lib/links";
import { useApp } from "../store/app";
import { useLibrary } from "../store/library";
import { Button } from "./ui/Button";
import { Dialog } from "./ui/Dialog";
import { inputClass } from "./ui/misc";

/** What the app will do with the link, shown under the field once it recognizes it. */
const RECOGNIZED: Record<LinkKind, string> = {
  media: "An audio or video file. The app downloads it and transcribes it.",
  bbb: "A BigBlueButton recording. The app downloads its audio, its slides and any screen share.",
  "moodle-bbb": "A BigBlueButton recording in Moodle. The app downloads it from the BigBlueButton server.",
  connect: "An Adobe Connect recording. The app downloads its source archive and mixes every speaker onto one timeline.",
};

const code = "rounded bg-sunken px-1";

/** Import a recording by pasting its link: a media file, a BigBlueButton or an Adobe Connect recording. */
export function ImportLinkDialog() {
  const open = useApp((s) => s.linkDialogOpen);
  const close = () => useApp.getState().setLinkDialogOpen(false);
  const [url, setUrl] = useState("");
  const [busy, setBusy] = useState(false);
  const valid = /^https?:\/\/[^/\s]+\/[^/\s?#]+/i.test(url.trim());
  const kind = valid ? linkKind(url) : null;

  const submit = async () => {
    if (!valid || busy) return;
    setBusy(true);
    const rec = await useLibrary.getState().importLink(url.trim());
    setBusy(false);
    if (rec) {
      setUrl("");
      close();
    }
  };

  return (
    <Dialog
      open={open}
      onClose={close}
      title="Import from a link"
      description="Paste the address of a recording. The app downloads it, then transcribes it on this computer."
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button variant="primary" icon={<Link2 className="size-3.5" />} disabled={!valid || busy} onClick={() => void submit()}>
            {busy ? "Starting…" : "Import"}
          </Button>
        </>
      }
    >
      <form
        onSubmit={(e) => {
          e.preventDefault();
          void submit();
        }}
        className="space-y-3"
      >
        <input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://…"
          aria-label="Recording link"
          aria-describedby="import-link-kind"
          dir="ltr"
          spellCheck={false}
          className={inputClass}
        />
        <p id="import-link-kind" aria-live="polite" className="min-h-[1lh] text-[12.5px] text-fg">
          {kind ? RECOGNIZED[kind] : ""}
        </p>
        <dl className="space-y-2 text-[12.5px] leading-relaxed text-muted">
          <div>
            <dt className="font-medium text-fg">Audio or video file</dt>
            <dd>A direct link to an mp3, m4a, wav, webm, mp4 or other media file.</dd>
          </div>
          <div>
            <dt className="font-medium text-fg">BigBlueButton</dt>
            <dd>
              The address of the playback page (<code className={code}>…/playback/presentation/2.3/…</code>), or the link of
              a recording in a Moodle BigBlueButton activity. The slides come with it, with the times each was shown.
              Servers that protect their recordings refuse a pasted link.
            </dd>
          </div>
          <div>
            <dt className="font-medium text-fg">Adobe Connect</dt>
            <dd>
              The recording's address. If it needs a login, open it in your browser first and copy the address from there;
              it then contains <code className={code}>?session=…</code>, which lets the app download it as you. You can also
              add <code className={code}>/output/download.zip?download=zip</code> to the link, download the ZIP yourself and
              drop it onto the app.
            </dd>
          </div>
        </dl>
      </form>
    </Dialog>
  );
}
