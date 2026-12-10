// Map a text selection in the transcript to the sentences it covers.
//
// Each segment row carries `data-seg-id`, and the element holding the sentence text
// carries `data-seg-text`. A selection usually starts or ends somewhere odd (a
// timestamp, a chapter heading, offset 0 of the next row after a triple-click), so
// instead of trusting the anchor/focus nodes we intersect the range with every
// sentence and keep the ones where actual text is selected.

/** Ids of the segments whose text the range really covers, in document order. */
export function segmentIdsInRange(range: Range, root: ParentNode): number[] {
  if (range.collapsed) return [];
  const doc = range.startContainer.ownerDocument ?? document;
  const out: number[] = [];
  for (const el of root.querySelectorAll<HTMLElement>("[data-seg-text]")) {
    if (!range.intersectsNode(el)) {
      // Rows are in document order: once past the selection, stop.
      if (out.length) break;
      continue;
    }
    const part = doc.createRange();
    part.selectNodeContents(el);
    if (range.compareBoundaryPoints(Range.START_TO_START, part) > 0) part.setStart(range.startContainer, range.startOffset);
    if (range.compareBoundaryPoints(Range.END_TO_END, part) < 0) part.setEnd(range.endContainer, range.endOffset);
    if (!part.toString().trim()) continue;
    const id = Number(el.closest("[data-seg-id]")?.getAttribute("data-seg-id"));
    if (Number.isInteger(id)) out.push(id);
  }
  return out;
}

/** A range over characters [start, end) of `el`'s text, or null if it doesn't have them. */
export function textRange(el: HTMLElement, start: number, end: number): Range | null {
  const walk = el.ownerDocument.createTreeWalker(el, NodeFilter.SHOW_TEXT);
  const range = el.ownerDocument.createRange();
  let at = 0;
  let started = false;
  for (let n = walk.nextNode(); n; n = walk.nextNode()) {
    const len = n.nodeValue?.length ?? 0;
    if (!started && start < at + len) {
      range.setStart(n, start - at);
      started = true;
    }
    if (started && end <= at + len) {
      range.setEnd(n, end - at);
      return range;
    }
    at += len;
  }
  return null;
}
