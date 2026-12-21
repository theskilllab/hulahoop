import { loadShell } from "../shell";
import { atTabletWidth, resetWidth } from "./device";
import { installMobileShell, removeShell } from "./mobileShell";

// Read through a glob so a missing `detailPane.ts` fails the tablet tests that
// need it, not the import of this helper.
const panes = import.meta.glob<{ resetDetailPanes?: () => void }>("../detailPane.ts", { eager: true });

/** The page as an iPad in portrait draws it: the mobile shell at 820px. */
export async function atTablet() {
  installMobileShell();
  await loadShell();
  atTabletWidth();
}

/** Every detail pane open again, as after a restart of the app. */
export function resetPanes() {
  panes["../detailPane.ts"]?.resetDetailPanes?.();
}

/** Back to the Mac in a browser, with every detail pane open, for the next test. */
export function leaveTablet() {
  resetWidth();
  removeShell();
  resetPanes();
}
