import { useState } from "react";
import { isDesktop } from "../../lib/ipc";
import { DesktopRelayPage } from "./DesktopRelayPage";
import { RelayPage } from "./RelayPage";

export function RelayEntry() {
  const [simulation, setSimulation] = useState(!isDesktop);
  if (!simulation)
    return <DesktopRelayPage openMock={() => setSimulation(true)} />;
  return (
    <>
      {isDesktop && (
        <button onClick={() => setSimulation(false)}>
          Return to desktop Relay
        </button>
      )}
      <RelayPage />
    </>
  );
}
