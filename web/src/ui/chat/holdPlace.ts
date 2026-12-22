// What a chat's rows ask of the list they stand in.
import { createContext } from "react";

/** Holds the chat where it stands for a moment, as something the reader opened in a row is about to show. Absent outside a chat. */
export const HoldPlace = createContext<(() => void) | undefined>(undefined);
