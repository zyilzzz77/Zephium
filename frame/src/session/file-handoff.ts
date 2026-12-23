import { commands, type HandoffFile, type HandoffOutcome } from "$shared/ipc/bindings";

/** How far the pointer goes, held, before a press is a drag and not a click. */
const DRAG_THRESHOLD = 5;

type Params = {
  /** The finished file under the pointer; none leaves presses alone. */
  file: HandoffFile | null;
  /** Hears how a drag began and ended. */
  onstart?: () => void;
  onend?: (outcome: HandoffOutcome) => void;
};

/**
 * Lets a finished file be dragged out of an element into another program or a
 * page. Native runs the drag itself, so from the threshold on the pointer is
 * the system's; a press that stays closer is an ordinary click.
 */
export function fileDrag(node: HTMLElement, params: Params) {
  let current = params;
  let origin: { id: number; x: number; y: number } | null = null;
  let dragged = false;

  const mark = () => node.toggleAttribute("data-file-drag", current.file !== null);
  const forget = () => {
    origin = null;
  };

  function down(event: PointerEvent) {
    dragged = false;
    forget();
    if (event.button !== 0 || !event.isPrimary || current.file === null) return;
    // The buttons of a row are pressed, never dragged.
    const control =
      event.target instanceof Element ? event.target.closest("button, a, input") : null;
    if (control && control !== node && node.contains(control)) return;
    origin = { id: event.pointerId, x: event.clientX, y: event.clientY };
  }

  function move(event: PointerEvent) {
    if (!origin || event.pointerId !== origin.id) return;
    if ((event.buttons & 1) === 0) return forget();
    const file = current.file;
    if (!file || Math.hypot(event.clientX - origin.x, event.clientY - origin.y) < DRAG_THRESHOLD)
      return;
    forget();
    dragged = true;
    node.dataset.dragging = "true";
    current.onstart?.();
    void commands
      .fileDrag(file)
      .catch(() => "failed" as const)
      .then((outcome) => {
        delete node.dataset.dragging;
        current.onend?.(outcome);
      });
  }

  /** The click a drag may leave behind opens nothing. */
  function click(event: MouseEvent) {
    if (!dragged) return;
    dragged = false;
    event.preventDefault();
    event.stopPropagation();
  }
  const refuse = (event: Event) => event.preventDefault();

  mark();
  node.addEventListener("pointerdown", down);
  node.addEventListener("click", click, true);
  node.addEventListener("dragstart", refuse);
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", forget);
  window.addEventListener("pointercancel", forget);
  return {
    update(next: Params) {
      current = next;
      mark();
    },
    destroy() {
      node.removeEventListener("pointerdown", down);
      node.removeEventListener("click", click, true);
      node.removeEventListener("dragstart", refuse);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", forget);
      window.removeEventListener("pointercancel", forget);
    },
  };
}

/** Puts a finished file on the clipboard, to be pasted as a file. */
export const copyFile = (file: HandoffFile): Promise<HandoffOutcome> =>
  commands.fileCopy(file).catch(() => "failed" as const);
