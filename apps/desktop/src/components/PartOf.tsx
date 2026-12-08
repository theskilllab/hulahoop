import "./PartOf.css";

/** A sub-task's first line: "Part of <KEY> <title>", a link that opens the parent. */
export default function PartOf({
  parent,
  onOpen,
}: {
  parent: { id: string; key: string; title?: string };
  onOpen: (id: string) => void;
}) {
  return (
    <nav className="crumb" aria-label="Part of">
      <span className="muted">Part of</span>
      <button type="button" className="linkbtn part-of" onClick={() => onOpen(parent.id)}>
        <span className="mono">{parent.key}</span>
        {parent.title ? <span className="truncate"> {parent.title}</span> : null}
      </button>
    </nav>
  );
}
