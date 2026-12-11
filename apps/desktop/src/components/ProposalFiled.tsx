import type { ProposalTask } from "../proposals";
import "./ProposalFiled.css";

/** After an accept: the tasks it filed, each a link, until the next decision. */
export default function ProposalFiled({ tasks, onOpenTask }: { tasks: ProposalTask[]; onOpenTask: (id: string) => void }) {
  return (
    <div className="proposal-filed" role="status">
      <span>Filed in Backlog:</span>
      {tasks.map((task) => (
        <button key={task.id} type="button" className="linkbtn mono" title={task.title} onClick={() => onOpenTask(task.id)}>
          {task.key}
        </button>
      ))}
    </div>
  );
}
