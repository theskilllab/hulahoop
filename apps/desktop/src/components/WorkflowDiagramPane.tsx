import type { WorkflowSection } from "../api";
import Icon from "../Icon";
import { H, W, cut, type layout } from "../workflowLayout";
import { applyBody, sectionOf, type Editable } from "../workflowSource";
import DiagramPane from "./DiagramPane";
import Inspector from "./WorkflowInspector";

/** The reading pane of the Workflow screen: the inspector for the selected status, the diagram, the checks and the transitions table. */
export default function WorkflowDiagramPane({
  sections,
  diagram,
  checks,
  shown,
  names,
  selected,
  source,
  onSelect: setSelected,
  onEdit: edit,
  onChange: change,
}: {
  sections: WorkflowSection[];
  diagram: ReturnType<typeof layout>;
  checks: { level: "bad" | "warn"; message: string }[];
  shown: WorkflowSection | undefined;
  names: string[];
  selected: string | null;
  source: string;
  onSelect: (title: string | null) => void;
  onEdit: (title: string, mutate: (state: Editable) => Editable) => void;
  onChange: (next: string, remember?: boolean) => void;
}) {
  return (
    <section className="wf-out" aria-label="Diagram preview">
      {shown ? (
        <Inspector
          section={shown}
          names={names}
          onToggle={(label) =>
            edit(shown.title, (state) => {
              const any = label === "Any agent" || label === "Any idle agent";
              if (any) return { ...state, any: !state.any, people: false };
              if (label === "You" || label === "human") {
                return { ...state, people: !state.people };
              }
              const named = state.agents.filter((name) => name.toLowerCase() !== label.toLowerCase());
              const has = named.length !== state.agents.length;
              return {
                ...state,
                agents: has ? named : [...state.agents, label],
                any: has ? state.any : false,
              };
            })
          }
          onMove={(index, patch) =>
            edit(shown.title, (state) => ({
              ...state,
              moves: state.moves.map((move, i) => (i === index ? { ...move, ...patch } : move)),
            }))
          }
          onAdd={() =>
            edit(shown.title, (state) => ({
              ...state,
              moves: [...state.moves, { to: sections[0]?.title ?? "Backlog", when: "" }],
            }))
          }
          onRemove={(index) =>
            edit(shown.title, (state) => ({
              ...state,
              moves: state.moves.filter((_, i) => i !== index),
            }))
          }
          onBody={(markdown) => {
            const next = applyBody(source, shown.title, markdown);
            if (next !== source) change(next);
          }}
          onClose={() => setSelected(null)}
          sections={sections}
        />
      ) : null}

      <div className="od-stack tight">
        <DiagramPane
          label="State diagram"
          meta={
            <>
              {sections.length} {sections.length === 1 ? "status" : "statuses"} ·{" "}
              {diagram.edges.length} {diagram.edges.length === 1 ? "transition" : "transitions"}
            </>
          }
          size={sections.length ? { width: diagram.width, height: diagram.height } : null}
        >
          {sections.length ? (
              <svg
                className="wf-svg"
                viewBox={`0 0 ${diagram.width} ${diagram.height}`}
                role="img"
                aria-label={`Workflow diagram with ${sections.length} statuses and ${diagram.edges.length} transitions`}
              >
                <defs>
                  <marker
                    id="wf-arrow"
                    viewBox="0 0 10 10"
                    refX="9"
                    refY="5"
                    markerWidth="7"
                    markerHeight="7"
                    orient="auto-start-reverse"
                  >
                    <path d="M1 1.5L9 5L1 8.5z" fill="currentColor" />
                  </marker>
                </defs>
                {diagram.edges.map((edge, i) => (
                  <g key={`${edge.from}-${edge.to}-${i}`}>
                    <path
                      className={edge.back ? "wf-edge back" : "wf-edge"}
                      d={edge.path}
                      markerEnd="url(#wf-arrow)"
                    />
                    <path
                      className="wf-hit"
                      d={edge.path}
                      onClick={() => setSelected(edge.from)}
                      role="button"
                      tabIndex={0}
                      aria-label={`Edit the move from ${edge.from} to ${edge.to}`}
                    />
                    {edge.label ? (
                      <text className="wf-lab" x={edge.label.x} y={edge.label.y} textAnchor="middle">
                        <title>{edge.when ?? ""}</title>
                        {edge.label.text}
                      </text>
                    ) : null}
                  </g>
                ))}
                {diagram.nodes.map((node) => {
                  const held = sectionOf(sections, node.key);
                  const agent =
                    (held?.agents ?? []).length > 0 || Boolean(held?.anyAgent);
                  const final = !(sectionOf(sections, node.key)?.transitions ?? []).length;
                  const sub = agent
                    ? (held?.agents ?? []).join(", ").replace(/@/g, "") || "any agent"
                    : "You";
                  return (
                    <g
                      key={node.key}
                      className={`wf-node${agent ? " ag" : ""}${final ? " end" : ""}${selected === node.key ? " sel" : ""}`}
                      transform={`translate(${node.x} ${node.y})`}
                      onClick={() => setSelected(node.key)}
                      role="button"
                      tabIndex={0}
                      aria-label={`Edit ${node.title}`}
                    >
                      <title>{`${node.title} · ${sub}`}</title>
                      <rect width={W} height={H} rx="10" />
                      <text className="t" x={W / 2} y={sub ? 24 : 34} textAnchor="middle">
                        {cut(node.title, 19)}
                      </text>
                      {sub ? (
                        <text className="s" x={W / 2} y={42} textAnchor="middle">
                          {cut(sub, 26)}
                        </text>
                      ) : null}
                    </g>
                  );
                })}
              </svg>
          ) : (
            <div className="empty">
              <strong>Nothing to draw yet</strong>
              Add a “## Status” heading in WORKFLOWS.md.
            </div>
          )}
        </DiagramPane>
        {sections.length ? (
          <>
            <p className="dim small">
              Not what you meant? Click a status or an arrow to correct it, or edit the file on the left.
            </p>
            <div className="wf-key">
              <span>
                <i className="ag" />
                An agent handles it
              </span>
              <span>
                <i />
                You handle it
              </span>
              <span>
                <i className="end" />
                Final status
              </span>
            </div>
          </>
        ) : null}
      </div>

      <div className="od-stack tight">
        <span className="field-label">Checks</span>
        {checks.length === 0 ? (
          <span className="chip ok">
            <Icon name="check" size={12} />
            No problems found
          </span>
        ) : (
          <ul className="wf-iss">
            {checks.map((check, i) => (
              <li key={i}>
                <span className={check.level === "bad" ? "chip bad" : "chip warn"}>
                  {check.level === "bad" ? "Error" : "Check"}
                </span>
                <span>{check.message}</span>
              </li>
            ))}
          </ul>
        )}
      </div>

      {diagram.edges.length > 0 ? (
        <div className="od-stack tight">
          <span className="field-label">Transitions</span>
          <div className="md-tablewrap">
            <table className="wf-table">
              <thead>
                <tr>
                  <th>From</th>
                  <th>To</th>
                  <th>Handled by</th>
                  <th>When</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {sections.flatMap((section) =>
                  (section.transitions ?? []).map((move, i) => (
                    <tr key={`${section.title}-${move.title}-${i}`}>
                      <td>{section.title}</td>
                      <td>{move.title}</td>
                      <td>{who(section)}</td>
                      <td>{move.when ?? "—"}</td>
                      <td>
                        <button className="linkbtn" onClick={() => setSelected(section.title)}>
                          Edit
                        </button>
                      </td>
                    </tr>
                  )),
                )}
              </tbody>
            </table>
          </div>
        </div>
      ) : null}
    </section>
  );
}

/** Who works a status, as the table prints it. */
function who(section: WorkflowSection): string {
  const agents = (section.agents ?? []).map((name) => name.replace(/@/g, ""));
  if (agents.length > 0) return agents.join(", ");
  return section.anyAgent ? "Any agent" : "You";
}
