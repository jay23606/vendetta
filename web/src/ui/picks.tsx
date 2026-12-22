// What the new chat, the new manager and the pickers of agents draw alike: a choice that opens a menu, the
// harness and its login, a project's row, and an agent's.
import { Check, ChevronDown } from "lucide-react";
import { type ReactNode, useRef } from "react";
import { type LaunchOptions, type LaunchProject, type Login, CHATS_NOTE, defaultLabel, launchableProviders, sandboxOnlyWords, sandboxProviders, shortPath } from "../kit/launch";
import type { RowLogin } from "../kit/placement";
import type { Topic } from "../kit/models";
import { HOST, isSandbox, placeName, placeView, shownPlace, statusThere } from "../kit/places";
import type * as Wire from "../kit/wire";
import { useApp } from "../model/store";
import { ChatPicture, Menu, type MenuItem, MutedMark, PlaceLine, ProviderIcon, StateGlyph, colorStyle, colored, cx, providerName, useMenu, usePlace, useProjectColor } from "./common";
import { harnessVerdict, loginValue } from "./loginPick";
import { highlight } from "./TopicRow";

/** A choice in words with its menu: quiet in a row of them, or with a field's edge under its label (`field`). */
export function MenuButton({ label, value, shown, items, icon, lead, field, disabled, wrong, className }: { label: string; value: string; /** What the button reads, when that is more than the value. */ shown?: string; items: MenuItem[]; icon?: ReactNode; /** A word before the value that says what it is. */ lead?: string; field?: boolean; disabled?: boolean; wrong?: boolean; className?: string }) {
  const menu = useMenu();
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={button} type="button" className={cx("pick", field && "pick--field", wrong && "is-wrong", className)} aria-label={`${label}: ${value}`} aria-haspopup="menu" aria-expanded={menu.open} disabled={disabled} onClick={menu.fromButton}>
        {icon}
        <span className="pick__value">
          {lead && <span className="pick__lead">{lead} </span>}
          {shown ?? value}
        </span>
        <ChevronDown size={12} className="pick__chevron" aria-hidden />
      </button>
      {menu.at && (
        <Menu
          at={menu.at}
          within={button.current?.closest("dialog")}
          title={label}
          items={items}
          onClose={() => {
            menu.close();
            button.current?.focus();
          }}
        />
      )}
    </>
  );
}

/** The harness an agent runs, by its logo and name; one the place refuses is greyed with the reason. */
export function ProviderMenu({ chosen, options, harnesses, sandbox, place, field, disabled, onChange }: { chosen: string; options?: LaunchOptions; harnesses: readonly Wire.Harness[]; sandbox: boolean; place: string; field?: boolean; disabled?: boolean; onChange: (provider: string) => void }) {
  const runs = chosen || options?.default_provider || "";
  const items = (sandbox ? sandboxProviders(harnesses) : ["", ...launchableProviders(options, harnesses)]).map((p): MenuItem => {
    const refused = sandbox ? undefined : harnessVerdict(options, place, p);
    return {
      label: p ? providerName(p) : defaultLabel(options?.default_provider ? providerName(options.default_provider) : undefined),
      icon: p ? <ProviderIcon provider={p} size={14} decorative /> : undefined,
      selected: chosen === p,
      ...(refused?.denied ? { disabled: true, detail: refused.reason } : {}),
      onSelect: () => onChange(p),
    };
  });
  return <MenuButton label="Provider" value={runs ? providerName(runs) : "Default"} icon={runs ? <ProviderIcon provider={runs} size={14} decorative /> : undefined} items={items} field={field} disabled={disabled} />;
}

/** The login the harness runs on. */
export function LoginMenu({ row, login, field, disabled, onPick }: { row: readonly RowLogin[]; login?: Login; field?: boolean; disabled?: boolean; onPick: (value: string) => void }) {
  return (
    <MenuButton
      label="Login"
      lead={field ? undefined : "Login"}
      value={row.find((l) => loginValue(l) === loginValue(login))?.label ?? "None allowed here"}
      field={field}
      disabled={disabled}
      items={row.map((l) => ({
        label: l.label,
        selected: loginValue(l) === loginValue(login),
        ...(!l.allowed ? { disabled: true, detail: l.reason } : {}),
        onSelect: () => onPick(loginValue(l)),
      }))}
    />
  );
}

/** A place in words: a host by its name, a sandbox by its own; `short` for one still to be made, where the project already shows. */
export function usePlaceName(): (place: Wire.ProjectPlace, project: string, short?: boolean) => string {
  const own = useApp((s) => (s.pairedWorker ? s.workerNameOf({ id: s.pairedWorker, name: "" }) : undefined));
  return (place, project, short) => (place.place === HOST && own ? own : short && isSandbox(place) && placeView(place, project).new_sandbox ? placeView(place, project).chip : placeName(place, project));
}

/** A project's colour, as the one small square before its name. */
export function ProjectSquare({ project }: { project: string }) {
  const color = useProjectColor(project);
  return <span className={cx("dash-square", ...colored(color))} style={colorStyle(color)} aria-hidden />;
}

/** Where a project's agents start and its folder there; for Chats and a shared one, what stands in for them. */
function ProjectWhere({ project, query }: { project: LaunchProject; query: string }) {
  const nameOf = usePlaceName();
  if (project.chats) return <>{CHATS_NOTE}</>;
  if (project.by) return <>Shared by {project.by}</>;
  const place = shownPlace(project);
  const folder = shortPath(project.cwd);
  // Its folder is another host's while the one it starts on has none.
  const elsewhere = !!place && !place.checkout && !query.trim();
  return (
    <>
      {place && `${nameOf(place, project.name, true)}${folder || elsewhere ? " · " : ""}`}
      {elsewhere ? statusThere(place, false) : <span className="mono project-option__folder">{highlight(folder, query)}</span>}
    </>
  );
}

/** A project to start in, as a row: its colour and name, then its host and folder. */
export function ProjectOption({ project, query, harnesses, runs, live, busy, chosen, selected, active, id, disabled, children, onPoint, onPick }: {
  project: LaunchProject;
  query: string;
  harnesses: readonly Wire.Harness[];
  /** Whether it runs the chosen harness. */
  runs: boolean;
  /** Its agents at work or ready now. */
  live?: number;
  busy?: boolean;
  chosen: boolean;
  /** What assistive tech hears as picked; `chosen` when absent. */
  selected?: boolean;
  active: boolean;
  id?: string;
  disabled?: boolean;
  /** At its end, in the check's place. */
  children?: ReactNode;
  onPoint?: () => void;
  onPick: () => void;
}) {
  const only = `Its sandbox runs ${sandboxOnlyWords(harnesses)}`;
  return (
    <button
      type="button"
      role="option"
      id={id}
      aria-selected={selected ?? chosen}
      aria-busy={busy || undefined}
      tabIndex={id ? -1 : undefined}
      className={cx("item project-option", active && "is-active", chosen && "is-chosen")}
      disabled={disabled || !runs}
      title={runs ? undefined : only}
      onMouseMove={onPoint}
      onClick={onPick}
    >
      <span className="item__lead">
        <ProjectSquare project={project.name} />
      </span>
      <span className="item__body">
        <span className="item__line">
          <span className="item__title project-option__name">{highlight(project.name, query)}</span>
          {!!live && <span className="item__end">{live === 1 ? "1 agent" : `${live} agents`}</span>}
        </span>
        <span className="item__sub">{runs ? <ProjectWhere project={project} query={query} /> : only}</span>
      </span>
      {children ?? (chosen && <Check size={15} className="item__check" aria-hidden />)}
    </button>
  );
}

/** An agent in a picker, as the list draws it: its state, title and where it runs. `end` stands at the title's right, `says` on a line beneath it. */
export function AgentPick({ topic, title, end, says, className }: { topic: Topic; title: ReactNode; end?: ReactNode; says?: ReactNode; className?: string }) {
  const parts = usePlace(topic);
  const recorded = useApp((s) => (topic.provider ? undefined : s.history?.find((e) => e.topic === topic.id)?.provider));
  return (
    <>
      <span className="item__lead">
        <StateGlyph state={topic.state} size={16} />
      </span>
      <span className="item__body">
        <span className="item__line item__line--agent">
          <ChatPicture avatar={topic.avatar} />
          <span className={cx("item__title", className)}>{title}</span>
          {topic.muted && <MutedMark />}
          {end && <span className="item__end">{end}</span>}
        </span>
        {says}
        <PlaceLine parts={parts} provider={topic.provider ?? recorded} className="item__sub" />
      </span>
    </>
  );
}
