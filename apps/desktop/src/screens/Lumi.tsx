import { useCallback, useEffect, useRef, useState } from "react";
import { askLumi, loadLumiMessages, type LumiMessage, type Workspace } from "../api";
import Icon from "../Icon";
import LumiActions from "../components/LumiActions";
import LumiChips from "../components/LumiChips";
import LumiSources, { LumiReading } from "../components/LumiSources";
import { MarkdownView } from "../components/prose";
import { touches, useReloadOnChange } from "../changes";

/**
 * Lumi, the workspace's assistant: a pill in the corner, a panel over the page.
 *
 * The conversation lives on the server, so the panel only reads and asks. A
 * question lands at once; the answer is a turn of the workspace's own harness,
 * so the panel polls until the reply row arrives. Lumi changes things only
 * when asked, through the person's own tools, and a reply lists what it did
 * while answering.
 */
export default function Lumi({
  workspace,
  context,
  open,
  onToggle,
  onActed,
  onOpenSettings,
  onOpenIssue,
  focusMessage = null,
  onFocused,
}: {
  workspace: Workspace;
  /** What the person is looking at: "Task HUL-3", "the board", a screen name. */
  context: string;
  open: boolean;
  onToggle: (open: boolean) => void;
  /** Lumi changed something: the board behind the panel reloads. */
  onActed: () => void;
  onOpenSettings: () => void;
  /** Opens a task Lumi names as a source. */
  onOpenIssue: (id: string) => void;
  /** A message to scroll into view once the panel is open and has it loaded. */
  focusMessage?: string | null;
  /** The message was shown, so the same one can be asked for again. */
  onFocused?: () => void;
}) {
  const [messages, setMessages] = useState<LumiMessage[]>([]);
  const [wide, setWide] = useState(false);
  const [text, setText] = useState("");
  const [failure, setFailure] = useState<string | null>(null);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const inputRef = useRef<HTMLTextAreaElement | null>(null);
  const configured = Boolean(workspace.lumiHarness && workspace.lumiModel);
  // The parent passes a new callback each render; a ref keeps `refresh` stable.
  const onActedRef = useRef(onActed);
  useEffect(() => {
    onActedRef.current = onActed;
  });
  /** Ids of the replies that carry actions; null until the first load. */
  const actedIds = useRef<Set<string> | null>(null);
  useEffect(() => {
    actedIds.current = null;
  }, [workspace.id]);

  const refresh = useCallback(async () => {
    try {
      const loaded = await loadLumiMessages(workspace.id);
      setMessages(loaded);
      const acted = loaded.filter((m) => m.actions.length > 0).map((m) => m.id);
      const known = actedIds.current;
      actedIds.current = new Set(acted);
      // The first load shows what was already done; only a new reply's changes are news.
      if (known && acted.some((id) => !known.has(id))) onActedRef.current();
    } catch {
      // The next change or poll tries again; a blink of staleness beats an error storm.
    }
  }, [workspace.id]);

  useEffect(() => {
    void refresh();
  }, [refresh]);
  // A question is stored as a message and answered by a job; either one changing is news here.
  // Each lookup Lumi makes is a recorded call, and the reading state follows them.
  useReloadOnChange(refresh, (change) =>
    touches(change, ["lumi_messages", "runner_jobs", "mcp_calls"]),
  );

  /** The server stores the question at once; a trailing user row means Lumi owes an answer. */
  const thinking = messages.length > 0 && messages[messages.length - 1].role === "user";

  const last = messages[messages.length - 1];
  const quickReplies = last?.role === "lumi" ? last.chips : [];

  // New words go where the eye already is: the bottom.
  useEffect(() => {
    const body = bodyRef.current;
    if (body) body.scrollTop = body.scrollHeight;
  }, [messages.length, thinking, open]);

  useEffect(() => {
    if (open) setTimeout(() => inputRef.current?.focus(), 0);
  }, [open]);

  // Declared after the scroll to the bottom, so it wins when both run.
  useEffect(() => {
    if (!open || !focusMessage) return;
    const marked = bodyRef.current?.querySelectorAll<HTMLElement>("[data-message-id]") ?? [];
    const target = [...marked].find((node) => node.dataset.messageId === focusMessage);
    if (!target) return;
    target.scrollIntoView({ block: "start" });
    onFocused?.();
  }, [open, focusMessage, messages, onFocused]);

  async function send(question: string) {
    const trimmed = question.trim();
    if (!trimmed || thinking) return;
    setText("");
    setFailure(null);
    try {
      await askLumi(workspace.id, trimmed, context);
      await refresh();
    } catch (cause) {
      setFailure(String(cause instanceof Error ? cause.message : cause));
    }
  }

  async function undone() {
    await refresh();
    onActed();
  }

  if (!open) {
    return (
      <button
        className="as-pill"
        onClick={() => onToggle(true)}
        aria-expanded={false}
        aria-label="Open Lumi"
      >
        <span className="as-ic">
          <Icon name="spark" size={18} />
        </span>
        <span>Ask Lumi</span>
        <kbd>⌘J</kbd>
      </button>
    );
  }

  return (
    <aside
      className={wide ? "as-panel wide" : "as-panel"}
      aria-label="Lumi"
      onKeyDown={(event) => {
        if (event.key === "Escape") onToggle(false);
      }}
    >
      <div className="as-h">
        <span className="av bot">
          <Icon name="spark" size={14} />
        </span>
        <div className="as-who">
          <strong>Lumi</strong>
          <span className="muted as-fine">
            {" "}
            · {workspace.lumiModel ?? "no model yet"}
          </span>
          <div className="muted as-ctx as-fine">
            Looking at: {context}
          </div>
        </div>
        <button
          className="icon-btn"
          onClick={() => setWide(!wide)}
          aria-label={wide ? "Make Lumi smaller" : "Make Lumi larger"}
          title={wide ? "Smaller" : "Larger"}
        >
          <Icon name={wide ? "shrink" : "expand"} size={15} />
        </button>
        <button
          className="icon-btn"
          onClick={() => onToggle(false)}
          aria-label="Collapse Lumi"
          title="Collapse (Esc)"
        >
          <Icon name="chevdown" size={15} />
        </button>
      </div>

      <div className="as-body" ref={bodyRef} role="log" aria-live="polite">
        {configured ? (
          <Bubble>
            Hi, I&apos;m Lumi. Ask about the board, the agents or a task. When you ask me to
            change something I do it at once and show what I changed, with Undo where I can.
            You&apos;re looking at {context}.
          </Bubble>
        ) : (
          <Bubble>
            Lumi has no harness yet, so there is nothing to answer with.{" "}
            <button className="linkbtn" onClick={onOpenSettings}>
              Pick one in Settings
            </button>
            .
          </Bubble>
        )}
        {messages.map((message) =>
          message.role === "user" ? (
            <div key={message.id} className="as-m user">
              <div className="as-c">{message.body}</div>
            </div>
          ) : (
            <div key={message.id} className="as-m bot" data-message-id={message.id}>
              <span className="av bot">
                <Icon name="spark" size={14} />
              </span>
              <div className="as-c">
                <MarkdownView className="as-md" value={message.body} mentions={[]} />
                <LumiActions
                  actions={message.actions}
                  skipped={message.skipped}
                  onOpen={onOpenIssue}
                  onUndone={() => void undone()}
                />
                <LumiSources sources={message.sources} onOpen={onOpenIssue} />
                {message === last && quickReplies.length > 0 ? (
                  <LumiChips chips={quickReplies} onPick={(chip) => void send(chip)} />
                ) : null}
              </div>
            </div>
          ),
        )}
        {messages.length === 0 && configured ? (
          <LumiChips chips={STARTERS} onPick={(chip) => void send(chip)} />
        ) : null}
        {thinking ? (
          <div className="as-m bot">
            <span className="av bot">
              <Icon name="spark" size={14} />
            </span>
            <div className="as-c">
              <LumiReading task={messages[messages.length - 1].reading} />
            </div>
          </div>
        ) : null}
        {failure ? <p className="error">{failure}</p> : null}
      </div>

      <div className="as-in">
        <textarea
          ref={inputRef}
          rows={1}
          placeholder="Ask Lumi…"
          aria-label="Message Lumi"
          value={text}
          disabled={!configured}
          onChange={(event) => {
            setText(event.target.value);
            event.target.style.height = "auto";
            event.target.style.height = `${Math.min(event.target.scrollHeight + 2, 108)}px`;
          }}
          onKeyDown={(event) => {
            if (event.key === "Enter" && !event.shiftKey) {
              event.preventDefault();
              void send(text);
            }
          }}
        />
        <button
          className="primary"
          disabled={!configured || !text.trim() || thinking}
          onClick={() => void send(text)}
        >
          Send
        </button>
      </div>
    </aside>
  );
}

/** What a person new to Lumi might ask first. */
const STARTERS = ["What needs my attention?", "Clean up the board", "Which agent is free?"];

function Bubble({ children }: { children: React.ReactNode }) {
  return (
    <div className="as-m bot">
      <span className="av bot">
        <Icon name="spark" size={14} />
      </span>
      <div className="as-c">
        <div className="as-greeting">{children}</div>
      </div>
    </div>
  );
}
