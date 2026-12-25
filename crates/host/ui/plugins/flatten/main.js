const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);
const BADGES = { ok: "", renamed: t("flatten.renamed"), replaces: t("flatten.replaces"), skipped: t("flatten.skipped") };

function say(text, isError = false) {
  $("message").textContent = text;
  $("message").className = isError ? "error" : "muted";
  $("message").title = text;
}

function element(className, text) {
  const node = document.createElement("div");
  node.className = className;
  node.textContent = text;
  node.title = text;
  return node;
}

function hint(text) {
  $("rows").replaceChildren(element("hint", text));
}

function row({ from, to, status }) {
  const node = document.createElement("div");
  node.className = `move ${status}`;
  node.append(element("from", from), element("arrow", "→"), element("to", to), element("badge", BADGES[status]));
  return node;
}

async function refreshUndo() {
  $("undo").disabled = !(await invoke("flatten_can_undo"));
}

async function preview() {
  $("apply").disabled = true;
  $("apply").textContent = t("flatten.apply");
  const plan = await invoke("flatten_preview", { conflict: $("conflict").value });
  $("folders").textContent = plan.folders.join(t("join.list"));
  $("folders").title = plan.folders.join("\n");
  say("");
  if (plan.folders.length === 0) {
    hint(t("flatten.empty"));
    return;
  }
  $("apply").disabled = false;
  if (plan.total === 0) {
    hint(t("flatten.noFiles"));
    return;
  }
  $("rows").replaceChildren(...plan.rows.map(row));
  if (plan.total > plan.rows.length) $("rows").append(element("hint", t("flatten.more", { n: plan.total - plan.rows.length })));
  $("apply").textContent = t("flatten.applyCount", { n: plan.moving });
  if (plan.moving < plan.total) say(t("flatten.stay", { n: plan.total - plan.moving }));
}

$("conflict").value = localStorage.getItem("flatten-conflict") ?? "skip";
$("conflict").addEventListener("change", () => {
  localStorage.setItem("flatten-conflict", $("conflict").value);
  preview();
});

$("apply").addEventListener("click", async () => {
  $("apply").disabled = true;
  $("conflict").disabled = true;
  say(t("flatten.moving"));
  try {
    const report = await invoke("flatten_apply", { conflict: $("conflict").value });
    await preview();
    // Nothing left to dissolve: the empty-selection hint would be misleading.
    if ($("folders").textContent === "") hint(t("flatten.done"));
    const parts = [t("flatten.moved", { n: report.moved })];
    if (report.skipped) parts.push(t("flatten.skippedCount", { n: report.skipped }));
    if (report.kept) parts.push(t("flatten.kept", { n: report.kept }));
    if (report.errors.length) parts.push(t("flatten.failed", { n: report.errors.length, error: report.errors[0] }));
    say(parts.join(t("join.parts")), report.errors.length > 0);
  } catch (error) {
    say(String(error), true);
  }
  $("conflict").disabled = false;
  refreshUndo();
});

$("undo").addEventListener("click", async () => {
  $("undo").disabled = true;
  try {
    const [undone, moved] = await invoke("flatten_undo");
    await preview();
    const parts = [t("flatten.undone", { n: undone })];
    if (undone < moved) parts.push(t("flatten.notUndone", { n: moved - undone }));
    say(parts.join(t("join.parts")), undone < moved);
  } catch (error) {
    say(String(error), true);
  }
  refreshUndo();
});

window.addEventListener("contextmenu", (event) => event.preventDefault());
preview();
refreshUndo();
