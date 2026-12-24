import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "../styles/fonts.css";
import "../styles/prototype.css";
import "../styles/app.css";
import "../styles/settings.css";
import "../styles/motion.css";
import "../styles/polish.css";
import "../styles/engines.css";
import { SettingsApp } from "./SettingsApp";
import { migrateLegacyStorage } from "../lib/storage";

migrateLegacyStorage();

document.title = "Settings";

const container = document.getElementById("root");
if (!container) throw new Error("missing #root");

createRoot(container).render(
  <StrictMode>
    <SettingsApp />
  </StrictMode>,
);
