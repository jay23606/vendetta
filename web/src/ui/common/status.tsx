// A chat's own marks, team tags, the sandbox's, and a project's.
import { Apple, BellOff, Bookmark, Cloud, Container, Cpu, FileCog, Flame, Laptop, Monitor, Server, Terminal, Users } from "lucide-react";
import { useState } from "react";
import type { AgentSandbox, Avatar as ChatAvatar, SandboxState } from "../../kit/models";
import { reasonText } from "../../kit/projectFiles";
import { deletesIn, staleFor } from "../../kit/support";
import { memberNames, memberSpoken, memberTags } from "../../kit/teams";
import { store, useApp } from "../../model/store";
import { cx } from "./controls";
import { Menu, type MenuItem, separator, useMenu } from "./dialogs";
import { useBlobUrl } from "./media";
import { SANDBOX_DOWN } from "./place";
import { colorStyle, colored, useManagerColor } from "./theme";

/** A picture filling its square, fetched once and cached; nothing while it loads or when it cannot be shown. */
function AvatarImage({ id }: { id: string }) {
  const { url } = useBlobUrl(id);
  const [broken, setBroken] = useState<string>();
  if (!url || url === broken) return null;
  return <img className="avatar__image" src={url} alt="" draggable={false} onError={() => setBroken(url)} />;
}

/** A chat's own picture before its title, the same wherever its title shows. Nothing stands in for a missing one. */
export function ChatPicture({ avatar, size = 18, className }: { avatar?: ChatAvatar; size?: number; className?: string }) {
  if (!avatar) return null;
  return (
    <span className={cx("chat-picture", className)} style={{ width: size, height: size, fontSize: size * 0.72 }} aria-hidden>
      {"emoji" in avatar ? avatar.emoji : <AvatarImage id={avatar.image} />}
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

const SANDBOX_TITLE: Record<SandboxState, string> = {
  running: "runs in this project's sandbox",
  stopped: "its sandbox is stopped: resuming the conversation starts it",
  unreachable: "its sandbox is out of reach: the state shown is the last one reported, and it takes no input until the sandbox is back",
  unavailable: "the container runtime cannot be used",
  updating: "its sandbox is being updated to Vendetta's new version: it takes input again once it runs",
};

const WORKER_GLYPHS: Record<string, typeof Server> = { linux: Terminal, apple: Apple, desktop: Monitor, laptop: Laptop, server: Server, "raspberry-pi": Cpu, cloud: Cloud };

/** A worker's icon as the kit names it (`workerIcon`): a built-in one's glyph, or the owner's emoji. */
export function WorkerGlyph({ icon, size = 12 }: { icon: string; size?: number }) {
  const Glyph = WORKER_GLYPHS[icon];
  return Glyph ? <Glyph size={size} aria-hidden /> : <span className="worker-glyph__emoji" style={{ fontSize: size }} aria-hidden>{icon}</span>;
}

/** A project's sandbox: a box, and its state in a word when it is not running. */
export function SandboxMark({ sandbox, className }: { sandbox: AgentSandbox; className?: string }) {
  const down = sandbox.state === "running" ? undefined : SANDBOX_DOWN[sandbox.state];
  return (
    <span className={cx("sandbox-mark", down && "is-down", className)} title={`Sandbox ${sandbox.name}: ${SANDBOX_TITLE[sandbox.state]}`} aria-label={`Sandbox ${sandbox.name}${down ? `, ${down}` : ""}`} role="img">
      <Container size={12} aria-hidden />
      {down}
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
