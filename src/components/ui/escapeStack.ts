/**
 * Escape belongs to the innermost open overlay. Dialogs, popovers and context menus register
 * here while open; one window listener (capture phase) gives Escape to the most recently
 * opened one only, so closing a menu inside a dialog never closes the dialog too.
 */
type Entry = { handle: () => void };
const stack: Entry[] = [];
let listening = false;

function onKey(e: KeyboardEvent): void {
  // Escape while an input method is composing cancels the composition, not the overlay
  if (e.key !== "Escape" || e.isComposing || !stack.length) return;
  e.stopPropagation();
  e.preventDefault();
  stack[stack.length - 1].handle();
}

/** Register an open overlay's Escape handler; call the returned function when it closes. */
export function pushEscape(handle: () => void): () => void {
  const entry = { handle };
  stack.push(entry);
  if (!listening) {
    window.addEventListener("keydown", onKey, true);
    listening = true;
  }
  return () => {
    const i = stack.indexOf(entry);
    if (i >= 0) stack.splice(i, 1);
  };
}
