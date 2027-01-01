import { renderHook, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";

vi.mock("../../lib/platform", async (original) => ({
  ...(await original<typeof import("../../lib/platform")>()),
  ASSET_NEEDS_BLOB: true,
  playableUrl: vi.fn(async (path: string) => {
    if (path === "/lecture.flac") throw new Error("no address");
    return `http://127.0.0.1/${path}`;
  }),
}));
vi.mock("../../lib/api", async (original) => {
  const mod = await original<typeof import("../../lib/api")>();
  return { ...mod, api: { ...mod.api, preparePlaybackWav: vi.fn(async () => "playback.wav") } };
});

import { api } from "../../lib/api";
import type { Recording } from "../../lib/types";
import { useMediaElement } from "./PlayerBar";

it("plays a converted copy when the original can't be opened", async () => {
  const recording = { id: "r1", audioPath: "/lecture.flac" } as Recording;
  const { result } = renderHook(() => useMediaElement(recording, false));
  await waitFor(() => expect(result.current.source.url).toBe("http://127.0.0.1/playback.wav"));
  expect(result.current.source.error).toBeNull();
  expect(api.preparePlaybackWav).toHaveBeenCalledWith("r1");
});
