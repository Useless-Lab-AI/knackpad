const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const panel = document.getElementById("panel");
const grid = document.getElementById("grid");
const appName = document.getElementById("app-name");
const appGrid = document.getElementById("app-grid");
const error = document.getElementById("error");

// Keep in sync with the fade-out transition in style.css.
const FADE_OUT_MS = 90;

function fill(target, columns, rows, cells, inApp) {
  target.style.gridTemplateColumns = `repeat(${columns}, 1fr)`;
  target.style.gridTemplateRows = `repeat(${rows}, 64px)`;
  target.replaceChildren(
    ...cells.map((cell, index) => {
      const button = document.createElement("button");
      button.className = "cell";
      if (cell.icon) {
        const icon = document.createElement("span");
        icon.className = "icon";
        icon.textContent = cell.icon;
        button.append(icon);
      }
      const label = document.createElement("span");
      label.className = "label";
      label.textContent = cell.label;
      button.append(label);
      button.addEventListener("click", () => invoke("run_cell", { index, inApp }));
      return button;
    }),
  );
}

async function render() {
  const view = await invoke("panel_view");
  error.textContent = view.error ? `config.toml: ${view.error}` : "";
  fill(grid, view.columns, view.rows, view.error ? [] : view.cells, false);
  // Cells of the program the panel was summoned over, if it has any.
  const app = view.error ? null : view.app;
  appName.hidden = appGrid.hidden = !app;
  if (app) {
    appName.textContent = app.name;
    fill(appGrid, view.columns, app.rows, app.cells, true);
  }
  // Asking the host covers a panel summoned before this page had loaded.
  panel.classList.toggle("open", view.visible);
}

listen("panel-shown", render);

// The window is only hidden once the panel has faded out, so the next time it
// is shown its first frame is empty rather than a stale open panel.
listen("panel-hidden", () => {
  panel.classList.remove("open");
  setTimeout(() => invoke("finish_hide"), FADE_OUT_MS);
});

window.addEventListener("contextmenu", (event) => event.preventDefault());
render();
