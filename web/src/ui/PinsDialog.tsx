// Reordering and removing pinned projects (chat ordering is synced via manual drag reorder).
import { ChevronDown, ChevronUp, Folder, GripVertical, X } from "lucide-react";
import { store, useApp } from "../model/store";
import { Button, Dialog, cx } from "./common";
import { useReorder } from "./touch";

/** Pinned projects: reorder and unpin. */
export function PinsDialog({ onClose }: { onClose: () => void }) {
  const pins = useApp((s) => s.pins);
  const move = (list: string[], index: number, step: number) => {
    const next = list.slice();
    const [item] = next.splice(index, 1);
    next.splice(index + step, 0, item);
    return next;
  };
  const drag = useReorder(pins.projects, (next) => store.setPins({ ...store.pins, projects: next }));
  return (
    <Dialog title="Pinned projects" onClose={onClose}>
      <section className="pins">
        <h3>Projects</h3>
        {pins.projects.length === 0 && <p className="muted small">Pin a project from its menu.</p>}
        <ol className={cx(drag.dragging !== undefined && "is-reordering")}>
          {pins.projects.map((id, index) => (
            <li key={id} className={cx("pins__item", drag.dragging === index && "is-lifted")} ref={drag.ref(index)} style={drag.style(index)}>
              <span className="reorder-grip" aria-hidden {...drag.grip(index)}>
                <GripVertical size={15} />
              </span>
              <Folder size={15} aria-hidden />
              <span className="pins__who">
                <span className="pins__name">{id}</span>
              </span>
              <Button variant="ghost" size="sm" label="Move up" icon={<ChevronUp size={15} />} disabled={index === 0} onClick={() => store.setPins({ ...pins, projects: move(pins.projects, index, -1) })} />
              <Button variant="ghost" size="sm" label="Move down" icon={<ChevronDown size={15} />} disabled={index === pins.projects.length - 1} onClick={() => store.setPins({ ...pins, projects: move(pins.projects, index, 1) })} />
              <Button variant="ghost" size="sm" label="Unpin" icon={<X size={15} />} onClick={() => store.setPins({ ...pins, projects: pins.projects.filter((x) => x !== id) })} />
            </li>
          ))}
        </ol>
      </section>
    </Dialog>
  );
}
