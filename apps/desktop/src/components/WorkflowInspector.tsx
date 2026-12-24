import type { WorkflowSection } from "../api";
import Icon from "../Icon";
import { editable } from "../workflowSource";
import { RichText } from "./prose";

/** What the screen read from one status, and the controls that write a correction back into the file. */
export default function Inspector({
  section,
  sections,
  names,
  onToggle,
  onMove,
  onAdd,
  onRemove,
  onBody,
  onClose,
}: {
  section: WorkflowSection;
  sections: WorkflowSection[];
  names: string[];
  onToggle: (label: string) => void;
  onMove: (index: number, patch: { to?: string; when?: string }) => void;
  onAdd: () => void;
  onRemove: (index: number) => void;
  onBody: (markdown: string) => void;
  onClose: () => void;
}) {
  const state = editable(section);
  const on = (label: string) => {
    if (label === "Any agent" || label === "Any idle agent") return state.any;
    if (label === "You" || label === "human") return state.people;
    return state.agents.some((name) => name.toLowerCase() === label.toLowerCase());
  };
  const chips = ["You", "Any agent", ...names];

  return (
    <div className="wf-insp">
      <div className="od-row">
        <strong className="od-fill">{section.title}</strong>
        <button className="icon-btn" onClick={onClose} aria-label="Close">
          <Icon name="close" size={14} />
        </button>
      </div>

      <div className="od-stack tight">
        <span className="field-label">How this was read</span>
        <p className="small">{say(section)}</p>
      </div>

      <div className="od-stack tight">
        <span className="field-label">What it says</span>
        <RichText
          value={section.body ?? ""}
          onChange={onBody}
          minHeight={90}
          placeholder="Describe what this status means. Markdown is fine."
          ariaLabel={`Prose under ${section.title}`}
        />
      </div>

      <div className="od-stack tight">
        <span className="field-label">Handled by</span>
        <div className="tgl-group" role="group" aria-label="Handled by">
          {chips.map((label) => (
            <button
              key={label}
              type="button"
              className={on(label) ? "tgl on" : "tgl"}
              aria-pressed={on(label)}
              onClick={() => onToggle(label)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      <div className="od-stack tight">
        <span className="field-label">Moves to</span>
        {state.moves.length === 0 ? (
          <span className="dim small">Nowhere yet. This is a final status.</span>
        ) : (
          state.moves.map((move, i) => (
            <div className="wf-row" key={i}>
              <select
                className="select"
                value={move.to}
                onChange={(event) => onMove(i, { to: event.target.value })}
                aria-label="Moves to"
              >
                {sections.map((entry) => (
                  <option key={entry.title} value={entry.title}>
                    {entry.title}
                  </option>
                ))}
                {sections.some((entry) => entry.title === move.to) ? null : (
                  <option value={move.to}>{move.to} (not defined)</option>
                )}
              </select>
              <input
                className="input"
                value={move.when}
                placeholder="When it moves"
                aria-label={`When it moves to ${move.to}`}
                onChange={(event) => onMove(i, { when: event.target.value })}
              />
              <button className="icon-btn" onClick={() => onRemove(i)} aria-label="Remove transition">
                <Icon name="close" size={14} />
              </button>
            </div>
          ))
        )}
        <button className="btn wf-add" onClick={onAdd}>
          <Icon name="plus" size={14} />
          Add transition
        </button>
      </div>
    </div>
  );
}

/** The prototype's plain-language reading of a section, which catches misreadings. */
function say(section: WorkflowSection): string {
  const agents = (section.agents ?? []).map((name) => name.replace(/@/g, ""));
  const by = section.owner === "agent" ? (agents.length ? agents.join(", ") : "an agent") : "you";
  const moves = (section.transitions ?? []).map(
    (move) => `“${move.title}”${move.when ? ` when ${move.when}` : ""}`,
  );
  return `Work in “${section.title}” is handled by ${by}. ${
    moves.length ? `It can move to ${moves.join(", ")}.` : "It is a final status, nothing follows it."
  }`;
}
