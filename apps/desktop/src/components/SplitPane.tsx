import { useEffect, useRef, type ReactNode } from "react";
import { useBackControl } from "../backControl";
import Icon from "../Icon";
import { useDevice } from "../useDevice";
import "./SplitPane.css";

/** A detail that a phone pushes over the list, with a Back button to return. */
export interface PushedDetail {
  /** The detail is shown; on a phone it is not rendered at all otherwise. */
  open: boolean;
  onBack: () => void;
  /** The Back button's text: the name of the list it returns to. */
  back: string;
}

/**
 * A list on the left beside the item being read on the right; stacked on
 * narrow windows. Given `pushed`, a phone shows the list alone and pushes the
 * detail over it while it is open.
 */
export default function SplitPane({
  list,
  detail,
  label,
  pushed,
}: {
  list: ReactNode;
  detail: ReactNode;
  label: string;
  pushed?: PushedDetail;
}) {
  const pushes = useDevice() === "phone" && pushed !== undefined;
  return (
    <div className={pushes ? "split-pane pushes" : "split-pane"}>
      <div className="split-pane-list" role="region" aria-label={label}>
        {list}
      </div>
      {!pushes ? <div className="split-pane-detail">{detail}</div> : null}
      {pushes && pushed.open ? <Pushed back={pushed.back} onBack={pushed.onBack}>{detail}</Pushed> : null}
    </div>
  );
}

function Pushed({ back, onBack, children }: { back: string; onBack: () => void; children: ReactNode }) {
  const button = useRef<HTMLButtonElement>(null);
  useEffect(() => button.current?.focus(), []);
  useBackControl(onBack);
  return (
    <div className="split-pane-detail pushed">
      <header className="split-pane-nav">
        <button ref={button} type="button" className="split-pane-back" onClick={onBack}>
          <Icon name="back" /> {back}
        </button>
      </header>
      <div className="split-pane-scroll">{children}</div>
    </div>
  );
}
