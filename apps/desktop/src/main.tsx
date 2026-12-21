import React from "react";
import { createRoot } from "react-dom/client";
import App from "./App";
import { preloadProse } from "./components/prose";
import { WhatsNew } from "./components/WhatsNew";
import { installDrag } from "./drag";
import { installKeyboardInset } from "./keyboardInset";
import { installExternalLinks } from "./links";
import { installPageZoomGuard } from "./pageZoom";
import { installSwipeBack } from "./swipeBack";
import "./styles.css";
import "./phone.css";
import "./phone.tasks.css";
import "./phone.pulls.css";
import "./phone.cost.css";
import "./tablet.css";

import { isMobileShell, loadShell, shellKind } from "./shell";
import { applyTheme, watchSystemTheme } from "./theme";

applyTheme();
watchSystemTheme();

/**
 * A render error used to leave a white window with nothing to read: the screen is
 * the only interface, so it says what broke and keeps the app alive to try again.
 */
class Boundary extends React.Component<{ children: React.ReactNode }, { error: Error | null }> {
  state = { error: null as Error | null };

  static getDerivedStateFromError(error: Error) {
    return { error };
  }

  render() {
    if (this.state.error) {
      return (
        <div className="boot">
          <h1>The screen hit a bug</h1>
          <p className="error">{this.state.error.message}</p>
          <pre className="log">{this.state.error.stack?.split("\n").slice(0, 8).join("\n")}</pre>
          <button className="primary" onClick={() => this.setState({ error: null })}>
            Try again
          </button>
        </div>
      );
    }
    return this.props.children;
  }
}

installDrag();
installExternalLinks();
installPageZoomGuard();
installSwipeBack();

// The native drop handler is off (`dragDropEnabled: false`) so the drop zones can
// read files through HTML5. A file let go anywhere else would make the webview
// navigate to it and throw away the app and every draft in it. Real drop zones
// handle the event on the way up and call `preventDefault` themselves; anywhere
// else the drag shows "no drop", and a drop that still arrives opens nothing.
window.addEventListener("dragover", (event) => {
  if (event.defaultPrevented) return;
  event.preventDefault();
  if (event.dataTransfer) event.dataTransfer.dropEffect = "none";
});
window.addEventListener("drop", (event) => event.preventDefault());

/** Marks the root with what the page runs in, for the stylesheet. */
function markShell() {
  const kind = shellKind();
  document.documentElement.dataset.shell = kind;
  // The window's title bar is an overlay on macOS: the traffic lights float over
  // our first row, so that row has to make room for them. An iPhone's user agent
  // also says "Mac OS X", and it has no traffic lights.
  if (kind !== "mobile" && (/Mac/i.test(navigator.platform) || /Mac OS X/i.test(navigator.userAgent))) {
    document.documentElement.dataset.os = "mac";
  }
}

// The page has to know which shell it is in before App decides what to call.
void loadShell().finally(() => {
  markShell();
  if (isMobileShell()) installKeyboardInset();
  createRoot(document.getElementById("root")!).render(
    <React.StrictMode>
      <Boundary>
        <App />
        <WhatsNew />
      </Boundary>
    </React.StrictMode>,
  );
});

// The editor is not needed for the first screen, so it loads once that screen is
// up. A failure here is left to the component that needs it, which reports it.
// Not `requestIdleCallback`: WebKit, the webview on macOS and Linux, lacks it.
window.setTimeout(() => void preloadProse().catch(() => {}), 300);
