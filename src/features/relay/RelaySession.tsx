import {
  createContext,
  useContext,
  useReducer,
  type Dispatch,
  type ReactNode,
} from "react";
import { initialState, reduceRelay, type Event } from "./mock";
import type { RelayState } from "./types";
import { LocalWritesProvider } from "./LocalWrites";
import { AuthorTemplatesProvider } from "./AuthorTemplates";

const RelaySession = createContext<[RelayState, Dispatch<Event>] | null>(null);

export function RelaySessionProvider({ children }: { children: ReactNode }) {
  return (
    <RelaySession.Provider
      value={useReducer(reduceRelay, undefined, initialState)}
    >
      <LocalWritesProvider>
        <AuthorTemplatesProvider>{children}</AuthorTemplatesProvider>
      </LocalWritesProvider>
    </RelaySession.Provider>
  );
}

export function useRelaySession() {
  const session = useContext(RelaySession);
  if (!session) throw new Error("Missing RelaySessionProvider");
  return session;
}
