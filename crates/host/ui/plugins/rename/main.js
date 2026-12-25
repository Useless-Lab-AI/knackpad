const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
const BLOCKED = { invalid: t("rename.invalid"), duplicate: t("rename.duplicate"), exists: t("rename.exists") };

let items = [];
let planRequest = 0;
let timer;

/** Texts of the find and replace panel, by their English ones. */
const PHRASES = Object.fromEntries(
  Object.entries(KNACKPAD_I18N.messages).flatMap(([key, text]) => (key.startsWith("find.") ? [[key.slice(5), text]] : [])),
);

const editor = KnackEditor.create($("editor"), "", PHRASES, () => {
  clearTimeout(timer);
  timer = setTimeout(refresh, 120);
});

function lines() {
  return editor.getText().split("\n");
}

function say(text, isError = false) {
  $("message").textContent = text;
  $("message").className = isError ? "error" : "muted";
}

/** Ask the host what each line would do and show it. */
async function refresh() {
  const request = ++planRequest;
  let plan;
  try {
    plan = await invoke("rename_plan", { names: lines() });
  } catch (error) {
    if (request !== planRequest) return;
    $("preview").replaceChildren(hint(t("rename.keepLines")));
    $("rename").disabled = true;
    say(String(error), true);
    return;
  }
  if (request !== planRequest) return;

  const changes = plan.filter((item) => item.status !== "unchanged");
  const ready = changes.filter((item) => item.status === "ok").length;
  const blocked = changes.length - ready;
  $("preview").replaceChildren(
    ...(changes.length ? changes.map(changeRow) : [hint(t("rename.hint"))]),
  );
  $("rename").disabled = ready === 0;
  $("rename").textContent = ready ? t("rename.renameCount", { n: ready }) : t("rename.rename");
  const parts = [t("rename.total", { n: plan.length })];
  if (blocked) parts.push(t("rename.blocked", { n: blocked }));
  say(parts.join(t("join.parts")));
}

function hint(text) {
  const node = document.createElement("div");
  node.className = "hint";
  node.textContent = text;
  return node;
}

function changeRow(item) {
  const row = document.createElement("div");
  row.className = item.status === "ok" ? "change" : "change blocked";
  const oldName = document.createElement("div");
  oldName.className = "old";
  oldName.textContent = item.old;
  const newName = document.createElement("div");
  newName.className = "new";
  newName.textContent = item.new;
  if (item.status !== "ok") {
    const badge = document.createElement("span");
    badge.className = "badge";
    badge.textContent = BLOCKED[item.status];
    newName.append(badge);
  }
  row.append(oldName, newName);
  return row;
}

async function load() {
  items = await invoke("rename_items");
  $("empty").hidden = items.length > 0;
  $("app").hidden = items.length === 0;
  editor.setText(items.map((item) => item.name).join("\n"));
  // The refresh below replaces the one the edit just scheduled, which would
  // otherwise overwrite the caller's result message.
  clearTimeout(timer);
  $("undo").disabled = !(await invoke("rename_can_undo"));
  await refresh();
  editor.focus();
}

function compactDate(time) {
  const date = new Date(time);
  const pad = (value) => String(value).padStart(2, "0");
  return `${date.getFullYear()}${pad(date.getMonth() + 1)}${pad(date.getDate())}`;
}

/** Split off the extension, which templates leave untouched. */
function splitName(name, isDir) {
  const dot = isDir ? -1 : name.lastIndexOf(".");
  return dot > 0 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
}

function applyTemplate() {
  const current = lines();
  if (current.length !== items.length) {
    say(t("rename.templateLines"), true);
    return;
  }
  const template = $("template").value;
  const start = Number($("start").value) || 0;
  editor.setText(
    current
      .map((line, index) => {
        const [stem, extension] = splitName(line, items[index].is_dir);
        const name = template.replace(/\{(name|n|date|mdate)(?::(\d+))?\}/g, (_, token, width) => {
          if (token === "name") return stem;
          if (token === "date") return compactDate(Date.now());
          if (token === "mdate") return compactDate(items[index].modified);
          return String(start + index).padStart(Number(width) || 1, "0");
        });
        return name + extension;
      })
      .join("\n"),
  );
}

for (const chip of document.querySelectorAll("[data-token]")) {
  chip.addEventListener("click", () => {
    const input = $("template");
    input.setRangeText(chip.dataset.token, input.selectionStart, input.selectionEnd, "end");
    input.focus();
  });
}

$("apply-template").addEventListener("click", applyTemplate);
$("search").addEventListener("click", () => editor.openSearch());

$("rename").addEventListener("click", async () => {
  try {
    const report = await invoke("rename_apply", { names: lines() });
    await load();
    const parts = [t("rename.done", { n: report.renamed })];
    if (report.skipped) parts.push(t("rename.skipped", { n: report.skipped }));
    if (report.errors.length) parts.push(t("rename.failed", { errors: report.errors.join(t("join.list")) }));
    say(parts.join(t("join.parts")), report.errors.length > 0);
  } catch (error) {
    say(String(error), true);
  }
});

$("undo").addEventListener("click", async () => {
  try {
    const undone = await invoke("rename_undo");
    await load();
    say(t("rename.undone", { n: undone }));
  } catch (error) {
    say(String(error), true);
  }
});

window.addEventListener("contextmenu", (event) => event.preventDefault());
load();
