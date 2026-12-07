// The top band of the window. The window buttons sit at its left (overlaid title bar); then the sidebar toggle,
// back and forward. Everything else in the band drags the window (lib/native.ts).
import { useApp } from "../../App";
import { IconButton } from "../ui";

export function TitleBar() {
  const app = useApp();
  return (
    <header className="titlebar">
      <span className="titlebar-nav">
        <IconButton icon="sidebar" label={app.paneOpen ? "Collapse the sidebar" : "Expand the sidebar"} onClick={app.toggleSidebar} data-titlebar="toggle" />
        <IconButton icon="arrow-left" label="Back" onClick={() => history.back()} data-titlebar="back" />
        <IconButton icon="arrow-right" label="Forward" onClick={() => history.forward()} data-titlebar="forward" />
      </span>
    </header>
  );
}
