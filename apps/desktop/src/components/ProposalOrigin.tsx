import type { ProposalTask } from "../proposals";

/** "Proposed by <agent> while working on <KEY title>", the task a link that opens it. */
export default function ProposalOrigin({
  proposedBy,
  fromTask,
  onOpenTask,
}: {
  proposedBy: string | null;
  fromTask: ProposalTask | null;
  onOpenTask: (id: string) => void;
}) {
  return (
    <>
      <span className="muted">Proposed by {proposedBy ?? "an agent"}</span>
      {fromTask ? (
        <>
          {" "}
          <span className="muted">while working on</span>{" "}
          <button type="button" className="linkbtn part-of" onClick={() => onOpenTask(fromTask.id)}>
            <span className="mono">{fromTask.key}</span>
            <span className="truncate"> {fromTask.title}</span>
          </button>
        </>
      ) : null}
    </>
  );
}
