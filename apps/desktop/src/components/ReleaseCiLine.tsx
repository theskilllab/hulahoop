import Icon from "../Icon";
import type { CiLine } from "../releaseApi";
import "./ReleaseCiLine.css";

interface Props {
  /** Null: nothing to show CI for — the draft is new or its target is not the saved one. */
  ci: CiLine | null;
  checking: boolean;
  /** What was typed, and the short commit it is fixed to. */
  target: string;
  commit: string;
  onAgain: () => void;
}

const LOOK: Record<CiLine["state"], { chip: string; icon: string; label: string }> = {
  passing: { chip: "chip ok", icon: "check", label: "CI passing" },
  failing: { chip: "chip bad", icon: "alert", label: "CI failing" },
  running: { chip: "chip warn", icon: "clock", label: "CI running" },
  none: { chip: "chip dashed", icon: "alert", label: "No CI result" },
};

function detail(ci: CiLine, target: string, commit: string): string {
  const at = `${target} · ${commit}`;
  if (ci.state === "failing") return `${at} · ${ci.failedCheck ? `${ci.failedCheck} failed` : "a check failed"}`;
  if (ci.state === "none") return ci.problem ?? `No checks found for ${commit}`;
  return at;
}

/** What CI says about a saved draft's fixed commit. It informs and never blocks. */
export default function ReleaseCiLine({ ci, checking, target, commit, onAgain }: Props) {
  return (
    <div className="rel-ci" aria-live="polite">
      {checking ? (
        <span className="muted">Checking CI…</span>
      ) : ci === null ? (
        <span className="muted">Save the draft to check CI.</span>
      ) : (
        <>
          <span className={LOOK[ci.state].chip}>
            <Icon name={LOOK[ci.state].icon} size={12} />
            {LOOK[ci.state].label}
          </span>
          <span className="muted od-fill rel-ci-detail">{detail(ci, target, commit)}</span>
          <button type="button" className="icon-btn" aria-label="Check CI again" title="Check again" onClick={onAgain}>
            <Icon name="refresh" size={12} />
          </button>
        </>
      )}
    </div>
  );
}
