import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../styles.css";
import WorkspaceApp from "./WorkspaceApp";

createRoot(document.getElementById("root") as HTMLElement).render(
  <StrictMode>
    <WorkspaceApp />
  </StrictMode>,
);
