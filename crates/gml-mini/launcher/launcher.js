const ru = navigator.language.startsWith("ru");
const strings = ru ? {
  title: "Сервер Mini",
  hint: "Укажите адрес запущенного сервера TaleShift. Подключайтесь только к знакомому серверу.",
  address: "Адрес сервера", submit: "Подключиться", hide: "Свернуть", cancel: "Отмена",
  busy: "Подключение…", invalid: "Укажите адрес HTTP или HTTPS без пути, пароля и параметров.",
  offline: "Сервер недоступен. Проверьте адрес, порт и подключение к сети.",
  unsupported: "По этому адресу нет интерфейса TaleShift Mini. Проверьте адрес или обновите сервер.",
} : {
  title: "Mini server",
  hint: "Enter the address of a running TaleShift server. Only connect to a server you trust.",
  address: "Server address", submit: "Connect", hide: "Hide", cancel: "Cancel",
  busy: "Connecting…", invalid: "Enter an HTTP or HTTPS address without a path, password or parameters.",
  offline: "Server unavailable. Check the address, port and network connection.",
  unsupported: "TaleShift Mini is unavailable at this address. Check the address or update the server.",
};
const { invoke } = window.__TAURI__.core;
const field = document.querySelector("#address");
const submit = document.querySelector("#submit");
const cancel = document.querySelector("#cancel");
const statusLine = document.querySelector("#status");
const form = document.querySelector("form");
document.documentElement.lang = ru ? "ru" : "en";
document.querySelector("h1").textContent = strings.title;
document.querySelector("#hint").textContent = strings.hint;
document.querySelector("label").textContent = strings.address;
submit.textContent = strings.submit;
cancel.textContent = strings.cancel;
cancel.onclick = () => history.back();
document.addEventListener("keydown", event => {
  if (event.key === "Escape" && !cancel.hidden) cancel.click();
});
const hide = document.querySelector("#hide");
hide.title = strings.hide;
hide.onclick = () => invoke("mini_window", { action: "hide" });
document.querySelector("header").onmousedown = event => {
  if (event.target === event.currentTarget && !event.button) invoke("mini_window", { action: "drag" });
};

async function connect() {
  if (submit.disabled) return;
  cancel.disabled = submit.disabled = field.disabled = true;
  submit.textContent = strings.busy;
  statusLine.textContent = "";
  try {
    const url = await invoke("connect", { address: field.value });
    try { localStorage.setItem("server", new URL(url).origin); } catch {}
    location.replace(url);
  } catch (error) {
    statusLine.textContent = strings[error] || strings.offline;
  } finally {
    cancel.disabled = submit.disabled = field.disabled = false;
    submit.textContent = strings.submit;
  }
}

form.onsubmit = event => {
  event.preventDefault();
  connect();
};

async function start() {
  let saved;
  try { saved = localStorage.getItem("server"); } catch {}
  field.value = saved || await invoke("server_hint");
  if (location.search === "?settings") {
    cancel.hidden = history.length < 2;
    field.select();
  } else await connect();
}

start().catch(() => { statusLine.textContent = strings.offline; });
