// What keeps a press meant for one request off another's answers.
import { useEffect, useState } from "react";
import { KIT } from "../kit/constants";

/**
 * Whether a request's answers take no press yet: for `KIT.answerGuardMs` from when they came to stand where they are, a
 * press on its way is meant for what stood there before. `stands`: the request, and its place among the cards around it;
 * none while there is nothing to answer.
 */
export function useAnswerGuard(stands: string | undefined): boolean {
  const [ready, setReady] = useState<string>();
  useEffect(() => {
    if (!stands || !KIT.answerGuardMs) return;
    const timer = setTimeout(() => setReady(stands), KIT.answerGuardMs);
    return () => {
      clearTimeout(timer);
      setReady(undefined);
    };
  }, [stands]);
  return !!stands && KIT.answerGuardMs > 0 && ready !== stands;
}
