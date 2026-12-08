import { beforeEach, describe, expect, it, vi } from "vitest";

const getSlides = vi.fn();
vi.mock("../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/api")>()),
  api: { getSlides: (id: string) => getSlides(id) },
}));

const { useSlides } = await import("./slides");

beforeEach(() => {
  getSlides.mockReset();
  getSlides.mockResolvedValue({ scan: null, slides: [], running: false, sourceMissing: false });
  useSlides.setState({ info: { r1: { scan: null, slides: [], running: true, sourceMissing: false } }, progress: {} });
});

describe("scan progress", () => {
  it.each(["done", "cancelled", "error"] as const)("reloads the slides when a scan ends (%s)", async (stage) => {
    useSlides.getState().applyProgress({ recordingId: "r1", stage, fraction: 1, message: null, slideCount: 3 });
    await vi.waitFor(() => expect(useSlides.getState().info.r1?.running).toBe(false));
    expect(getSlides).toHaveBeenCalledWith("r1");
  });

  it("doesn't reload while it runs", () => {
    useSlides.getState().applyProgress({ recordingId: "r1", stage: "running", fraction: 0.5, message: null, slideCount: null });
    expect(getSlides).not.toHaveBeenCalled();
  });
});
