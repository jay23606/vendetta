// A chat's place in its teams, in the inspector: every manager above it, to the
// top, and for a manager its members beneath, team by team, each opening its chat.
import { ChevronUp, Crown } from "lucide-react";
import { type ChatState, activity, displayName } from "../kit/chatState";
import { unreachableWorker } from "../kit/models";
import { managersOf } from "../kit/teams";
import { ago } from "../kit/words";
import { store, useApp } from "../model/store";
import { PlaceLine, StateGlyph, cx, usePlace } from "./common";
import { useMinute } from "./minute";
import { useRowWords } from "./rowWords";

/** Its managers are the rows above it. */
const NO_MANAGER = ["manager"] as const;

/** How deep the view follows teams, up or down: past it, a loop the worker never makes. */
const DEEPEST = 8;

/** Who manages `id` at each level up: its managers, and each one's above it. */
interface Up {
  id: string;
  above: Up[];
}

function upward(state: Pick<ChatState, "topics">, id: string, seen: string[] = []): Up[] {
  if (seen.length >= DEEPEST) return [];
  return managersOf(state, id)
    .filter((m) => !seen.includes(m) && m !== id)
    .map((m) => ({ id: m, above: upward(state, m, [...seen, id]) }));
}

/** Its members, each with theirs. */
interface Down {
  id: string;
  members: Down[];
}

function downward(state: Pick<ChatState, "topics">, id: string, seen: string[] = []): Down[] {
  if (seen.length >= DEEPEST) return [];
  return Object.values(state.topics)
    .filter((t) => t.id !== id && !seen.includes(t.id) && managersOf(state, t.id).includes(id))
    .sort((a, b) => a.title.localeCompare(b.title))
    .map((t) => ({ id: t.id, members: downward(state, t.id, [...seen, id]) }));
}

/** One chat in the view, as the list shows it: its state and name, where it runs, its own team; a tap opens it. */
function Member({ id, current = false }: { id: string; current?: boolean }) {
  const topic = useApp((s) => s.state.topics[id]);
  const name = useApp((s) => displayName(s.state, id));
  const away = useApp((s) => !!unreachableWorker(topic, s.endpoints));
  const waited = useApp((s) => (topic ? activity(s.state, topic) : 0));
  const place = usePlace(topic, NO_MANAGER);
  const words = useRowWords(topic);
  useMinute();
  if (!topic) return null;
  const body = (
    <>
      <span className="row__glyph">{topic.master && topic.state === "idle" ? <Crown size={16} className="row__crown" aria-label="Ready" /> : <StateGlyph state={away ? "unknown" : topic.state} size={16} />}</span>
      <span className="row__body">
        <span className="row__top">
          <span className="team-view__name">{topic.master ? "Master" : name}</span>
          {waited > 0 && <span className="row__time num">{ago(waited)}</span>}
        </span>
        {!topic.master && (
          <span className="row__bottom">
            <PlaceLine parts={place} provider={topic.provider} className="row__place" />
            {words.team && <span className={cx("row__facts row__team", `tone-${words.team.tone}`)}>{words.team.text}</span>}
          </span>
        )}
      </span>
    </>
  );
  return current ? (
    <span className="team-view__row is-current" aria-current="true">
      {body}
    </span>
  ) : (
    <button type="button" className="team-view__row" onClick={() => store.show({ kind: "topic", topic: id })} title={`Open ${name}`}>
      {body}
    </button>
  );
}

function UpList({ ups }: { ups: Up[] }) {
  return (
    <ul className="team-view__list">
      {ups.map((up) => (
        <li key={up.id}>
          <Member id={up.id} />
          {up.above.length > 0 && (
            <>
              <span className="team-view__by">
                <ChevronUp size={12} aria-hidden /> managed by
              </span>
              <UpList ups={up.above} />
            </>
          )}
        </li>
      ))}
    </ul>
  );
}

function DownList({ downs }: { downs: Down[] }) {
  return (
    <ul className="team-view__list">
      {downs.map((down) => (
        <li key={down.id}>
          <Member id={down.id} />
          {down.members.length > 0 && <DownList downs={down.members} />}
        </li>
      ))}
    </ul>
  );
}

/** The Team view: above the chat, its managers to the top; then the chat; beneath it, its members. */
export function TeamView({ topic }: { topic: string }) {
  const state = useApp((s) => s.state);
  const ups = upward(state, topic);
  const downs = downward(state, topic);
  return (
    <section className="team-view" aria-label="Team">
      <section aria-label="Managers">
        <h4 className="team-view__label">Managers</h4>
        {ups.length ? <UpList ups={ups} /> : <p className="team-view__none">In no team</p>}
      </section>
      <h4 className="team-view__label">This chat</h4>
      <Member id={topic} current />
      {(downs.length > 0 || state.topics[topic]?.manager) && (
        <section aria-label="Its team">
          <h4 className="team-view__label">Its team</h4>
          {downs.length ? <DownList downs={downs} /> : <p className="team-view__none">No members yet</p>}
        </section>
      )}
    </section>
  );
}
