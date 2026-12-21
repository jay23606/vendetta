// A browser fetches only the files of the scripts a page shows.
import "@fontsource-variable/inter/wght.css";
import "@fontsource/jetbrains-mono/latin-400.css";
import "@fontsource/jetbrains-mono/cyrillic-400.css";
import "@fontsource/jetbrains-mono/latin-600.css";
import "@fontsource/jetbrains-mono/cyrillic-600.css";
import "./styles/app.css";
import "./styles/push.css";
import "./styles/media.css";
import "./styles/home.css";
import "./styles/marks.css";
import "./styles/photo-editor.css";
import "./styles/sharing.css";
import "./styles/people.css";
import "./styles/quiet.css";
import "./styles/phone.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { Recover } from "./ui/Recover";
import { trackVisualViewport } from "./ui/viewport";
// Subtitles in the marks editor: captions, the cue list, and the cue checks.
import "./ui/EditorCues";

trackVisualViewport();

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <Recover part="app">
      <App />
    </Recover>
  </StrictMode>,
);
