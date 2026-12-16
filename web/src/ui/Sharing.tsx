// The marks shared chats and projects carry (docs/app-protocol.md), and starting an agent in a shared project.
import { ArrowLeftRight, Users } from "lucide-react";
import type { ProjectGroup } from "../kit/models";
import { type SharedFrom, inputBlocked } from "../kit/sharing";
import * as kit from "../kit/rust";
import { store, useApp } from "../model/store";
import { cx } from "./common";

/** A chat or project another person shares: two people and their name, as iOS shows it, dimmed while their Vendetta is out of reach. */
export function SharedMark({ shared, className }: { shared?: SharedFrom; className?: string }) {
  if (!shared) return null;
  const down = shared.state !== "linked";
  const title = kit.sharingAccessibility(shared.by, !down);
  return (
    <span className={cx("shared-mark", down && "is-down", className)} title={title} aria-label={title} role="img">
      <Users size={11} fill="currentColor" aria-hidden />
      <span className="shared-mark__by">{shared.by}</span>
    </span>
  );
}

/**
 * A project's name as its list shows it, as iOS's group mark: a shared one by its own name with its
 * sharer's mark beside it. `title` is its key in the list.
 */
export function ProjectName({ title, group, className }: { title: string; group?: ProjectGroup; className?: string }) {
  const state = useSharedState(group);
  return (
    <>
      <span className={className}>{group?.sharedBy ? group.name : title}</span>
      {group?.sharedBy && <SharedMark shared={{ by: group.sharedBy, state: state ?? "linked" }} className="project__shared" />}
    </>
  );
}

/** In place of the composer, why a shared chat takes no input. */
export function SharedInputLine({ shared }: { shared: SharedFrom }) {
  const why = inputBlocked(shared);
  if (!why) return null;
  return (
    <div className={cx("shared-line", shared.state !== "linked" && "is-down")} role="status">
      <ArrowLeftRight size={14} aria-hidden />
      <span>{why}</span>
    </div>
  );
}

/** Whether a shared project's sharer is in reach, as its chats last said. */
function useSharedState(group?: { id: string; sharedBy?: string }): SharedFrom["state"] | undefined {
  return useApp((s) => (group?.sharedBy ? Object.values(s.state.topics).find((t) => t.group === group.id && t.shared)?.shared?.state : undefined));
}

/**
 * How a project's New agent or + behaves: one's own opens the usual dialog
 * (`own`); a shared one starts an agent at the sharer's while their Vendetta is
 * linked (`start`), and offers nothing while it is out of reach or not known yet.
 */
export function useSharedStart(group?: { id: string; name: string; sharedBy?: string }): { own: true } | { own: false; start?: () => void } {
  const state = useSharedState(group);
  if (!group?.sharedBy) return { own: true };
  if (state !== "linked") return { own: false };
  return { own: false, start: () => void store.createAgent({ project: group.name, cwd: "", group: group.id }) };
}
