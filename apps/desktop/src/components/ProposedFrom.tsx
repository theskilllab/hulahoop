import type { ProposalTask } from "../proposals";
import ProposalOrigin from "./ProposalOrigin";
import "./PartOf.css";

/** A task filed from a proposal says, in its first line, who proposed it and from which task. */
export default function ProposedFrom({
  origin,
  onOpen,
}: {
  origin: { proposedBy: string | null; fromTask: ProposalTask | null };
  onOpen: (id: string) => void;
}) {
  return (
    <nav className="crumb" aria-label="Proposed from">
      <ProposalOrigin proposedBy={origin.proposedBy} fromTask={origin.fromTask} onOpenTask={onOpen} />
    </nav>
  );
}
