import { useEffect, type RefObject } from "react";

/** Show a `<dialog>` as a modal for as long as its component is on screen. */
export function useModal(dialog: RefObject<HTMLDialogElement | null>) {
  useEffect(() => {
    const node = dialog.current;
    node?.showModal();
    return () => closeModal(node);
  }, [dialog]);
}

/**
 * Close a dialog an effect opened. A dialog already taken off the page is left
 * alone: closing it then would send a late `close` event to nobody.
 */
export function closeModal(node: HTMLDialogElement | null) {
  if (node?.isConnected) node.close();
}
