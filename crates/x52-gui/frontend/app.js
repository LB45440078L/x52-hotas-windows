// SPDX-License-Identifier: BSD-3-Clause
// Panel logic: a thin view over the service's JSON API.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const AXES = ["x", "y", "twist", "throttle", "rotary-x", "rotary-y", "slider"];
const LEDS = ["fire", "a", "b", "d", "e", "t1", "t2", "t3", "pov", "clutch", "throttle"];
const COLORS = ["off", "red", "amber", "green"];
const PAGES = ["clock", "stopwatch", "status", "custom", "profile", "telemetry"];
const BUTTON_NAMES = [
  "trigger", "fire", "a", "b", "c", "shift", "d", "e",
  "t1-up", "t1-down", "t2-up", "t2-down", "t3-up", "t3-down",
  "trigger-2", "mouse-1", "wheel-down", "wheel-up", "mouse-2",
  "hat-up", "hat-right", "hat-down", "hat-left",
  "thr-hat-up", "thr-hat-right", "thr-hat-down", "thr-hat-left",
  "mode-1", "mode-2", "mode-3", "clutch", "function", "start-stop",
  "reset", "page-up", "page-down", "up", "down", "mfd-select",
];

// The mode dial and the shift switch are selectors, not momentary buttons: their
// bits stay set for as long as that position is selected, so listing them as
// "pressed" would show something that never appears to be released.
const isSelector = (i) => /^(mode-|shift$)/.test(BUTTON_NAMES[i] || "");

let state = null;
let frame = null;
let settings = null;
let profileDraft = null;
let rulesDraft = [];
let selectedButton = null;
let selectedMode = 1;
let shiftLayer = false;
let activeProfile = "";
let serviceUp = false;

const $ = (id) => document.getElementById(id);

function toast(message, isError) {
  const t = $("toast");
  t.textContent = message;
  t.className = "toast" + (isError ? " error" : "");
  clearTimeout(toast._timer);
  toast._timer = setTimeout(() => (t.className = "toast hidden"), 3800);
}

async function call(cmd, args) {
  try {
    return await invoke("service_call", { cmd, args: args || {} });
  } catch (e) {
    toast(String(e), true);
    throw e;
  }
}

// ------------------------------------------------------------------ navigation

document.querySelectorAll(".nav-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".nav-btn").forEach((b) => b.classList.remove("active"));
    btn.classList.add("active");
    document.querySelectorAll(".page").forEach((p) => p.classList.remove("active"));
    $("page-" + btn.dataset.page).classList.add("active");
    if (btn.dataset.page === "buttons") loadProfileDraft();
    if (btn.dataset.page === "profiles") refreshProfiles();
    if (btn.dataset.page === "telemetry") loadTelemetry();
    // The diagnosis card is empty until it runs, which reads as a broken page.
    if (btn.dataset.page === "test") runDiagnostics();
  });
});

// ------------------------------------------------------------------ builds

function buildAxisBars(container, compact) {
  container.innerHTML = "";
  AXES.forEach((axis) => {
    const row = document.createElement("div");
    row.className = "axis-row";
    row.innerHTML = `<span class="name">${axis}</span>
      <span class="axis-track"><span class="axis-fill" data-axis="${axis}"></span></span>
      <span class="val" data-val="${axis}">0%</span>`;
    container.appendChild(row);
  });
}

function buildLedGrid() {
  const grid = $("led-grid");
  grid.innerHTML = "";
  LEDS.forEach((name) => {
    const card = document.createElement("div");
    card.className = "led";
    card.dataset.led = name;
    card.innerHTML = `<div class="lamp off" data-lamp="${name}"></div>
      <div class="name">${name}</div><div class="color" data-color="${name}">off</div>`;
    card.addEventListener("click", () => cycleLed(name));
    grid.appendChild(card);
  });
}

function buildButtonGrid() {
  const grid = $("button-grid");
  grid.innerHTML = "";
  BUTTON_NAMES.forEach((name, index) => {
    const cell = document.createElement("div");
    cell.className = "btn-cell";
    cell.dataset.index = index;
    cell.innerHTML = `<div class="num">${index}</div><div class="act" data-act="${index}">passthrough</div><div class="num">${name}</div>`;
    cell.addEventListener("click", () => selectButton(index));
    grid.appendChild(cell);
  });
}

function buildAxisSelect() {
  const sel = $("axis-select");
  sel.innerHTML = "";
  AXES.forEach((a) => {
    const o = document.createElement("option");
    o.value = a;
    o.textContent = a;
    sel.appendChild(o);
  });
}

// ------------------------------------------------------------------ state

function applyState(s) {
  state = s;
  if (!s) return;

  $("device-chip").textContent = s.connected ? "device connected" : "device offline";
  $("device-chip").className = "status-chip " + (s.connected ? "ok" : "bad");

  for (let i = 0; i < 3; i++) {
    $("mfd" + i).textContent = (s.mfd && s.mfd[i]) || " ";
  }
  $("stopwatch-display").textContent = formatMs(s.stopwatch.elapsed_ms);
  $("stopwatch-big").textContent = formatMs(s.stopwatch.elapsed_ms);

  document.querySelectorAll(".mode-btn").forEach((b) => {
    const m = Number(b.dataset.mode);
    b.classList.toggle("active", m === s.mode);
  });

  $("page-select").value = s.page;
  $("ov-profile").textContent = s.profile + (s.profile_dirty ? " *" : "");
  $("ov-shift").textContent = s.shift ? "on" : "off";
  $("ov-transport").textContent =
    s.device.transport + (s.device.output_available ? " (output)" : " (input only)");
  $("ov-agent").textContent = s.sink.subscribers + " client(s)";
  $("info-transport").textContent = s.device.transport;
  $("output-hint").textContent = s.device.output_available
    ? ""
    : "LED/MFD/clock output unavailable in HIDAPI mode — see docs/HARDWARE-MODE.md";

  // Never fight the user's hand: the service pushes state at 5 Hz and would
  // otherwise snap a slider back while it is being dragged.
  const dragging = document.activeElement;
  if (dragging !== $("mfd-bright")) {
    $("mfd-bright").value = s.mfd_brightness;
    $("mfd-bright-val").textContent = s.mfd_brightness;
  }
  if (dragging !== $("led-level")) {
    $("led-level").value = s.led_brightness;
    $("led-level-val").textContent = s.led_brightness;
  }
  if (dragging !== $("led-bright")) {
    $("led-bright").value = s.led_brightness;
    $("led-bright-val").textContent = s.led_brightness;
  }

  for (const axis of AXES) {
    const v = (s.axes && s.axes[axis]) || 0;
    document.querySelectorAll(`[data-axis="${axis}"]`).forEach((fill) => {
      fill.style.width = (v * 100).toFixed(1) + "%";
    });
    document.querySelectorAll(`[data-val="${axis}"]`).forEach((el) => {
      el.textContent = Math.round(v * 100) + "%";
    });
  }

  const pressed = $("pressed-list");
  const held = (s.buttons || []).filter((i) => !isSelector(i));
  pressed.innerHTML = held.length
    ? held
        .map(
          (i) => `<span class="chip on">${i} ${BUTTON_NAMES[i] || "button"}</span>`
        )
        .join("")
    : '<span class="chip idle">nothing pressed</span>';

  for (const led of LEDS) {
    const color = (s.leds && s.leds[led]) || "off";
    const lamp = document.querySelector(`[data-lamp="${led}"]`);
    if (lamp) lamp.className = "lamp " + color;
    const label = document.querySelector(`[data-color="${led}"]`);
    if (label) label.textContent = color;
  }

  if (s.profile !== activeProfile) {
    activeProfile = s.profile;
  }
  if (!document.querySelector("#page-profiles.active")) {
    // keep the profile list fresh in the background
  }
}

function formatMs(ms) {
  const cs = Math.floor((ms || 0) / 10);
  const m = Math.floor(cs / 6000);
  const s = Math.floor((cs / 100) % 60);
  const h = cs % 100;
  return `${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}.${String(h).padStart(2, "0")}`;
}

function applyInput(f) {
  frame = f;
  const mapping = { x: 0, y: 1, twist: 2, throttle: 3, "rotary-x": 4, "rotary-y": 5, slider: 6 };
  // Feed every axis bar on every page from the 50 Hz input stream, not the 5 Hz
  // state snapshot: that is what makes the panel feel live.
  for (const [axis, idx] of Object.entries(mapping)) {
    const max = idx <= 2 ? 1023 : 255;
    const v = (f.a[idx] || 0) / max;
    document.querySelectorAll(`[data-axis="${axis}"]`).forEach((fill) => {
      fill.style.width = (v * 100).toFixed(1) + "%";
    });
    document.querySelectorAll(`[data-val="${axis}"]`).forEach((el) => {
      el.textContent = Math.round(v * 100) + "%";
    });
  }

  // Circular gimbal. Raw axis values follow the DirectInput convention: 0 is
  // left/top and the maximum is right/bottom, which is already screen space.
  const gdot = $("gimbal-dot");
  if (gdot) {
    const gx = 100 + ((f.a[0] || 0) / 1023 - 0.5) * 148;
    const gy = 100 + ((f.a[1] || 0) / 1023 - 0.5) * 148;
    gdot.setAttribute("cx", gx.toFixed(1));
    gdot.setAttribute("cy", gy.toFixed(1));
  }
  const gtw = $("gimbal-twist");
  if (gtw) {
    const deg = -90 + ((f.a[2] || 0) / 1023 - 0.5) * 180;
    gtw.setAttribute("transform", `rotate(${deg.toFixed(1)} 100 100)`);
  }
  const metric = (id, v) => {
    const el = $(id);
    if (el) el.textContent = Math.round(v * 100) + "%";
  };
  metric("gimbal-x", (f.a[0] || 0) / 1023);
  metric("gimbal-y", (f.a[1] || 0) / 1023);
  metric("gimbal-t", (f.a[2] || 0) / 1023);

  const angle = (f.h || 0) === 0 ? null : (f.h - 1) * 45;
  const dot = $("hat-dot");
  if (angle === null) {
    dot.style.left = "50%";
    dot.style.top = "50%";
  } else {
    const rad = ((angle - 90) * Math.PI) / 180;
    dot.style.left = 50 + Math.cos(rad) * 32 + "%";
    dot.style.top = 50 + Math.sin(rad) * 32 + "%";
  }

  const mini = $("mini-dot");
  mini.style.left = 50 + ((f.tx - 7.5) / 15) * 80 + "%";
  mini.style.top = 50 + ((f.ty - 7.5) / 15) * 80 + "%";

  // f.b arrives as a JSON number, so it has to be converted before shifting:
  // mixing Number and BigInt throws a TypeError, which is why the chips never
  // filled in. The number shown matches the button grid, so the two agree.
  const chips = $("test-buttons");
  if (chips) {
    const mask = BigInt(Math.trunc(Number(f.b) || 0));
    const pressed = [];
    for (let i = 0; i < 39; i++) {
      if ((mask >> BigInt(i)) & 1n && !isSelector(i)) pressed.push(i);
    }
    chips.innerHTML = pressed.length
      ? pressed
          .map(
            (i) =>
              `<span class="chip on"><b>${i}</b>${BUTTON_NAMES[i] || "button"}</span>`
          )
          .join("")
      : '<span class="chip idle">nothing pressed</span>';
  }
}

// ------------------------------------------------------------------ overview + display

document.querySelectorAll(".mode-btn").forEach((btn) => {
  btn.addEventListener("click", async () => {
    selectedMode = Number(btn.dataset.mode);
    await call("set_mode", { mode: selectedMode });
    refreshDraftView();
  });
});

$("page-select").addEventListener("change", (e) => call("set_page", { page: e.target.value }));

$("text-apply").addEventListener("click", async () => {
  const lines = [$("text1").value, $("text2").value, $("text3").value];
  await call("set_text", { lines, show: $("text-show").checked });
  toast("MFD updated");
});

let brightTimer = null;
let brightArgs = {};

function pushBrightness(patch) {
  Object.assign(brightArgs, patch);
  clearTimeout(brightTimer);
  brightTimer = setTimeout(() => {
    call("set_brightness", brightArgs);
    brightArgs = {};
  }, 120);
}

$("mfd-bright").addEventListener("input", (e) => {
  $("mfd-bright-val").textContent = e.target.value;
  pushBrightness({ mfd: Number(e.target.value) });
});
$("led-bright").addEventListener("input", (e) => {
  $("led-bright-val").textContent = e.target.value;
  pushBrightness({ led: Number(e.target.value) });
});
$("led-level").addEventListener("input", (e) => {
  $("led-level-val").textContent = e.target.value;
  pushBrightness({ led: Number(e.target.value) });
});

$("clock-apply").addEventListener("click", async () => {
  await call("set_clock", {
    h24: $("clock-24h").checked,
    clock2_offset: Number($("clock-offset2").value),
    clock3_offset: Number($("clock-offset3").value),
  });
  toast("Clock updated");
});
$("clock-now").addEventListener("click", () => call("clock_now"));

$("sw-start").addEventListener("click", () => call("stopwatch", { op: "start" }));
$("sw-stop").addEventListener("click", () => call("stopwatch", { op: "stop" }));
$("sw-reset").addEventListener("click", () => call("stopwatch", { op: "reset" }));

// ------------------------------------------------------------------ LEDs

async function cycleLed(name) {
  const current = (state && state.leds && state.leds[name]) || "off";
  const next = COLORS[(COLORS.indexOf(current) + 1) % COLORS.length];
  await call("set_led", {
    led: name,
    color: next,
    persist: $("led-persist").checked,
  });
}

$("shift-on").addEventListener("click", () => call("set_shift", { on: true }));
$("shift-off").addEventListener("click", () => call("set_shift", { on: false }));
$("leds-refresh").addEventListener("click", () => call("leds_refresh"));

// ------------------------------------------------------------------ buttons page

async function loadProfileDraft() {
  try {
    const result = await call("profile", { action: "get" });
    profileDraft = result.profile;
    activeProfile = result.name;
    selectedMode = state ? state.mode : 1;
    refreshDraftView();
    $("draft-status").textContent = "Editing " + result.name;
  } catch (e) {
    /* the banner already reported it */
  }
}

function layerKey() {
  return shiftLayer ? "shift_buttons" : "buttons";
}

function currentLayer() {
  if (!profileDraft) return null;
  const mode = profileDraft.modes[String(selectedMode)];
  if (!mode) return null;
  if (!mode[layerKey()]) mode[layerKey()] = {};
  return mode;
}

function bindingFor(index) {
  const layer = currentLayer();
  if (!layer) return null;
  return layer[layerKey()] ? layer[layerKey()][String(index)] : null;
}

function describeAction(a) {
  if (!a) return "passthrough";
  switch (a.action) {
    case "none": return "swallow";
    case "key": return "key " + a.key;
    case "mouse": return "mouse " + a.button;
    case "wheel": return "wheel " + a.delta;
    case "macro": return "macro x" + (a.sequence ? a.sequence.length : 0);
    case "mode": return "mode " + a.mode;
    case "mfd_page": return "page " + a.page;
    case "exec": return a.command;
    case "button": return "button " + a.button;
    default: return "passthrough";
  }
}

function refreshDraftView() {
  document.querySelectorAll(".btn-cell").forEach((cell) => {
    const index = Number(cell.dataset.index);
    const action = bindingFor(index);
    const label = cell.querySelector(".act");
    label.textContent = describeAction(action);
    label.classList.toggle("passthrough", !action);
    cell.classList.toggle("bound", !!action);
    cell.classList.toggle("selected", index === selectedButton);
  });
  document.querySelectorAll("#page-buttons .mode-btn").forEach((b) => {
    b.classList.toggle("active", Number(b.dataset.mode) === selectedMode);
  });
}

document.querySelectorAll("#page-buttons .mode-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    selectedMode = Number(btn.dataset.mode);
    refreshDraftView();
  });
});

$("shift-layer").addEventListener("change", (e) => {
  shiftLayer = e.target.checked;
  refreshDraftView();
});

function selectButton(index) {
  selectedButton = index;
  $("selected-button").textContent = `Button ${index} — ${BUTTON_NAMES[index]}`;
  const action = bindingFor(index);
  const type = action ? action.action : "passthrough";
  $("action-type").value = type;
  if (action) {
    if (action.key) $("action-key").value = action.key;
    if (action.button && type === "mouse") $("action-mouse").value = action.button;
    if (action.delta !== undefined && type === "wheel") $("action-wheel").value = action.delta;
    if (action.sequence) $("action-macro").value = action.sequence.join("\n");
    if (action.mode) $("action-mode").value = String(action.mode);
    if (action.page) $("action-page").value = action.page;
    if (action.command) $("action-command").value = action.command;
    if (action.button !== undefined && type === "button") $("action-button").value = action.button;
  }
  syncActionFields();
  refreshDraftView();
}

function syncActionFields() {
  const type = $("action-type").value;
  document.querySelectorAll("[data-for]").forEach((el) => {
    el.style.display = el.dataset.for === type ? "block" : "none";
  });
}

$("action-type").addEventListener("change", syncActionFields);

$("action-apply").addEventListener("click", () => {
  if (selectedButton === null) {
    toast("Pick a button first", true);
    return;
  }
  const layer = currentLayer();
  if (!layer) return;
  if (!layer[layerKey()]) layer[layerKey()] = {};
  const type = $("action-type").value;
  let action = null;
  if (type === "passthrough") {
    delete layer[layerKey()][String(selectedButton)];
    action = null;
  } else if (type === "none") {
    action = { action: "none" };
  } else if (type === "key") {
    action = { action: "key", key: $("action-key").value.trim() };
  } else if (type === "mouse") {
    action = { action: "mouse", button: $("action-mouse").value };
  } else if (type === "wheel") {
    action = { action: "wheel", delta: Number($("action-wheel").value) };
  } else if (type === "macro") {
    action = {
      action: "macro",
      sequence: $("action-macro").value.split("\n").map((s) => s.trim()).filter(Boolean),
    };
  } else if (type === "mode") {
    action = { action: "mode", mode: Number($("action-mode").value) };
  } else if (type === "mfd_page") {
    action = { action: "mfd_page", page: $("action-page").value };
  } else if (type === "exec") {
    action = { action: "exec", command: $("action-command").value };
  } else if (type === "button") {
    action = { action: "button", button: Number($("action-button").value) };
  }
  if (action) layer[layerKey()][String(selectedButton)] = action;
  refreshDraftView();
  $("draft-status").textContent = "Staged — apply the profile to send it to the service.";
});

$("action-clear").addEventListener("click", () => {
  if (selectedButton === null) return;
  const layer = currentLayer();
  if (layer && layer[layerKey()]) delete layer[layerKey()][String(selectedButton)];
  refreshDraftView();
});

$("profile-apply").addEventListener("click", async () => {
  if (!profileDraft) return;
  await call("profile", { action: "set", profile: profileDraft });
  toast("Profile applied");
  $("draft-status").textContent = "Applied to the service.";
});

$("profile-save").addEventListener("click", async () => {
  if (!profileDraft) return;
  await call("profile", { action: "save", name: activeProfile });
  toast("Profile saved");
  $("draft-status").textContent = "Saved as " + activeProfile;
});

// ------------------------------------------------------------------ test page

const LEVEL_GLYPH = { ok: "✓", warn: "!", fail: "✕" };

async function runDiagnostics(attempt = 0) {
  const list = $("diag-list");
  try {
    const result = await call("diagnostics");
    // The row markup has to match the .check grid in styles.css - it previously
    // used a class that had no rules, so the columns never lined up.
    list.innerHTML = (result.checks || [])
      .map(
        (c) => `<div class="check ${c.level}">
        <span class="lvl">${LEVEL_GLYPH[c.level] || "·"}</span>
        <span class="name">${c.name}</span>
        <span class="detail">${c.detail}</span>
      </div>`
      )
      .join("");
  } catch (e) {
    // Called on page open, which can land before the pipe client is ready. Retry
    // twice, then show the failure instead of leaving the card silently empty.
    if (attempt < 2) {
      setTimeout(() => runDiagnostics(attempt + 1), 700);
      return;
    }
    list.innerHTML = `<div class="check fail">
      <span class="lvl">✕</span>
      <span class="name">Health check</span>
      <span class="detail">${e}</span>
    </div>`;
  }
}

$("run-diagnostics").addEventListener("click", runDiagnostics);

let driftTimer = null;

$("drift-start").addEventListener("click", async () => {
  await call("drift", { op: "start" });
  $("drift-status").textContent = "Measuring — keep the stick still…";
  clearInterval(driftTimer);
  driftTimer = setInterval(async () => {
    try {
      const s = await invoke("service_state");
      applyState(s);
      renderDrift(s.drift);
    } catch (e) {
      /* keep the previous table */
    }
  }, 500);
  setTimeout(async () => {
    clearInterval(driftTimer);
    await call("drift", { op: "stop" });
    $("drift-status").textContent = "Measurement complete.";
    const s = await invoke("service_state");
    applyState(s);
    renderDrift(s.drift);
  }, 5000);
});

$("drift-stop").addEventListener("click", async () => {
  clearInterval(driftTimer);
  await call("drift", { op: "stop" });
  $("drift-status").textContent = "Stopped.";
});

function renderDrift(drift) {
  if (!drift) return;
  const tbody = $("drift-table").querySelector("tbody");
  tbody.innerHTML = "";
  Object.entries(drift.axes || {}).forEach(([name, d]) => {
    const centred = ["x", "y", "twist"].includes(name);
    const offset = d.offset || 0;
    const verdict = !centred
      ? ""
      : Math.abs(offset) > 0.08
      ? "needs correction"
      : Math.abs(offset) > 0.03
      ? "slight drift"
      : "centred";
    const tr = document.createElement("tr");
    tr.innerHTML = `<td>${name}</td>
      <td>${(offset * 100).toFixed(1)}%</td>
      <td>${((d.jitter || 0) * 100).toFixed(1)}%</td>
      <td>${verdict}</td>`;
    tbody.appendChild(tr);
  });
}

$("axis-apply").addEventListener("click", async () => {
  await call("apply_axis", {
    axis: $("axis-select").value,
    center: Number($("axis-center").value) / 100,
    deadzone: Number($("axis-dz").value) / 100,
    curve: Number($("axis-curve").value) / 100,
    invert: $("axis-invert").checked,
  });
  toast("Axis updated");
});

$("axis-center").addEventListener("input", (e) => {
  $("axis-center-val").textContent = (Number(e.target.value) / 100).toFixed(2);
});
$("axis-dz").addEventListener("input", (e) => {
  $("axis-dz-val").textContent = (Number(e.target.value) / 100).toFixed(2);
});
$("axis-curve").addEventListener("input", (e) => {
  $("axis-curve-val").textContent = (Number(e.target.value) / 100).toFixed(2);
});

// ------------------------------------------------------------------ profiles

async function refreshProfiles() {
  try {
    const result = await call("profile", { action: "list" });
    const list = $("profile-list");
    list.innerHTML = "";
    (result.profiles || []).forEach((name) => {
      const li = document.createElement("li");
      li.textContent = name + (name === result.current ? "  •" : "");
      li.className = name === result.current ? "active" : "";
      li.dataset.name = name;
      li.addEventListener("click", () => {
        list.querySelectorAll("li").forEach((x) => x.classList.remove("active"));
        li.classList.add("active");
      });
      list.appendChild(li);
    });
    const detail = await call("profile", { action: "get" });
    $("profile-json").textContent = JSON.stringify(detail.profile, null, 2).slice(0, 4000);
  } catch (e) {
    /* banner reports it */
  }
}

function selectedProfileName() {
  const active = document.querySelector("#profile-list li.active");
  return active ? active.dataset.name : null;
}

$("profile-load").addEventListener("click", async () => {
  const name = selectedProfileName();
  if (!name) return toast("Select a profile", true);
  await call("profile", { action: "load", name });
  toast("Loaded " + name);
  refreshProfiles();
});

$("profile-delete").addEventListener("click", async () => {
  const name = selectedProfileName();
  if (!name) return toast("Select a profile", true);
  await call("profile", { action: "delete", name });
  toast("Deleted " + name);
  refreshProfiles();
});

$("profile-new").addEventListener("click", async () => {
  const name = $("new-profile-name").value.trim();
  if (!name) return toast("Name the new profile", true);
  await call("profile", { action: "create", name });
  toast("Created " + name);
  refreshProfiles();
});

$("profile-export").addEventListener("click", async () => {
  const detail = await call("profile", { action: "get" });
  const blob = new Blob([JSON.stringify(detail.profile, null, 2)], { type: "application/json" });
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = (detail.name || "profile") + ".json";
  a.click();
  URL.revokeObjectURL(a.href);
});

$("profile-import").addEventListener("click", () => $("import-file").click());
$("import-file").addEventListener("change", async (e) => {
  const file = e.target.files[0];
  if (!file) return;
  const text = await file.text();
  try {
    const profile = JSON.parse(text);
    await call("profile", { action: "set", profile });
    await call("profile", { action: "save", name: profile.name || "Imported" });
    toast("Imported " + (profile.name || "profile"));
    refreshProfiles();
  } catch (err) {
    toast("Import failed: " + err, true);
  }
  e.target.value = "";
});

// ------------------------------------------------------------------ telemetry

let telemetryLoaded = false;

async function loadTelemetry() {
  const result = await call("telemetry");
  $("telemetry-source").value = result.source || "none";
  $("telemetry-status").textContent = result.valid
    ? "live"
    : result.connected
    ? "no flight data"
    : "offline — " + (result.error || "no source");

  const values = $("telemetry-values");
  values.innerHTML = "";
  Object.entries(result.values || {}).forEach(([k, v]) => {
    const div = document.createElement("div");
    div.className = "v";
    div.innerHTML = `${k} <b>${typeof v === "number" ? v.toFixed(1) : v}</b>`;
    values.appendChild(div);
  });

  if (!telemetryLoaded) {
    const detail = await call("profile", { action: "get" });
    const s = detail.profile.settings;
    $("tmpl1").value = s.telemetry_lines[0];
    $("tmpl2").value = s.telemetry_lines[1];
    $("tmpl3").value = s.telemetry_lines[2];
    rulesDraft = (detail.profile.telemetry_rules || []).map((r) => ({ ...r }));
    renderRules();
    telemetryLoaded = true;
  }
}

$("telemetry-apply").addEventListener("click", async () => {
  await call("set_telemetry", { source: $("telemetry-source").value });
  telemetryLoaded = false;
  loadTelemetry();
});
$("telemetry-probe").addEventListener("click", loadTelemetry);

$("telemetry-lines").addEventListener("click", async () => {
  await call("set_telemetry", {
    lines: [$("tmpl1").value, $("tmpl2").value, $("tmpl3").value],
  });
  toast("Template saved");
});

function renderRules() {
  const tbody = $("rule-table").querySelector("tbody");
  tbody.innerHTML = "";
  rulesDraft.forEach((rule, index) => {
    const tr = document.createElement("tr");
    tr.innerHTML = `
      <td><input data-rule="${index}" data-field="when" value="${rule.when || ""}" /></td>
      <td><select data-rule="${index}" data-field="led">${LEDS.map(
        (l) => `<option ${l === rule.led ? "selected" : ""}>${l}</option>`
      ).join("")}</select></td>
      <td><select data-rule="${index}" data-field="color">${COLORS.slice(1).map(
        (c) => `<option ${c === rule.color ? "selected" : ""}>${c}</option>`
      ).join("")}</select></td>
      <td><input type="checkbox" data-rule="${index}" data-field="enabled" ${
      rule.enabled !== false ? "checked" : ""
    } /></td>
      <td><button data-remove="${index}" class="link">remove</button></td>`;
    tbody.appendChild(tr);
  });

  tbody.querySelectorAll("input,select").forEach((el) => {
    el.addEventListener("change", (e) => {
      const i = Number(e.target.dataset.rule);
      const field = e.target.dataset.field;
      rulesDraft[i][field] =
        e.target.type === "checkbox" ? e.target.checked : e.target.value;
    });
  });
  tbody.querySelectorAll("[data-remove]").forEach((el) => {
    el.addEventListener("click", (e) => {
      rulesDraft.splice(Number(e.target.dataset.remove), 1);
      renderRules();
    });
  });
}

$("rule-add").addEventListener("click", () => {
  rulesDraft.push({ when: "alt < 1000", led: "t1", color: "red", enabled: true });
  renderRules();
});

$("rules-save").addEventListener("click", async () => {
  await call("set_telemetry", { rules: rulesDraft });
  toast("Rules saved");
});

// ------------------------------------------------------------------ settings

async function loadSettings() {
  try {
    settings = await call("get_settings");
    $("set-autostart").checked = !!settings.autostart;
    $("set-minimized").checked = !!settings.start_minimized;
    $("set-autosave").checked = !!settings.autosave;
    $("set-virtual-pad").checked = !!settings.virtual_joystick;
  } catch (e) {
    /* service offline */
  }
}

$("settings-save").addEventListener("click", async () => {
  const result = await call("set_settings", {
    autostart: $("set-autostart").checked,
    start_minimized: $("set-minimized").checked,
    autosave: $("set-autosave").checked,
    virtual_joystick: $("set-virtual-pad").checked,
  });
  settings = result;
  toast("Settings saved");
});

$("link-test").addEventListener("click", async () => {
  const result = await call("link_test");
  $("link-result").textContent = JSON.stringify(result, null, 2);
});

$("service-reconnect").addEventListener("click", async () => {
  await call("reconnect");
  toast("Asked the service to reopen the device");
});

$("check-update").addEventListener("click", async () => {
  $("update-status").textContent = "Checking…";
  try {
    const result = await invoke("check_update");
    $("update-status").textContent = result.available
      ? `Version ${result.version} is available. ${result.notes || ""}`
      : "You are running the latest version.";
  } catch (e) {
    $("update-status").textContent = "Update check unavailable: " + e;
  }
});

$("banner-retry").addEventListener("click", () => window.location.reload());

// ------------------------------------------------------------------ boot

async function boot() {
  buildAxisBars($("axis-bars"), false);
  buildAxisBars($("test-axis-bars"), true);
  buildLedGrid();
  buildButtonGrid();
  buildAxisSelect();
  syncActionFields();

  try {
    const info = await invoke("app_info");
    $("info-pipe").textContent = info.service_pipe;
    $("info-data").textContent = info.data;
    $("info-version").textContent = "v" + info.version;
  } catch (e) {
    /* ignore */
  }

  try {
    const s = await invoke("service_state");
    applyState(s);
    serviceUp = true;
    $("device-chip").className = "status-chip " + (s.connected ? "ok" : "bad");
  } catch (e) {
    serviceUp = false;
  }

  loadSettings();
  await refreshProfiles();
}

// ----------------------------------------------------------- windows service
// The panel never runs elevated. Each action hands the work to the service
// binary through an elevated child, so Windows shows its own consent prompt.

async function serviceAction(action) {
  const out = $("svc-result");
  if (out) out.textContent = action + "…";
  try {
    const msg = await invoke("service_manage", { action });
    if (out) out.textContent = msg;
  } catch (e) {
    if (out) out.textContent = String(e);
  }
}

for (const [id, action] of [
  ["svc-install", "install"],
  ["svc-start", "start"],
  ["svc-stop", "stop"],
  ["svc-remove", "uninstall"],
]) {
  const el = $(id);
  if (el) el.addEventListener("click", () => serviceAction(action));
}

function wireEvents() {
  listen("state", (event) => applyState(event.payload));
  listen("input", (event) => applyInput(event.payload));
  listen("service", (event) => {
    const up = !!event.payload.connected;
    const banner = $("service-banner");
    if (up) {
      banner.classList.add("hidden");
    } else {
      banner.classList.remove("hidden");
      $("service-banner-text").textContent =
        "Service offline — " +
        (event.payload.error || "is the X52 Pro service installed and running?");
      $("device-chip").textContent = "service offline";
      $("device-chip").className = "status-chip bad";
    }
    serviceUp = up;
  });
  listen("action", (event) => {
    const line = event.payload.text;
    if (line) console.debug("action", line);
  });
  listen("notice", (event) => toast(event.payload.message));
}

// A classic script has no top-level await: wire the event listeners inside an
// async entry point so a failure is reported instead of leaving a dead page.
window.addEventListener("error", (e) => {
  const chip = document.getElementById("device-chip");
  if (chip) {
    chip.textContent = "panel error";
    chip.className = "status-chip bad";
  }
  console.error(e.message);
});

(async function start() {
  try {
    wireEvents();
    await boot();
  } catch (err) {
    console.error(err);
    toast("Panel failed to start: " + err, true);
  }
})();
