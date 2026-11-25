import React, { useEffect, useState } from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { RecordPage } from "./pages/RecordPage";
import { ReplayPage } from "./pages/ReplayPage";
import type { Route } from "./components/NavTabs";

/**
 * Minimal hash router (no dependency, works in the Tauri bundle too):
 *   #/          live monitor
 *   #/record    raw data recorder
 *   #/replay    replay of recorded data
 */
function currentRoute(): Route {
  const hash = window.location.hash;
  if (hash.startsWith("#/record")) return "record";
  if (hash.startsWith("#/replay")) return "replay";
  return "monitor";
}

function Root() {
  const [route, setRoute] = useState<Route>(currentRoute());
  useEffect(() => {
    const onHash = () => setRoute(currentRoute());
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);
  if (route === "record") return <RecordPage />;
  if (route === "replay") return <ReplayPage />;
  return <App />;
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <Root />
  </React.StrictMode>,
);
