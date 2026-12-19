// The agent beside its chat on wide screens: its state, and tabs for Changes, Plan, Terminal, Team and
// Usage. Narrow screens show status and terminal in a dialog.
import { AudioLines, Eye, OctagonX, RefreshCw, RotateCw, StopCircle } from "lucide-react";
import { useEffect, useMemo, useRef, useState } from "react";
import { displayName } from "../kit/chatState";
import { sandboxDown, stateLabel, topicPlace, unreachableWorker } from "../kit/models";
import { StartStatus } from "./Start";
import { formatMoment } from "../kit/time";
import { type Inspection, type InspectorView, TERMINAL_PREFIX, store, useApp, voiceModeOn } from "../model/store";
import { Avatar, Button, ChatMark, RuledRow, RuledTable, StateGlyph, type Confirmation, ConfirmDialog, DeletesIn, Dialog, EphemeralMark, KeptMark, LimitedWords, SandboxMark, MutedMark, Spinner, TeamTags, cx } from "./common";
import { ProgressList } from "./Progress";
import { TeamView } from "./TeamView";
import { UsagePanel } from "./Usage";
import { ChangesPane, useChangeRows } from "./InspectorChanges";
import { forceStopConfirmation, restartAgent, useStopControl } from "./chatActions";
import { restartOffered } from "../kit/chatMenu";

/** A read-only copy of an agent's terminal screen. */
export function TerminalView({ text }: { text: string }) {
  const screen = text.startsWith(TERMINAL_PREFIX) && text.includes("\n") ? text.slice(text.indexOf("\n") + 1) : text;
  const ref = useRef<HTMLPreElement>(null);
  useEffect(() => {
    if (ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  }, [screen]);
  return (
    <div className="terminal">
      <p className="terminal__note">
        <Eye size={13} aria-hidden /> Read-only snapshot of the agent’s screen
      </p>
      <pre ref={ref} tabIndex={0} aria-label="Terminal snapshot">
        {screen}
      </pre>
    </div>
  );
}

function InspectionBody({ inspection }: { inspection: Inspection }) {
  if (inspection.reply) return <TerminalView text={inspection.reply.text} />;
  if (inspection.failed) {
    return (
      <div className="inspection-state">
        <p>{inspection.failed}</p>
        <Button size="sm" onClick={() => store.inspect(inspection.topic)}>
          Try again
        </Button>
      </div>
    );
  }
  return (
    <div className="inspection-state" role="status">
      <Spinner /> Asking Vendetta
    </div>
  );
}

export function InspectionDialog() {
  const inspection = useApp((s) => s.inspection);
  if (!inspection) return null;
  return (
    <Dialog
      title="Terminal"
      onClose={() => store.closeInspection()}
      wide
      footer={
        <Button size="sm" icon={<RotateCw size={14} />} onClick={() => store.inspect(inspection.topic)} disabled={!inspection.reply && !inspection.failed}>
          Refresh
        </Button>
      }
    >
      <InspectionBody inspection={inspection} />
    </Dialog>
  );
}

export function Inspector({ topic }: { topic?: string }) {
  const info = useApp((s) => (topic ? s.view.topics[topic] : undefined));
  const list = useApp((s) => s.state.messages[topic ?? ""]);
  const project = useApp((s) => (info?.group ? s.state.groups[info.group]?.name : undefined));
  const name = useApp((s) => (info?.master ? "Master" : displayName(s.state, topic)));
  const voiceOn = useApp(voiceModeOn);
  const inspection = useApp((s) => s.inspection);
  const queue = useApp((s) => (topic ? s.state.queues[topic] : undefined));
  const stopping = useApp((s) => !!topic && s.stopping.has(topic));
  const forcing = useApp((s) => !!topic && s.forceStopping.has(topic));
  const stopControl = useStopControl(info?.stoppingMs);
  const restarting = useApp((s) => !!topic && s.restarting.has(topic));
  // Another worker's out of reach: its last state is no longer known, and it is read-only.
  const away = useApp((s) => !!unreachableWorker(info, s.endpoints));
  const restarts = useMemo(() => !!info && restartOffered(info, away), [info, away]);
  const place = info ? topicPlace(info) : undefined;
  const [confirm, setConfirm] = useState<Confirmation>();
  const progress = useApp((s) => (topic ? s.state.progress[topic] : undefined));
  const mine = inspection && inspection.topic === topic ? inspection : undefined;
  const chosen = useApp((s) => s.inspectorView);
  const { rows: changes } = useChangeRows(topic ?? "", !!info?.manager);
  const hasPlan = !!progress;
  // The tab the owner chose stays as they move between chats, when this chat has it; else Changes when there are
  // changes, then Plan, then Usage.
  const offered = (v: InspectorView) => (v === "changes" ? changes.length > 0 : v === "plan" ? hasPlan : v === "team" ? !info?.master : v === "terminal" ? !away : true);
  // A terminal asked for from anywhere (a starting agent's card) opens its tab.
  const view: InspectorView = mine ? "terminal" : chosen && offered(chosen) ? chosen : changes.length ? "changes" : hasPlan ? "plan" : "usage";
  // Terminal reads the chat now shown.
  useEffect(() => {
    if (!topic || view !== "terminal") return;
    if (store.inspection?.topic !== topic) store.inspect(topic);
  }, [topic, view]);
  const latest = list?.[list.length - 1];

  if (!topic || !info) {
    return (
      <aside className="inspector" aria-label="Details">
        <div className="inspector__card">
          <Avatar name="Vendetta" size={36} />
          <div>
            <h2>Vendetta</h2>
            <p className="muted small">The root chat takes Vendetta’s own commands.</p>
          </div>
        </div>
      </aside>
    );
  }
  return (
    <aside className="inspector" aria-label={`About ${name}`}>
      <div className="inspector__tabs" role="tablist" aria-label="Details">
        {(
          [
            ["changes", "Changes", changes.length || undefined],
            ["plan", "Plan", progress ? `${progress.summary.done}/${progress.summary.total}` : undefined],
            ["terminal", "Terminal", undefined],
            ["team", "Team", undefined],
            ["usage", "Usage", undefined],
          ] as const
        )
          .filter(([id]) => id === "changes" || id === "usage" || offered(id))
          .map(([id, label, count]) => (
            <button key={id} type="button" role="tab" aria-selected={view === id} className={cx("inspector__tab", view === id && "is-on")} onClick={() => store.showInspectorView(id, topic)}>
              {label}
              {count !== undefined && <span className="inspector__tab-count num">{count}</span>}
            </button>
          ))}
      </div>
      <div className="inspector__pane" role="tabpanel">
        {view === "changes" && <ChangesPane rows={changes} />}
        {view === "plan" && progress && (
          <section aria-label="Plan">
            <ProgressList progress={progress} topic={topic} replyable={() => true} />
          </section>
        )}
        {view === "terminal" &&
          (mine ? (
            <section aria-label="Terminal">
              <div className="inspector__pane-actions">
                <Button variant="ghost" size="sm" label="Refresh" icon={<RotateCw size={14} />} onClick={() => store.inspect(topic)} disabled={!mine.reply && !mine.failed} />
              </div>
              <InspectionBody inspection={mine} />
            </section>
          ) : (
            <div className="inspection-state" role="status">
              <Spinner /> Asking Vendetta
            </div>
          ))}
        {view === "team" && !info.master && (
          <section aria-label="Team">
            <TeamView topic={topic} />
          </section>
        )}
        {view === "usage" && <UsagePanel topic={topic} />}
      </div>
      <div className="inspector__card inspector__about">
        <ChatMark name={name} master={info.master} state={info.state} avatar={info.avatar} dim={sandboxDown(info.sandbox)} />
        <div className="inspector__who">
          <h2>
            {name}
            <SandboxMark sandbox={info.sandbox} />
            {info.muted && <MutedMark />}
            {info.kept && <KeptMark />}
            {info.ephemeral && <EphemeralMark />}
          </h2>
          <p className="muted small">
            <TeamTags topic={topic} opens className="line-tag" />
            {project ?? (info.master ? "Your personal agent" : "No project")}
          </p>
        </div>
      </div>
      <RuledTable className="inspector__facts">
        <RuledRow label="State">
          <span className="state-text">
            {away ? (
              "Unreachable"
            ) : info.start ? (
              <StartStatus start={info.start} />
            ) : (
              <>
                <StateGlyph state={info.state} size={8} /> {info.state === "limited" ? <LimitedWords resetsMs={info.limitResetsMs} /> : stateLabel[info.state]}
              </>
            )}
            {!info.start && <DeletesIn deletesMs={info.deletesMs} />}
          </span>
        </RuledRow>
        {place && (
          <RuledRow label="Runs on">
            <span data-testid="inspector-place">{place.full}</span>
          </RuledRow>
        )}
        {latest && (
          <RuledRow label="Last message" mono>
            {formatMoment(new Date(latest.ts))}
          </RuledRow>
        )}
        {queue && (
          <RuledRow label="Queued" mono>
            {queue.items.length}
          </RuledRow>
        )}
      </RuledTable>
      <div className="inspector__actions">
        {voiceOn && !info.start && !away && (
          <Button size="sm" icon={<AudioLines size={15} />} onClick={() => store.startVoiceMode(topic)}>
            Voice
          </Button>
        )}
        {restarts && (
          <Button size="sm" icon={<RefreshCw size={15} />} busy={restarting} onClick={() => void restartAgent(topic!, setConfirm)}>
            Restart
          </Button>
        )}
        {info.state !== "exited" && !info.start && !away && stopControl.phase === "stopping" && (
          <Button size="sm" icon={<StopCircle size={15} />} disabled>
            {stopControl.label}
          </Button>
        )}
        {info.state !== "exited" && !info.start && !away && stopControl.phase === "force_stop" && (
          <Button size="sm" variant="danger" icon={<OctagonX size={15} />} busy={forcing} onClick={() => setConfirm(forceStopConfirmation(topic!))}>
            {stopControl.label}
          </Button>
        )}
        {info.state !== "exited" && !info.start && !away && stopControl.phase === "stop" && (
          <Button
            size="sm"
            icon={<StopCircle size={15} />}
            busy={stopping}
            onClick={() =>
              setConfirm({
                title: "Stop this agent?",
                message: "The agent process exits; its conversation is kept and resumes with your next prompt or from History.",
                confirm: "Stop agent",
                danger: true,
                onConfirm: () => void store.stopAgent(topic),
              })
            }
          >
            Stop
          </Button>
        )}
      </div>
      {confirm && <ConfirmDialog confirmation={confirm} onClose={() => setConfirm(undefined)} />}
    </aside>
  );
}
