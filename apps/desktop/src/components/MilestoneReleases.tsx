import { useEffect, useState } from "react";
import type { Milestone, Project } from "../api";
import type { ReleaseRow } from "../releaseApi";
import { takeRequest } from "../releaseOpen";
import { useContentsWriteMissing } from "../useReleases";
import { useDevice } from "../useDevice";
import ReleaseSheet from "./ReleaseSheet";
import ReleasesSection from "./ReleasesSection";
import { useToast } from "./Toast";

interface Props {
  milestone: Milestone;
  projects: Project[];
  releases: ReleaseRow[];
  /** Shows another milestone, revealing it when the filter hides it. */
  onSelect: (milestoneId: string) => void;
}

/** A milestone's Releases section and the sheet it opens, new or saved; read-only off the Mac. */
export default function MilestoneReleases({ milestone, projects, releases, onSelect }: Props) {
  // undefined: no sheet; null: a new release; a string: that saved release.
  const [open, setOpen] = useState<string | null | undefined>(undefined);
  const repos = projects.filter((project) => !milestone.projectId || project.id === milestone.projectId).flatMap((project) => project.repos);
  const readOnly = useDevice() !== "desktop";
  // An empty list asks nothing: read-only never shows the warning.
  const missingContentsWrite = useContentsWriteMissing(readOnly ? [] : repos.map((repo) => repo.id));
  const [toast, showToast] = useToast();

  // A task asked for a release before this page was on screen.
  useEffect(() => {
    const request = takeRequest();
    if (!request) return;
    onSelect(request.milestoneId);
    if (!readOnly) setOpen(request.releaseId);
  }, [onSelect, readOnly]);

  return (
    <>
      <ReleasesSection
        releases={releases}
        onNew={repos.length ? () => setOpen(null) : null}
        onOpen={setOpen}
        missingContentsWrite={missingContentsWrite}
        readOnly={readOnly}
      />
      {/* Gated on readOnly too: a sheet opened on the Mac must not stay up once the window is a tablet's. */}
      {!readOnly && open !== undefined ? (
        <ReleaseSheet
          key={open ?? "new"}
          milestoneId={milestone.id}
          repos={repos}
          releaseId={open}
          onClose={() => setOpen(undefined)}
          onPublished={(release) => {
            setOpen(undefined);
            showToast(`Published ${release.version} on GitHub`);
          }}
        />
      ) : null}
      {toast}
    </>
  );
}
