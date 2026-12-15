import type { CiLine } from "../releaseApi";

interface Props {
  version: string;
  /** The repository's name. */
  repository: string;
  ci: CiLine;
  busy: boolean;
  onNo: () => void;
  onYes: () => void;
}

/** The CI problem the question repeats, or null while CI passes. */
function problem(ci: CiLine): string | null {
  switch (ci.state) {
    case "passing":
      return null;
    case "failing":
      return ci.failedCheck ? `CI is failing: ${ci.failedCheck}.` : "CI is failing.";
    case "running":
      return "CI is still running.";
    case "none":
      return "CI has no result.";
  }
}

/** The question before a release goes public; CI that is not passing makes the answer a red one. */
export default function ReleasePublish({ version, repository, ci, busy, onNo, onYes }: Props) {
  const issue = problem(ci);
  return (
    <div className="review-bar" role="alert">
      <span className="od-fill">
        <strong>
          Create tag {version} on {repository} and publish?
        </strong>{" "}
        It goes public on GitHub and can’t be undone here.
        {issue ? (
          <>
            {" "}
            <strong>{issue}</strong>
          </>
        ) : null}
      </span>
      <button type="button" className="ghost" onClick={onNo} disabled={busy}>
        Not yet
      </button>
      <button type="button" className={issue ? "danger" : "primary"} onClick={onYes} disabled={busy}>
        {busy ? "Publishing…" : issue ? "Publish anyway" : "Publish"}
      </button>
    </div>
  );
}
