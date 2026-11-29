import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./app/App";
import "./app/styles.css";
import "./app/shared.css";
import "./app/selects.css";
import "./app/layout.css";
import "./features/tools/tools.css";
import "./features/git/git.css";
import "./features/extensions/extensions.css";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
