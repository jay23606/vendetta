// What an agent's own records say of it, read once when its chat opens and again when a turn starts or ends:
// the header's model, the composer's chips and the context ring read it. Usage keeps its own, polled read.
import { useEffect, useState } from "react";
import type { AgentInfo } from "../kit/usage";
import { store, useApp } from "../model/store";

const known = new Map<string, AgentInfo>();
/** A read already out, which a second reader of the same chat joins. */
const reading = new Map<string, Promise<AgentInfo | undefined>>();

function read(topic: string): Promise<AgentInfo | undefined> {
  let pending = reading.get(topic);
  if (!pending) {
    pending = store.agentInfo(topic, true).then((result) => {
      reading.delete(topic);
      if (!("info" in result)) return undefined;
      known.set(topic, result.info);
      return result.info;
    });
    reading.set(topic, pending);
  }
  return pending;
}

export function useAgentFacts(topic: string | undefined, running: boolean): AgentInfo | undefined {
  const online = useApp((s) => s.link.kind === "online");
  const [info, setInfo] = useState<AgentInfo | undefined>(() => (topic ? known.get(topic) : undefined));
  useEffect(() => {
    setInfo(topic ? known.get(topic) : undefined);
    if (!topic || !online) return;
    let live = true;
    void read(topic).then((fresh) => {
      if (live && fresh) setInfo(fresh);
    });
    return () => {
      live = false;
    };
  }, [topic, running, online]);
  return info;
}
