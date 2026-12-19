import { describe, expect, it } from "vitest";
import { linkKind } from "./links";

const ID = "183f0bf3a0982a127bdb8161e0c44eb696b3e75c-1700000000000";

describe("linkKind", () => {
  it("recognizes BigBlueButton playback pages and files", () => {
    expect(linkKind(`https://bbb.example.org/playback/presentation/2.3/${ID}`)).toBe("bbb");
    expect(linkKind(`https://bbb.example.org/playback/presentation/2.0/playback.html?meetingId=${ID}`)).toBe("bbb");
    expect(linkKind(`https://bbb.example.org/presentation/${ID}/video/webcams.webm`)).toBe("bbb");
    expect(linkKind(`https://m.example.edu/mod/bigbluebuttonbn/bbb_view.php?action=play&href=x`)).toBe("moodle-bbb");
  });
  it("tells media files from Adobe Connect", () => {
    expect(linkKind("https://x.org/content/1/Lecture%201.MP4?forcedownload=1")).toBe("media");
    expect(linkKind("https://connect.example.edu/p1a2b3c4d5/?session=abc")).toBe("connect");
    expect(linkKind(`https://x.org/view.php?id=${ID}`)).toBe("connect");
  });
  it("rejects what isn't a web link", () => {
    expect(linkKind("ftp://x.org/a.mp3")).toBeNull();
    expect(linkKind("not a link")).toBeNull();
  });
});
