// A project's places, as iOS shows them: the choice of one in the new chat, the sheet that
// picks another, and the rows both that sheet and the project's settings list.
import { Check, ChevronDown, Container } from "lucide-react";
import { useState } from "react";
import { PROJECT_COLOR_NAMES, projectColor } from "../kit/colors";
import { store } from "../model/store";
import { HOST, isSandbox, placeDetail, placeGroups, placeTitle, placesOf, startsThere, statusThere } from "../kit/places";
import type { ProjectSession } from "../kit/support";
import type * as Wire from "../kit/wire";
import { Button, Dialog, cx, useDark, useProjectColor } from "./common";
import { usePlaceName } from "./picks";

/** Where the agent starts, by its host's or sandbox's name; it opens the project's places. */
export function PlaceButton({ project, place, field, onOpen }: { project: ProjectSession; place: Wire.ProjectPlace; field?: boolean; onOpen: () => void }) {
  const nameOf = usePlaceName();
  return (
    <button type="button" className={cx("pick", field && "pick--field", !startsThere(place, !!project.chats) && "is-wrong")} onClick={onOpen} aria-haspopup="dialog" aria-label={`Place: ${placeTitle(place.place)}`}>
      {isSandbox(place) && <Container size={13} aria-hidden />}
      <span className="pick__value">{nameOf(place, project.name, true)}</span>
      <ChevronDown size={12} className="pick__chevron" aria-hidden />
    </button>
  );
}

/**
 * A place as the pickers list it: its name, Default, then where a sandbox is, its system and tags, and its checkout,
 * a clone, or, quietly, why it cannot be picked.
 */
export function PlaceRow({ place, project, isDefault, chosen, onPick, chats = false }: { place: Wire.ProjectPlace; project: string; isDefault: boolean; chosen: boolean; onPick: () => void; chats?: boolean }) {
  const nameOf = usePlaceName();
  const starts = startsThere(place, chats);
  const detail = placeDetail(place);
  return (
    <button type="button" role="option" aria-selected={chosen} className={cx("item place-row", chosen && "is-chosen")} disabled={!starts && !chosen} onClick={onPick}>
      <span className="item__body">
        <span className="item__line">
          <span className="item__title">{nameOf(place, project)}</span>
          {isDefault && <span className="place-row__default">Default</span>}
        </span>
        <span className="item__sub is-prose">
          {detail && <>{detail} · </>}
          <span className="place-row__status">{statusThere(place, chats)}</span>
        </span>
      </span>
      {chosen && <Check size={15} className="item__check" aria-hidden />}
    </button>
  );
}

/** A project's places in their groups: its hosts, then its sandboxes, named only where it has both. */
function PlaceRows({ project, chosen, onPick, label }: { project: ProjectSession; chosen: string; onPick: (place: string) => void; label: string }) {
  const { hosts, sandboxes } = placeGroups(placesOf(project));
  const both = hosts.length > 0 && sandboxes.length > 0;
  const group = (title: string, places: Wire.ProjectPlace[]) =>
    places.length > 0 && (
      <>
        {both && (
          <div className="place-list__group" role="presentation">
            {title}
          </div>
        )}
        <div className="rows" role="presentation">
          {places.map((place) => (
            <PlaceRow key={place.place} place={place} project={project.name} chats={!!project.chats} isDefault={place.place === project.defaultPlace} chosen={place.place === chosen} onPick={() => onPick(place.place)} />
          ))}
        </div>
      </>
    );
  return (
    <div className="place-list" role="listbox" aria-label={label}>
      {group("Hosts", hosts)}
      {group("Sandboxes", sandboxes)}
    </div>
  );
}

/** The project's places, its default first, for a new agent to start on. */
export function PlacePicker({ project, chosen, onPick, onClose }: { project: ProjectSession; chosen: string; onPick: (place: string) => void; onClose: () => void }) {
  return (
    <Dialog title={`Start ${project.name} on`} onClose={onClose} closeLabel="Cancel" className="place-picker">
      <PlaceRows
        project={project}
        chosen={chosen}
        label="Places"
        onPick={(place) => {
          onPick(place);
          onClose();
        }}
      />
      <p className="field__help">Change the default in the project's settings.</p>
    </Dialog>
  );
}

/** A project's name, colour, and default place, as its record keeps them: every app shows the change at once. */
export function ProjectSettings({ project, onClose }: { project: ProjectSession; onClose: () => void }) {
  const listColor = useProjectColor(project.name);
  const dark = useDark();
  const [name, setName] = useState(project.name);
  const [color, setColor] = useState(listColor ?? project.color ?? 0);
  const [place, setPlace] = useState(project.defaultPlace ?? HOST);
  const [saving, setSaving] = useState(false);
  const chats = !!project.chats;
  const changed = (!chats && name.trim() !== project.name) || color !== (listColor ?? project.color ?? 0) || place !== project.defaultPlace;
  const save = async () => {
    setSaving(true);
    const ok = await store.setProject(project, { name: chats ? undefined : name, color, defaultPlace: place });
    setSaving(false);
    if (ok) onClose();
  };
  return (
    <Dialog
      title={chats ? project.name : "Project settings"}
      onClose={onClose}
      className="project-settings"
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" onClick={() => void save()} disabled={!changed || saving || (!chats && !name.trim())}>
            Save
          </Button>
        </>
      }
    >
      {!chats && (
        <label className="field">
          <span className="field__label">Name</span>
          <input value={name} onChange={(e) => setName(e.target.value)} aria-label="Project name" autoCapitalize="none" autoCorrect="off" spellCheck={false} autoComplete="off" />
        </label>
      )}
      <fieldset className="field project-settings__colors">
        <legend className="field__label">Color</legend>
        <div className="color-grid" role="radiogroup" aria-label="Color">
          {PROJECT_COLOR_NAMES.map((label, index) => (
            <button
              key={label}
              type="button"
              role="radio"
              aria-checked={index === color}
              aria-label={label}
              className="swatch-button"
              style={{ "--swatch": projectColor(index, dark) } as React.CSSProperties}
              onClick={() => setColor(index)}
            >
              {index === color && <Check size={14} strokeWidth={3} aria-hidden />}
            </button>
          ))}
        </div>
      </fieldset>
      {placesOf(project).length > 0 && (
        <fieldset className="field">
          <legend className="field__label">Default place</legend>
          <PlaceRows project={project} chosen={place} label="Default place" onPick={setPlace} />
          <p className="field__help">New agents start here unless you pick another place.</p>
        </fieldset>
      )}
    </Dialog>
  );
}
