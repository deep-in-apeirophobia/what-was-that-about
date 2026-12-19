import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { BrowserBar } from "./BrowserBar";
import "../styles.css";

// The app's pages never run inside a frame: a site in the sign-in window could frame them
// (Windows doesn't let the app filter sub-frame navigations) to trick clicks.
if (window.top === window.self)
  createRoot(document.getElementById("root")!).render(
    <StrictMode>
      <BrowserBar />
    </StrictMode>,
  );
