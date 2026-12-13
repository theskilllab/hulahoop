import Icon from "../Icon";
import type { TaskProposal } from "../proposals";
import { age } from "./PullRequestChips";
import "./ProposalRow.css";

/**
 * A proposed task in the Inbox's list: a box to check it for a bulk decision,
 * beside a row that opens it. The box sits outside the row's button, since a
 * checkbox may not sit inside a button, so the highlight is painted on the
 * whole row rather than on the button.
 */
export default function ProposalRow({
  proposal,
  selected,
  checked,
  onSelect,
  onCheck,
}: {
  proposal: TaskProposal;
  selected: boolean;
  checked: boolean;
  onSelect: (id: string) => void;
  onCheck: (id: string, on: boolean) => void;
}) {
  return (
    <div className="proposal-row" data-current={selected}>
      <input
        type="checkbox"
        className="proposal-row-check"
        aria-label={`Select ${proposal.title}`}
        checked={checked}
        onChange={(event) => onCheck(proposal.id, event.target.checked)}
      />
      <button type="button" className="inbox-item proposal" aria-current={selected} onClick={() => onSelect(proposal.id)}>
        <span className="inbox-item-icon" aria-hidden="true">
          <Icon name="plus" size={16} />
        </span>
        <span className="inbox-item-main">
          <span className="inbox-item-title clamp-2">{proposal.title}</span>
          <span className="inbox-item-reason">{proposal.reason}</span>
          <span className="inbox-item-meta">
            <span>Proposed</span>
            {proposal.proposedBy ? <span>{proposal.proposedBy}</span> : null}
            {proposal.fromTask ? <span className="mono">from {proposal.fromTask.key}</span> : null}
          </span>
        </span>
        <span className="inbox-item-age">{age(proposal.createdAt)}</span>
      </button>
    </div>
  );
}
