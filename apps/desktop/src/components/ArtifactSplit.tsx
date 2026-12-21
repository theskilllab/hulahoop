import type { ReactNode } from "react";
import "./ArtifactSplit.css";

/** The artifacts table beside the open artifact, on a tablet. */
export default function ArtifactSplit({ list, detail }: { list: ReactNode; detail: ReactNode | null }) {
  return (
    <div className={detail ? "asplit" : "asplit nodetail"}>
      <div className="asplit-list">{list}</div>
      {detail ? <div className="asplit-detail">{detail}</div> : null}
    </div>
  );
}
