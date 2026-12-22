// The owner's pins, the same on every device: pinned projects to reorder or unpin, and pinned chats to unpin.
import { ChevronDown, ChevronUp, GripVertical, X } from "lucide-react";
import { projectMove } from "../kit/support";
import { store, useApp } from "../model/store";
import { Button, ChatPicture, Dialog, SectionLabel, StateGlyph, cx } from "./common";
import { ProjectSquare } from "./picks";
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
        <SectionLabel as="h3" title="Projects" />
        {projects.length === 0 && <p className="field__help">Pin a project from its menu.</p>}
        <ol className={cx("rows", drag.dragging !== undefined && "is-reordering")}>
          {projects.map((id, index) => (
            <li key={id} className={cx("item pins__item", drag.dragging === index && "is-lifted")} ref={drag.ref(index)} style={drag.style(index)}>
              <span className="reorder-grip" aria-hidden {...drag.grip(index)}>
                <GripVertical size={15} />
              </span>
              <ProjectSquare project={id} />
              <span className="item__title pins__name">{id}</span>
              <Button variant="ghost" size="sm" label="Move up" icon={<ChevronUp size={15} />} disabled={index === 0} onClick={() => step(index, -1)} />
              <Button variant="ghost" size="sm" label="Move down" icon={<ChevronDown size={15} />} disabled={index === projects.length - 1} onClick={() => step(index, 1)} />
              <Button variant="ghost" size="sm" label="Unpin" icon={<X size={15} />} onClick={() => void store.pinProject(id, false)} />
            </li>
          ))}
        </ol>
      </section>
      <section className="pins">
        <SectionLabel as="h3" title="Chats" />
        {chats.length === 0 && <p className="field__help">Pin a chat from its menu: it stays first in its project.</p>}
        <ol className="rows">
          {chats.map((topic) => (
            <li key={topic.id} className="item pins__item">
              <StateGlyph state={topic.state} size={16} />
              <ChatPicture avatar={topic.avatar} />
              <span className="item__title pins__name">{topic.title}</span>
              <Button variant="ghost" size="sm" label={`Unpin ${topic.title}`} icon={<X size={15} />} onClick={() => void store.pinAgent(topic.id, false)} />
            </li>
          ))}
        </ol>
      </section>
    </Dialog>
  );
}
