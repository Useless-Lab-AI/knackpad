const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const PHASES = { list: t("dedupe.list"), quick: t("dedupe.quick"), full: t("dedupe.full") };
const PAGE = 100;

let groups = [];
/** Paths ticked for removal. */
const selected = new Set();
let shown = PAGE;
let confirmTimer;

function formatSize(bytes) {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${unit === 0 ? value : value.toFixed(value < 10 ? 2 : 1)} ${units[unit]}`;
}

function formatDate(time) {
  const date = new Date(time);
  const pad = (value) => String(value).padStart(2, "0");
  return (
    `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())} ` +
    `${pad(date.getHours())}:${pad(date.getMinutes())}`
  );
}

function say(text, isError = false) {
  $("message").textContent = text;
  $("message").className = isError ? "error" : "muted";
}

/** Tick every file except the one `pick` chooses to keep in each group. */
function keepOne(pick) {
  selected.clear();
  for (const group of groups) {
    const keep = pick(group.files);
    for (const file of group.files) {
      if (file !== keep) selected.add(file.path);
    }
  }
  render();
}

function fileRow(group, file) {
  const row = document.createElement("label");
  row.className = selected.has(file.path) ? "file selected" : "file";
  const box = document.createElement("input");
  box.type = "checkbox";
  box.checked = selected.has(file.path);
  box.addEventListener("change", () => {
    const others = group.files.filter((other) => other !== file);
    if (box.checked && others.every((other) => selected.has(other.path))) {
      box.checked = false;
      say(t("dedupe.keepOne"), true);
      return;
    }
    if (box.checked) selected.add(file.path);
    else selected.delete(file.path);
    row.classList.toggle("selected", box.checked);
    summarise();
  });
  const path = document.createElement("span");
  path.className = "path";
  // The path is shown right-aligned so its end stays visible; the mark keeps
  // the left-to-right text from being reordered.
  path.textContent = `\u200e${file.path}`;
  path.title = file.path;
  const date = document.createElement("span");
  date.className = "date";
  date.textContent = formatDate(file.modified);
  const reveal = document.createElement("button");
  reveal.className = "link";
  reveal.textContent = t("dedupe.reveal");
  reveal.addEventListener("click", (event) => {
    event.preventDefault();
    invoke("dedupe_reveal", { path: file.path });
  });
  row.append(box, path, date, reveal);
  return row;
}

function render() {
  const nodes = groups.slice(0, shown).map((group) => {
    const card = document.createElement("div");
    card.className = "card";
    const title = document.createElement("div");
    title.className = "group-title";
    title.textContent = t("dedupe.group", { n: group.files.length, size: formatSize(group.size) });
    card.append(title, ...group.files.map((file) => fileRow(group, file)));
    return card;
  });
  if (groups.length === 0) {
    const hint = document.createElement("div");
    hint.className = "hint";
    hint.textContent = t("dedupe.none");
    nodes.push(hint);
  }
  if (groups.length > shown) {
    const more = document.createElement("button");
    more.id = "more";
    more.textContent = t("dedupe.more", { n: groups.length - shown });
    more.addEventListener("click", () => {
      shown += PAGE;
      render();
    });
    nodes.push(more);
  }
  $("groups").replaceChildren(...nodes);
  summarise();
}

function summarise() {
  const sizes = new Map(groups.flatMap((group) => group.files.map((file) => [file.path, group.size])));
  let bytes = 0;
  for (const path of selected) bytes += sizes.get(path) ?? 0;
  const wasted = groups.reduce((sum, group) => sum + group.size * (group.files.length - 1), 0);
  resetConfirm();
  $("trash").disabled = selected.size === 0;
  say(
    groups.length
      ? [
          t("dedupe.groups", { n: groups.length, size: formatSize(wasted) }),
          t("dedupe.selected", { n: selected.size, size: formatSize(bytes) }),
        ].join(t("join.list"))
      : "",
  );
}

function resetConfirm() {
  clearTimeout(confirmTimer);
  $("trash").dataset.armed = "";
  $("trash").textContent = selected.size ? t("dedupe.trashCount", { n: selected.size }) : t("dedupe.trash");
}

function setBusy(busy) {
  $("progress").hidden = !busy;
  $("groups").hidden = busy;
  for (const id of ["keep-oldest", "keep-newest", "keep-all", "rescan"]) $(id).disabled = busy;
  if (busy) $("trash").disabled = true;
}

async function scan() {
  setBusy(true);
  $("progress-text").textContent = PHASES.list;
  $("progress-fill").style.width = "0";
  say("");
  groups = await invoke("dedupe_scan");
  shown = PAGE;
  setBusy(false);
  keepOne((files) => files[0]);
}

listen("dedupe-progress", ({ payload }) => {
  const count = payload.total ? ` ${payload.done} / ${payload.total}` : "";
  $("progress-text").textContent = PHASES[payload.phase] + count;
  $("progress-fill").style.width = payload.total ? `${(payload.done / payload.total) * 100}%` : "0";
});

$("keep-oldest").addEventListener("click", () => keepOne((files) => files[0]));
$("keep-newest").addEventListener("click", () => keepOne((files) => files[files.length - 1]));
$("keep-all").addEventListener("click", () => {
  selected.clear();
  render();
});
$("rescan").addEventListener("click", scan);

// Removing files takes two clicks: the first arms the button for a moment.
$("trash").addEventListener("click", async () => {
  const button = $("trash");
  if (!button.dataset.armed) {
    button.dataset.armed = "yes";
    button.textContent = t("dedupe.trashAgain", { n: selected.size });
    confirmTimer = setTimeout(resetConfirm, 4000);
    return;
  }
  const paths = [...selected];
  button.disabled = true;
  try {
    groups = await invoke("dedupe_trash", { paths });
    selected.clear();
    render();
    const parts = [t("dedupe.done", { n: paths.length })];
    if (groups.length) parts.push(t("dedupe.left", { n: groups.length }));
    say(parts.join(t("join.parts")));
  } catch (error) {
    resetConfirm();
    button.disabled = false;
    say(String(error), true);
  }
});

window.addEventListener("contextmenu", (event) => event.preventDefault());

(async () => {
  const roots = await invoke("dedupe_roots");
  $("empty").hidden = roots.length > 0;
  $("app").hidden = roots.length === 0;
  if (roots.length === 0) return;
  $("roots").textContent = roots.join(t("join.list"));
  $("roots").title = roots.join("\n");
  await scan();
})();
