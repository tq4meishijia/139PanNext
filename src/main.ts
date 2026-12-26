import { createApp } from "vue";
import App from "./App.vue";
import FloatApp from "./features/float/FloatApp.vue";
import { resolveAppMode } from "./features/float/mode";
import "./styles/tokens.css";
import "./styles/base.css";

// F18：`index.html?mode=float`（或 /float 路径）挂载紧凑悬浮窗，其余挂载主应用。
const mode = resolveAppMode(window.location.search, window.location.pathname);
if (mode === "float") {
  document.documentElement.classList.add("float-mode");
}

createApp(mode === "float" ? FloatApp : App).mount("#app");
