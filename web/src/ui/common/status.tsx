// Avatars, agent status marks, team tags, worker/sandbox badges, and row marks.
import { Apple, BellOff, Bookmark, Cloud, Container, Cpu, Crown, FileCog, Flame, Folder, Laptop, Monitor, Server, Terminal, Users } from "lucide-react";
import { type ReactNode, useEffect, useState } from "react";
import type { AgentPlace, AgentSandbox, AgentState, Avatar as ChatAvatar, SandboxState } from "../../kit/models";
import { sandboxDown, stateLabel } from "../../kit/models";
import { reasonText } from "../../kit/projectFiles";
import { deletesIn, initials, limitResets, staleFor } from "../../kit/support";
import { memberNames, memberSpoken, memberTags, teamSize } from "../../kit/teams";
import { store, useApp } from "../../model/store";
import { cx } from "./controls";
import { Menu, type MenuItem, separator, useMenu } from "./dialogs";
import { useBlobUrl } from "./media";
import { StateGlyph, stateTone } from "./quiet";
import { ProviderIcon, colorStyle, colored, useManagerColor, useProjectColor } from "./theme";

/**
 * The chat's picture, or else its initials on a neutral tile (Master's crown),
 * with the state in a corner.
 */
export function Avatar({ name, state, master, size = 40, dim, avatar, team, topic }: { name: string; state?: AgentState; master?: boolean; size?: number; dim?: boolean; avatar?: ChatAvatar; team?: boolean; topic?: string }) {
  const badge = team;
  const emoji = avatar && "emoji" in avatar ? avatar.emoji : undefined;
  const fallback = master ? <Crown size={size * 0.44} strokeWidth={1.75} /> : <span style={{ fontSize: size * 0.36 }}>{initials(name)}</span>;
  return (
    <span className={cx("avatar", master && "avatar--master", emoji && "avatar--emoji", dim && "is-dim", badge && "has-team")} style={{ width: size, height: size }} aria-hidden>
      {emoji ? (
        <span className="avatar__emoji" style={{ fontSize: size * 0.55 }}>
          {emoji}
        </span>
      ) : avatar && "image" in avatar ? (
        <AvatarImage id={avatar.image} fallback={fallback} />
      ) : (
        fallback
      )}
      {state && !badge && <StateGlyph state={state} size={Math.max(11, size * 0.38)} />}
      {badge && <TeamBadge state={state} topic={topic} />}
    </span>
  );
}

/** A manager's team badge at its avatar's bottom corner: coloured by its state, reusing one icon for both. */
function TeamBadge({ state, topic }: { state?: AgentState; topic?: string }) {
  const size = useApp((s) => (topic ? teamSize(s.state, topic) : undefined));
  const tone = state ? stateTone[state] : "quiet";
  const detail = state && state !== "idle" ? stateLabel[state].toLowerCase() : undefined;
  const label = detail ? `Manager, ${detail}` : "Manager";
  const title = size === undefined ? label : `Manager of ${size} agent${size === 1 ? "" : "s"}${detail ? `, ${detail}` : ""}`;
  return (
    <span
      className={cx("q-mark__team", `tone-${tone}`, state === "team_working" && "is-team-working", state === "running" && "is-running", state === "starting" && "is-starting")}
      role="img"
      aria-label={label}
      title={title}
    >
      <Users size={9} fill="currentColor" strokeWidth={1.5} aria-hidden />
    </span>
  );
}

/** A picture filling the circle, fetched once and cached; the initials while it loads or when it cannot be shown. */
function AvatarImage({ id, fallback }: { id: string; fallback: ReactNode }) {
  const { url } = useBlobUrl(id);
  const [broken, setBroken] = useState<string>();
  if (!url || url === broken) return fallback;
  return <img className="avatar__image" src={url} alt="" draggable={false} onError={() => setBroken(url)} />;
}

/** A chat's own picture before its title, the same wherever its title shows. Nothing stands in for a missing one. */
export function ChatPicture({ avatar, size = 18, className }: { avatar?: ChatAvatar; size?: number; className?: string }) {
  if (!avatar) return null;
  return (
    <span className={cx("chat-picture", className)} style={{ width: size, height: size, fontSize: size * 0.72 }} aria-hidden>
      {"emoji" in avatar ? avatar.emoji : <AvatarImage id={avatar.image} fallback={null} />}
    </span>
  );
}

/** A muted agent's mark beside its name: nothing about it notifies the owner, but for its alerts. */
export function MutedMark({ className }: { className?: string }) {
  return (
    <span className={cx("muted-mark", className)} role="img" aria-label="Muted" title="Muted: no notifications but its alerts">
      <BellOff size={12} aria-hidden />
    </span>
  );
}

/** A kept conversation's mark beside its name: auto-delete never removes it. */
export function KeptMark({ className }: { className?: string }) {
  return (
    <span className={cx("kept-mark", className)} role="img" aria-label="Kept" title="Kept: never deleted automatically">
      <Bookmark size={12} aria-hidden />
    </span>
  );
}

/** An ephemeral conversation's mark beside its name: it goes once idle for the server's time. */
export function EphemeralMark({ className }: { className?: string }) {
  return (
    <span className={cx("ephemeral-mark", className)} role="img" aria-label="Ephemeral" title="Ephemeral: deleted after a while idle">
      <Flame size={12} aria-hidden />
    </span>
  );
}

/** What a chat waiting to reload for new tools says. */
export const RELOAD_WORDS = { label: "Updating tools when idle", title: "Updating tools when idle: its session reloads for the new tools it was given" };

/** How long a member's reference names its manager; shorter when it names two. */
const MEMBER_REFERENCE = 18;
const MEMBER_REFERENCE_OF_TWO = 14;

/** Where the last press went down, before a touch screen moves it onto something it can press. */
let pressedAt: { x: number; y: number } | undefined;
if (typeof window !== "undefined") window.addEventListener("pointerdown", (e) => (pressedAt = { x: e.clientX, y: e.clientY }), true);

/** Whether a point lies on a member tag's drawn glyph or names: its separator and the room around them are the row's. */
function onDrawnTag(tag: HTMLElement, point: { x: number; y: number }): boolean {
  return [...tag.querySelectorAll(".team-tag__glyph, .team-tag__names")].some((part) => {
    const r = part.getBoundingClientRect();
    return point.x >= r.left && point.x <= r.right && point.y >= r.top && point.y <= r.bottom;
  });
}

/**
 * A member's reference after its name, away from its managers, as on iOS: the
 * team glyph in the first one's colour, "also" beneath another of them, the
 * first two names and how many more; read as "Managed by" or "Also managed by"
 * with every name. `link` makes each name open that manager's chat.
 */
export function MemberTag({ tags, also = false, opens = false, member, className, color }: { tags: [string, string][]; also?: boolean; opens?: boolean; member?: string; className?: string; color?: number }) {
  const menu = useMenu();
  const names = tags.map(([, name]) => name);
  const says = memberSpoken(names, also);
  const limit = tags.length > 1 ? MEMBER_REFERENCE_OF_TWO : MEMBER_REFERENCE;
  // One manager's chat at a tap; several from a short list of their names. Inside a row's link, never the row's.
  const open = (event: React.MouseEvent<HTMLElement> | React.KeyboardEvent<HTMLElement>) => {
    // A press beside the drawn tag, or one a touch screen moved onto it, is the row's.
    if ("clientX" in event && event.detail > 0 && !onDrawnTag(event.currentTarget, pressedAt ?? { x: event.clientX, y: event.clientY })) return;
    event.preventDefault();
    event.stopPropagation();
    if (tags.length === 1) store.show({ kind: "topic", topic: tags[0][0] });
    else {
      // One layer: a confirmation still showing would cover the menu.
      if (store.toast && !store.toast.error && !store.toast.warning) store.dismissToast();
      const box = event.currentTarget.getBoundingClientRect();
      menu.openAt({ x: box.left, y: box.bottom + 4 });
    }
  };
  const editable = useApp((s) => {
    const t = member ? s.state.topics[member] : undefined;
    return !!t && !t.master && !t.declared && !t.shared;
  });
  const content = (
    <>
      <Users size={11} className="team-tag__glyph" fill="currentColor" strokeWidth={1.5} aria-hidden />
      <span className="team-tag__names" aria-hidden>
        {memberNames(names, also, limit)}
      </span>
      <span className="visually-hidden">{says}</span>
    </>
  );
  const classes = cx("team-tag", "team-tag--member", also && "team-also", opens && "is-opening", className, ...colored(color));
  if (!opens)
    return (
      <span className={classes} style={colorStyle(color)} title={says}>
        {content}
      </span>
    );
  return (
    <>
      <span
        className={classes}
        style={colorStyle(color)}
        role="button"
        tabIndex={0}
        aria-haspopup={tags.length > 1 ? "menu" : undefined}
        onClick={open}
        onPointerDown={(e) => onDrawnTag(e.currentTarget, { x: e.clientX, y: e.clientY }) && e.stopPropagation()}
        onKeyDown={(e) => (e.key === "Enter" || e.key === " ") && open(e)}
      >
        {content}
      </span>
      {menu.at && (
        <Menu
          at={menu.at}
          onClose={menu.close}
          title="Open a Manager's Chat"
          items={[
            ...tags.map(([id, name]): MenuItem => ({ label: name, onSelect: () => store.show({ kind: "topic", topic: id }) })),
            ...(editable && member ? [separator, { label: "Managers…", icon: <Users size={15} aria-hidden />, onSelect: () => store.editManagers(member) }] : []),
          ]}
        />
      )}
    </>
  );
}

/**
 * A member's team tag after its name: its managers' names, each but `under`, the
 * manager its row is drawn beneath, where those read "also". `opens` makes the
 * names open a manager's chat, as everywhere but a picker. A manager carries no
 * tag: its avatar's team badge marks it.
 */
export function TeamTags({ topic, under, opens = false, className }: { topic?: string; under?: string; opens?: boolean; className?: string }) {
  // As one string, so the selector's value stays the same between renders.
  const leads = useApp((s) => memberTags(s.state, topic, under).map((t) => `${t.id}\t${t.name}`).join("\n"));
  if (!leads) return null;
  const tags = leads.split("\n").map((line) => line.split("\t") as [string, string]);
  return <MemberTagOf tags={tags} also={!!under} opens={opens} member={topic} className={className} />;
}

function MemberTagOf(props: { tags: [string, string][]; also: boolean; opens: boolean; member?: string; className?: string }) {
  const color = useManagerColor(props.tags[0][0]);
  return <MemberTag {...props} color={color} />;
}

const SANDBOX_DOWN: Record<Exclude<SandboxState, "running">, string> = {
  stopped: "stopped",
  unreachable: "unreachable",
  unavailable: "unavailable",
  updating: "updating",
};
const SANDBOX_TITLE: Record<SandboxState, string> = {
  running: "runs in this project's sandbox",
  stopped: "its sandbox is stopped: resuming the conversation starts it",
  unreachable: "its sandbox is out of reach: the state shown is the last one reported, and it takes no input until the sandbox is back",
  unavailable: "the container runtime cannot be used",
  updating: "its sandbox is being updated to Vendetta's new version: it takes input again once it runs",
};

/**
 * The worker an agent, or a project's agents, run on, while chats run on more than one: each by
 * its icon, its name the label's; a worker the workers list lacks by its name, after a rack.
 */
export function WorkerMark({ workers, unreachable, className, symbol = true }: { workers: readonly { id: string; name: string }[]; unreachable?: boolean; className?: string; symbol?: boolean }) {
  // As one string, so the selector's value stays the same between renders.
  const icons = useApp((s) => workers.map((w) => s.listedWorkerIconOf(w.id) ?? "").join("\n")).split("\n");
  if (!workers.length) return null;
  const list = workers.map((w) => w.name).join(", ");
  const named = workers.filter((_, i) => !icons[i]).map((w) => w.name);
  return (
    <span className={cx("worker-mark", unreachable && "is-down", className)} title={unreachable ? `Runs on ${list}, which can't be reached now` : `Runs on ${list}`} aria-label={`On ${list}${unreachable ? ", unreachable" : ""}`} role="img">
      {workers.map((w, i) => icons[i] && <span key={w.id} className="worker-mark__icon" data-worker={w.name} data-icon={icons[i]}><WorkerGlyph icon={icons[i]} size={12} /></span>)}
      {named.length > 0 && symbol && <Server size={12} aria-hidden />}
      {named.length > 0 && <span className="worker-mark__name">{named.join(", ")}</span>}
      {unreachable && <span className="sandbox-mark__state">unreachable</span>}
    </span>
  );
}

const WORKER_GLYPHS: Record<string, typeof Server> = { linux: Terminal, apple: Apple, desktop: Monitor, laptop: Laptop, server: Server, "raspberry-pi": Cpu, cloud: Cloud };

/** A worker's icon as the kit names it (`workerIcon`): a built-in one's glyph, or the owner's emoji. */
export function WorkerGlyph({ icon, size = 12 }: { icon: string; size?: number }) {
  const Glyph = WORKER_GLYPHS[icon];
  return Glyph ? <Glyph size={size} aria-hidden /> : <span className="worker-glyph__emoji" style={{ fontSize: size }} aria-hidden>{icon}</span>;
}

/**
 * Where an agent runs (#381), quietly: its worker's icon, with a box and its sandbox's name in one;
 * a worker the workers list lacks is named instead (`arch`, `arch/home`) after a rack or a box.
 * The worker's name is the label's.
 */
export function PlaceMark({ place, className, symbol = true }: { place: AgentPlace; className?: string; symbol?: boolean }) {
  const icon = useApp((s) => (place.worker ? s.listedWorkerIconOf(place.worker) : undefined));
  const Icon = place.sandbox ? Container : Server;
  return (
    <span className={cx("place-mark", className)} title={`Runs on ${place.full}`} aria-label={`On ${place.full}`} role="img" data-place={place.short} data-icon={icon}>
      {icon ? (
        <>
          <WorkerGlyph icon={icon} size={12} />
          {place.sandboxName && (
            <>
              <Container size={12} aria-hidden className="place-mark__box" />
              <span className="place-mark__name">{place.sandboxName}</span>
            </>
          )}
        </>
      ) : (
        <>
          {(symbol || place.sandbox) && <Icon size={12} aria-hidden />}
          <span className="place-mark__name">{place.short}</span>
        </>
      )}
    </span>
  );
}

/** An agent in a project sandbox: the sandbox's name, and its state when it is not running, dimmed. */
export function SandboxMark({ sandbox, className, named = true }: { sandbox?: AgentSandbox; className?: string; named?: boolean }) {
  if (!sandbox) return null;
  const down = sandbox.state === "running" ? undefined : SANDBOX_DOWN[sandbox.state];
  return (
    <span className={cx("sandbox-mark", down && "is-down", className)} title={`Sandbox ${sandbox.name}: ${SANDBOX_TITLE[sandbox.state]}`} aria-label={`Sandbox ${sandbox.name}${down ? `, ${down}` : ""}`} role="img">
      <Container size={12} aria-hidden />
      {named && <span className="sandbox-mark__name">{sandbox.name}</span>}
      {down && <span className="sandbox-mark__state">{down}</span>}
    </span>
  );
}

/**
 * An agent its project's vendetta.toml declares: an icon, and "paused" or
 * "failed" while it waits for the owner's Start, or "idle stopped" until a
 * prompt starts it. Failure alone takes colour.
 */
export function DeclaredMark({ declared, state, reason, className }: { declared?: { paused: boolean; idle_stopped?: boolean; failed?: string }; state?: string; reason?: string; className?: string }) {
  if (!declared && !state) return null;
  const shown = state ?? (declared?.failed ? "failed" : declared?.paused ? "paused" : declared?.idle_stopped ? "idle_stopped" : undefined);
  const why = reasonText(reason ?? declared?.failed);
  const title = `Declared in its project’s vendetta.toml: it always runs, a stop pauses it${shown === "paused" ? ". Paused: Start runs it again" : shown === "idle_stopped" ? ". Stopped while idle: a prompt, schedule, or team update starts it again" : shown === "failed" ? `. Failed${why ? `: ${why}` : ""}. Start runs it again` : ""}`;
  return (
    <span className={cx("team-tag", "declared-mark", shown === "failed" && "is-failed", className)} title={title} role="img" aria-label={`Declared in vendetta.toml${shown && shown !== "running" ? `, ${shown.replace("_", " ")}` : ""}`}>
      <FileCog size={12} aria-hidden />
      {shown && shown !== "running" && <span className="declared-mark__state">{shown.replace("_", " ")}</span>}
    </span>
  );
}

/** When auto-delete removes a stopped conversation, where its state shows; nothing for one it keeps. */
export function DeletesIn({ deletesMs, className }: { deletesMs?: number; className?: string }) {
  const text = deletesIn(deletesMs);
  if (!text) return null;
  return (
    <span className={cx("deletes-in", className)} title={`Vendetta deletes this conversation ${new Date(deletesMs!).toLocaleString()}; its files stay. Keep it to stop that.`}>
      {text}
    </span>
  );
}

/** How long an agent's status has gone unreported, where its state shows; nothing while it is reported. */
export function StaleFor({ staleMs, className }: { staleMs?: number; className?: string }) {
  const text = staleFor(staleMs);
  if (!text) return null;
  return (
    <span className={cx("stale-for", className)} title={`Its status was last reported ${new Date(staleMs!).toLocaleString()}.`}>
      {text}
    </span>
  );
}

/** The time now, again every `every` ms while `on`: for words that count down. */
function useClock(every: number, on: boolean): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!on) return;
    setNow(Date.now());
    const timer = setInterval(() => setNow(Date.now()), every);
    return () => clearInterval(timer);
  }, [every, on]);
  return now;
}

/**
 * A limited chat's state as its row and header say it: "Usage limit · Resets in 2h 10m", the
 * reset words counting down each half minute; "Usage limit" alone while the reset time is unknown.
 */
export function LimitedWords({ resetsMs }: { resetsMs?: number }) {
  const now = useClock(30_000, resetsMs !== undefined);
  const resets = limitResets(resetsMs, now);
  return (
    <span title={resetsMs !== undefined ? `Its provider’s usage limit resets ${new Date(resetsMs).toLocaleString()}.` : "Its provider’s usage limit is reached."}>
      {stateLabel.limited}
      {resets && <span className="limit-resets"> · {resets}</span>}
    </span>
  );
}

/** Unread messages; a muted chat's own count is drawn quiet, and never joins a total. */
/** `text` is the count as the kit words a row's (`rowLook`). */
export function UnreadBadge({ count, muted = false, text }: { count: number; muted?: boolean; text?: string }) {
  if (!count) return null;
  return (
    <span className={cx("badge", muted && "is-muted")} data-count={count} aria-label={`${count} unread${muted ? ", muted" : ""}`}>
      {text ?? (count > 99 ? "99+" : count)}
    </span>
  );
}

/** A short bar in a project's colour before its name; grey while the board has not given it one. */
export function ProjectBar({ project, small = false, className }: { project?: string; small?: boolean; className?: string }) {
  const color = useProjectColor(project);
  return <span className={cx("q-pbar", small && "is-small", className, ...colored(color))} style={colorStyle(color)} aria-hidden />;
}

/** A project's mark: a folder in its colour on a tile tinted with it; grey with no colour known. */
export function ProjectTile({ project, state, className }: { project: string; state?: AgentState; className?: string }) {
  const color = useProjectColor(project);
  return (
    <RowMark state={state} className={cx("q-tile", className, ...colored(color))} style={colorStyle(color)} icon={<Folder size={16} fill="currentColor" strokeWidth={1.5} />} />
  );
}

/**
 * A chat row's host or sandbox icon at the row's right-most end; named on hover and for assistive tech.
 */
export function RowHost({ place, away, sandbox }: { place?: AgentPlace; away?: { id: string; name: string }; sandbox?: AgentSandbox }) {
  const workerId = away?.id ?? place?.worker;
  const icon = useApp((s) => (workerId ? s.listedWorkerIconOf(workerId) : undefined));
  if (away) {
    return (
      <span className="place-mark row__host is-down" role="img" aria-label={`On ${away.name}, unreachable`} title={`Runs on ${away.name}, which can't be reached now`} data-icon={icon}>
        {icon ? <WorkerGlyph icon={icon} size={12} /> : <Server size={12} aria-hidden />}
      </span>
    );
  }
  if (sandboxDown(sandbox)) {
    const down = SANDBOX_DOWN[sandbox!.state as Exclude<SandboxState, "running">];
    return (
      <span className="place-mark row__host is-down" role="img" aria-label={`Sandbox ${sandbox!.name}, ${down}`} title={`Sandbox ${sandbox!.name}: ${SANDBOX_TITLE[sandbox!.state]}`}>
        <Container size={12} aria-hidden />
      </span>
    );
  }
  if (!place) return null;
  const Icon = place.sandbox ? Container : Server;
  return (
    <span className="place-mark row__host" role="img" aria-label={`On ${place.full}`} title={`Runs on ${place.full}`} data-place={place.short} data-icon={icon}>
      {icon ? <WorkerGlyph icon={icon} size={12} /> : <Icon size={12} aria-hidden />}
    </span>
  );
}

/**
 * A row's leading mark: a monochrome icon (or the chat's own picture) in a neutral circle, the state at its corner.
 * With `plain` and nothing to hold, no circle: the state's glyph alone, centred in the same width, so titles line up.
 */
export function RowMark({ state, icon, dim, children, className, plain = false, style }: { state?: AgentState; icon?: ReactNode; dim?: boolean; children?: ReactNode; className?: string; plain?: boolean; style?: React.CSSProperties }) {
  const inner = children ?? icon;
  return (
    <span className={cx("q-mark", dim && "is-dim", plain && !inner && "is-plain", className)} style={style} aria-hidden>
      <span className="q-mark__circle">
        {inner ?? (state && <StateGlyph state={state} size={13} />)}
      </span>
      {inner && state && (
        <span className="q-mark__state">
          <StateGlyph state={state} size={11} />
        </span>
      )}
    </span>
  );
}

/**
 * A chat's row avatar status: coloured ring around the avatar for state, one small harness logo
 * chip at the bottom-right, dimmed picture when muted, and dimmed mark when inactive.
 */
function RowStatusMark({
  state,
  tone: given,
  error,
  dim,
  muted,
  provider,
  className,
  children,
}: {
  state?: AgentState;
  tone?: string;
  error?: boolean;
  dim?: boolean;
  muted?: boolean;
  provider?: string;
  className?: string;
  children: ReactNode;
}) {
  const effectiveState = state ?? "exited";
  const tone = error ? "alarm" : (given ?? stateTone[effectiveState]);
  const label = error ? "Failed" : stateLabel[effectiveState];
  const showRing = !!state || !!error;
  const showHarness = !!provider;
  return (
    <span className={cx("q-mark", "chat-mark", dim && "is-dim", muted && "is-muted", showRing && `tone-${tone}`, className)}>
      <span className="q-mark__circle" aria-hidden>
        {children}
      </span>
      {showRing && (
        <span
          className={cx("q-mark__ring", `tone-${tone}`, !error && state === "team_working" && "is-team-working", !error && state === "running" && "is-running", !error && state === "starting" && "is-starting")}
          role="img"
          aria-label={label}
          title={label}
        />
      )}
      {showHarness && (
        <span className="q-mark__chip">
          <ProviderIcon provider={provider} size={9} />
        </span>
      )}
    </span>
  );
}

/**
 * An agent's avatar in rows and chat headers: its picture or emoji, else the Master's crown,
 * else its initials, framed by its coloured state ring and optional bottom-right harness chip.
 */
export function ChatMark({
  state,
  tone,
  error,
  name,
  master,
  avatar,
  dim,
  provider,
  muted,
}: {
  state?: AgentState;
  /** Its ring's tone, as the kit's row model says (`RowLook.tone`); else the state's. */
  tone?: string;
  error?: boolean;
  name?: string;
  master?: boolean;
  avatar?: ChatAvatar;
  dim?: boolean;
  provider?: string;
  muted?: boolean;
}) {
  const crown = master ? <Crown size={16} strokeWidth={1.75} /> : undefined;
  const emoji = avatar && "emoji" in avatar ? avatar.emoji : undefined;
  const fallback = crown ?? (name ? <span className="avatar__initials">{initials(name)}</span> : undefined);
  const inner = emoji ? <span className="avatar__emoji">{emoji}</span> : avatar && "image" in avatar ? <AvatarImage id={avatar.image} fallback={fallback} /> : fallback;
  return (
    <RowStatusMark state={state} tone={tone} error={error} dim={dim} muted={muted} provider={provider} className={cx(master && "is-master", avatar && "has-picture")}>
      {inner}
    </RowStatusMark>
  );
}
