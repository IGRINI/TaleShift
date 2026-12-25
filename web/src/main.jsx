import { createRoot } from "react-dom/client";
import "./i18n/index.js";
import App from "./App.jsx";
// Порядок каскада: шрифты → токены/примитивы → экраны.
import "./fonts.css";
import "./theme.css";
import "./styles.css";
import "./styles-redesign.css";
import "./styles-wizard.css";
import "./styles-studio.css";
import "./styles-visuals.css";
import "./styles-search.css";
import "./styles-connectors.css";
import { isMini } from "./mini.js";
import "./mini.css";

if (isMini) {
  document.documentElement.classList.add("mini");
  if (window.__TAURI__) document.documentElement.classList.add("mini-native");
}

createRoot(document.getElementById("root")).render(<App />);
