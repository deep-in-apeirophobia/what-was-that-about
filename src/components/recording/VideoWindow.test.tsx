import { afterEach, describe, expect, it } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { isVideoFile, mayHaveVideo } from "../../lib/platform";
import { VideoWindow, clampPlacement, useVideoWindow } from "./VideoWindow";

afterEach(() => {
  cleanup();
  localStorage.clear();
  useVideoWindow.setState({ hidden: false, right: 20, bottom: 112, width: 360 });
});

describe("isVideoFile", () => {
  it("is true for video files, not for audio or Adobe Connect archives", () => {
    expect(isVideoFile("/v/talk.MP4")).toBe(true);
    expect(isVideoFile("C:\\v\\call.mkv")).toBe(true);
    expect(isVideoFile("/a/memo.m4a")).toBe(false);
    expect(isVideoFile("/c/meeting.zip")).toBe(false);
    expect(isVideoFile("/c/connect-folder")).toBe(false);
    expect(isVideoFile(null)).toBe(false);
  });
});

describe("mayHaveVideo", () => {
  it("is false only for sound-only files", () => {
    expect(mayHaveVideo("/v/talk.mp4")).toBe(true);
    expect(mayHaveVideo("/c/meeting.zip")).toBe(true);
    expect(mayHaveVideo("/c/connect-folder")).toBe(true);
    // an extracted Adobe Connect folder named with a date
    expect(mayHaveVideo("/c/Lecture 2026.12.07")).toBe(true);
    expect(mayHaveVideo("C:\\a\\memo.M4A")).toBe(false);
    expect(mayHaveVideo("/a/song.flac")).toBe(false);
    expect(mayHaveVideo(undefined)).toBe(false);
  });
});

describe("clampPlacement", () => {
  it("keeps the window inside the viewport and between its size limits", () => {
    expect(clampPlacement({ right: 20, bottom: 100, width: 360 }, 1280, 800)).toEqual({ right: 20, bottom: 100, width: 360 });
    // dragged off the top-left corner
    expect(clampPlacement({ right: 2000, bottom: 2000, width: 360 }, 1280, 800)).toEqual({
      right: 1280 - 360 - 12,
      bottom: Math.round(800 - 202.5 - 12),
      width: 360,
    });
    expect(clampPlacement({ right: -50, bottom: 0, width: 100 }, 1280, 800)).toMatchObject({ right: 12, bottom: 12, width: 240 });
    expect(clampPlacement({ right: 20, bottom: 20, width: 5000 }, 1280, 800).width).toBe(960);
    // a short viewport: no wider than its height allows, so the top stays in view
    expect(clampPlacement({ right: 20, bottom: 20, width: 960 }, 1280, 500).width).toBe(Math.round((476 * 16) / 9));
  });
});

describe("VideoWindow", () => {
  it("hides, keeping the video element mounted so the sound plays on", () => {
    render(<VideoWindow src="blob:x" title="Talk" />);
    const region = screen.getByRole("region", { name: "Video: Talk" });
    fireEvent.click(screen.getByRole("button", { name: "Hide video" }));
    expect(useVideoWindow.getState().hidden).toBe(true);
    expect(region.className).toContain("hidden");
    expect(region.querySelector("video")).not.toBeNull();
  });

  it("fills the app's window when the system's full screen isn't available, until Escape", async () => {
    render(<VideoWindow src="blob:x" title="Talk" />);
    const region = screen.getByRole("region", { name: "Video: Talk" });
    // jsdom has no requestFullscreen
    await act(async () => fireEvent.click(screen.getByRole("button", { name: "Full screen" })));
    expect(region.className).toContain("inset-0");
    expect(screen.getByRole("button", { name: "Exit full screen" })).toBeTruthy();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(region.className).not.toContain("inset-0");
  });
});
