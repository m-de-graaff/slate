// The phone app's entry. See docs/plans/2026-12-05-phone-screens.md.
import React from "react";
import ReactDOM from "react-dom/client";
import PhoneApp from "./PhoneApp";
import "../styles.css";
import "./phone.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <PhoneApp />
  </React.StrictMode>,
);
