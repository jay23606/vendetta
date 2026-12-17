// Where a project's agent starts (its places), in the kit's words (`launch`): each place's view
// is asked of the kit once per place and project, then kept.
import * as kit from "./rust";
import type { ProjectSession } from "./support";
import type * as Wire from "./wire";

/** The worker's own place. */
export const HOST = "host";

/** A place as a picker and the new chat show it. */
export interface PlaceView {
  place: string;
  title: string;
  name: string;
  chip: string;
  detail: string;
  note: string;
  status: string;
  starts: boolean;
  sandbox: boolean;
  new_sandbox: boolean;
  glyph: "sandbox" | "laptop" | "desktop";
}

const views = new WeakMap<Wire.ProjectPlace, Map<string, PlaceView>>();

/** `place` for an agent of `project`, Chats when `chats`. */
export function placeView(place: Wire.ProjectPlace, project = "", chats = false): PlaceView {
  let kept = views.get(place);
  if (!kept) views.set(place, (kept = new Map()));
  const key = `${chats ? 1 : 0}${project}`;
  let view = kept.get(key);
  if (!view) {
    view = JSON.parse(kit.launchPlaceView(JSON.stringify(place), project, chats) ?? "null") as PlaceView;
    kept.set(key, view);
  }
  return view;
}

/** A place as a picker names it: a worker by its name, its sandbox "shop on vm"; `host` "This host". */
export const placeTitle = (place: string): string => kit.launchPlaceTitle(place);

/** A project's sandbox, not a host. */
export const isSandbox = (place: Wire.ProjectPlace): boolean => place.kind === "sandbox";

export const placeName = (place: Wire.ProjectPlace, project: string): string => placeView(place, project).name;
export const placeChip = (place: Wire.ProjectPlace, project: string): string => placeView(place, project).chip;
export const placeDetail = (place: Wire.ProjectPlace): string => placeView(place).detail;

/** The places as a picker groups them: hosts, then sandboxes, each in the order given. */
export function placeGroups(places: readonly Wire.ProjectPlace[]): { hosts: Wire.ProjectPlace[]; sandboxes: Wire.ProjectPlace[] } {
  return { hosts: places.filter((p) => !isSandbox(p)), sandboxes: places.filter(isSandbox) };
}

/** Whether an agent of a project, Chats when `chats`, can start there. */
export const startsThere = (place: Wire.ProjectPlace, chats: boolean): boolean => placeView(place, "", chats).starts;

/** The places a project offers: Chats only those that do not refuse, every other project all. */
export const placesOf = (project: ProjectSession): Wire.ProjectPlace[] => (project.chats ? (project.places ?? []).filter((p) => !p.refused) : (project.places ?? []));

/** What starting a project's agent there does, under the new chat's place, or why it cannot. */
export const placeNote = (place: Wire.ProjectPlace, project: string, chats: boolean): string => placeView(place, project, chats).note;

/** What a start there does for a project, Chats when `chats`, or why it cannot. */
export const statusThere = (place: Wire.ProjectPlace, chats: boolean): string => placeView(place, "", chats).status;

/** The place a launch on `chosen` runs on: that one when listed, else the default; none when the record lists none. */
export function placeOf(project: ProjectSession, chosen?: string): Wire.ProjectPlace | undefined {
  const places = placesOf(project);
  return (chosen ? places.find((p) => p.place === chosen) : undefined) ?? places.find((p) => p.place === project.defaultPlace) ?? places[0];
}

/** The project as the kit's `launch` takes it. */
const launchProject = (project: ProjectSession & { group?: string }) =>
  JSON.stringify({ name: project.name, cwd: project.cwd, record: project.id, group: project.group, default_place: project.defaultPlace ?? "", places: placesOf(project), chats: !!project.chats });

/** Whether starting here asks where: one's own record with more than one place; elsewhere a tap starts it at once, Chats on its default (the new chat picks another). */
export const offersPlaces = (project: ProjectSession & { group?: string }): boolean => kit.launchPlaceChoice(launchProject(project))[0] === 1;

/** The place a new agent of the project shows it starts on: none for a shared project, one with no record, or Chats with only this host's. */
export const shownPlace = (project: (ProjectSession & { group?: string }) | undefined, chosen?: string): Wire.ProjectPlace | undefined =>
  project && !project.group && (project.chats ? placesOf(project).length > 1 : !!project.places?.length) ? placeOf(project, chosen) : undefined;

/** What `create` names for an agent: a shared project its name, folder and group; Chats another worker's place; a record its id and a place away from its default; else its name and folder. */
export function createArgs(project: ProjectSession & { group?: string }, chosen?: string): { project?: string; cwd?: string; group?: string; project_id?: string; place?: string } {
  return JSON.parse(kit.launchCreateArgs(launchProject(project), chosen));
}
