import { useCallback, useEffect, useRef, useState } from "react";
import { askLumi, loadLumiMessages, type LumiMessage, type Workspace } from "../api";
import { useBackControl } from "../backControl";
import Icon from "../Icon";
import LumiChips from "../components/LumiChips";
import LumiPill from "../components/LumiPill";
import LumiReply from "../components/LumiReply";
import { LumiReading } from "../components/LumiSources";
import { touches, useReloadOnChange } from "../changes";
import { useLumiUnread } from "../useLumiUnread";

const NONE: LumiMessage[] = [];

/**
 * Lumi, the workspace's assistant: a pill in the corner, a panel over the page,
 * or, on a tablet, a screen of its own in the stage.
 *
 * The conversation lives on the server, so the panel only reads and asks. A
 * question lands at once; the answer is a turn of the workspace's own harness,
 * so the panel polls until the reply row arrives. Lumi changes things only
 * when asked, through the person's own tools, and a reply lists what it did
 * while answering. A routine's report is Lumi speaking first: it is never an
 * answer to the question waiting, and the closed pill counts the unread ones.
 */
export default function Lumi({
  workspace,
  context,
  open,
  onToggle,
  onActed,
  onOpenSettings,
  onOpenIssue,
  onOpenArtifact,
  onOpenRoutine,
  focusMessage = null,
  onFocused,
  back,
  screen = false,
  onUnread,
}: {
  workspace: Workspace;
  /** What the person is looking at: "Task HUL-3", "the board", a screen name. */
  context: string;
  open: boolean;
  onToggle: (open: boolean) => void;
  /** Lumi changed something: the board behind the panel reloads. */
  onActed: () => void;
  /** Opens the settings where a harness is picked; without it Lumi sends the person to their Mac. */
  onOpenSettings?: () => void;
  /** Opens a task Lumi names as a source. */
  onOpenIssue: (id: string) => void;
  /** Opens an artifact Lumi names as a source. */
  onOpenArtifact: (id: string) => void;
  /** Opens a routine Lumi created, on the Routines screen. */
  onOpenRoutine: (id: string) => void;
  /** A message to scroll into view once the panel is open and has it loaded. */
  focusMessage?: string | null;
  /** The message was shown, so the same one can be asked for again. */
  onFocused?: () => void;
  /** The screen Back returns to, on a phone, where Lumi is a full screen; without it Lumi is a panel that grows and collapses. */
  back?: string;
  /** Drawn as a screen in the stage: nothing at all when closed, and no Back, Larger, Collapse or Escape. */
  screen?: boolean;
  /** Told how many reports are unread, for a sidebar that shows the count instead of the pill. */
  onUnread?: (count: number) => void;
}) {
  // Kept with the workspace it was loaded for, so a switch never shows or marks seen the other's.
  const [loaded, setLoaded] = useState<{ workspaceId: string; messages: LumiMessage[] } | null>(null);
  const mine = loaded?.workspaceId === workspace.id ? loaded.messages : null;
  const messages = mine ?? NONE;
  const unread = useLumiUnread(workspace.id, mine, open);
  useEffect(() => {
    onUnread?.(unread.length);
  }, [onUnread, unread.length]);
  const backTo = screen ? undefined : back;
  const panelControls = back === undefined && !screen;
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
      const fresh = await loadLumiMessages(workspace.id);
      setLoaded({ workspaceId: workspace.id, messages: fresh });
      const acted = fresh.filter((m) => m.actions.length > 0).map((m) => m.id);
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
  // A routine card says when its routine was deleted.
  useReloadOnChange(refresh, (change) =>
    touches(change, ["lumi_messages", "runner_jobs", "mcp_calls", "routines"]),
  );

  // A report can land while a question waits; it is not the answer, so the talk ignores it.
  const talk = messages.filter((message) => !message.routineId);
  const asked = talk[talk.length - 1];
  /** The server stores the question at once; a trailing user row means Lumi owes an answer. */
  const thinking = asked?.role === "user";

  const last = messages[messages.length - 1];
  const quickReplies = last?.role === "lumi" && !last.routineId ? last.chips : [];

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

  useBackControl(() => onToggle(false), open && backTo !== undefined);

  if (!open) return screen ? null : <LumiPill unread={unread} onOpen={() => onToggle(true)} />;

  return (
    <aside
      className={screen ? "as-panel as-screen" : wide ? "as-panel wide" : "as-panel"}
      aria-label="Lumi"
      onKeyDown={(event) => {
        if (event.key === "Escape" && !screen) onToggle(false);
      }}
    >
      <div className="as-h">
        {backTo !== undefined ? (
          <button type="button" className="as-back" aria-label={`Back to ${backTo}`} onClick={() => onToggle(false)}>
            <Icon name="back" size={16} />
            {backTo}
          </button>
        ) : null}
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
        {panelControls ? (
          <>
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
          </>
        ) : null}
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
            {onOpenSettings ? (
              <>
                <button className="linkbtn" onClick={onOpenSettings}>
                  Pick one in Settings
                </button>
                .
              </>
            ) : (
              "Pick one in Workspace settings on your Mac."
            )}
          </Bubble>
        )}
        {messages.map((message) =>
          message.role === "user" ? (
            <div key={message.id} className="as-m user">
              <div className="as-c">{message.body}</div>
            </div>
          ) : (
            <LumiReply
              key={message.id}
              message={message}
              chips={message === last ? quickReplies : NO_CHIPS}
              onOpenIssue={onOpenIssue}
              onOpenArtifact={onOpenArtifact}
              onOpenRoutine={onOpenRoutine}
              onUndone={() => void undone()}
              onExpand={() => setWide(true)}
              onPick={(chip) => void send(chip)}
            />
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
              <LumiReading task={asked?.reading ?? null} />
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

const NO_CHIPS: string[] = [];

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
