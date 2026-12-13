import { useState } from "react";
import { isDesktop } from "../../lib/ipc";
import { DesktopRelayPage } from "./DesktopRelayPage";
import { RelayPage } from "./RelayPage";
import "./relay.css";

export function RelayEntry() {
  const [simulation, setSimulation] = useState(!isDesktop);
  if (!simulation)
    return <DesktopRelayPage openMock={() => setSimulation(true)} />;
  return (
    <RelayPage closeMock={isDesktop ? () => setSimulation(false) : undefined} />
  );
}
