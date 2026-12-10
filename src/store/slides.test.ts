import { beforeEach, describe, expect, it, vi } from "vitest";

const getSlides = vi.fn();
const setSlideHidden = vi.fn();
vi.mock("../lib/api", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../lib/api")>()),
  api: {
    getSlides: (id: string) => getSlides(id),
    setSlideHidden: (id: string, hidden: boolean) => setSlideHidden(id, hidden),
  },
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

describe("overlapping loads", () => {
  type Info = { scan: null; slides: unknown[]; running: boolean; sourceMissing: boolean };
  const later = () => {
    let resolve!: (v: Info) => void;
    let reject!: (e: unknown) => void;
    const promise = new Promise<Info>((res, rej) => {
      resolve = res;
      reject = rej;
    });
    return { promise, resolve, reject };
  };
  const info = (running: boolean, slides: unknown[] = []): Info => ({ scan: null, slides, running, sourceMissing: false });

  it("keeps the newer result when an older one finishes last", async () => {
    const [a, b] = [later(), later()];
    getSlides.mockReturnValueOnce(a.promise).mockReturnValueOnce(b.promise);
    const first = useSlides.getState().load("o1");
    const second = useSlides.getState().load("o1");
    b.resolve(info(false));
    await second;
    a.resolve(info(true));
    await first;
    expect(useSlides.getState().info.o1?.running).toBe(false);
  });

  it("keeps an older result when the newer load fails", async () => {
    const [a, b] = [later(), later()];
    getSlides.mockReturnValueOnce(a.promise).mockReturnValueOnce(b.promise);
    const first = useSlides.getState().load("o2");
    const second = useSlides.getState().load("o2");
    b.reject(new Error("busy"));
    await second;
    a.resolve(info(false));
    await first;
    expect(useSlides.getState().info.o2).toBeDefined();
  });

  it("doesn't let a load from before a hide undo it", async () => {
    const slide = { id: "s1", recordingId: "o3", idx: 0, hidden: false, appearances: [] };
    useSlides.setState((s) => ({ info: { ...s.info, o3: info(false, [slide]) as never } }));
    const a = later();
    getSlides.mockReturnValueOnce(a.promise);
    const stale = useSlides.getState().load("o3");
    setSlideHidden.mockResolvedValue({ ...slide, hidden: true });
    await useSlides.getState().setHidden(slide as never, true);
    a.resolve(info(false, [slide]));
    await stale;
    expect((useSlides.getState().info.o3?.slides[0] as { hidden: boolean }).hidden).toBe(true);
  });
});
