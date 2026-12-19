// What an agent's own records say of it, read once when its chat opens and again when a turn starts or ends:
// the header's model, the composer's chips and the context ring read it. Usage keeps its own, polled read.
import { useEffect, useState } from "react";
import type { AgentInfo } from "../kit/usage";
import { store, useApp } from "../model/store";

const known = new Map<string, AgentInfo>();

export function useAgentFacts(topic: string | undefined, running: boolean): AgentInfo | undefined {
  const online = useApp((s) => s.link.kind === "online");
  const [info, setInfo] = useState<AgentInfo | undefined>(() => (topic ? known.get(topic) : undefined));
  useEffect(() => {
    setInfo(topic ? known.get(topic) : undefined);
    if (!topic || !online) return;
    let live = true;
    void store.agentInfo(topic, true).then((result) => {
      if (!("info" in result)) return;
      known.set(topic, result.info);
      if (live) setInfo(result.info);
    });
    return () => {
      live = false;
    };
  }, [topic, running, online]);
  return info;
}
