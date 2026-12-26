import { createRoot } from "react-dom/client";
import "./i18n/index.js";
import App from "./App.jsx";
import { isTelegram } from "./telegram.js";
import TelegramApp from "./components/TelegramApp.jsx";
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
import "./mini.css";
import "./telegram.css";

const root = createRoot(document.getElementById("root"));
root.render(isTelegram ? <TelegramApp><App /></TelegramApp> : <App />);
