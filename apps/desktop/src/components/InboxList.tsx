import Icon, { type IconName } from "../Icon";
import { entryId, type InboxEntry, type InboxItem, type InboxKind } from "../inbox";
import ProposalRow from "./ProposalRow";
import { age } from "./PullRequestChips";
import "./InboxList.css";

const KIND: Record<InboxKind, { icon: IconName; label: string }> = {
  question: { icon: "bot", label: "Question" },
  ask: { icon: "spark", label: "Lumi asks" },
  stopped: { icon: "alert", label: "Stopped" },
  review: { icon: "pr", label: "Review" },
};

/**
 * The Inbox's rows: what each item is, who raised it and how long it has
 * waited. A proposed task can also be checked, to decide several at once.
 */
export default function InboxList({
  entries,
  selectedId,
  onSelect,
  checked,
  onCheck,
}: {
  entries: InboxEntry[];
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** The ids of the checked proposals. */
  checked: ReadonlySet<string>;
  onCheck: (id: string, on: boolean) => void;
}) {
  return (
    <div className="inbox-rows">
      {entries.map((entry) =>
        entry.kind === "proposal" ? (
          <ProposalRow
            key={entryId(entry)}
            proposal={entry.proposal}
            selected={entryId(entry) === selectedId}
            checked={checked.has(entryId(entry))}
            onSelect={onSelect}
            onCheck={onCheck}
          />
        ) : (
          <TaskRow key={entryId(entry)} item={entry} selected={entryId(entry) === selectedId} onSelect={onSelect} />
        ),
      )}
    </div>
  );
}

/** A task that waits for a person. */
function TaskRow({ item, selected, onSelect }: { item: InboxItem; selected: boolean; onSelect: (id: string) => void }) {
  const { issue, kind, raisedBy, since, reason } = item;
  return (
    <button
      type="button"
      className={`inbox-item ${kind}`}
      aria-current={selected}
      onClick={() => onSelect(item.id)}
    >
      <span className="inbox-item-icon" aria-hidden="true">
        <Icon name={KIND[kind].icon} size={16} />
      </span>
      <span className="inbox-item-main">
        <span className="mono inbox-item-key">{issue.key}</span>
        <span className="inbox-item-title clamp-2">{issue.title}</span>
        {reason ? (
          <span className="inbox-item-reason" title={`Read by ${reason.reader}`}>
            {reason.text} <span className="mono">{reason.quote}</span>
          </span>
        ) : null}
        <span className="inbox-item-meta">
          <span>{KIND[kind].label}</span>
          {raisedBy ? <span>{raisedBy}</span> : null}
        </span>
      </span>
      <span className="inbox-item-age">{age(since)}</span>
    </button>
  );
}
