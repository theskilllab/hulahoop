import Icon, { type IconName } from "../Icon";
import type { InboxItem, InboxKind } from "../inbox";
import { age } from "./PullRequestChips";
import "./InboxList.css";

const KIND: Record<InboxKind, { icon: IconName; label: string }> = {
  question: { icon: "bot", label: "Question" },
  stopped: { icon: "alert", label: "Stopped" },
  review: { icon: "pr", label: "Review" },
};

/** The Inbox's rows: what each item is, who raised it and how long it has waited. */
export default function InboxList({
  items,
  selectedId,
  onSelect,
}: {
  items: InboxItem[];
  selectedId: string | null;
  onSelect: (id: string) => void;
}) {
  return (
    <div className="inbox-rows">
      {items.map(({ issue, kind, raisedBy, since }) => (
        <button
          key={issue.id}
          type="button"
          className={`inbox-item ${kind}`}
          aria-current={issue.id === selectedId}
          onClick={() => onSelect(issue.id)}
        >
          <span className="inbox-item-icon" aria-hidden="true">
            <Icon name={KIND[kind].icon} size={16} />
          </span>
          <span className="inbox-item-main">
            <span className="mono inbox-item-key">{issue.key}</span>
            <span className="inbox-item-title clamp-2">{issue.title}</span>
            <span className="inbox-item-meta">
              <span>{KIND[kind].label}</span>
              {raisedBy ? <span>{raisedBy}</span> : null}
            </span>
          </span>
          <span className="inbox-item-age">{age(since)}</span>
        </button>
      ))}
    </div>
  );
}
