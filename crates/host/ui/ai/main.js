const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const $ = (id) => document.getElementById(id);
const reply = $("reply");

let session;
let text = "";
let running = false;
let frame = 0;

function say(message, isError = false) {
  $("message").textContent = message;
  $("message").className = isError ? "error" : "muted";
}

/**
 * Re-render at most every 30 ms, however fast the text arrives. A timer, not
 * requestAnimationFrame, which stops while the window is covered.
 */
function scheduleRender() {
  if (frame) return;
  frame = setTimeout(() => {
    frame = 0;
    const atBottom = reply.scrollHeight - reply.scrollTop - reply.clientHeight < 40;
    reply.innerHTML = KnackMarkdown.render(text);
    reply.classList.toggle("waiting", running && text === "");
    if (atBottom) reply.scrollTop = reply.scrollHeight;
  }, 30);
}

function setRunning(value) {
  running = value;
  $("stop").hidden = !value;
  $("retry").hidden = value;
  $("copy").disabled = value || text === "";
  $("replace").hidden = value || text === "" || session.output !== "replace";
  scheduleRender();
}

async function start() {
  text = "";
  say(`${session.provider} · ${session.model}`);
  setRunning(true);
  try {
    await invoke("ai_start");
  } catch (error) {
    setRunning(false);
    say(String(error), true);
  }
}

async function copy() {
  await invoke("ai_copy", { text });
  say(t("ai.copied"));
}

listen("ai-event", async ({ payload }) => {
  if (payload.type === "text") {
    text += payload.text;
    scheduleRender();
    return;
  }
  setRunning(false);
  if (payload.type === "error") {
    say(payload.message, true);
    return;
  }
  say(t("ai.usage", { model: session.model, input: payload.usage.input_tokens, output: payload.usage.output_tokens }));
  // What the cell asked to happen with a finished reply.
  if (session.output === "copy") await copy();
  if (session.output === "replace") await invoke("ai_replace", { text });
});

$("stop").addEventListener("click", async () => {
  await invoke("ai_stop");
  setRunning(false);
  say(t("ai.stopped"));
});
$("retry").addEventListener("click", start);
$("copy").addEventListener("click", copy);
$("replace").addEventListener("click", () => invoke("ai_replace", { text }));

(async () => {
  try {
    session = await invoke("ai_session");
    document.title = session.title;
    await start();
  } catch (error) {
    say(String(error), true);
  }
})();
