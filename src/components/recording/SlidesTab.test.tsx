import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import type { Slide, SlidesInfo, SlideToolStatus } from "../../lib/types";

let info: SlidesInfo;
let tool: SlideToolStatus;
vi.mock("../../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../../lib/api")>()),
  api: {
    getSlides: () => Promise.resolve(info),
    slidesToolStatus: () => Promise.resolve(tool),
  },
}));

// jsdom has no scrollIntoView (the card of the slide on screen scrolls into view)
Element.prototype.scrollIntoView = vi.fn();

const { SlidesTab } = await import("./SlidesTab");
const { useSlides } = await import("../../store/slides");
const { useRecording } = await import("../../store/recording");

const slide: Slide = {
  id: "a",
  recordingId: "r1",
  idx: 0,
  imagePath: "data:image/png;base64,",
  width: 16,
  height: 9,
  hash: "",
  origin: "detected",
  hidden: false,
  appearances: [{ start: 0, end: 10 }],
  createdAt: "",
};

function show(i: SlidesInfo, t: SlideToolStatus) {
  info = i;
  tool = t;
  useSlides.setState({ tool: t, info: { r1: i }, progress: {} });
  useRecording.setState({ id: "r1" } as Partial<ReturnType<typeof useRecording.getState>>);
  render(<SlidesTab />);
}

const ffmpeg = { ffmpeg: { path: "/usr/bin/ffmpeg", version: "7" }, customPath: "" };

afterEach(cleanup);

describe("SlidesTab without the video or ffmpeg", () => {
  it("keeps showing slides already found when the video has moved", async () => {
    show({ scan: null, slides: [slide], running: false, sourceMissing: true }, ffmpeg);
    expect(await screen.findByRole("button", { name: /^Slide 1$|Play from here/ })).toBeTruthy();
    expect(screen.getByText("The video file has moved.")).toBeTruthy();
    expect(screen.getByRole("button", { name: /^Add / })).toHaveProperty("disabled", true);
  });

  it("keeps showing them without ffmpeg too", async () => {
    show({ scan: null, slides: [slide], running: false, sourceMissing: false }, { ffmpeg: null, customPath: "" });
    expect(await screen.findByText("ffmpeg wasn't found.")).toBeTruthy();
    expect(screen.getByText("Slide 1")).toBeTruthy();
  });

  it("asks for the file when there are no slides yet", async () => {
    show({ scan: null, slides: [], running: false, sourceMissing: true }, ffmpeg);
    expect(await screen.findByRole("button", { name: "Locate the file…" })).toBeTruthy();
  });
});
