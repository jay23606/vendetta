// The owner's pins, the same on every device: pinned projects to reorder or unpin, and pinned chats to unpin.
import { ChevronDown, ChevronUp, Folder, GripVertical, MessageSquare, X } from "lucide-react";
import { projectMove } from "../kit/support";
import { store, useApp } from "../model/store";
import { Button, Dialog, cx } from "./common";
import { useReorder } from "./touch";

/** Moves one pinned project to where `next` lists it. */
function reorder(next: string[]) {
  const move = projectMove(store.state.pinned.projects, next);
  if (move) void store.pinProject(move.project, true, move.before);
}

/** Pinned projects: reorder and unpin; pinned chats: unpin. */
export function PinsDialog({ onClose }: { onClose: () => void }) {
  const projects = useApp((s) => s.state.pinned.projects);
  const agents = useApp((s) => s.state.pinned.agents);
  const topics = useApp((s) => s.state.topics);
  const chats = agents.flatMap((id) => (topics[id] ? [topics[id]] : []));
  const step = (index: number, by: number) => {
    const next = projects.slice();
    const [item] = next.splice(index, 1);
    next.splice(index + by, 0, item);
    reorder(next);
  };
  const drag = useReorder(projects, reorder);
  return (
    <Dialog title="Pins" onClose={onClose}>
      <section className="pins">
        <h3>Projects</h3>
        {projects.length === 0 && <p className="muted small">Pin a project from its menu.</p>}
        <ol className={cx(drag.dragging !== undefined && "is-reordering")}>
          {projects.map((id, index) => (
            <li key={id} className={cx("pins__item", drag.dragging === index && "is-lifted")} ref={drag.ref(index)} style={drag.style(index)}>
              <span className="reorder-grip" aria-hidden {...drag.grip(index)}>
                <GripVertical size={15} />
              </span>
              <Folder size={15} aria-hidden />
              <span className="pins__who">
                <span className="pins__name">{id}</span>
              </span>
              <Button variant="ghost" size="sm" label="Move up" icon={<ChevronUp size={15} />} disabled={index === 0} onClick={() => step(index, -1)} />
              <Button variant="ghost" size="sm" label="Move down" icon={<ChevronDown size={15} />} disabled={index === projects.length - 1} onClick={() => step(index, 1)} />
              <Button variant="ghost" size="sm" label="Unpin" icon={<X size={15} />} onClick={() => void store.pinProject(id, false)} />
            </li>
          ))}
        </ol>
      </section>
      <section className="pins">
        <h3>Chats</h3>
        {chats.length === 0 && <p className="muted small">Pin a chat from its menu: it stays first in its project.</p>}
        <ol>
          {chats.map((topic) => (
            <li key={topic.id} className="pins__item pins__chat">
              <MessageSquare size={15} aria-hidden />
              <span className="pins__who">
                <span className="pins__name">{topic.title}</span>
              </span>
              <Button variant="ghost" size="sm" label={`Unpin ${topic.title}`} icon={<X size={15} />} onClick={() => void store.pinAgent(topic.id, false)} />
            </li>
          ))}
        </ol>
      </section>
    </Dialog>
  );
}
