import type { IssueRelease } from "../releaseApi";

interface Props {
  release: IssueRelease;
  onOpen: (target: { releaseId: string; milestoneId: string }) => void;
}

/** The task panel's "Released in" line; nothing while the task has no merge to place. */
export default function ReleasedIn({ release, onOpen }: Props) {
  if (release === null) return null;
  return (
    <>
      <dt>Released in</dt>
      <dd>
        {release.kind === "unreleased" ? <span className="dim">Unreleased</span> : <Version release={release} onOpen={onOpen} />}
      </dd>
    </>
  );
}

function Version({ release, onOpen }: { release: Extract<IssueRelease, { kind: "released" }>; onOpen: Props["onOpen"] }) {
  const { releaseId, milestoneId } = release;
  // A tag made outside Hulahoop has no release here to open.
  if (!releaseId || !milestoneId) return <span className="mono">{release.version}</span>;
  return (
    <button type="button" className="linkbtn mono" onClick={() => onOpen({ releaseId, milestoneId })}>
      {release.version}
    </button>
  );
}
