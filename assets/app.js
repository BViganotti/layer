/* Layer Studio client. Original, dependency-free. */
(function () {
  "use strict";

  var $ = function (id) { return document.getElementById(id); };
  var api = {
    status: null,
    profiles: null,
    settings: null,
    layers: [],
    layerCache: {},
    layerRequest: 0,
    playing: false,
    playTimer: 0,
    pollTimer: 0,
    slicing: false,
    meshId: -1,
    gcodeText: "",
    gcodeLoaded: false,
    warnings: [],
    currentLayer: 0
  };

  function fmt(n, digits) {
    if (typeof n !== "number" || !isFinite(n)) return "—";
    var d = typeof digits === "number" ? digits : 1;
    return n.toLocaleString(undefined, { maximumFractionDigits: d });
  }

  function fmtBytes(n) {
    if (!isFinite(n) || n < 0) return "—";
    if (n < 1024) return n + " B";
    if (n < 1024 * 1024) return (n / 1024).toFixed(1) + " KB";
    return (n / (1024 * 1024)).toFixed(2) + " MB";
  }

  function fmtTime(seconds) {
    if (!isFinite(seconds) || seconds <= 0) return "—";
    var s = Math.round(seconds);
    var h = Math.floor(s / 3600);
    var m = Math.floor((s % 3600) / 60);
    var ss = s % 60;
    if (h > 0) return h + "h " + m + "m";
    if (m > 0) return m + "m " + String(ss).padStart(2, "0") + "s";
    return ss + "s";
  }

  function fmtDims(b) {
    if (!b || !b.min || !b.max) return "—";
    return (b.max[0] - b.min[0]).toFixed(1) + " × " + (b.max[1] - b.min[1]).toFixed(1) + " × " + (b.max[2] - b.min[2]).toFixed(1) + " mm";
  }

  function escape(s) {
    return String(s).replace(/[&<>"']/g, function (c) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c];
    });
  }

  var toastTimer = 0;
  function toast(msg, isError) {
    var el = $("toast");
    el.textContent = msg;
    el.classList.toggle("error", !!isError);
    el.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(function () { el.classList.remove("show"); }, isError ? 6500 : 3200);
  }

  function setBusy(on, text) {
    var el = $("busy");
    if (on) { $("busyText").textContent = text || "working…"; el.hidden = false; }
    else el.hidden = true;
  }

  async function request(path, opts) {
    var options = Object.assign({ credentials: "same-origin" }, opts || {});
    var res;
    try {
      res = await fetch(path, options);
    } catch (e) {
      throw new Error("studio server unreachable");
    }
    if (!res.ok) {
      var msg = res.status + " " + res.statusText;
      try {
        var j = await res.json();
        if (j && j.error) msg = j.error;
      } catch (e) { /* not JSON */ }
      throw new Error(msg);
    }
    return res;
  }

  function jsonBody(v) {
    return { headers: { "Content-Type": "application/json" }, body: JSON.stringify(v) };
  }

  function setStatus(kind, text, detail) {
    var dot = $("status-dot");
    dot.className = "dot " + kind;
    $("status-text").textContent = text;
    $("status-detail").textContent = detail || "";
    $("slice").disabled = api.slicing || !api.status || !api.status.mesh;
    $("progress").style.width = (api.status && api.status.progress || 0) + "%";
  }

  function applyStatus(s) {
    if (!s) return;
    api.status = s;
    api.slicing = s.status === "slicing";
    if (s.settings) applySettings(s.settings);
    if (s.mesh) {
      $("modelName").textContent = s.mesh.name || "mesh";
      $("modelFormat").textContent = s.mesh.format || "—";
      $("modelSize").textContent = fmtBytes(s.mesh.bytes || 0);
      $("modelPaths").textContent = s.mesh.triangles ? fmt(s.mesh.triangles, 0) + " tris" : "—";
    } else {
      $("modelName").textContent = "—";
      $("modelFormat").textContent = "—";
      $("modelSize").textContent = "—";
      $("modelPaths").textContent = "—";
    }
    if (s.status === "error") {
      setStatus("error", "error", s.message || "");
      if (s.message) toast(s.message, true);
    } else if (s.status === "slicing") {
      setStatus("busy", "slicing", s.message || "computing layers");
    } else if (s.status === "ready") {
      setStatus("ready", "ready", s.job ? (s.job.layers + " layers") : "");
    } else if (s.status === "loaded") {
      setStatus("ready", "model loaded", s.mesh ? s.mesh.name : "");
    } else {
      setStatus("", "ready", "");
    }
    $("slice").disabled = api.slicing || !s.mesh;
  }

  function setProgress(p, message) {
    if (typeof p === "number" && isFinite(p)) {
      $("progress").style.width = Math.max(0, Math.min(100, p)) + "%";
    }
    if (message) $("status-detail").textContent = message;
  }

  function getNum(id) {
    var el = $(id);
    return el ? Number(el.value) : 0;
  }

  function collectSettings() {
    var s = Object.assign({}, api.settings || {});
    s.layerHeight = getNum("layerHeight");
    s.firstLayerHeight = getNum("firstLayerHeight");
    s.lineWidth = getNum("lineWidth");
    s.rotationXDeg = getNum("rotateX");
    s.rotationYDeg = getNum("rotateY");
    s.rotationZDeg = getNum("rotateZ");
    s.scalePercent = getNum("scale");
    s.wallCount = Math.round(getNum("walls"));
    s.topLayers = Math.round(getNum("topLayers"));
    s.bottomLayers = Math.round(getNum("bottomLayers"));
    s.infillPattern = $("pattern").value;
    s.infillDensity = getNum("density") / 100;
    s.infillAngleDeg = getNum("angle");
    s.supportEnabled = $("support").checked;
    s.supportAngleDeg = getNum("supportAngle");
    s.supportDensity = getNum("supportDensity") / 100;
    s.skirtLoops = Math.round(getNum("skirt"));
    s.brimWidth = getNum("brim");
    s.centerOnBed = $("center").checked;
    s.optimizeTravel = $("optimizeTravel").checked;
    s.perimeterSpeed = getNum("perimeterSpeed");
    s.infillSpeed = getNum("infillSpeed");
    s.travelSpeed = getNum("travelSpeed");
    s.nozzleTemp = getNum("nozzleTemp");
    s.bedTemp = getNum("bedTemp");
    s.fanPercent = getNum("fan");
    s.printerId = $("printer").value;
    return s;
  }

  function applySettings(s) {
    if (!s) return;
    api.settings = s;
    function setv(id, v) { var el = $(id); if (el && v !== undefined && v !== null) el.value = v; }
    function setc(id, v) { var el = $(id); if (el && typeof v === "boolean") el.checked = v; }
    setv("layerHeight", s.layerHeight);
    setv("firstLayerHeight", s.firstLayerHeight);
    setv("lineWidth", s.lineWidth);
    setv("rotateX", s.rotationXDeg);
    setv("rotateY", s.rotationYDeg);
    setv("rotateZ", s.rotationZDeg);
    setv("scale", s.scalePercent);
    setv("walls", s.wallCount);
    setv("topLayers", s.topLayers);
    setv("bottomLayers", s.bottomLayers);
    setv("pattern", s.infillPattern);
    setv("density", Math.round((s.infillDensity || 0) * 100));
    setv("angle", s.infillAngleDeg);
    setc("support", s.supportEnabled);
    setv("supportAngle", s.supportAngleDeg);
    setv("supportDensity", Math.round((s.supportDensity || 0) * 100));
    setv("skirt", s.skirtLoops);
    setv("brim", s.brimWidth);
    setc("center", s.centerOnBed);
    setc("optimizeTravel", s.optimizeTravel !== false);
    setv("perimeterSpeed", s.perimeterSpeed);
    setv("infillSpeed", s.infillSpeed);
    setv("travelSpeed", s.travelSpeed);
    setv("nozzleTemp", s.nozzleTemp);
    setv("bedTemp", s.bedTemp);
    setv("fan", s.fanPercent);
    if (s.printerId) {
      $("printer").value = s.printerId;
    }
    updateSliderLabels();
  }

  function updateSliderLabels() {
    $("densityVal").textContent = getNum("density") + "%";
    $("supportDensityVal").textContent = getNum("supportDensity") + "%";
    $("fanVal").textContent = getNum("fan") + "%";
  }

  function populatePrinters(profiles) {
    var sel = $("printer");
    sel.innerHTML = "";
    profiles.printers.forEach(function (p) {
      var o = document.createElement("option");
      o.value = p.id;
      o.textContent = p.name + " · " + p.buildZ.toFixed(0) + "mm";
      sel.appendChild(o);
    });
    if (api.settings && api.settings.printerId) sel.value = api.settings.printerId;
    var mat = $("material");
    mat.innerHTML = "";
    (profiles.materials || []).forEach(function (m) {
      var o = document.createElement("option");
      o.value = m.id;
      o.textContent = m.name;
      mat.appendChild(o);
    });
  }

  function applyMaterialPreset(materialId) {
    if (!api.profiles) return;
    var m = (api.profiles.materials || []).find(function (x) { return x.id === materialId; });
    if (!m) return;
    $("nozzleTemp").value = Math.round(m.nozzleTemp);
    $("bedTemp").value = Math.round(m.bedTemp);
    $("fan").value = Math.round(m.fanPercent);
    updateSliderLabels();
    markDirty();
  }

  function printerById(id) {
    if (!api.profiles) return null;
    return api.profiles.printers.find(function (p) { return p.id === id; }) || null;
  }

  function applyPrinterDefaults(profile) {
    if (!profile) return;
    $("lineWidth").value = Math.max(0.2, Math.min(2, profile.nozzleDiameter * 1.125)).toFixed(2);
    $("nozzleTemp").value = Math.round(profile.nozzleTemp);
    $("bedTemp").value = Math.round(profile.bedTemp);
    $("fan").value = Math.round(profile.fanPercent);
    $("travelSpeed").value = Math.round(Math.min(200, profile.maxFeedrate * 0.9));
    updateSliderLabels();
  }

  function loadLayerMeta() {
    return request("/api/layers").then(function (r) { return r.json(); }).then(function (j) {
      api.layers = j.layers || [];
      api.currentLayer = Math.min(api.currentLayer, Math.max(0, api.layers.length - 1));
      var slider = $("layerSlider");
      slider.max = Math.max(0, api.layers.length - 1);
      slider.value = api.currentLayer;
      slider.disabled = api.layers.length === 0;
      $("play").disabled = api.layers.length === 0;
      window.LayerViewer.setLayerMeta(api.layers, api.currentLayer);
      return j;
    });
  }

  function layerFromServer(i) {
    return request("/api/layer?i=" + encodeURIComponent(i)).then(function (r) { return r.json(); });
  }

  function renderLayer(j) {
    if (!j) return;
    api.currentLayer = j.index;
    $("layerSlider").value = j.index;
    $("layerNumber").textContent = "layer " + j.index + " / " + Math.max(0, api.layers.length - 1);
    $("layerZ").textContent = "z " + Number(j.z).toFixed(2) + " mm";
    $("layerArea").textContent = Number(j.area).toFixed(1) + " mm² · " + (j.paths ? j.paths.length : 0) + " paths";
    $("hud2d").textContent = "layer " + j.index + " · z " + Number(j.z).toFixed(2) + " mm";
    window.LayerViewer.setLayer(j);
    window.LayerViewer.setCurrent(j.index);
  }

  async function loadLayer(i, force) {
    i = Math.max(0, Math.round(i));
    if (!api.layers.length) return;
    i = Math.min(i, api.layers.length - 1);
    api.currentLayer = i;
    $("layerSlider").value = i;
    var key = String(i);
    if (!force && api.layerCache[key]) { renderLayer(api.layerCache[key]); return; }
    var token = ++api.layerRequest;
    try {
      var j = await layerFromServer(i);
      if (token !== api.layerRequest) return;
      api.layerCache[key] = j;
      renderLayer(j);
      var keys = Object.keys(api.layerCache);
      if (keys.length > 240) { delete api.layerCache[keys[0]]; }
    } catch (e) {
      toast("layer: " + e.message, true);
    }
  }

  function setMode(mode) {
    ["3d", "layer", "gcode"].forEach(function (m) {
      var tab = $("tab" + (m === "3d" ? "3d" : (m === "layer" ? "Layer" : "Gcode")));
      var view = $(m === "3d" ? "view3d" : (m === "layer" ? "viewLayer" : "viewGcode"));
      if (tab) { tab.classList.toggle("active", m === mode); tab.setAttribute("aria-selected", m === mode ? "true" : "false"); }
      if (view) view.classList.toggle("active", m === mode);
    });
    window.LayerViewer.setMode(mode === "3d" ? "3d" : (mode === "layer" ? "layer" : "3d"));
    if (mode === "gcode") loadGcode();
    if (mode !== "gcode") window.LayerViewer.redraw();
  }

  async function loadGcode() {
    if (api.gcodeLoaded) { renderGcode(); return; }
    try {
      var r = await request("/api/gcode");
      api.gcodeText = await r.text();
      api.gcodeLoaded = true;
      renderGcode();
    } catch (e) {
      $("gcode").textContent = "G-code unavailable: " + e.message;
    }
  }

  function renderGcode() {
    var query = $("gcodeSearch").value.trim().toLowerCase();
    var lines = api.gcodeText.split("\n");
    var shown = [];
    var total = 0;
    if (query) {
      for (var i = 0; i < lines.length; i++) {
        if (lines[i].toLowerCase().indexOf(query) !== -1) {
          total++;
          if (shown.length < 2200) shown.push(String(i + 1).padStart(6, " ") + "  " + lines[i]);
        }
      }
    } else {
      total = lines.length;
      var limit = 8000;
      if (lines.length <= limit) {
        for (var k = 0; k < lines.length; k++) {
          shown.push(String(k + 1).padStart(6, " ") + "  " + lines[k]);
        }
      } else {
        // Keep both the header/body and the footer visible; the middle is
        // available through search or download.
        var tail = 900;
        var head = limit - tail;
        for (var h = 0; h < head; h++) {
          shown.push(String(h + 1).padStart(6, " ") + "  " + lines[h]);
        }
        shown.push("… " + (lines.length - limit) + " lines omitted (search or download for the full file) …");
        for (var t = lines.length - tail; t < lines.length; t++) {
          shown.push(String(t + 1).padStart(6, " ") + "  " + lines[t]);
        }
      }
    }
    $("gcode").textContent = shown.join("\n");
    $("gcodeInfo").textContent = query
      ? total + " matching line" + (total === 1 ? "" : "s")
      : lines.length + " lines · " + fmtBytes(api.gcodeText.length);
    $("download").disabled = !api.gcodeText;
  }

  async function saveBlob(r, filename, label) {
    var blob = await r.blob();
    var a = document.createElement("a");
    var url = URL.createObjectURL(blob);
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(function () { URL.revokeObjectURL(url); }, 4000);
    toast(label + " downloaded");
  }

  async function downloadGcode() {
    try {
      var r = await request("/api/gcode?download=1");
      await saveBlob(r, "layer-print.gcode", "G-code");
    } catch (e) {
      toast("download: " + e.message, true);
    }
  }

  async function downloadExport(kind) {
    try {
      var r = await request("/api/export/" + kind);
      await saveBlob(r, "layer-model." + kind, kind.toUpperCase() + " mesh");
    } catch (e) {
      toast("export: " + e.message, true);
    }
  }

  function setStat(id, value) { var el = $(id); if (el) el.textContent = value; }

  function renderStats(s) {
    if (!s) return;
    var a = s.analysis || s;
    setStat("stLayers", fmt(a.layerCount, 0));
    setStat("stHeight", fmt(a.heightMm, 2) + " mm");
    setStat("stTime", fmtTime(a.estimatedTimeS));
    setStat("stFilament", fmt(a.filamentMassG, 1) + " g");
    setStat("stVolume", fmt(a.extrusionVolume / 1000, 2) + " cm³");
    setStat("stGcode", fmtBytes(a.gcodeBytes));
    setStat("stSupport", fmt(a.supportVolume / 1000, 2) + " cm³");
    setStat("stBridge", fmt(a.bridgeCount, 0));
    setStat("gcodeHash", a.gcodeHash ? "0x" + String(a.gcodeHash).slice(0, 8) : "");
    var health = s.mesh || {};
    setStat("mWatertight", health.watertight ? "yes" : "no");
    setStat("mManifold", health.manifold ? "yes" : "no");
    setStat("mTriangles", fmt(health.triangles, 0));
    setStat("mVolume", fmt((health.volume || 0) / 1000, 2) + " cm³");
    setStat("mError", fmt(a.volumeErrorPct, 3) + " %");
    setStat("mBounds", health.bounds ? fmtDims(health.bounds) : "—");
    api.warnings = s.warnings || [];
    renderWarnings(api.warnings);
  }

  function renderWarnings(list) {
    var ul = $("warnings");
    ul.innerHTML = "";
    $("warningCount").textContent = list.length ? String(list.length) : "";
    $("warningCount").classList.toggle("hot", list.length > 0);
    if (!list.length) {
      var li = document.createElement("li");
      li.className = "muted";
      li.textContent = "No warnings.";
      ul.appendChild(li);
      return;
    }
    list.slice(0, 30).forEach(function (w) {
      var li = document.createElement("li");
      li.textContent = w;
      ul.appendChild(li);
    });
  }

  async function loadJob(forceMesh) {
    var stats = await request("/api/stats").then(function (r) { return r.json(); });
    renderStats(stats);
    await loadLayerMeta();
    var st = api.status;
    if (forceMesh || (st && st.meshId !== api.meshId)) {
      try {
        var m = await request("/api/mesh").then(function (r) { return r.json(); });
        window.LayerViewer.setMesh(m.vertices, m.triangles);
        api.meshId = st ? st.meshId : api.meshId;
        $("empty3d").classList.add("hidden");
      } catch (e) {
        toast("mesh preview: " + e.message, true);
      }
    }
    await loadLayer(api.currentLayer || 0, true);
    api.gcodeLoaded = false;
    api.gcodeText = "";
    $("download").disabled = false;
    $("exportStl").disabled = false;
    $("exportObj").disabled = false;
    if (document.getElementById("viewGcode").classList.contains("active")) loadGcode();
  }

  async function refreshStatus(silent) {
    try {
      var s = await request("/api/status").then(function (r) { return r.json(); });
      var wasReady = api.status && api.status.status === "ready" && api.status.job;
      applyStatus(s);
      setProgress(s.progress, s.message);
      if (s.status === "ready" && s.job) {
        var key = String(s.meshId);
        if (!wasReady || statusJobKey(api.status) !== key) {
          await loadJob(true);
        }
      } else if (s.status === "loaded" && s.mesh) {
        // Nothing to preview until sliced.
        setStatus("ready", "model loaded", s.mesh.name || "");
      }
    } catch (e) {
      if (!silent) toast(e.message, true);
    }
  }

  function statusJobKey(s) {
    return s && s.job ? String(s.meshId) : "";
  }

  async function waitForJob() {
    if (api.pollTimer) { clearInterval(api.pollTimer); api.pollTimer = 0; }
    var attempts = 0;
    api.pollTimer = setInterval(async function () {
      attempts++;
      try {
        var s = await request("/api/status").then(function (r) { return r.json(); });
        applyStatus(s);
        setProgress(s.progress, s.message);
        if (s.status === "ready" && s.job) {
          clearInterval(api.pollTimer); api.pollTimer = 0;
          await loadJob(true);
          toast("Sliced " + (s.job.layers || 0) + " layers in " + fmtTime((s.job.timeS || 0)) + " print time");
        } else if (s.status === "error") {
          clearInterval(api.pollTimer); api.pollTimer = 0;
          toast(s.message || "slice failed", true);
        } else if (attempts > 2400) {
          clearInterval(api.pollTimer); api.pollTimer = 0;
          toast("slice is taking longer than expected", true);
        }
      } catch (e) {
        if (attempts % 10 === 0) toast(e.message, true);
      }
    }, 500);
  }

  async function sliceNow() {
    if (api.slicing) return;
    setBusy(true, "starting slicer…");
    try {
      var s = collectSettings();
      var r = await request("/api/settings", { method: "POST", headers: jsonBody(s).headers, body: jsonBody(s).body });
      var applied = await r.json();
      applySettings(applied.settings || s);
      api.slicing = true;
      await request("/api/slice", { method: "POST" });
      setStatus("busy", "slicing", "starting");
      setProgress(2, "starting");
      setBusy(false);
      waitForJob();
    } catch (e) {
      setBusy(false);
      toast(e.message, true);
      setStatus("error", "error", e.message);
    }
  }

  async function uploadFile(file) {
    if (!file) return;
    if (file.size > 64 * 1024 * 1024) { toast("model is larger than 64 MB", true); return; }
    setBusy(true, "loading " + file.name);
    try {
      var buf = await file.arrayBuffer();
      await request("/api/mesh?name=" + encodeURIComponent(file.name), {
        method: "POST",
        headers: { "Content-Type": "application/octet-stream" },
        body: buf
      });
      api.layers = [];
      api.layerCache = {};
      api.gcodeLoaded = false;
      api.meshId = -1;
      setBusy(true, "slicing " + file.name);
      await sliceNow();
    } catch (e) {
      setBusy(false);
      toast(e.message, true);
      setStatus("error", "error", e.message);
    }
  }

  async function loadDemo() {
    setBusy(true, "loading demo bracket");
    try {
      var r = await request("/api/demo?which=bracket", { method: "POST" });
      var j = await r.json();
      applyStatus(j);
      api.layers = [];
      api.layerCache = {};
      api.gcodeLoaded = false;
      api.meshId = -1;
      setBusy(false);
      waitForJob();
    } catch (e) {
      setBusy(false);
      toast(e.message, true);
    }
  }

  function togglePlay() {
    if (api.playing) {
      api.playing = false;
      clearInterval(api.playTimer);
      api.playTimer = 0;
      $("play").textContent = "▶";
      return;
    }
    if (!api.layers.length) return;
    if (api.currentLayer >= api.layers.length - 1) api.currentLayer = 0;
    api.playing = true;
    $("play").textContent = "❚❚";
    api.playTimer = setInterval(function () {
      if (!api.playing) return;
      var next = api.currentLayer + 1;
      if (next >= api.layers.length) {
        api.playing = false;
        clearInterval(api.playTimer);
        api.playTimer = 0;
        $("play").textContent = "▶";
        return;
      }
      loadLayer(next);
    }, 85);
  }

  function bind() {
    $("slice").addEventListener("click", sliceNow);
    $("demo").addEventListener("click", loadDemo);
    $("demo2").addEventListener("click", loadDemo);
    ["file", "file2"].forEach(function (id) {
      var el = $(id);
      if (el) el.addEventListener("change", function (e) {
        var f = e.target.files && e.target.files[0];
        if (f) uploadFile(f);
        e.target.value = "";
      });
    });
    $("printer").addEventListener("change", function () {
      var p = printerById($("printer").value);
      if (p) { applyPrinterDefaults(p); markDirty(); }
    });
    $("material").addEventListener("change", function () {
      applyMaterialPreset($("material").value);
    });
    document.querySelectorAll(".settings input, .settings select").forEach(function (el) {
      el.addEventListener("input", function () {
        updateSliderLabels();
        markDirty();
      });
      el.addEventListener("change", function () {
        updateSliderLabels();
        markDirty();
      });
    });
    $("tab3d").addEventListener("click", function () { setMode("3d"); });
    $("tabLayer").addEventListener("click", function () { setMode("layer"); });
    $("tabGcode").addEventListener("click", function () { setMode("gcode"); });
    $("layerSlider").addEventListener("input", function () {
      var i = Number($("layerSlider").value);
      loadLayer(i);
    });
    $("play").addEventListener("click", togglePlay);
    $("download").addEventListener("click", downloadGcode);
    $("exportStl").addEventListener("click", function () { downloadExport("stl"); });
    $("exportObj").addEventListener("click", function () { downloadExport("obj"); });
    $("gcodeSearch").addEventListener("input", function () {
      if (api.gcodeLoaded) renderGcode();
    });
    document.addEventListener("keydown", function (e) {
      var tag = (e.target && e.target.tagName || "").toLowerCase();
      if (tag === "input" || tag === "select" || tag === "textarea") return;
      if (e.code === "Space") { e.preventDefault(); togglePlay(); }
      if (e.code === "ArrowRight") { e.preventDefault(); loadLayer(api.currentLayer + 1); }
      if (e.code === "ArrowLeft") { e.preventDefault(); loadLayer(api.currentLayer - 1); }
    });
    window.addEventListener("resize", function () { window.LayerViewer.redraw(); });
  }

  var dirtyTimer = 0;
  function markDirty() {
    clearTimeout(dirtyTimer);
    dirtyTimer = setTimeout(function () {
      $("slice").classList.add("primary");
      if (api.status && api.status.mesh) $("slice").disabled = false;
    }, 0);
  }

  function connectEvents() {
    if (!window.EventSource) return;
    try {
      var es = new EventSource("/api/events");
      es.onmessage = function (e) {
        try {
          var m = JSON.parse(e.data);
          if (m.type === "status") {
            if (typeof m.progress === "number") setProgress(m.progress, m.message);
            var s = api.status || {};
            s.status = m.status || s.status;
            s.message = m.message;
            s.progress = m.progress;
            if (m.job) s.job = m.job;
            if (m.meshId !== undefined) s.meshId = m.meshId;
            s.mesh = m.mesh || s.mesh;
            applyStatus(s);
            if (m.status === "ready" && m.job) {
              if (api.pollTimer) { clearInterval(api.pollTimer); api.pollTimer = 0; }
              loadJob(true);
            }
          }
        } catch (err) { /* ignore malformed event */ }
      };
      es.onerror = function () { /* EventSource retries by itself */ };
    } catch (e) { /* SSE unsupported */ }
  }

  async function start() {
    bind();
    window.LayerViewer.init();
    try {
      var both = await Promise.all([
        request("/api/status").then(function (r) { return r.json(); }),
        request("/api/profiles").then(function (r) { return r.json(); })
      ]);
      api.profiles = both[1];
      populatePrinters(both[1]);
      applyStatus(both[0]);
      if (both[0].settings) applySettings(both[0].settings);
      if (both[0].meshId !== undefined) api.meshId = both[0].meshId;
      var p = printerById((both[0].settings || {}).printerId);
      if (p) window.LayerViewer.setPrinter(p);
      updateSliderLabels();
      $("serverInfo").textContent = location.host;
      connectEvents();
      if (both[0].status === "ready" && both[0].job) {
        await loadJob(true);
      } else if (both[0].status === "slicing") {
        waitForJob();
      }
    } catch (e) {
      setStatus("error", "error", e.message);
      toast(e.message, true);
    }
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", start);
  } else {
    start();
  }
})();
