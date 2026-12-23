import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import "@fontsource/alata/latin-400.css";
import "@fontsource/instrument-serif/latin-400.css";
import "@fontsource/instrument-serif/latin-ext-400.css";
import "@fontsource/oswald/latin-600.css";
import "@fontsource/oswald/latin-ext-600.css";
import "@fontsource/oswald/cyrillic-600.css";
import "@fontsource/onest/latin-400.css";
import "@fontsource/onest/latin-ext-400.css";
import "@fontsource/onest/cyrillic-400.css";
import "@fontsource/onest/latin-500.css";
import "@fontsource/onest/latin-ext-500.css";
import "@fontsource/onest/cyrillic-500.css";
import "@fontsource/onest/latin-600.css";
import "@fontsource/onest/latin-ext-600.css";
import "@fontsource/onest/cyrillic-600.css";
import "@fontsource/onest/latin-700.css";
import "@fontsource/onest/latin-ext-700.css";
import "@fontsource/onest/cyrillic-700.css";
import "@flaticon/flaticon-uicons/css/regular/rounded.css";
import "./styles/tokens.css";
import "./styles/base.css";
import "./styles/components.css";
import App from "./App";

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>
);
