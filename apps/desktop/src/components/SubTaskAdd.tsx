import { useId, useRef, useState, type KeyboardEvent } from "react";
import type { Issue, IssueSummary, Project } from "../api";
import Icon from "../Icon";
import { createSubTask, detachSubTask, linkSubTask, reorderSubTasks, undoCreatedSubTask } from "../subTaskApi";
import { errorText, suggestions, undoThen, type Suggestion } from "../subTaskPanel";

type Props = {
  /** The parent the field adds to. */
  parent: Pick<Issue, "id" | "key" | "projectId">;
  /** The app's flat task list: what can be linked, and each task's parent and sub-tasks. */
  issues: IssueSummary[];
  projects?: Project[];
  onChanged: () => void | Promise<void>;
  onSaved: (message: string, undo?: () => void) => void;
  onError: (message: string) => void;
};

const pickable = (item: Suggestion | undefined) => Boolean(item) && !(item?.kind === "link" && item.off);

/** The first row from `from` in direction `step` that can be picked, wrapping; -1 when none can. */
function nextPickable(items: Suggestion[], from: number, step: number): number {
  for (let offset = 1; offset <= items.length; offset += 1) {
    const at = (((from + step * offset) % items.length) + items.length) % items.length;
    if (pickable(items[at])) return at;
  }
  return -1;
}

/**
 * The one field that adds a sub-task or links an existing task. A title creates
 * a sub-task; a key or a few words offer the matching open tasks. After a pick
 * the field is empty and keeps focus, so several can be added in a row.
 */
export default function SubTaskAdd({ parent, issues, projects = [], onChanged, onSaved, onError }: Props) {
  const [text, setText] = useState("");
  const [listed, setListed] = useState(false);
  const [active, setActive] = useState(0);
  const input = useRef<HTMLInputElement>(null);
  const picking = useRef(false);
  const listId = useId();

  const items = suggestions(text, parent, issues);
  const current = pickable(items[active]) ? active : nextPickable(items, -1, 1);
  const open = listed && items.length > 0;
  const optionId = (index: number) => `${listId}-${index}`;

  const finish = async (message: string, undo: () => Promise<void>) => {
    setText("");
    setActive(0);
    try {
      await onChanged();
    } catch (cause) {
      onError(errorText(cause));
    }
    input.current?.focus();
    onSaved(message, undo);
  };

  const create = async (title: string) => {
    const created = await createSubTask(parent.id, title);
    await finish(`Added ${created.key} to ${parent.key}`, undoThen(() => undoCreatedSubTask(created.id), onChanged, onError));
  };

  const link = async (task: IssueSummary) => {
    // Read the old parent's order now: after the move, the list no longer has it.
    const orderOf = (id: string) => issues.find((each) => each.id === id)?.subTasks.map((sub) => sub.id);
    const oldOrder = task.parent ? orderOf(task.parent.id) : undefined;
    const { movedFrom } = await linkSubTask(parent.id, task.id);
    const putBack = async () => {
      if (!movedFrom) return detachSubTask(task.id);
      await linkSubTask(movedFrom.id, task.id);
      if (oldOrder) await reorderSubTasks(movedFrom.id, oldOrder);
    };
    const moved = movedFrom ? `, moved from ${movedFrom.key}` : "";
    await finish(`Linked ${task.key} to ${parent.key}${moved}`, undoThen(putBack, onChanged, onError));
  };

  const pick = async (item: Suggestion | undefined) => {
    if (!item || !pickable(item) || picking.current) return;
    picking.current = true;
    try {
      await (item.kind === "new" ? create(item.title) : link(item.task));
    } catch (cause) {
      onError(errorText(cause));
    } finally {
      picking.current = false;
    }
  };

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      if (!items.length) return;
      event.preventDefault();
      setListed(true);
      const next = nextPickable(items, current, event.key === "ArrowDown" ? 1 : -1);
      if (next >= 0) setActive(next);
    } else if (event.key === "Enter") {
      event.preventDefault();
      void pick(items[current]);
    } else if (event.key === "Escape" && text) {
      // The panel closes on an Escape nobody handled; this one only clears the field.
      event.preventDefault();
      setText("");
    }
  };

  return (
    <div className="sub-add">
      <span className="sub-add-ic" aria-hidden="true">
        <Icon name="plus" size={12} />
      </span>
      <input
        ref={input}
        type="text"
        data-sub-task-add
        role="combobox"
        aria-expanded={open}
        aria-controls={listId}
        aria-autocomplete="list"
        aria-activedescendant={open && current >= 0 ? optionId(current) : undefined}
        placeholder="Add or link a sub-task"
        aria-label="Add a new sub-task, or link an existing task by ID or title"
        autoComplete="off"
        spellCheck={false}
        value={text}
        onChange={(event) => {
          setText(event.target.value);
          setActive(0);
          setListed(true);
        }}
        onFocus={() => setListed(true)}
        onBlur={() => setListed(false)}
        onKeyDown={onKeyDown}
      />
      <ul className="sub-sug" id={listId} role="listbox" aria-label="Create or link" hidden={!open}>
        {open
          ? items.map((item, index) => (
              <SuggestionRow
                key={item.kind === "new" ? "new" : item.task.id}
                id={optionId(index)}
                item={item}
                selected={index === current}
                color={item.kind === "link" ? projects.find((project) => project.id === item.task.projectId)?.color : undefined}
                onPick={() => void pick(item)}
              />
            ))
          : null}
      </ul>
    </div>
  );
}

/** One row of the list: "Create “…”", or a task with its project's dot, key, title and tag. */
function SuggestionRow({
  id,
  item,
  selected,
  color,
  onPick,
}: {
  id: string;
  item: Suggestion;
  selected: boolean;
  color: string | undefined;
  onPick: () => void;
}) {
  const off = item.kind === "link" && item.off;
  const className = item.kind === "new" ? "ss-i new" : off ? "ss-i off" : "ss-i";
  return (
    <li
      role="option"
      id={id}
      className={className}
      aria-selected={selected}
      aria-disabled={off || undefined}
      onMouseDown={(event) => {
        // Picking must not take focus from the field: the next sub-task is typed there.
        event.preventDefault();
        if (!off) onPick();
      }}
    >
      {item.kind === "new" ? (
        <>
          <Icon name="plus" size={12} />
          <span className="truncate ss-fill">Create “{item.title}”</span>
          <kbd>↵</kbd>
        </>
      ) : (
        <>
          <span className="dot ss-dot" style={color ? { background: color } : undefined} aria-hidden="true" />
          <span className="mono muted sub-key">{item.task.key}</span>
          <span className="truncate ss-fill">{item.task.title}</span>
          {item.tag ? <span className="ss-tag">{item.tag}</span> : null}
        </>
      )}
    </li>
  );
}
