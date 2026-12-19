// External loader keeps the candidate's CSP free of inline scripts.
import init from "./vibehub-ui.js";

init().catch(() => {
  const message = document.createElement("p");
  message.setAttribute("role", "alert");
  message.textContent =
    "VibeHub Atlas could not load its WebAssembly resources.";
  document.body.append(message);
});
