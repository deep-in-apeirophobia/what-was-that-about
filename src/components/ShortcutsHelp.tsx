import { Fragment } from "react";
import { MOD } from "../lib/platform";
import { useApp } from "../store/app";
import { Dialog } from "./ui/Dialog";
import { Kbd } from "./ui/misc";

/** `column`: 2 for the right-hand column; the two columns are about the same height. */
const GROUPS: { title: string; column?: 2; items: [string[], string][] }[] = [
  {
    title: "Everywhere",
    items: [
      [[MOD, "K"], "Search everything"],
      [["?"], "Show this help"],
      [[MOD, "B"], "Show or hide the sidebar"],
      [["Esc"], "Close dialogs and panels"],
    ],
  },
  {
    title: "Playback",
    column: 2,
    items: [
      [["Space"], "Play / pause"],
      [["←"], "Back 5 seconds"],
      [["→"], "Forward 5 seconds"],
      [["Shift", "←"], "Previous sentence"],
      [["Shift", "→"], "Next sentence"],
    ],
  },
  {
    title: "Recent recordings",
    column: 2,
    items: [
      [["↑", "/", "↓"], "Move between recordings"],
      [["A–Z · ا–ی"], "Jump to a title"],
      [["Enter"], "Open the recording"],
    ],
  },
  {
    title: "Transcript",
    items: [
      [[MOD, "F"], "Find in transcript"],
      [["Enter"], "Next match"],
      [["Shift", "Enter"], "Previous match"],
      [["Click"], "Play from that sentence"],
      [["↑", "/", "↓"], "Move between sentences"],
      [["Shift", "↓"], "Select sentences"],
      [["Shift", "F10"], "Sentence actions"],
      [["N"], "Note on the selection or current sentence"],
      [[MOD, "Enter"], "Save a note"],
    ],
  },
];

export function ShortcutsHelp() {
  const open = useApp((s) => s.shortcutsOpen);
  const setOpen = useApp((s) => s.setShortcutsOpen);
  return (
    <Dialog open={open} onClose={() => setOpen(false)} title="Keyboard shortcuts" size="md">
      <div className="grid gap-5 sm:grid-cols-2">
        {[1, 2].map((col) => (
          <div key={col} className="space-y-5">
            {GROUPS.filter((g) => (g.column ?? 1) === col).map((g) => (
              <section key={g.title}>
                <h3 className="mb-2 eyebrow">{g.title}</h3>
                <dl className="space-y-2">
                  {g.items.map(([keys, label]) => (
                    <div key={label} className="flex items-center justify-between gap-3 text-[13px]">
                      <dt className="text-muted">{label}</dt>
                      <dd className="flex shrink-0 items-center gap-1">
                        {/* "+" joins keys pressed together; "/" separates alternatives */}
                        {keys.map((k, i) =>
                          k === "/" ? (
                            <span key={i} className="text-[11px] text-faint">
                              or
                            </span>
                          ) : (
                            <Fragment key={i}>
                              {i > 0 && keys[i - 1] !== "/" && <span className="text-[11px] text-faint">+</span>}
                              <Kbd>{k}</Kbd>
                            </Fragment>
                          ),
                        )}
                      </dd>
                    </div>
                  ))}
                </dl>
              </section>
            ))}
          </div>
        ))}
      </div>
    </Dialog>
  );
}
