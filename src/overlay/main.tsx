import React from "react";
import { createRoot } from "react-dom/client";
import { Overlay } from "./Overlay";
import "../styles/fonts.css";
import "../styles/prototype.css";
import "../styles/app.css";
import "../styles/motion.css";
import "../styles/polish.css";
import "../styles/stocks.css";
import "../styles/engines.css";
import "../styles/icon-state.css";
import { migrateLegacyStorage } from "../lib/storage";
import "../styles/file-icons.css";

migrateLegacyStorage();

const container = document.getElementById("root");
if (container) createRoot(container).render(<React.StrictMode><Overlay /></React.StrictMode>);
