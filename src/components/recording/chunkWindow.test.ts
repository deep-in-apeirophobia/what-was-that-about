import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useChunkWindow } from "./chunkWindow";

class FakeIO {
  static last: FakeIO | null = null;
  observed = new Set<Element>();
  constructor(public cb: IntersectionObserverCallback) {
    FakeIO.last = this;
  }
  observe(el: Element) {
    this.observed.add(el);
  }
  unobserve(el: Element) {
    this.observed.delete(el);
  }
  disconnect() {
    this.observed.clear();
  }
  /** Report which observed chunks are inside the margin. */
  report(inside: number[]) {
    const entries = [...this.observed].map((target) => ({
      target,
      isIntersecting: inside.includes(Number((target as HTMLElement).dataset.chunk)),
    }));
    this.cb(entries as unknown as IntersectionObserverEntry[], this as unknown as IntersectionObserver);
  }
}

class FakeRO {
  observe() {}
  unobserve() {}
  disconnect() {}
}

function setup(count: number, props: { pinned?: number[]; freeze?: boolean } = {}) {
  const root = document.createElement("div");
  const scrollRef = { current: root };
  const hook = renderHook(
    ({ pinned, freeze, all }: { pinned: number[]; freeze: boolean; all: boolean }) => useChunkWindow(scrollRef, count, pinned, freeze, all, "k", 1),
    { initialProps: { pinned: props.pinned ?? [], freeze: props.freeze ?? false, all: false } },
  );
  return hook;
}

function mount(hook: ReturnType<typeof setup>, count: number) {
  act(() => {
    for (let k = 0; k < count; k++) {
      const el = document.createElement("div");
      el.dataset.chunk = String(k);
      hook.result.current.ref(k)(el);
    }
  });
}

const live = (hook: ReturnType<typeof setup>) => [...hook.result.current.live].sort((a, b) => a - b);

describe("useChunkWindow", () => {
  afterEach(() => {
    vi.unstubAllGlobals();
    FakeIO.last = null;
  });

  it("mounts every chunk where the observers are missing", () => {
    vi.stubGlobal("IntersectionObserver", undefined);
    const hook = setup(5);
    expect(live(hook)).toEqual([0, 1, 2, 3, 4]);
  });

  it("mounts the chunks near the view plus the pinned ones", () => {
    vi.stubGlobal("IntersectionObserver", FakeIO);
    vi.stubGlobal("ResizeObserver", FakeRO);
    const hook = setup(10, { pinned: [7, -1] });
    expect(live(hook)).toEqual([0, 1, 7]);
    mount(hook, 10);
    act(() => FakeIO.last!.report([4, 5]));
    expect(live(hook)).toEqual([4, 5, 7]);
    hook.rerender({ pinned: [9], freeze: false, all: false });
    expect(live(hook)).toEqual([4, 5, 9]);
  });

  it("keeps mounted chunks while frozen, and lets them go after", () => {
    vi.stubGlobal("IntersectionObserver", FakeIO);
    vi.stubGlobal("ResizeObserver", FakeRO);
    const hook = setup(10, { freeze: true });
    mount(hook, 10);
    act(() => FakeIO.last!.report([2, 3]));
    act(() => FakeIO.last!.report([6]));
    expect(live(hook)).toEqual([0, 1, 2, 3, 6]);
    hook.rerender({ pinned: [], freeze: false, all: false });
    expect(live(hook)).toEqual([6]);
  });

  it("mounts every chunk when asked to", () => {
    vi.stubGlobal("IntersectionObserver", FakeIO);
    vi.stubGlobal("ResizeObserver", FakeRO);
    const hook = setup(6);
    mount(hook, 6);
    act(() => FakeIO.last!.report([3]));
    hook.rerender({ pinned: [], freeze: false, all: true });
    expect(live(hook)).toEqual([0, 1, 2, 3, 4, 5]);
    hook.rerender({ pinned: [], freeze: false, all: false });
    expect(live(hook)).toEqual([3]);
  });

  it("estimates unmeasured chunks from the row count", () => {
    vi.stubGlobal("IntersectionObserver", FakeIO);
    vi.stubGlobal("ResizeObserver", FakeRO);
    const hook = setup(3);
    expect(hook.result.current.placeholderHeight(2, 10)).toBe(460);
  });
});
