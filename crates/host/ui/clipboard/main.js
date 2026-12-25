const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
/** Longer texts are cut in the preview; pasting always uses all of it. */
const PREVIEW = 20000;

let items = [];
let current = null;
let kind = null;
/** Paths of all folders; the empty path is the clipboard history. */
let folders = [];
let folder = "";
const collapsed = new Set(JSON.parse(localStorage.getItem("clipboard-collapsed") ?? "[]"));
/** Rows by item id, so moving the selection does not rebuild the list. */
let rows = new Map();
let latestLoad = 0;
/** The text being written: `{ input, item }`, without an item when it is new. */
let editor = null;
/** The item being dragged. */
let dragged = null;
/** Path of the folder being dragged. */
let draggedFolder = null;
/** Ctrl+Z belongs to the search text once something was typed there. */
let typed = false;

function say(text, isError = false) {
  $("message").textContent = text;
  $("message").className = isError ? "error" : "muted";
}

function formatSize(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function formatTime(time) {
  const date = new Date(time);
  const today = date.toDateString() === new Date().toDateString();
  return date.toLocaleString(KNACKPAD_I18N.language, {
    ...(today ? {} : { month: "numeric", day: "numeric" }),
    hour: "2-digit",
    minute: "2-digit",
  });
}

function element(tag, className, text = "") {
  const node = document.createElement(tag);
  node.className = className;
  node.textContent = text;
  return node;
}

function unmark() {
  for (const node of document.querySelectorAll(".drop-above, .drop-below, .target")) node.classList.remove("drop-above", "drop-below", "target");
}

function row(item) {
  const node = element("div", "item");
  if (item.kind === "image") {
    const image = element("img", "");
    image.loading = "lazy";
    image.src = `http://clip.localhost/thumb/${item.id}`;
    node.append(image, element("span", "size", `${item.width} × ${item.height}`));
  } else {
    node.append(element("span", "excerpt", item.excerpt.trim()));
  }
  if (item.pinned) node.append(element("span", "pin", "📌"));
  node.addEventListener("click", () => select(item));
  node.addEventListener("dblclick", () => use({}));
  node.draggable = true;
  node.addEventListener("dragstart", (event) => {
    dragged = item;
    draggedFolder = null;
    event.dataTransfer.setData("text/plain", String(item.id));
    event.dataTransfer.effectAllowed = "copyMove";
  });
  node.addEventListener("dragend", () => {
    dragged = null;
    unmark();
  });
  // Pinned items and those of other folders are listed apart.
  const accepts = () => dragged && dragged !== item && dragged.folder === item.folder && dragged.pinned === item.pinned;
  const isBelow = (event) => {
    const { top, height } = node.getBoundingClientRect();
    return event.clientY > top + height / 2;
  };
  node.addEventListener("dragover", (event) => {
    unmark();
    if (!accepts()) return;
    event.preventDefault();
    event.dataTransfer.dropEffect = "move";
    node.classList.add(isBelow(event) ? "drop-below" : "drop-above");
  });
  node.addEventListener("dragleave", unmark);
  node.addEventListener("drop", (event) => {
    event.preventDefault();
    unmark();
    if (!accepts()) return;
    const move = { id: dragged.id, target: item.id, below: isBelow(event) };
    run(async () => {
      await invoke("clipboard_move", move);
      await load(false, move.id);
    });
  });
  return node;
}

async function showPreview() {
  const item = current;
  const box = $("preview");
  box.className = "";
  if (!item) {
    box.replaceChildren();
    return;
  }
  if (item.kind === "image") {
    const image = element("img", "");
    image.src = `http://clip.localhost/full/${item.id}`;
    image.addEventListener("click", () => box.classList.toggle("actual"));
    box.replaceChildren(image);
    return;
  }
  const text = await invoke("clipboard_text", { id: item.id });
  if (current !== item || editor) return;
  box.replaceChildren(element("pre", "", text.length > PREVIEW ? `${text.slice(0, PREVIEW)}…` : text));
}

function select(item) {
  rows.get(current?.id)?.classList.remove("current");
  current = item ?? null;
  const node = rows.get(current?.id);
  node?.classList.add("current");
  node?.scrollIntoView({ block: "nearest" });
  $("undo").hidden = true;
  $("edit").hidden = current?.kind !== "text";
  for (const id of ["remove", "pin", "copy", "paste", "file-into"]) $(id).disabled = !current;
  for (const id of ["save", "paste-file"]) $(id).hidden = current?.kind !== "image";
  $("pin").textContent = t(current?.pinned ? "clipboard.unpin" : "clipboard.pin");
  say(current ? `${formatTime(current.used)} · ${formatSize(current.bytes)}` : "");
  showPreview().catch((error) => say(String(error), true));
}

/** Reload the list; keeps the selection, or selects item `id`, unless `toTop`. */
async function load(toTop = false, id = null) {
  // Would take the editor away. The list is loaded again when it closes.
  if (editor) return;
  const load = ++latestLoad;
  const query = $("query").value.trim();
  const found = await invoke("clipboard_list", { folder, query, kind });
  // An answer to an older request must not replace a newer one.
  if (load !== latestLoad || editor) return;
  const index = items.indexOf(current);
  items = found;
  rows = new Map(items.map((item) => [item.id, row(item)]));
  $("list").replaceChildren(...rows.values());
  if (items.length === 0) $("list").append(element("div", "hint", query || kind ? t("clipboard.notFound") : folder ? t("clipboard.emptyFolder") : t("clipboard.empty")));
  if (toTop) $("list").scrollTop = 0;
  const kept = !toTop && items.find((item) => item.id === (id ?? current?.id));
  select(kept || items[toTop ? 0 : Math.min(Math.max(index, 0), items.length - 1)]);
}

async function run(action) {
  try {
    await action();
  } catch (error) {
    say(String(error), true);
  }
}

function use({ asFile = false, paste = true }) {
  if (!current || (asFile && current.kind !== "image")) return;
  run(() => invoke("clipboard_use", { id: current.id, asFile, paste }));
}

function remove() {
  if (!current) return;
  run(async () => {
    await invoke("clipboard_remove", { id: current.id });
    typed = false;
    await load();
    say(t("clipboard.deleted"));
    $("undo").hidden = false;
  });
}

function restore() {
  run(async () => {
    const restored = await invoke("clipboard_restore");
    if (!restored) return;
    await loadFolders();
    await reveal(...restored);
  });
}

/** Select an item, wherever it is. */
async function reveal(id, path) {
  if (folder ? !isWithin(path, folder) : path) openFolder(path);
  $("query").value = "";
  setKind("");
  await load(false, id);
}

function startEditor(item, text) {
  const input = element("textarea", "");
  input.spellcheck = false;
  input.value = text;
  editor = { input, item, before: input.value, crlf: text.includes("\r\n") };
  $("preview").className = "";
  $("preview").replaceChildren(input);
  document.body.classList.add("editing");
  for (const node of [$("query").parentElement, $("tree").parentElement, $("list")]) node.inert = true;
  say("");
  input.focus();
  input.setSelectionRange(0, 0);
}

function edit() {
  const item = current;
  if (item?.kind !== "text") return;
  run(async () => {
    const text = await invoke("clipboard_text", { id: item.id });
    if (current === item && !editor) startEditor(item, text);
  });
}

async function closeEditor(id, path) {
  editor = null;
  document.body.classList.remove("editing");
  for (const node of document.querySelectorAll("[inert]")) node.inert = false;
  $("query").focus();
  await (id ? reveal(id, path) : load());
}

async function saveEditor() {
  if (!editor || editor.saving) return;
  const { input, item, before, crlf } = editor;
  // A text field only knows \n.
  const text = crlf ? input.value.replaceAll("\n", "\r\n") : input.value;
  editor.saving = true;
  try {
    if (!item) {
      const id = await invoke("clipboard_text_new", { folder, text });
      await closeEditor(id, folder);
    } else {
      if (input.value !== before) await invoke("clipboard_text_set", { id: item.id, text });
      await closeEditor();
    }
  } catch (error) {
    if (editor) editor.saving = false;
    say(String(error), true);
  }
}

function pin() {
  if (current) run(() => invoke("clipboard_pin", { id: current.id, pinned: !current.pinned }).then(() => load()));
}

function save() {
  if (current?.kind !== "image") return;
  run(async () => {
    if (await invoke("clipboard_save", { id: current.id })) say(t("saved"));
  });
}

/** Whether `path` is `parent` or below it. */
const isWithin = (path, parent) => path === parent || path.startsWith(`${parent}/`);
const nameOf = (path) => path.slice(path.lastIndexOf("/") + 1);

/** Folders with each one's children right below it. */
function inTreeOrder(parent = "", depth = 0) {
  return folders
    .filter((path) => path.slice(0, Math.max(path.lastIndexOf("/"), 0)) === parent)
    .flatMap((path) => [{ path, depth }, ...inTreeOrder(path, depth + 1)]);
}

function visibleFolders() {
  const hidden = (path) => [...collapsed].some((closed) => path !== closed && isWithin(path, closed));
  return [{ path: "", depth: 0 }, ...inTreeOrder().filter(({ path }) => !hidden(path))];
}

function folderRow({ path, depth }) {
  const node = element("div", path === folder ? "folder current" : "folder");
  node.style.setProperty("--depth", depth);
  node.dataset.path = path;
  const hasChildren = path && folders.some((other) => other !== path && isWithin(other, path));
  const arrow = element("span", "arrow", hasChildren ? (collapsed.has(path) ? "▶" : "▼") : "");
  arrow.addEventListener("click", (event) => {
    if (!hasChildren) return;
    event.stopPropagation();
    if (!collapsed.delete(path)) {
      collapsed.add(path);
      if (isWithin(folder, path)) openFolder(path);
    }
    localStorage.setItem("clipboard-collapsed", JSON.stringify([...collapsed]));
    renderTree();
  });
  const name = element("span", "name", path ? nameOf(path) : t("clipboard.title"));
  name.title = path;
  node.append(arrow, name);
  node.addEventListener("click", () => openFolder(path));
  if (path) {
    node.draggable = true;
    node.addEventListener("dragstart", (event) => {
      draggedFolder = path;
      dragged = null;
      event.dataTransfer.setData("text/plain", path);
      event.dataTransfer.effectAllowed = "move";
    });
    node.addEventListener("dragend", () => {
      draggedFolder = null;
      unmark();
    });
    // Near an edge a folder goes beside this one, otherwise into it.
    const placeOf = (event) => {
      const { top, height } = node.getBoundingClientRect();
      const at = (event.clientY - top) / height;
      return at < 0.3 ? "above" : at > 0.7 ? "below" : "inside";
    };
    const accepts = () => dragged || (draggedFolder && !isWithin(path, draggedFolder));
    node.addEventListener("dragover", (event) => {
      unmark();
      if (!accepts()) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = dragged ? "copy" : "move";
      const place = dragged ? "inside" : placeOf(event);
      if (place === "inside") {
        node.classList.add("target");
        return;
      }
      // Below a folder means below everything shown in it.
      const shown = [...$("tree").children].filter((other) => isWithin(other.dataset.path ?? "", path));
      const edge = place === "above" ? node : shown.at(-1);
      edge.style.setProperty("--drop-depth", depth);
      edge.classList.add(`drop-${place}`);
    });
    node.addEventListener("dragleave", unmark);
    node.addEventListener("drop", (event) => {
      event.preventDefault();
      unmark();
      if (!accepts()) return;
      if (dragged) fileInto(dragged.id, path);
      else moveFolder(draggedFolder, path, placeOf(event));
    });
  }
  return node;
}

function moveFolder(path, target, place) {
  run(async () => {
    const moved = await invoke("clipboard_folder_move", { path, target, place });
    const follow = (other) => (isWithin(other, path) ? moved + other.slice(path.length) : other);
    folder = follow(folder);
    const closed = [...collapsed].map(follow);
    collapsed.clear();
    for (const other of closed) if (place !== "inside" || other !== target) collapsed.add(other);
    localStorage.setItem("clipboard-collapsed", JSON.stringify([...collapsed]));
    await loadFolders();
    await load();
  });
}

function renderTree() {
  $("tree").replaceChildren(...visibleFolders().map(folderRow));
  for (const id of ["folder-rename", "folder-remove"]) $(id).hidden = !folder;
  const options = inTreeOrder().map(({ path, depth }) => new Option("\u3000".repeat(depth) + nameOf(path), path));
  $("file-into").replaceChildren(new Option(t("clipboard.fileInto"), ""), ...options);
  $("file-into").hidden = folders.length === 0;
}

async function loadFolders() {
  folders = await invoke("clipboard_folders");
  if (!folders.includes(folder)) folder = "";
  renderTree();
}

function openFolder(path) {
  folder = path;
  $("query").value = "";
  $("query").focus();
  $("clear").hidden = Boolean(folder);
  renderTree();
  run(() => load(true));
}

function fileInto(id, path) {
  if (!id) return;
  run(async () => {
    await invoke("clipboard_file_into", { id, folder: path });
    await load();
    say(t("clipboard.filed", { name: nameOf(path) }));
  });
}

/** Type a folder name in the tree; `node` is replaced by the input. */
function editName(node, value, done) {
  const input = element("input", "");
  input.type = "text";
  input.value = value;
  input.spellcheck = false;
  // Otherwise selecting text with the mouse would drag the folder.
  node.draggable = false;
  node.replaceChildren(input);
  let finished = false;
  const finish = (keep) => {
    if (finished) return;
    finished = true;
    const name = input.value.trim();
    renderTree();
    $("query").focus();
    if (keep && name && name !== value) run(() => done(name));
  };
  input.addEventListener("keydown", (event) => {
    event.stopPropagation();
    if (event.key === "Enter" && !event.isComposing) finish(true);
    if (event.key === "Escape") finish(false);
  });
  input.addEventListener("blur", () => finish(true));
  input.select();
  input.focus();
}

$("folder-add").addEventListener("click", () => {
  const parent = folder;
  collapsed.delete(parent);
  renderTree();
  const at = [...$("tree").children].find((node) => node.dataset.path === parent);
  const node = element("div", "folder");
  node.style.setProperty("--depth", parent ? parent.split("/").length : 0);
  at.after(node);
  editName(node, "", async (name) => {
    const path = await invoke("clipboard_folder_add", { path: parent ? `${parent}/${name}` : name });
    await loadFolders();
    openFolder(path);
  });
});

function renameFolder() {
  if (!folder) return;
  const path = folder;
  const node = [...$("tree").children].find((row) => row.dataset.path === path);
  editName(node, nameOf(path), async (name) => {
    const renamed = await invoke("clipboard_folder_rename", { path, name });
    folder = renamed;
    await loadFolders();
    await load();
  });
}

/** A button that needs a second click within a moment; returns its reset. */
function twoClicks(button, question, action) {
  const label = button.textContent;
  let timer;
  const disarm = () => {
    clearTimeout(timer);
    button.className = "";
    button.textContent = label;
  };
  button.addEventListener("click", () => {
    if (button.className) {
      disarm();
      run(action);
      return;
    }
    button.className = "danger";
    button.textContent = question;
    timer = setTimeout(disarm, 3000);
  });
  return disarm;
}

function setKind(value) {
  kind = value || null;
  for (const button of $("kinds").children) button.classList.toggle("on", button.dataset.kind === (value || ""));
  $("query").focus();
  run(() => load(true));
}

const disarmFolder = twoClicks($("folder-remove"), t("clipboard.removeAgain"), async () => {
  await invoke("clipboard_folder_remove", { path: folder });
  await loadFolders();
  openFolder("");
});
const disarmClear = twoClicks($("clear"), t("clipboard.clearAgain"), async () => {
  await invoke("clipboard_clear");
  await load(true);
});

$("query").addEventListener("input", () => {
  typed = true;
  run(() => load(true));
});
$("kinds").addEventListener("click", (event) => {
  if (event.target.dataset.kind !== undefined) setKind(event.target.dataset.kind);
});
$("paste").addEventListener("click", () => use({}));
$("paste-file").addEventListener("click", () => use({ asFile: true }));
$("copy").addEventListener("click", () => use({ paste: false }));
$("remove").addEventListener("click", remove);
$("undo").addEventListener("click", restore);
$("new").addEventListener("click", () => startEditor(null, ""));
$("edit").addEventListener("click", edit);
$("edit-cancel").addEventListener("click", () => run(() => closeEditor()));
$("edit-save").addEventListener("click", saveEditor);
$("pin").addEventListener("click", pin);
$("save").addEventListener("click", save);

$("folder-rename").addEventListener("click", renameFolder);
$("file-into").addEventListener("change", () => {
  const path = $("file-into").value;
  $("file-into").value = "";
  if (current && path) fileInto(current.id, path);
});

window.addEventListener("keydown", (event) => {
  const { key, ctrlKey, shiftKey } = event;
  const query = $("query");
  const letter = ctrlKey && !shiftKey && !event.altKey ? key.toLowerCase() : "";
  if (editor) {
    if (letter === "s") saveEditor();
    else if (key === "Escape" && !event.isComposing) run(() => closeEditor());
    else return;
    event.preventDefault();
    return;
  }
  const step = { ArrowDown: 1, ArrowUp: -1, PageDown: 8, PageUp: -8 }[key];
  if (step && ctrlKey) {
    const paths = visibleFolders().map(({ path }) => path);
    const index = paths.indexOf(folder) + Math.sign(step);
    openFolder(paths[Math.min(Math.max(index, 0), paths.length - 1)]);
  } else if (step) {
    const index = items.indexOf(current) + step;
    select(items[Math.min(Math.max(index, 0), items.length - 1)]);
  } else if (key === "Enter" && !event.isComposing) {
    use({ asFile: shiftKey });
  } else if (key === "Escape") {
    run(() => invoke("clipboard_hide"));
  } else if (key === "Tab") {
    const order = ["", "text", "image"];
    setKind(order[(order.indexOf(kind ?? "") + (shiftKey ? 2 : 1)) % 3]);
  } else if (key === "Delete" && (document.activeElement !== query || query.selectionEnd === query.value.length && query.selectionStart === query.selectionEnd)) {
    remove();
  } else if (key === "F4" && !event.altKey) {
    edit();
  } else if (letter === "n") {
    startEditor(null, "");
  } else if (letter === "z" && !(typed && query.value)) {
    restore();
  } else if (key === "F2") {
    renameFolder();
  } else if (letter === "p") {
    pin();
  } else if (letter === "s") {
    save();
  } else if (letter === "c" && String(getSelection()) === "" && query.selectionStart === query.selectionEnd) {
    use({ paste: false });
  } else {
    return;
  }
  event.preventDefault();
});
window.addEventListener("contextmenu", (event) => event.preventDefault());

listen("clipboard-shown", () => {
  // Hidden while writing, for example to look something up: go on.
  if (editor) {
    editor.input.focus();
    return;
  }
  if (outdated) {
    location.reload();
    return;
  }
  disarmClear();
  disarmFolder();
  setKind("");
  run(loadFolders);
  openFolder("");
});
// This window is kept, so it has to be told. One with an open editor is left
// alone and changes when it is shown the next time.
let outdated = false;
listen("language-changed", () => {
  if (editor) outdated = true;
  else location.reload();
});
listen("clipboard-changed", () => {
  if (!folder) run(() => load());
});
$("query").focus();
run(async () => {
  await loadFolders();
  await load(true);
});
