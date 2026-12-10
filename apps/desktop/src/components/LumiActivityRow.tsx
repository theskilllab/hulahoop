import Icon from "../Icon";
import type { LumiAction } from "../lumiApi";
import { fmtWhen } from "./TaskBits";
import "./LumiActivityRow.css";

/** A change Lumi made on the task, as its own line in the task's activity. */
export default function LumiActivityRow({ action }: { action: LumiAction }) {
  return (
    <li className="act lumi">
      <span className="av lumi" aria-hidden="true">
        <Icon name="spark" size={12} />
      </span>
      <div className="act-b">
        <strong>Lumi, for {action.forMe ? "you" : action.for}</strong>
        <span>· {action.activity}</span>
        <time className="dim">{fmtWhen(action.createdAt)}</time>
      </div>
    </li>
  );
}
