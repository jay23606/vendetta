// The `agent` element: the app's own agent card. The plugin sends the overview's
// entry; the card adds what the app holds from the chat (the state glyph, the
// running tool, the team badge, the open question's or approval's answers) and
// the app's own Open chat, Terminal, Stop, and Resume. The plugin's `actions`
// are extra buttons, such as Show team.
import { allows } from "../../kit/sharing";
import { BellOff, ChevronDown, ChevronUp, CornerDownLeft, Folder, FolderPlus, Hand, MessageSquareText, MoreHorizontal, OctagonX, Pin, RotateCcw, SquareTerminal, StopCircle, Trash2 } from "lucide-react";
import { memo, useEffect, useRef, useState } from "react";
import * as chat from "../../kit/chatState";
import { type AgentState, type Choice, type Message, type Topic, toolText, unreachableWorker } from "../../kit/models";
import { type OverviewAgent } from "../../kit/overview";
import { isResolvedMenu, questionCard } from "../../kit/question";
import { isManager, managersOf, teamSize } from "../../kit/teams";
import { type UiAsk, type UiOn, lastReply, teamBadge, todoShare } from "../../kit/ui";
import { store, useApp } from "../../model/store";
import { deleteConfirmation, forceStopConfirmation, resumeConfirmation, stopConfirmation, useChatActions, useStopControl } from "../chatActions";
import { Button, type Confirmation, LimitedWords, Menu, type MenuItem, ProviderIcon, StateGlyph, colorStyle, colored, cx, separator, useMenu, useProjectColor } from "../common";
import { Age } from "./motion";
import { UiIcon } from "./icons";

const COLLAPSE_MS = 250;
/** The gap between cards, which a collapsing card takes with it. */
const CARD_GAP = 8;

/** One of the plugin's extra buttons on a card. */
export interface CardAction {
  label: string;
  icon?: { symbol?: string };
  on: UiOn;
  /** Optional prompt fields / choices shown before running `on`. */
  ask?: UiAsk;
  /** Its place among the node's `actions`, which a plugin call names. */
  item: number;
  /** Its accessible name, `{title}` standing for the agent's. */
  aria?: string;
}

/** The agent's newest full reply message from the store, falling back to `overview`'s `peek`. */
function latestFullReply(messages: Message[] | undefined, agent: Pick<OverviewAgent, "peek" | "detail">): { text: string; fromMessagesOrPeek: boolean } {
  if (messages) {
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i];
      if (m.from !== "agent" || m.kind !== "text") continue;
      const body = m.responses
        ? m.responses.filter((_, idx) => !m.thinking?.includes(idx)).join("\n\n").trim()
        : m.text.trim();
      if (body) return { text: body, fromMessagesOrPeek: true };
    }
  }
  const peekReply = agent.peek?.filter((m) => !m.owner && !m.response && m.text.trim()).at(-1)?.text.trim();
  if (peekReply) return { text: peekReply, fromMessagesOrPeek: true };
  return { text: lastReply(agent), fromMessagesOrPeek: false };
}

// MARK: What a card reads from its chat

/** The chat's open question, among its newest messages. */
function openQuestion(messages: Message[] | undefined): Message | undefined {
  if (!messages) return undefined;
  for (let i = messages.length - 1; i >= Math.max(0, messages.length - 8); i--) {
    const m = messages[i];
    if (m.question && !isResolvedMenu(m)) return m;
  }
  return undefined;
}

const APPROVAL_BUTTON = /^a:[^:]+:(allow|deny)$/;

/** The chat's open permission dialog: the message with its Allow and Deny. */
function openApproval(messages: Message[] | undefined): Message | undefined {
  if (!messages) return undefined;
  for (let i = messages.length - 1; i >= Math.max(0, messages.length - 12); i--) {
    const m = messages[i];
    if (m.buttons.some((row) => row.some((b) => APPROVAL_BUTTON.test(b.data)))) return m;
  }
  return undefined;
}

const buttonOf = (message: Message, answer: "allow" | "deny"): Choice | undefined => message.buttons.flat().find((b) => b.data.endsWith(`:${answer}`) && APPROVAL_BUTTON.test(b.data));

// MARK: Pieces

export function ProjectSquare({ project }: { project: string }) {
  const color = useProjectColor(project);
  return <span className={cx("dash-square", ...colored(color))} style={colorStyle(color)} aria-hidden />;
}

function Todo({ done, total }: { done: number; total: number }) {
  return (
    <span className="dash-todo" title={`${done} of ${total} done`}>
      <span className="dash-todo__track" aria-hidden>
        <span className="dash-todo__fill" style={{ transform: `scaleX(${todoShare({ done, total })})` }} />
      </span>
      <span className="num">
        {done}/{total}
      </span>
    </span>
  );
}

const openChat = (topic?: string) => topic && store.show({ kind: "topic", topic });

/** One answer on a card; `answer` is what the keyboard presses it by. */
function AnswerButton({ answer, filled, title, onClick, children }: { answer: string; filled?: boolean; title?: string; onClick: () => void; children: React.ReactNode }) {
  return (
    <button type="button" className={cx("btn btn--sm dash-answer", filled ? "btn--primary" : "btn--secondary")} data-answer={answer} title={title} onClick={onClick}>
      {children}
    </button>
  );
}

/** A question's options or an approval's two answers, pressed on the card through the app's question path; anything more opens the chat. */
function Answers({ agent, onPressed }: { agent: OverviewAgent; onPressed: () => void }) {
  const question = useApp((s) => (agent.state === "question" && agent.topic ? openQuestion(s.state.messages[agent.topic]) : undefined));
  const approval = useApp((s) => (agent.state === "approval" && agent.topic ? openApproval(s.state.messages[agent.topic]) : undefined));
  const press = (button: Choice | undefined, message: Message) => {
    if (button && store.press(button, message)) onPressed();
  };
  if (approval) {
    return (
      <div className="dash-answers">
        <AnswerButton answer="approve" filled onClick={() => press(buttonOf(approval, "allow"), approval)}>
          Approve
        </AnswerButton>
        <AnswerButton answer="deny" onClick={() => press(buttonOf(approval, "deny"), approval)}>
          Deny
        </AnswerButton>
      </div>
    );
  }
  const card = question ? questionCard(question) : undefined;
  // One question, one pick: the router submits it at once. Anything more is answered in the chat.
  if (question && card && card.submitsOnPick && !card.multi && card.options.length && (card.steps ?? 1) <= 1) {
    const options = [...card.options].sort((a, b) => Number(b.recommended) - Number(a.recommended));
    return (
      <div className="dash-answers">
        {options.map((option, index) => (
          <AnswerButton key={option.button.data} answer={String(index + 1)} filled={option.recommended} title={option.detail} onClick={() => press(option.button, question)}>
            {option.label}
          </AnswerButton>
        ))}
      </div>
    );
  }
  return (
    <div className="dash-answers">
      <Button size="sm" variant="ghost" onClick={() => openChat(agent.topic)} disabled={!agent.topic}>
        Open
      </Button>
    </div>
  );
}

// MARK: The card

export interface CardProps {
  agent: OverviewAgent;
  /** Its node's key: the card's identity, kept as it moves. */
  cardKey: string;
  /** The column it is in (a lane's `id`), which styles it; none outside lanes. */
  lane?: string;
  answers: boolean;
  actions: readonly CardAction[];
  focused: boolean;
  onFocus: (key: string) => void;
  onConfirm: (c: Confirmation) => void;
  onAnswered: (key: string) => void;
  onAction: (action: CardAction) => void;
  onNewAgent?: (project: string) => void;
}

const sameCard = (a: CardProps, b: CardProps) =>
  a.agent === b.agent && a.cardKey === b.cardKey && a.lane === b.lane && a.answers === b.answers && a.actions === b.actions && a.focused === b.focused && a.onFocus === b.onFocus && a.onConfirm === b.onConfirm && a.onAnswered === b.onAnswered && a.onAction === b.onAction && a.onNewAgent === b.onNewAgent;

export const AgentCard = memo(function AgentCard(props: CardProps) {
  const topic = useApp((s) => (props.agent.topic ? s.state.topics[props.agent.topic] : undefined));
  if (topic) return <TopicAgentCard {...props} topic={topic} />;
  return <PlainAgentCard {...props} />;
}, sameCard);

interface BodyProps extends CardProps {
  topic?: Topic;
  /** Builds the chat's menu, when it opens. */
  chatMenuItems?: () => readonly MenuItem[];
  chatDialogs?: React.ReactNode;
}

function TopicAgentCard({ topic, ...props }: CardProps & { topic: Topic }) {
  // A chat row's menu, as the kit gives it; the card's own items go around it.
  const chatActions = useChatActions(topic, props.agent.title, props.onConfirm);
  return <AgentCardBody {...props} topic={topic} chatMenuItems={chatActions.items} chatDialogs={chatActions.dialogs} />;
}

function PlainAgentCard(props: CardProps) {
  return <AgentCardBody {...props} />;
}

function AgentCardBody({ agent, cardKey, lane, answers, actions, focused, onFocus, onConfirm, onAnswered, onAction, onNewAgent, topic, chatMenuItems, chatDialogs }: BodyProps) {
  const ref = useRef<HTMLDivElement>(null);
  const resuming = useApp((s) => agent.state === "exited" && s.resuming.has(agent.conversation_key || agent.id));
  const pinned = useApp((s) => !!agent.topic && s.state.pinned.agents.includes(agent.topic));
  const messages = useApp((s) => (agent.topic ? s.state.messages[agent.topic] : undefined));
  const team = useApp((s) => {
    const t = agent.topic ? s.state.topics[agent.topic] : undefined;
    if (!t) return undefined;
    if (isManager(t)) return teamBadge(true, teamSize(s.state, t.id));
    const first = managersOf(s.state, t.id)[0];
    return first ? teamBadge(false, 0, chat.displayName(s.state, first)) : undefined;
  });
  const menu = useMenu();
  const [replyExpanded, setReplyExpanded] = useState(false);
  const [replying, setReplying] = useState(false);
  const [replyDraft, setReplyDraft] = useState("");
  const state: AgentState = resuming ? "starting" : agent.state;
  const ended = agent.state === "exited";
  const muted = Boolean(topic?.muted ?? agent.muted);
  const live: Topic | undefined = topic && topic.state !== "exited" ? topic : undefined;
  const forcing = useApp((s) => !!live && s.forceStopping.has(live.id));
  const interrupting = useApp((s) => !!live && s.interrupting.has(live.id));
  const away = useApp((s) => !!live && !!unreachableWorker(live, s.endpoints));
  const stopControl = useStopControl(live?.stoppingMs);
  const tool = state === "running" && !!live?.tools?.some((t) => !t.done);
  useEffect(() => {
    if (focused && ref.current && !ref.current.contains(document.activeElement)) {
      ref.current.focus({ preventScroll: true });
      ref.current.scrollIntoView({ block: "nearest", inline: "nearest" });
    }
  }, [focused]);

  const collapse = () => {
    const el = ref.current;
    if (!el) return onAnswered(cardKey);
    el.dataset.collapsing = "1";
    el.style.overflow = "hidden";
    const height = el.offsetHeight;
    const out = el.animate([{ height: `${height}px`, opacity: 1, marginBottom: "0px" }, { height: "0px", opacity: 0, marginBottom: `-${CARD_GAP}px`, paddingTop: "0px", paddingBottom: "0px" }], { duration: COLLAPSE_MS, easing: "ease-out", fill: "forwards" });
    out.onfinish = () => onAnswered(cardKey);
  };

  const canReplyInline = Boolean(live && !live.shared && agent.topic);
  const resume = () =>
    onConfirm(resumeConfirmation({ id: agent.id, provider: agent.provider, project: agent.project, title: agent.title, state: "exited", updatedMs: agent.updated_ms, exited: true, conversationKey: agent.conversation_key, topic: agent.topic, muted, kept: false, ephemeral: false }));
  const replyShowing = !["question", "approval", "limited", "running", "starting"].includes(state);
  const collapsedReply = replyShowing ? lastReply(agent) : "";
  const fullReply = replyShowing ? latestFullReply(messages, agent) : { text: "", fromMessagesOrPeek: false };
  const activeReply = replyExpanded ? fullReply.text || collapsedReply : collapsedReply || fullReply.text;
  const canExpandReply = Boolean(
    activeReply &&
      (replyExpanded ||
        (fullReply.text && fullReply.text !== collapsedReply) ||
        collapsedReply.length > 80 ||
        collapsedReply.includes("\n") ||
        (ended && fullReply.fromMessagesOrPeek)),
  );

  // The card's own items, then its chat's menu, then its project's: as iOS's card.
  const cardExtras: MenuItem[] = [
    ...(agent.topic ? [{ label: "Open Chat", icon: <MessageSquareText size={15} />, onSelect: () => openChat(agent.topic) }] : []),
    ...(canReplyInline ? [{ label: "Reply…", icon: <CornerDownLeft size={15} />, onSelect: () => setReplying(true) }] : []),
    // Its turn, interrupted from the card: a card's own item, as the chat row's menu has none.
    ...(live?.state === "running" && allows(live.shared, "interrupt") && !away ? [{ label: "Interrupt", icon: <Hand size={15} />, disabled: interrupting, onSelect: () => void store.interruptAgent(live.id) }] : []),
    ...(canExpandReply ? [{ label: replyExpanded ? "Hide full reply" : "Read latest reply", icon: replyExpanded ? <ChevronUp size={15} /> : <ChevronDown size={15} />, onSelect: () => setReplyExpanded((v) => !v) }] : []),
    ...(ended && agent.id && !resuming ? [{ label: "Resume", icon: <RotateCcw size={15} />, onSelect: resume }] : []),
    ...actions.map((a) => ({ label: a.label, icon: <UiIcon icon={a.icon} size={15} />, onSelect: () => onAction(a) })),
  ];
  const projectItems: MenuItem[] = agent.project
    ? [
        { label: "Open project", icon: <Folder size={15} />, onSelect: () => store.show({ kind: "project", project: agent.project }) },
        ...(onNewAgent ? [{ label: `New agent in ${agent.project}`, icon: <FolderPlus size={15} />, onSelect: () => onNewAgent(agent.project) }] : []),
      ]
    : [];
  const deleteItems: MenuItem[] = ended && (agent.conversation_key || agent.id)
    ? [
        {
          label: "Delete conversation",
          icon: <Trash2 size={15} />,
          danger: true,
          onSelect: () => onConfirm(deleteConfirmation([{ conversationKey: agent.conversation_key || agent.id, title: agent.title }])),
        },
      ]
    : [];
  const sections = (chatItems: readonly MenuItem[] | undefined): MenuItem[] =>
    [cardExtras, chatItems ? [...chatItems] : [], projectItems, chatItems ? [] : deleteItems]
      .filter((section) => section.length > 0)
      .flatMap((section, index) => (index > 0 ? [separator, ...section] : section));
  // A chat's menu is built only when it opens; it always has items.
  const items = (): MenuItem[] => sections(chatMenuItems?.());
  const hasItems = !!chatMenuItems || items().length > 0;

  let line: React.ReactNode = null;
  if (state === "question") {
    line = (
      <p className="dash-card__line">
        <span className="dash-card__kicker tone-ask-text">Question</span> {agent.detail}
      </p>
    );
  } else if (state === "approval") {
    line = (
      <p className="dash-card__line">
        <span className="dash-card__kicker tone-alarm-text">Approval</span> <code className="dash-card__code">{agent.detail}</code>
      </p>
    );
  } else if (state === "limited") {
    line = (
      <p className="dash-card__line tone-limit-text">
        <LimitedWords resetsMs={live?.limitResetsMs} />
      </p>
    );
  } else if (state === "running" || state === "starting") {
    const text = tool && live?.tools ? toolText(live.tools.filter((t) => !t.done).at(-1)!) : agent.detail;
    if (text) line = <p className={cx("dash-card__line", tool && "is-mono")}>{text}</p>;
  } else if (!ended && activeReply) {
    line = (
      <>
        <p className={cx("dash-card__line", replyExpanded && "is-expanded")}>{activeReply}</p>
        {canExpandReply && (
          <button type="button" className="dash-card__reply-toggle" onClick={() => setReplyExpanded((v) => !v)}>
            {replyExpanded ? "Show less" : "Read more"}
          </button>
        )}
      </>
    );
  } else if (ended && fullReply.fromMessagesOrPeek && fullReply.text) {
    line = (
      <>
        {replyExpanded && <p className="dash-card__line is-expanded">{fullReply.text}</p>}
        <button type="button" className="dash-card__reply-toggle" onClick={() => setReplyExpanded((v) => !v)}>
          {replyExpanded ? "Hide latest reply" : "Read latest reply"}
        </button>
      </>
    );
  }

  const submitReply = (event: React.FormEvent) => {
    event.preventDefault();
    const text = replyDraft.trim();
    if (!text || !agent.topic) return;
    store.send(text, agent.topic);
    setReplyDraft("");
    setReplying(false);
  };

  return (
    <div
      ref={ref}
      className={cx("dash-card", lane ? `is-${lane}` : ended && "is-ended", focused && "is-focused")}
      data-card={cardKey}
      data-lane={lane ?? ""}
      role="group"
      aria-label={agent.title}
      tabIndex={focused ? 0 : -1}
      onFocus={(event) => event.target === event.currentTarget && onFocus(cardKey)}
      onClick={(event) => {
        if ((event.target as Element).closest("button, a, input, form, .dash-reply, .menu-layer")) return;
        onFocus(cardKey);
        if (agent.topic) openChat(agent.topic);
        else if (hasItems) menu.fromContext(event);
      }}
      onContextMenu={hasItems ? menu.fromContext : undefined}
      onPointerDown={hasItems ? menu.fromHold : undefined}
    >
      <div className="dash-card__head">
        <StateGlyph state={state} size={10} />
        <span className="dash-card__title">{agent.title}</span>
        {pinned && (
          <span className="dash-card__mark" title="Pinned" aria-label="Pinned">
            <Pin size={12} aria-hidden />
          </span>
        )}
        {muted && (
          <span className="dash-card__mark" title="Muted" aria-label="Muted">
            <BellOff size={12} aria-hidden />
          </span>
        )}
        <Age ms={agent.updated_ms} />
        {hasItems && (
          <button type="button" className="icon-button dash-card__more" onClick={menu.fromButton} aria-label={`Actions for ${agent.title}`} aria-haspopup="menu">
            <MoreHorizontal size={15} />
          </button>
        )}
      </div>
      {line}
      {!ended && (
        <div className="dash-card__meta">
          {agent.project && (
            <span className="dash-meta is-project">
              <ProjectSquare project={agent.project} />
              <span className="dash-meta__name">{agent.project}</span>
            </span>
          )}
          {agent.provider && (
            <span className="dash-meta">
              <ProviderIcon provider={agent.provider} size={12} />
            </span>
          )}
          {agent.todo && agent.todo.total > 0 && (
            <span className="dash-meta">
              <Todo done={agent.todo.done} total={agent.todo.total} />
            </span>
          )}
          {team && (
            <span className="dash-meta dash-team">
              <span className="dash-meta__name">{team}</span>
            </span>
          )}
          {agent.schedule && (
            <span className="dash-meta dash-schedule" title={`Started by the schedule ${agent.schedule}`}>
              ⏱ <span className="dash-schedule__id dash-meta__name">{agent.schedule}</span>
            </span>
          )}
          <span className="dash-card__actions">
            {canReplyInline && (
              <button type="button" className="icon-button" onClick={() => setReplying((v) => !v)} aria-label={`Reply to ${agent.title}`} title="Reply">
                <CornerDownLeft size={14} />
              </button>
            )}
            {agent.topic && (
              <button type="button" className="icon-button" onClick={() => openChat(agent.topic)} aria-label={`Open ${agent.title}`} title="Open">
                <MessageSquareText size={14} />
              </button>
            )}
            {live && (
              <button type="button" className="icon-button" onClick={() => store.inspect(live.id)} aria-label={`Terminal of ${agent.title}`} title="Terminal">
                <SquareTerminal size={14} />
              </button>
            )}
            {actions.map((a) => (
              <button key={a.label} type="button" className="icon-button" onClick={() => onAction(a)} aria-label={a.aria ? a.aria.replaceAll("{title}", agent.title) : `${a.label}: ${agent.title}`} title={a.label}>
                <UiIcon icon={a.icon} size={14} />
              </button>
            ))}
            {live && !live.shared && !live.master && (
              stopControl.phase === "force_stop" ? (
                <button type="button" className="icon-button" onClick={() => onConfirm(forceStopConfirmation(live.id))} disabled={forcing} aria-label={`Force stop ${agent.title}`} title={stopControl.label}>
                  <OctagonX size={14} />
                </button>
              ) : (
                <button type="button" className="icon-button" onClick={() => onConfirm(stopConfirmation(live))} disabled={stopControl.phase === "stopping"} aria-label={stopControl.phase === "stopping" ? `${stopControl.label}: ${agent.title}` : `Stop ${agent.title}`} title={stopControl.label}>
                  <StopCircle size={14} />
                </button>
              )
            )}
          </span>
        </div>
      )}
      {replying && (
        <form className="dash-reply" onSubmit={submitReply}>
          <input
            type="text"
            className="dash-reply__input"
            aria-label={`Message to ${agent.title}`}
            placeholder={`Reply to ${agent.title}…`}
            value={replyDraft}
            onChange={(event) => setReplyDraft(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.stopPropagation();
                setReplying(false);
              }
            }}
            autoFocus
          />
          <button type="submit" className="btn btn--primary btn--sm" disabled={!replyDraft.trim()}>
            Send
          </button>
        </form>
      )}
      {answers && <Answers agent={agent} onPressed={collapse} />}
      {menu.at && <Menu items={items()} at={menu.at} onClose={menu.close} />}
      {chatDialogs}
    </div>
  );
}
