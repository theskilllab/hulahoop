import { useState } from "react";
import type { Project } from "../api";
import type { TaskProposal } from "../proposals";
import { MarkdownView } from "./prose";
import ProposalOrigin from "./ProposalOrigin";
import { age } from "./PullRequestChips";
import Select from "./Select";
import { priorityChoices } from "./TaskBits";
import "./InboxTaskPane.css";
import "./PartOf.css";
import "./ProposalPane.css";

/**
 * A proposed task read in full: why the agent proposed it, where it came from
 * and what to do. Accepting files it in Backlog; dismissing turns it down.
 */
export default function ProposalPane({
  proposal,
  projects,
  busy,
  onOpenTask,
  onAccept,
  onDismiss,
}: {
  proposal: TaskProposal;
  projects: Project[];
  /** A decision is on its way. */
  busy: boolean;
  onOpenTask: (id: string) => void;
  onAccept: (priority: string) => void;
  onDismiss: () => void;
}) {
  const [priority, setPriority] = useState("medium");
  const project = projects.find((each) => each.id === proposal.projectId);
  return (
    <div className="inbox-task">
      <div className="inbox-task-head">
        <span className="chip">Proposed task</span>
        <span className="muted proposal-pane-when">
          {project ? `${project.name} · ` : ""}
          {age(proposal.createdAt)}
        </span>
      </div>
      <h2>{proposal.title}</h2>
      <p className="proposal-pane-reason">{proposal.reason}</p>
      <div className="crumb">
        <ProposalOrigin proposedBy={proposal.proposedBy} fromTask={proposal.fromTask} onOpenTask={onOpenTask} />
      </div>
      <MarkdownView value={proposal.body} />
      <div className="inbox-task-moves">
        <Select label="Priority" value={priority} options={priorityChoices} onChange={setPriority} disabled={busy} />
        <button type="button" className="primary" disabled={busy} onClick={() => onAccept(priority)}>
          Accept
        </button>
        <button type="button" className="btn" disabled={busy} onClick={onDismiss}>
          Dismiss
        </button>
      </div>
    </div>
  );
}
