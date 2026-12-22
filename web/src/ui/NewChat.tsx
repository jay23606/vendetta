// New agent: the message box with, under its text, where the agent starts and what it runs on as one row of
// quiet choices. Start starts an agent with the text as its first message; To Master sends it to the Master's
// chat instead.
import { Camera, ChevronDown, Crown, ImagePlus, Paperclip, Plus, Search } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { readPaste } from "../kit/clipboard";
import { type Choice, type LaunchProject, choiceArgs, sandboxProvider, sandboxProviders, defaultProject, idleWords, keepChoice, launchKey, launchProjects, launchWhere, sharedProjects, modelProblem, providerChoices, rankProjects, teamArg } from "../kit/launch";
import { withDraft } from "../kit/forward";
import { Recorder, type VoiceNote } from "../model/recorder";
import { readLocal, writeLocal } from "../model/storage";
import { type Outgoing, store, useApp } from "../model/store";
import { Button, Menu, Spinner, Switch, providerName, useMenu } from "./common";
import { AttachmentTray, RecordingBar, VoiceButton, attachAll, prepareFiles } from "./Composer";
import { PhotoEditor } from "./PhotoEditor";
import { FormatBar, RichField, type RichFieldHandle } from "./RichField";
import { PlacePicker } from "./Places";
import { HOST, placeNote, shownPlace, startsThere } from "../kit/places";
import { harnessVerdict, useAllowedPick, useLoginPick } from "./loginPick";
import { placementNotes } from "../kit/placement";
import { ChoicePicker, teamDefaults } from "./TeamChoices";
import { HostPick, LoginMenu, MenuButton, ProjectOption, ProjectSquare, ProviderMenu, usePlaceWords } from "./picks";
import { finePointer } from "./viewport";

const DRAFT = "newChatDraft";
/** The project list's tallest, and its distance from its button and the window's edge. */
const PANEL = 420;
const GAP = 8;

/**
 * `draft`, from a page's New agent, leads the first message, before what was
 * left typed here; `project` is picked when it is one of the list's.
 */
export function NewChat({ project: from, place: startOn, draft, inTeam, onClose }: { project?: string; /** The place picked to begin with, where the project has it. */ place?: string; draft?: string; inTeam?: string; onClose: () => void }) {
  const listed = useApp((s) => s.projects);
  const groups = useApp((s) => s.state.groups);
  const shared = useMemo(() => sharedProjects(groups), [groups]);
  const projects = useMemo(() => (listed || shared.length ? launchProjects(listed ?? [], shared) : undefined), [listed, shared]);
  const options = useApp((s) => s.launchOptions);
  const online = useApp((s) => s.link.kind === "online");
  const harnesses = useApp((s) => s.harnesses);
  const voiceOn = useApp((s) => s.state.transcription);
  // The Master's chat as the list shows it: the most recently active of them, as an
  // owner with older, exited Master chats has several.
  const master = useApp((s) => s.masterTopic);
  // The manager whose team it joins.
  const lead = useApp((s) => (inTeam ? s.state.topics[inTeam]?.title : undefined));

  const [text, setText] = useState(() => withDraft(readLocal(DRAFT, ""), draft));
  const [attachments, setAttachments] = useState<Outgoing[]>([]);
  /** The attached photo open in the editor, by its place. */
  const [editing, setEditing] = useState<number>();
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const [ephemeral, setEphemeral] = useState(false);
  const [kind, setKind] = useState<"agent" | "manager">("agent");
  const [provider, setProvider] = useState<string>(() => readLocal("newAgentProvider", ""));
  const [choice, setChoice] = useState<Choice>({ model: "", effort: "" });
  const [teamPick, setTeamPick] = useState<Choice>({ model: "", effort: "" });
  /** The place picked for the project; none is its default. */
  const [placePick, setPlacePick] = useState(startOn);
  const [pickingPlace, setPickingPlace] = useState(false);
  const [busy, setBusy] = useState<"start" | "master" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [cancelling, setCancelling] = useState(false);
  const field = useRef<RichFieldHandle>(null);
  const dialog = useRef<HTMLDialogElement>(null);
  const photos = useRef<HTMLInputElement>(null);
  const camera = useRef<HTMLInputElement>(null);
  const files = useRef<HTMLInputElement>(null);
  const attachMenu = useMenu();
  const recorderRef = useRef<Recorder>(null);
  if (!recorderRef.current) {
    recorderRef.current = new Recorder();
    recorderRef.current.onChange = () => store.changed();
  }
  const recorder = recorderRef.current;
  const recording = useApp(() => recorder.active);

  useEffect(() => {
    store.refreshProjects();
    dialog.current?.showModal();
    // The keyboard comes up with the field, as on iOS.
    field.current?.focus();
    return () => void recorder.finish(true);
  }, [recorder]);
  // Asked on every opening, as on iOS: a new model may have come since.
  useEffect(() => {
    if (online) void store.refreshLaunchOptions();
  }, [online]);
  useEffect(() => writeLocal(DRAFT, text), [text]);

  const project = (picked !== undefined ? projects?.find((p) => launchKey(p) === picked) : undefined) ?? (projects ? defaultProject(projects, from) : undefined);
  // Another project starts on its own default.
  const projectKey = project && launchKey(project);
  const placed = useRef(projectKey);
  useEffect(() => {
    if (placed.current && placed.current !== projectKey) setPlacePick(undefined);
    placed.current = projectKey;
  }, [projectKey]);
  // Where it starts: a shared project and one with no record list no places.
  const place = shownPlace(project, placePick);
  const placeRefuses = !!place && !startsThere(place, !!project?.chats);
  const sandboxOnly = (p: LaunchProject) => !!p.group || store.launchPlace(p.name) === "sandbox";
  const inSandbox = !!project && sandboxOnly(project);
  // In a sandbox, the chosen harness when sandboxes run it, else one they do.
  const chosenProvider = inSandbox ? (sandboxProvider(harnesses, provider, options?.default_provider) ?? "") : provider;
  const offered = providerChoices(options, chosenProvider);
  // What the place denies, by its name; this worker's own is `host`. The login it starts on, and the models offered: that login's.
  const placeKey = place?.place ?? HOST;
  const { hostOf } = usePlaceWords();
  const host = project && hostOf(place, project.name).name;
  const { row, login, choices, pick: pickLogin, arg: loginArg, reset: resetLogin } = useLoginPick(options, placeKey, offered, host);
  const managing = kind === "manager";
  const problem = modelProblem(choice.model) ?? (managing ? modelProblem(teamPick.model) : undefined);
  const after = idleWords(options?.ephemeral_after_ms ?? 30 * 60_000);
  const filled = !!text.trim() || attachments.length > 0;
  // Photos and files go with a new agent's first message, never a manager's request; voice goes with both.
  const uploading = useApp((s) => s.creatingUpload);
  const takesFiles = !managing;
  const filesRefused = attachments.length > 0 && !takesFiles;

  /** Picks harness `value`; one the place moved to is not remembered as the owner's. */
  const changeProvider = (value: string, remember = true) => {
    // A harness the place refuses takes no pick, wherever a control lets it through.
    if (!inSandbox && harnessVerdict(options, placeKey, value).denied && !harnessVerdict(options, placeKey, provider).denied) return;
    const next = providerChoices(options, value);
    setChoice(keepChoice(choice, choices, next));
    setTeamPick(keepChoice(teamPick, choices, next));
    setProvider(value);
    // Another harness starts on its own default login.
    resetLogin();
    if (remember) writeLocal("newAgentProvider", value);
  };
  // A place that denies the chosen harness moves the pick to one it allows; a model of another login is dropped.
  const harnessDenied = useAllowedPick({ options, harnesses, place: placeKey, provider, active: !inSandbox, changeProvider: (p) => changeProvider(p, false), offered, choices, login, model: choice.model, clearModel: () => setChoice({ ...choice, model: "" }) });
  // What the place refuses, harnesses first, then the chosen harness's logins; none in a sandbox project.
  const notes = inSandbox ? [] : placementNotes(options, placeKey, provider, providerName, host);
  /** Under the choices: what starting there brings about first, or why it cannot. */
  const starts = place && project ? placeNote(place, project.name, !!project.chats) : undefined;
  /** Why nothing starts there as chosen, typed or spoken. */
  const runsHere = providerName(provider || options?.default_provider || "");
  const refused = !project ? "Choose a project first" : placeRefuses ? starts : harnessDenied ? notes.find((n) => n.startsWith(runsHere)) : problem;
  const canStart = filled && !refused && busy === null && !filesRefused;

  const finish = () => {
    writeLocal(DRAFT, "");
    onClose();
  };

  const start = async (voice?: VoiceNote) => {
    if (!project || busy !== null || (!voice && !filled)) return;
    if (refused) return setError(refused);
    setBusy("start");
    setError(null);
    const typed = text.trim();
    // Sent: the draft goes, and comes back only if the start is refused.
    writeLocal(DRAFT, "");
    const where = { ...launchWhere(project, placePick), ...(ephemeral ? { ephemeral: true } : {}), ...(inTeam ? { inTeam } : {}) };
    const runs = { provider: chosenProvider || undefined, ...choiceArgs(choice), ...(inSandbox ? {} : loginArg) };
    const outcome =
      managing
        ? await store.createAgent({ ...where, ...runs, manager: true, members: [], task: voice ? undefined : typed, team: teamArg(choices?.provider, teamPick), voice })
        : await store.createAgent({ ...where, ...runs, prompt: typed || undefined, attachments: attachments.length ? attachments : undefined, voice });
    setBusy(null);
    if (outcome.kind === "failed") {
      writeLocal(DRAFT, text);
      return setError(outcome.message);
    }
    finish();
  };

  const toMaster = (voice?: VoiceNote) => {
    if (!master || busy !== null) return;
    if (voice) store.sendVoice(master, voice);
    else {
      if (!filled) return;
      store.send(text, master, undefined, attachments);
    }
    store.show({ kind: "topic", topic: master });
    finish();
  };

  const onNote = useCallback((note: VoiceNote) => void start(note), [start]);

  const attach = async (list: File[]) => {
    const prepared = await prepareFiles(list, attachments.length);
    setAttachments((a) => attachAll(a, prepared));
  };

  const toMessage = () => field.current?.focus();

  return (
    <dialog
      ref={dialog}
      className="new-chat"
      aria-label={managing ? "New manager" : "New agent"}
      onCancel={(event) => {
        event.preventDefault();
        // Escape closes an open menu first, never the screen behind it.
        if (recording || dialog.current?.querySelector("[role=menu], .project-menu__panel")) return;
        onClose();
      }}
      onPaste={(event) => {
        // Photos and files pasted anywhere here attach; the field takes the text.
        const pasted = readPaste(event.clipboardData);
        if (!pasted.files.length) return;
        event.preventDefault();
        void attach(pasted.files);
      }}
    >
      <div className="new-chat__panel">
        <header className="new-chat__head">
          <h2>
            <MenuButton
              label="Type"
              value={managing ? "Manager" : "Agent"}
              shown={managing ? "New manager" : "New agent"}
              className="new-chat__type"
              items={[
                { label: "Agent", detail: "Does what you ask itself", selected: !managing, onSelect: () => setKind("agent") },
                { label: "Manager", detail: "Runs a team of agents in the project", selected: managing, onSelect: () => setKind("manager") },
              ]}
            />
          </h2>
          {inTeam && (
            <p className="new-chat__team" data-testid="new-chat-in-team">
              Joins {lead ?? "the manager"}’s team
            </p>
          )}
          <span className="new-chat__spacer" />
          <span className="new-chat__ephemeral">
            {ephemeral ? <span role="status">Deletes after {after} idle</span> : <span aria-hidden>Ephemeral</span>}
            <Switch checked={ephemeral} label="Ephemeral" onChange={setEphemeral} />
          </span>
          {/* While it starts, the screen may close: the agent still gets its message once ready. */}
          <Button variant="ghost" size="sm" onClick={onClose} disabled={recording}>
            {busy === "start" ? "Close" : "Cancel"}
          </Button>
        </header>
        {attachments.length > 0 && (
          <AttachmentTray
            attachments={attachments}
            onRemove={(i) => {
              setAttachments((a) => a.filter((_, j) => j !== i));
              setEditing(undefined);
            }}
            onEdit={setEditing}
          />
        )}
        {editing !== undefined && attachments[editing]?.kind === "photo" && (
          <PhotoEditor
            photo={attachments[editing]}
            onCancel={() => setEditing(undefined)}
            onDone={(edited) => {
              // In its place, as the chat composer does.
              const at = editing;
              setAttachments((a) => a.map((x, j) => (j === at ? edited : x)));
              setEditing(undefined);
            }}
          />
        )}
        <div className="new-chat__editor">
          {recording ? (
            <RecordingBar recorder={recorder} cancelling={cancelling} />
          ) : (
            <RichField
              ref={field}
              className="new-chat__field"
              value={text}
              onChange={setText}
              label={managing ? "Request" : "First message"}
              placeholder={managing ? "What should the team get done?" : "What should it do?"}
              onKeyDown={(event) => {
                // Enter starts it, as Enter sends in a chat; Shift+Enter is a new line.
                if (event.key === "Enter" && !event.shiftKey && !event.nativeEvent.isComposing) {
                  event.preventDefault();
                  if (canStart) void start();
                }
              }}
            />
          )}
        </div>
        <div className="new-chat__choices">
          <ProjectPicker projects={projects} chosen={project} runs={(p) => !sandboxOnly(p) || !provider || sandboxProviders(harnesses).includes(provider)} onPick={(p) => setPicked(launchKey(p))} />
          {project && <HostPick project={project} place={place} sandbox={inSandbox} onOpen={() => setPickingPlace(true)} />}
          <div className="new-chat__agent" role="group" aria-label="Agent">
            <ProviderMenu chosen={chosenProvider} options={options} harnesses={harnesses} sandbox={inSandbox} place={placeKey} onChange={changeProvider} />
            {!inSandbox && row && row.length > 1 && <LoginMenu row={row} login={login} onPick={pickLogin} />}
            {choices && <ChoicePicker key={choices.provider} quiet provider={choices} choice={choice} onChange={setChoice} onModelEnter={toMessage} />}
          </div>
          {managing && choices && (
            <div className="new-chat__team-row" role="group" aria-label="Its team">
              <span className="new-chat__whose" aria-hidden>
                Its team runs on
              </span>
              <ChoicePicker key={`team-${choices.provider}`} quiet provider={choices} choice={teamPick} onChange={setTeamPick} onModelEnter={toMessage} names={{ model: "Team model", effort: "Team effort" }} defaults={teamDefaults(choices, options, project?.name)} />
            </div>
          )}
        </div>
        <div className="new-chat__notes">
          {starts && (
            <p className={placeRefuses ? "new-chat__where is-refused" : "new-chat__where"} role={placeRefuses ? "alert" : undefined}>
              {starts}
            </p>
          )}
          {notes.length > 0 && (
            <div className="placement" data-testid="new-chat-placement">
              {notes.map((note) => (
                <p key={note}>{note}</p>
              ))}
            </div>
          )}
          {busy === "start" && uploading !== undefined && <p role="status">Uploading {Math.floor(uploading * 100)}%</p>}
          {busy === "start" && uploading === undefined && text.trim() && !managing && <p>It gets your message once it is ready.</p>}
          {filesRefused && <p className="new-chat__refused">A manager’s request is text or a voice note: remove the attachments, or start an Agent.</p>}
          {error && (
            <p className="new-chat__error" role="alert">
              {error}
            </p>
          )}
        </div>
        <footer className="new-chat__foot">
          {/* A manager's request is text or a voice note, as on iOS. */}
          {takesFiles && <Button variant="ghost" label="Attach" icon={<Plus size={18} />} onClick={attachMenu.fromButton} disabled={recording} />}
          <FormatBar field={field} className="new-chat__format" />
          <span className="new-chat__spacer" />
          {/* Always there for an agent, waiting for something to send. */}
          {master && !managing && !inTeam && (
            <Button variant="ghost" className="new-chat__master" icon={<Crown size={15} />} onClick={() => toMaster()} disabled={!filled || busy !== null || recording} title="Send this to the Master’s chat instead">
              To Master
            </Button>
          )}
          {/* A voice note goes alone: with something typed or attached the mic waits. */}
          {(voiceOn || recording) && (
            <span className="new-chat__mic">
              <VoiceButton waits={recording ? undefined : busy !== null ? "It is starting" : filled ? "A voice note goes alone: clear the message to record one" : refused} recorder={recorder} onNote={onNote} cancelling={cancelling} setCancelling={setCancelling} />
            </span>
          )}
          <Button variant="primary" className="new-chat__start" busy={busy === "start"} disabled={!canStart || recording} onClick={() => void start()} label={busy === "start" ? "Starting" : project ? `Start the ${managing ? "manager" : "agent"} in ${project.name}` : "Start"} title={`Start the ${managing ? "manager" : "agent"} (Enter)`}>
            Start
          </Button>
        </footer>
      </div>
      <input ref={photos} type="file" accept="image/*,video/*" multiple hidden onChange={(e) => void attach([...(e.target.files ?? [])]).then(() => (e.target.value = ""))} />
      <input ref={files} type="file" multiple hidden onChange={(e) => void attach([...(e.target.files ?? [])]).then(() => (e.target.value = ""))} />
      <input ref={camera} type="file" accept="image/*" capture="environment" hidden aria-label="Take a photo" onChange={(e) => void attach([...(e.target.files ?? [])]).then(() => (e.target.value = ""))} />
      {attachMenu.at && (
        <Menu
          at={attachMenu.at}
          within={dialog.current}
          onClose={attachMenu.close}
          items={[
            { label: "Photos", icon: <ImagePlus size={15} />, onSelect: () => photos.current?.click() },
            ...(finePointer() ? [] : [{ label: "Camera", icon: <Camera size={15} />, onSelect: () => camera.current?.click() }]),
            { label: "File", icon: <Paperclip size={15} />, onSelect: () => files.current?.click() },
          ]}
        />
      )}
      {pickingPlace && project && place && (
        <PlacePicker project={project} chosen={place.place} onPick={(picked) => setPlacePick(picked === project.defaultPlace ? undefined : picked)} onClose={() => setPickingPlace(false)} />
      )}
    </dialog>
  );
}

/** The project's choice: its name in the row, its list searchable when long, opening where there is room. */
function ProjectPicker({ projects, chosen, runs, onPick }: { projects?: LaunchProject[]; chosen?: LaunchProject; runs: (p: LaunchProject) => boolean; onPick: (p: LaunchProject) => void }) {
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const [active, setActive] = useState(0);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const projectsError = useApp((s) => s.projectsError);
  const harnesses = useApp((s) => s.harnesses);
  const found = useMemo(() => rankProjects(projects ?? [], query), [projects, query]);
  const long = (projects?.length ?? 0) > 7;
  useEffect(() => {
    if (!open) return;
    const away = (event: PointerEvent) => {
      if (!panel.current?.contains(event.target as Node) && !button.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", away);
    return () => document.removeEventListener("pointerdown", away);
  }, [open]);
  // Below its button, or above where more of the window is free.
  useLayoutEffect(() => {
    if (!open || !panel.current || !button.current) return;
    const at = button.current.getBoundingClientRect();
    const height = window.visualViewport?.height ?? window.innerHeight;
    const below = height - at.bottom - GAP * 2;
    const above = at.top - GAP * 2;
    const up = below < PANEL && above > below;
    panel.current.classList.toggle("is-up", up);
    panel.current.style.maxHeight = `${Math.min(PANEL, up ? above : below)}px`;
  }, [open]);
  useEffect(() => {
    panel.current?.querySelector(".is-active")?.scrollIntoView({ block: "nearest" });
  }, [active]);
  const pick = (p: LaunchProject) => {
    onPick(p);
    setOpen(false);
    setQuery("");
  };
  return (
    <div className="project-menu">
      <button ref={button} type="button" className="pick pick--project" aria-haspopup="listbox" aria-expanded={open} aria-label={`Project: ${chosen?.name ?? "none"}`} onClick={() => setOpen(!open)}>
        {chosen && <ProjectSquare project={chosen.name} />}
        <span className="pick__value">{chosen?.name ?? (!projects ? "Projects…" : projects.length ? "Choose a project" : "No projects yet")}</span>
        <ChevronDown size={12} className="pick__chevron" aria-hidden />
      </button>
      {open && (
        <div
          ref={panel}
          className="project-menu__panel"
          onKeyDown={(e) => {
            if (e.key === "Escape") {
              e.preventDefault();
              e.stopPropagation();
              setOpen(false);
              button.current?.focus();
            }
          }}
        >
          {long && (
            <span className="search">
              <Search size={15} aria-hidden />
              <input
                autoFocus
                value={query}
                placeholder="Find a project"
                aria-label="Find a project"
                onChange={(e) => {
                  setQuery(e.target.value);
                  setActive(0);
                }}
                onKeyDown={(e) => {
                  if (e.key === "ArrowDown" || e.key === "ArrowUp") {
                    e.preventDefault();
                    setActive((i) => Math.max(0, Math.min(found.length - 1, i + (e.key === "ArrowDown" ? 1 : -1))));
                  } else if (e.key === "Enter" && found[active] && runs(found[active])) {
                    e.preventDefault();
                    pick(found[active]);
                  }
                }}
              />
            </span>
          )}
          <div className="project-menu__list" role="listbox" aria-label="Projects">
            {!projects && (projectsError ? <p className="project-picker__none">{projectsError}</p> : <Spinner label="Loading projects" />)}
            {projects && !projects.length && <p className="project-picker__none">No projects yet.</p>}
            {projects && projects.length > 0 && !found.length && <p className="project-picker__none">No project matches “{query.trim()}”.</p>}
            {found.map((p, i) => (
              <ProjectOption key={launchKey(p)} project={p} query={query} harnesses={harnesses} runs={runs(p)} active={i === active && long} chosen={chosen === p} onPick={() => pick(p)} />
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
