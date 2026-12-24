import { useEffect, useMemo, useRef, useState } from "react";

import { saveWorkflow, type Agent, type WorkflowDoc } from "../api";
import WorkflowDiagramPane from "../components/WorkflowDiagramPane";
import WorkflowSourcePane from "../components/WorkflowSourcePane";
import PageHeader from "../PageHeader";
import { layout } from "../workflowLayout";
import { apply, editable, sectionOf, type Editable } from "../workflowSource";

/**
 * WORKFLOWS.md, as the prototype draws it: a file pane on the left, and on the right
 * an inspector for whatever is selected, the state diagram, the checks and the
 * transitions table. The source of truth is the text; everything on the right is a
 * reading of it, and every edit is written back into its own section's lines.
 */

type View = "both" | "md" | "diagram";

export default function Workflow({
  workspaceId,
  agents,
  appWorkflow,
  onSaved,
}: {
  workspaceId: string;
  agents: Agent[];
  /** App's copy: the starting document. Null until App has loaded it for this workspace. */
  appWorkflow: WorkflowDoc | null;
  /** Hands App the document the server saved, so its copy is not older than this screen's. */
  onSaved?: (saved: WorkflowDoc) => void;
}) {
  const [doc, setDoc] = useState<WorkflowDoc | null>(appWorkflow);
  const [source, setSource] = useState(appWorkflow?.source ?? "");
  const [view, setView] = useState<View>("both");
  // The file opens as formatted text and keeps a source view, because `Users:`
  // and `Next:` are lines the parser reads and sometimes want typing by hand.
  const [rich, setRich] = useState<boolean>(() => localStorage.getItem("hulahoop.wf-editor") !== "source");
  const [ratio, setRatio] = useState<number>(() => Number(localStorage.getItem("hulahoop.wf-ratio") ?? 0.42));
  const [selected, setSelected] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [busy, setBusy] = useState(false);
  const undo = useRef<string[]>([]);

  const seeded = useRef(appWorkflow !== null);

  // App's copy is taken once, while the screen has none: a later refresh must never
  // replace text a person is typing. Text typed before it arrived stays, as Unsaved.
  useEffect(() => {
    if (seeded.current || appWorkflow === null) return;
    seeded.current = true;
    setDoc(appWorkflow);
    setSource((typed) => (typed === "" ? appWorkflow.source : typed));
  }, [appWorkflow]);

  const sections = useMemo(() => doc?.sections ?? [], [doc]);
  const dirty = doc !== null && source !== doc.source;

  /** Section titles and the agents the document names, for the inspector's chips. */
  const names = useMemo(() => agents.map((agent) => agent.name), [agents]);
  /** One list, so "No problems found" cannot sit beside a warning. */
  const checks = useMemo(() => {
    const list: { level: "bad" | "warn"; message: string }[] = (doc?.errors ?? []).map((message) => ({
      level: "bad" as const,
      message,
    }));
    for (const section of sections) {
      for (const name of section.agents ?? []) {
        if (name.toLowerCase() !== "any" && !names.some((known) => known.toLowerCase() === name.toLowerCase())) {
          list.push({
            level: "warn",
            message: `\`${section.title}\` names \`${name}\`, which is not an agent in this workspace.`,
          });
        }
      }
      const titles = new Set(sections.map((entry) => entry.title));
      for (const move of section.transitions ?? []) {
        if (!titles.has(move.title)) {
          list.push({ level: "bad", message: `\`${section.title}\` moves to \`${move.title}\`, which has no section.` });
        }
      }
    }
    return list;
  }, [doc, sections, names]);

  /** Drag the divider between the file and the diagram. */
  function startResize(event: React.PointerEvent<HTMLDivElement>) {
    const pane = event.currentTarget.parentElement;
    if (!pane) return;
    const box = pane.getBoundingClientRect();
    const move = (pointer: PointerEvent) => {
      const share = Math.min(0.75, Math.max(0.2, (pointer.clientX - box.left) / box.width));
      setRatio(share);
      localStorage.setItem("hulahoop.wf-ratio", String(share));
    };
    const stop = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", stop);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", stop);
  }

  function change(next: string, remember = true) {
    if (remember) undo.current = [...undo.current.slice(-199), source];
    setSource(next);
    setNote("");
  }

  function edit(title: string, mutate: (state: Editable) => Editable) {
    const section = sectionOf(sections, title);
    if (!section) return;
    change(apply(source, title, mutate(editable(section))));
  }

  async function save() {
    setBusy(true);
    setNote("");
    try {
      const saved = await saveWorkflow(workspaceId, source);
      setDoc(saved);
      setSource(saved.source);
      undo.current = [];
      setNote("Saved WORKFLOWS.md");
      onSaved?.(saved);
    } catch (failure) {
      setNote(failure instanceof Error ? failure.message : String(failure));
    } finally {
      setBusy(false);
    }
  }

  const shown = selected ? sectionOf(sections, selected) : undefined;
  const diagram = useMemo(() => layout(sections), [sections]);

  return (
    <section className="screen fill">
      <PageHeader
        title="Workflow"
        subtitle="defined in WORKFLOWS.md"
        actions={
          <>
            {note ? <span className="dim small">{note}</span> : null}
            <div className="seg" role="group" aria-label="Layout">
              {([
                ["both", "Both"],
                ["md", "Markdown"],
                ["diagram", "Diagram"],
              ] as [View, string][]).map(([key, label]) => (
                <button key={key} type="button" aria-pressed={view === key} onClick={() => setView(key)}>
                  {label}
                </button>
              ))}
            </div>
            <button className="primary" disabled={!dirty || busy} onClick={() => void save()}>
              Save
            </button>
          </>
        }
      />

      <div className="wf-body">
        <div
          className={`wf wf-${view}`}
          style={
            view === "both"
              ? { gridTemplateColumns: `minmax(240px, ${ratio}fr) 7px minmax(0, ${1 - ratio}fr)` }
              : undefined
          }
        >
          <WorkflowSourcePane
            doc={doc}
            source={source}
            dirty={dirty}
            rich={rich}
            names={names}
            undo={undo}
            setRich={setRich}
            setSource={setSource}
            setNote={setNote}
            onChange={change}
          />

          {view === "both" ? (
            <div
              className="wf-grip"
              role="separator"
              aria-orientation="vertical"
              aria-label="Resize the file and the diagram"
              onPointerDown={startResize}
            />
          ) : null}

          <WorkflowDiagramPane
            sections={sections}
            diagram={diagram}
            checks={checks}
            shown={shown}
            names={names}
            selected={selected}
            source={source}
            onSelect={setSelected}
            onEdit={edit}
            onChange={change}
          />
        </div>
      </div>
    </section>
  );
}
