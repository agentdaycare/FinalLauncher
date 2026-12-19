import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { loadLangPref } from "./lib/i18n";
import "./index.css";

// Preferencja języka z configu (asynchronicznie, bez blokowania renderu).
void loadLangPref();

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
