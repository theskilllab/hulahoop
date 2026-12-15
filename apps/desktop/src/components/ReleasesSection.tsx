import Icon from "../Icon";
import type { ReleaseRow } from "../releaseApi";
import { groupByVersion } from "../releaseRows";
import { plural } from "./TaskBits";
import "./ReleasesSection.css";

interface Props {
  releases: ReleaseRow[];
  /** Opens a new release; null while no repository can take one. */
  onNew: (() => void) | null;
  onOpen: (releaseId: string) => void;
  /** The GitHub connection lacks Contents write on one of the repositories, so publishing would be refused. */
  missingContentsWrite?: boolean;
}

const NO_REPOSITORY = "Link a repository to the project first";

function shortDate(iso: string): string {
  const date = new Date(iso);
  return Number.isNaN(date.getTime()) ? "" : date.toLocaleDateString("en-US", { month: "short", day: "numeric" });
}

/** A milestone's releases, the same version together, with the button that starts one. */
export default function ReleasesSection({ releases, onNew, onOpen, missingContentsWrite = false }: Props) {
  const rows = groupByVersion(releases).flatMap((group) => group.rows);
  return (
    <>
      <div className="rel-head">
        <span className="field-label od-fill">Releases · {releases.length}</span>
        {missingContentsWrite ? (
          <span className="chip warn" title="Publishing needs Contents write on the GitHub connection">
            <Icon name="alert" size={12} />
            Missing · Contents write
          </span>
        ) : null}
        <button
          type="button"
          className="secondary"
          onClick={onNew ?? undefined}
          disabled={onNew === null}
          title={onNew === null ? NO_REPOSITORY : undefined}
        >
          <Icon name="plus" size={12} />
          New release
        </button>
      </div>
      {rows.length ? (
        <div className="mt-list">
          {rows.map((row) => (
            <ReleaseLine key={row.id} row={row} onOpen={onOpen} />
          ))}
        </div>
      ) : (
        <div className="empty ms-empty">
          <strong>No releases yet</strong>Cut one when a set of done tasks is ready to ship. It becomes a tag and a release on GitHub.
        </div>
      )}
    </>
  );
}

function ReleaseLine({ row, onOpen }: { row: ReleaseRow; onOpen: (releaseId: string) => void }) {
  return (
    <div className="mt-row">
      <button type="button" className="mt-main" onClick={() => onOpen(row.id)}>
        <span className="mono rel-fixed">{row.version}</span>
        {row.name && <span className="rel-name">{row.name}</span>}
        <span className="od-fill rel-repo">
          <Icon name="branch" size={12} />
          <span className="rel-name">{row.repoName}</span>
        </span>
        {row.prerelease && <span className="chip">Pre-release</span>}
        {row.state === "draft" ? <span className="chip dashed">Draft</span> : <span className="chip ok">Published</span>}
        <span className="muted rel-fixed rel-meta">
          {plural(row.taskCount, "task")} · {shortDate(row.date)}
        </span>
      </button>
    </div>
  );
}
