import { useState, type DragEvent } from "react";

const carriesFiles = (event: DragEvent) => event.dataTransfer.types.includes("Files");

/**
 * Whether a file is being dragged over an element, for its `handlers` to be
 * spread on. It never accepts the drop: that is left to the drop zone inside.
 * A dragover sets it as well as a dragenter, because WebKit can report a
 * leave with no `relatedTarget` while the drag moves between children.
 */
export function useFileDragOver() {
  const [dragging, setDragging] = useState(false);
  const enter = (event: DragEvent) => {
    if (carriesFiles(event)) setDragging(true);
  };
  const handlers = {
    onDragEnter: enter,
    onDragOver: enter,
    onDragLeave: (event: DragEvent) => {
      if (!event.currentTarget.contains(event.relatedTarget as Node | null)) setDragging(false);
    },
    onDrop: () => setDragging(false),
  };
  return { dragging, handlers };
}
