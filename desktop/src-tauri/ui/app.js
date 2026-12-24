/* Vira launcher UI wiring: consumes `vira://event` messages from Rust. */
"use strict";

const stageOrder = ["paths", "data", "secrets", "runtimes", "pythonenv", "ocrhealth"];
const $ = (id) => document.getElementById(id);

const els = {
  progress: $("progress"),
  message: $("message"),
  title: $("stage-title"),
  steps: document.getElementById("steps"),
  errorBox: $("error-box"),
  errorDetail: $("error-detail"),
  start: $("start"),
  retry: $("retry"),
  installAi: $("install-ai"),
  aiBadge: $("ai-badge"),
  note: $("note"),
  // "Install AI" detail panel (replaces the checklist while installing).
  aiPanel: $("ai-panel"),
  aiSteps: $("ai-steps"),
  aiStats: $("ai-stats"),
  aiFile: $("ai-file"),
  aiFileName: $("ai-file-name"),
  aiFilePct: $("ai-file-pct"),
  aiFileBar: $("ai-file-bar"),
  aiComment: $("ai-comment"),
  aiActions: $("ai-actions"),
  aiDeep: $("ai-deep"),
  aiReset: $("ai-reset"),
  // New-version banner.
  banner: $("update-banner"),
  updTitle: $("upd-title"),
  updSub: $("upd-sub"),
  updPrimary: $("upd-primary"),
  updBarWrap: $("upd-bar-wrap"),
  updBar: $("upd-bar"),
  updStats: $("upd-stats"),
  version: $("app-version"),
};

/** Last UpdateInfo pushed by Rust (null until the release check answers). */
let update = null;
/** Which AI repair is running: "install" | "deep" | "reset". */
let aiMode = "install";
/** The overall bar never moves backwards between events. */
let lastProgress = 0;
/** Last per-file byte sample, for the speed/ETA readout. */
let lastFileSample = null;

function setProgress(p) {
  const v = Math.max(lastProgress, Math.max(0, Math.min(100, Number(p) || 0)));
  lastProgress = v;
  els.progress.style.width = v + "%";
  document.getElementById("progress-shell").setAttribute("aria-valuenow", String(v));
}

function mb(bytes) {
  const b = Number(bytes) || 0;
  if (b >= 1073741824) return (b / 1073741824).toFixed(2) + " GB";
  if (b >= 1048576) return (b / 1048576).toFixed(1) + " MB";
  if (b > 0) return b + " KB";
  return "0 MB";
}

function stageRows() {
  return Object.fromEntries(
    Array.from(els.steps.querySelectorAll("li")).map((li) => [li.dataset.stage, li]),
  );
}

function markStage(name, cls) {
  const li = stageRows()[name];
  if (!li) return;
  li.classList.remove("active", "done", "error");
  if (cls) li.classList.add(cls);
}

/** Mark every row done except rows holding a final verdict (e.g. OCR health). */
function markSetupDone() {
  stageOrder.forEach((s) => {
    const li = stageRows()[s];
    if (li && !li.dataset.final) markStage(s, "done");
  });
}

function setError(title, detail) {
  els.errorBox.classList.remove("hidden");
  els.errorDetail.textContent = detail || "";
  els.errorBox.querySelector("strong").textContent = title || "Something went wrong";
}

function clearError() {
  els.errorBox.classList.add("hidden");
}

/** Swap the bootstrap checklist for the AI-install panel (or back). */
function setAiMode(on) {
  els.steps.classList.toggle("hidden", on);
  els.aiPanel.classList.toggle("hidden", !on);
}

/** Clear the transient AI indicators so a retry starts from a clean panel. */
function clearAiIndicators() {
  els.progress.classList.remove("busy");
  for (const li of els.aiSteps.querySelectorAll("li")) li.classList.remove("error");
}

/** Render the AiProgress payload: phase chips, counts, file bar, comment. */
function renderAi(a) {
  if (!a) return;
  setAiMode(true);

  const step = Number(a.step) || 0;
  for (const li of els.aiSteps.querySelectorAll("li")) {
    const s = Number(li.dataset.step);
    li.classList.toggle("done", step > 0 && s < step);
    li.classList.toggle("active", s === step);
  }

  // Every row is optional: pip phases publish no byte sizes, and phase 0
  // publishes no file counts until TOTAL arrives. Hide what we don't know
  // rather than rendering a plausible-looking wrong number.
  const bits = [];
  if (a.total > 0) bits.push(`${mb(a.done)} of ${mb(a.total)}`);
  if (a.files_total > 0) bits.push(`${a.files_done} of ${a.files_total} files`);
  if (a.verified > 0 && a.files_total > 0) bits.push(`✓ ${a.verified} verified`);
  els.aiStats.textContent = bits.join("  ·  ");
  els.aiStats.classList.toggle("hidden", bits.length === 0);

  const showFile = !!a.file && a.file_total > 0;
  els.aiFile.classList.toggle("hidden", !showFile);
  // Striped movement on the overall bar while a phase has no byte counts
  // (pip install, final test): the user sees it is still running.
  els.progress.classList.toggle("busy", step >= 2 && !showFile);
  if (showFile) {
    const pct = Math.max(0, Math.min(100, Number(a.file_pct) || 0));
    const now = performance.now();
    let extra = "";
    if (lastFileSample && lastFileSample.file === a.file && now - lastFileSample.t >= 400) {
      const dt = (now - lastFileSample.t) / 1000;
      const speed = Math.max(0, (a.file_done - lastFileSample.bytes) / dt);
      if (speed > 0) {
        const eta = Math.max(0, (a.file_total - a.file_done) / speed);
        extra = `  ·  ${mb(speed)}/s  ·  ${Math.ceil(eta)}s left`;
      }
    }
    lastFileSample = { file: a.file, bytes: a.file_done, t: now };
    els.aiFileName.textContent = a.file;
    els.aiFilePct.textContent = `${pct}%  ·  ${mb(a.file_done)} / ${mb(a.file_total)}${extra}`;
    els.aiFileBar.style.width = pct + "%";
  }

  els.aiComment.textContent = a.comment || "";
}

/** Render the update banner for every state of the download lifecycle. */
function renderUpdate(u) {
  if (!u) return;
  update = u;
  els.banner.classList.remove("hidden");
  els.updTitle.textContent = `Vira ${u.version} is available`;

  const size = u.size > 0 ? ` · ${mb(u.size)} download` : "";
  const pct = Math.max(0, Math.min(100, Number(u.pct) || 0));
  els.updBar.style.width = pct + "%";

  switch (u.state) {
    case "downloading":
      els.updSub.textContent = "Downloading the installer — you can keep using Vira meanwhile.";
      els.updPrimary.textContent = "Downloading…";
      els.updPrimary.disabled = true;
      els.updBarWrap.classList.remove("hidden");
      els.updStats.textContent = `${mb(u.done)} of ${mb(u.total || u.size)}  ·  ${pct}%`;
      break;
    case "ready":
      els.updSub.textContent = "Installer downloaded. Vira will close and the installer will open.";
      els.updPrimary.textContent = "Install & restart";
      els.updPrimary.disabled = false;
      els.updBarWrap.classList.remove("hidden");
      els.updStats.textContent = `${mb(u.done)} of ${mb(u.total || u.size)}  ·  ready`;
      break;
    case "failed":
      els.updSub.textContent = "The download did not finish — nothing was lost, try again.";
      els.updPrimary.textContent = "Try again";
      els.updPrimary.disabled = false;
      els.updBarWrap.classList.add("hidden");
      break;
    default: {
      const head = u.notes || "A newer build is ready.";
      els.updSub.textContent = size ? `${head}${size}` : head;
      els.updPrimary.textContent = "Update now";
      els.updPrimary.disabled = false;
      els.updBarWrap.classList.add("hidden");
    }
  }
}

async function init() {
  const tauri = window.__TAURI__;
  if (!tauri) return;

  const { listen } = tauri.event;
  const { invoke } = tauri.core;

  $("open-logs").addEventListener("click", () => invoke("open_logs"));
  $("open-logs-2").addEventListener("click", () => invoke("open_logs"));

  // Footer credits: open the author's links in the user's browser.
  for (const a of document.querySelectorAll("button[data-url]")) {
    a.addEventListener("click", () =>
      invoke("open_url", { url: a.getAttribute("data-url") }),
    );
  }
  els.retry.addEventListener("click", () => {
    clearError();
    stageOrder.forEach((s) => {
      const li = stageRows()[s];
      if (li) delete li.dataset.final;
      markStage(s, null);
    });
    const ocrRow = stageRows().ocrhealth;
    if (ocrRow) {
      markStage("ocrhealth", "active");
      ocrRow.lastChild.textContent = "OCR engine: checking…";
    }
    lastProgress = 0;
    lastFileSample = null;
    setProgress(0);
    invoke("retry_setup");
  });
  els.start.addEventListener("click", () => {
    els.start.disabled = true;
    els.start.textContent = "Starting…";
    els.note.textContent = "Starting services — the studio will open here automatically.";
    // A new operation owns a new progress baseline: the bootstrap already
    // reached 100, so without this every later event would clamp to full.
    lastProgress = 0;
    lastFileSample = null;
    clearError();
    invoke("start_studio");
  });
  els.installAi.addEventListener("click", () => {
    els.installAi.disabled = true;
    els.installAi.textContent = "Installing…";
    aiMode = "install";
    lastProgress = 0;
    lastFileSample = null;
    clearAiIndicators();
    clearError();
    // force: a failed install may still have a marker from an earlier run;
    // without force the command would no-op instead of repairing.
    invoke("install_ai", { force: true }).catch((e) => {
      setAiState("not_installed");
      setError("Install AI could not start", String(e));
    });
  });
  els.aiDeep.addEventListener("click", () => {
    els.aiDeep.disabled = true;
    els.installAi.disabled = true;
    aiMode = "deep";
    lastProgress = 0;
    lastFileSample = null;
    clearAiIndicators();
    clearError();
    invoke("install_ai", { force: true, deep: true }).catch((e) => {
      setError("Deep repair could not start", String(e));
      els.aiDeep.disabled = false;
    });
  });
  els.aiReset.addEventListener("click", () => {
    if (!window.confirm("This will restart the studio. Continue?")) return;
    els.aiReset.disabled = true;
    els.aiDeep.disabled = true;
    els.installAi.disabled = true;
    aiMode = "reset";
    lastProgress = 0;
    lastFileSample = null;
    clearAiIndicators();
    clearError();
    invoke("full_reset_ai").catch((e) => {
      setError("Full reset could not start", String(e));
      els.aiReset.disabled = false;
    });
  });

  // Update banner actions.
  els.updPrimary.addEventListener("click", async () => {
    if (!update) return;
    if (update.state === "ready") {
      els.updPrimary.disabled = true;
      els.updPrimary.textContent = "Starting installer…";
      try {
        await invoke("run_update");
      } catch (e) {
        // The launcher survives a failed spawn — say why, offer the retry.
        els.updSub.textContent = String(e);
        els.updPrimary.disabled = false;
        els.updPrimary.textContent = "Install & restart";
      }
      return;
    }
    els.updPrimary.disabled = true;
    els.updPrimary.textContent = "Downloading…";
    invoke("download_update");
  });
  $("upd-page").addEventListener("click", () => {
    if (update && update.page) invoke("open_url", { url: update.page });
  });
  $("upd-later").addEventListener("click", () => els.banner.classList.add("hidden"));

  await listen("vira://event", (event) => {
    const payload = event.payload || {};
    handleMessage(payload);
  });

  // Sync with whatever already happened before this page loaded.
  try {
    const snap = await invoke("get_snapshot");
    if (snap && snap.stage) {
      if (snap.version) els.version.textContent = `Vira ${snap.version}`;
      handleMessage({
        stage: snap.stage,
        message: snap.stage_message ?? "",
        error: snap.failed || undefined,
        progress: null,
      });
      // The release check may have answered before this page loaded.
      if (snap.update) renderUpdate(snap.update);
      applyAiState(snap.ai_state);
    }
  } catch (e) {
    // ignore
  }
}

const stageTitles = {
  init: "Starting Vira",
  paths: "Locating application files",
  data: "Preparing your data folder",
  secrets: "Loading settings",
  runtimes: "Verifying built-in runtimes",
  pythonenv: "Preparing Python libraries",
  ocrhealth: "Checking the OCR engine",
  ready: "Ready",
  starting: "Starting the studio",
  ports: "Allocating local ports",
  migrate: "Updating your database",
  backend: "Starting translator service",
  frontend: "Starting studio interface",
  app: "Studio running",
  failed: "Something went wrong",
  aiinstall: "Installing AI libraries",
};

function handleMessage(payload) {
  // Rust serializes Stage as snake_case (PythonEnv → "python_env",
  // AiInstall → "ai_install") while this UI names the checklist rows
  // "pythonenv"/"aiinstall". Normalize once here so every case below —
  // notably the aiinstall success branch that flips the AI badge — matches.
  const rawStage = payload.stage;
  const stage =
    rawStage === "python_env" ? "pythonenv"
    : rawStage === "ocr_health" ? "ocrhealth"
    : rawStage === "ai_install" ? "aiinstall"
    : rawStage;
  const { message, detail, progress, error, ai, update: upd } = payload;
  if (message) els.message.textContent = message;
  if (progress !== null && progress !== undefined) setProgress(progress);
  if (ai) renderAi(ai);
  if (upd) renderUpdate(upd);

  switch (stage) {
    case "paths": markStage("paths", "active"); break;
    case "data": for (const s of stageBefore("data")) markStage(s, "done"); markStage("data", "active"); break;
    case "secrets": for (const s of stageBefore("secrets")) markStage(s, "done"); markStage("secrets", "active"); break;
    case "runtimes": for (const s of stageBefore("runtimes")) markStage(s, "done"); markStage("runtimes", "active"); break;
    case "pythonenv": for (const s of stageBefore("pythonenv")) markStage(s, "done"); markStage("pythonenv", "active"); break;
    case "ocrhealth": {
      const li = stageRows().ocrhealth;
      for (const s of stageBefore("ocrhealth")) markStage(s, "done");
      if (li) {
        li.dataset.final = "1"; // "ready" must not overwrite this verdict
        li.classList.remove("active", "done", "error");
        // The first event ("Checking the OCR engine…") carries no reason:
        // that is a pending state, not a failure. Show the same amber dot as
        // every other in-progress row instead of flashing red.
        if (payload.reason === "ok") li.classList.add("done");
        else if (!payload.reason) li.classList.add("active");
        else if (payload.reason !== "not_installed") li.classList.add("error");
        if (message) li.lastChild.textContent = message;
      }
      break;
    }
    case "ready": {
      markSetupDone();
      markStage("ready", "done");
      els.title.textContent = "Ready";
      els.start.disabled = false;
      els.start.textContent = "Start";
      els.message.textContent = message || "Ready — press Start to open the studio.";
      setAiMode(false);
      clearError();
      // The initial snapshot usually lands before setup decides the AI
      // state (Unknown); re-read it now that Ready has been reached.
      const tauri = window.__TAURI__;
      if (tauri) {
        tauri.core
          .invoke("get_snapshot")
          .then((s) => s && applyAiState(s.ai_state))
          .catch(() => {});
      }
      break;
    }
    case "ports":
    case "migrate":
    case "backend":
    case "frontend":
    case "app": {
      els.title.textContent = stageTitles[stage] || "Starting the studio";
      markSetupDone();
      markStage("ready", "done");
      break;
    }
    case "aiinstall": {
      els.title.textContent = stageTitles.aiinstall;
      if (progress !== null && progress !== undefined) setProgress(progress);
      if (error) {
        // Failure: offer a retry (requirement #7). The package cache is
        // kept, so retrying resumes instead of starting over. The panel
        // stays up so the user can see exactly where it stopped.
        setAiState("not_installed");
        els.installAi.disabled = false;
        els.installAi.textContent = "Retry install";
        els.aiActions.classList.remove("hidden");
        els.aiDeep.disabled = false;
        els.progress.classList.remove("busy");
        // Full reset is the last rung: after a Deep repair or a failed reset.
        els.aiReset.classList.toggle("hidden", aiMode !== "deep" && aiMode !== "reset");
        const active = els.aiSteps.querySelector("li.active");
        if (active) active.classList.add("error");
        setAiMode(true);
      } else if (progress >= 100) {
        els.title.textContent = "AI libraries installed";
        els.progress.classList.remove("busy");
        for (const li of els.aiSteps.querySelectorAll("li")) {
          li.classList.remove("active", "error");
          li.classList.add("done");
        }
        clearError();
        setAiState("installed");
        els.aiActions.classList.add("hidden");
        // Hand the screen back to the normal checklist, fully ticked.
        setAiMode(false);
        markSetupDone();
        markStage("ready", "done");
        els.message.textContent =
          message || "AI libraries installed — press Start to open the studio.";
        els.start.disabled = false;
        // The OCR checklist row was painted before this install: re-check it
        // now instead of leaving a stale red line.
        const ocrRow = stageRows().ocrhealth;
        if (ocrRow) {
          ocrRow.dataset.final = "1";
          markStage("ocrhealth", "active");
          ocrRow.lastChild.textContent = "OCR engine: re-checking…";
        }
        const tauri = window.__TAURI__;
        if (tauri) tauri.core.invoke("check_ocr_health").catch(() => {});
      }
      break;
    }
    case "failed": {
      stageOrder.forEach((s) => {
        if (!stageRows()[s].classList.contains("done")) markStage(s, "error");
      });
      els.title.textContent = "Something went wrong";
      els.start.disabled = true;
      els.start.textContent = "Start";
      setAiMode(false);
setError(titleFallback(stage), [message, detail].filter(Boolean).join("\n\n"));
      els.note.textContent = "You can retry — progress already made is kept.";
      break;
    }
  }

  if (error) {
    setError(message || "Something went wrong", detail || "");
  }
}

function titleFallback() {
  return "Something went wrong";
}

function stageBefore(stage) {
  const i = stageOrder.indexOf(stage);
  return stageOrder.slice(0, Math.max(0, i));
}

function setAiState(state) {
  if (state === "installed") {
    els.aiBadge.textContent = "installed";
    els.aiBadge.className = "badge ok";
    els.installAi.disabled = true;
    els.installAi.textContent = "AI ready";
  } else if (state === "update_available") {
    els.aiBadge.textContent = "update available";
    els.aiBadge.className = "badge";
    els.installAi.disabled = false;
    els.installAi.textContent = "Update AI";
  } else if (state === "not_installed") {
    els.aiBadge.textContent = "not installed";
    els.aiBadge.className = "badge miss";
    els.installAi.disabled = false;
    els.installAi.textContent = "Install AI";
  } else if (state === "installing") {
    els.aiBadge.textContent = "installing…";
    els.aiBadge.className = "badge";
    // A snapshot of "installing" means a run is live (state is in-memory
    // only, so this can't be a stale post-restart value) — block double-clicks.
    els.installAi.disabled = true;
    els.installAi.textContent = "Installing…";
  } else {
    // Unknown: setup has not decided yet. Never pretend an install is
    // running — that would disable the only repair button.
    els.aiBadge.textContent = "checking…";
    els.aiBadge.className = "badge";
    els.installAi.disabled = true;
    els.installAi.textContent = "Install AI";
  }
}

/** Map a serialized AiState (snapshot or event) to the badge. */
function applyAiState(state) {
  if (state === "installed") setAiState("installed");
  else if (state === "update_available") setAiState("update_available");
  else if (state === "not_installed") setAiState("not_installed");
  else if (state === "installing") setAiState("installing");
  else setAiState("unknown");
}

init();
