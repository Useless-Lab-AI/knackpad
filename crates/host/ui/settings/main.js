const { invoke } = window.__TAURI__.core;

const $ = (id) => document.getElementById(id);

/** Starting points offered by the "add" menu. */
const PRESETS = [
  { label: "Claude", name: "claude", kind: "claude", model: "claude-opus-5-6" },
  { label: "DeepSeek", name: "deepseek", kind: "openai", base_url: "https://api.deepseek.com/v1", model: "deepseek-chat" },
  { label: "OpenAI", name: "openai", kind: "openai", base_url: "https://api.openai.com/v1" },
  { label: t("settings.ollama"), name: "ollama", kind: "openai", base_url: "http://127.0.0.1:11434/v1" },
  { label: t("settings.other"), name: "", kind: "openai" },
];

let providers = [];
/** The provider in the form; `isNew` until it is saved. */
let current = null;

function say(message, state = "") {
  $("result").textContent = message;
  $("result").className = state;
}

function renderList() {
  $("providers").replaceChildren(
    ...providers.map((provider) => {
      const button = document.createElement("button");
      button.className = provider.name === current?.name && !current.isNew ? "current" : "";
      const name = document.createElement("span");
      name.className = "name";
      name.textContent = provider.name;
      button.append(name);
      if (provider.is_default) {
        const tag = document.createElement("span");
        tag.className = "tag";
        tag.textContent = t("settings.default");
        button.append(tag);
      }
      button.addEventListener("click", () => show(provider));
      return button;
    }),
  );
}

function updateHints() {
  const claude = $("kind").value === "claude";
  $("base-url").placeholder = claude ? t("settings.baseUrlHint") : "https://…/v1";
  $("key").placeholder = current.has_key ? t("settings.keyStored") : claude ? "" : t("settings.keyLocal");
}

function show(provider) {
  current = provider;
  $("form").hidden = !provider;
  $("empty").hidden = Boolean(provider);
  renderList();
  say("");
  if (!provider) return;
  $("name").value = provider.name;
  $("name").readOnly = !provider.isNew;
  $("kind").value = provider.kind;
  $("base-url").value = provider.base_url ?? "";
  $("model").value = provider.model ?? "";
  $("proxy").value = provider.proxy ?? "";
  $("key").value = "";
  $("clear-key").hidden = !provider.has_key;
  $("delete").hidden = provider.isNew;
  $("default").hidden = provider.isNew || provider.is_default;
  updateHints();
}

/** What the form holds, or null (with a message) when something is missing. */
function read() {
  const text = (id) => $(id).value.trim();
  const provider = {
    kind: $("kind").value,
    model: text("model"),
    base_url: text("base-url") || null,
    proxy: text("proxy") || null,
  };
  const missing =
    (!text("name") && "name") ||
    (provider.kind === "openai" && !provider.base_url && "base-url") ||
    (!provider.model && "model");
  if (missing) {
    $(missing).focus();
    say(t("settings.missing", { field: document.querySelector(`label[for="${missing}"]`).textContent }), "error");
    return null;
  }
  return { name: text("name"), provider, key: text("key") || null };
}

async function reload(name) {
  providers = await invoke("llm_providers");
  show(providers.find((provider) => provider.name === name) ?? providers[0] ?? null);
}

/** Run a change, then show the result or the error. */
async function change(action, name, message) {
  try {
    await action();
    await reload(name);
    say(message, "ok");
  } catch (error) {
    say(String(error), "error");
  }
}

$("form").addEventListener("submit", (event) => {
  event.preventDefault();
  const input = read();
  if (input) change(() => invoke("llm_save", { ...input, create: Boolean(current.isNew) }), input.name, t("saved"));
});

$("clear-key").addEventListener("click", () => {
  const { name, kind, model, base_url, proxy } = current;
  const provider = { kind, model, base_url, proxy };
  change(() => invoke("llm_save", { name, provider, key: "", create: false }), name, t("settings.keyCleared"));
});

$("default").addEventListener("click", () => {
  const { name } = current;
  change(() => invoke("llm_set_default", { name }), name, t("settings.defaultSet"));
});

// Deleting takes two clicks: the first arms the button for a moment.
$("delete").addEventListener("click", () => {
  const button = $("delete");
  const disarm = () => {
    button.className = "";
    button.textContent = t("delete");
  };
  if (!button.className) {
    button.className = "danger";
    button.textContent = t("settings.deleteAgain");
    setTimeout(disarm, 3000);
    return;
  }
  disarm();
  const { name } = current;
  change(() => invoke("llm_delete", { name }), null, t("settings.deleted", { name }));
});

$("test").addEventListener("click", async () => {
  const input = read();
  if (!input) return;
  $("test").disabled = true;
  say(t("settings.testing"));
  try {
    say(t("settings.works", { reply: await invoke("llm_test", input) }), "ok");
  } catch (error) {
    say(String(error), "error");
  }
  $("test").disabled = false;
});

$("kind").addEventListener("change", updateHints);

$("add").append(new Option(t("settings.add"), ""), ...PRESETS.map((preset, index) => new Option(preset.label, index)));
$("add").addEventListener("change", () => {
  const { label, ...preset } = PRESETS[$("add").value];
  $("add").value = "";
  const taken = providers.some((provider) => provider.name === preset.name);
  show({ ...preset, name: taken ? "" : preset.name, isNew: true });
  $(preset.name && !taken ? (preset.model ? "key" : "model") : "name").focus();
});

window.addEventListener("contextmenu", (event) => event.preventDefault());

reload().catch((error) => {
  // A config file with a mistake in it has to be fixed by hand first.
  $("empty").hidden = false;
  $("empty").textContent = String(error);
});
