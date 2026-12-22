// What a chat's rows ask of the list they stand in.
import { createContext } from "react";

/** Holds the chat where it stands for a moment, as what the reader opened under `line` is about to show. Absent outside a chat. */
export const HoldPlace = createContext<((line: Element) => void) | undefined>(undefined);
