/* Layer Studio — original software renderer and layer inspector.
 * No external libraries, no web fonts, no network requests. */
(function () {
  "use strict";

  var COLORS = {
    perimeter: "#f2a94a",
    solid: "#ffd889",
    infill: "#48c9d8",
    support: "#b39ddb",
    bridge: "#7ed0a8",
    skirt: "#61778b",
    brim: "#4b5f70",
    contour: "#d9a75c"
  };

  function colorFor(role) {
    var k = String(role || "").toLowerCase();
    return COLORS[k] || "#8fa3b5";
  }

  var V3 = {
    sub: function (a, b) { return [a[0] - b[0], a[1] - b[1], a[2] - b[2]]; },
    add: function (a, b) { return [a[0] + b[0], a[1] + b[1], a[2] + b[2]]; },
    mul: function (a, s) { return [a[0] * s, a[1] * s, a[2] * s]; },
    dot: function (a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; },
    cross: function (a, b) {
      return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    },
    len: function (a) { return Math.sqrt(V3.dot(a, a)); },
    norm: function (a) {
      var l = V3.len(a);
      return l > 1e-9 ? [a[0] / l, a[1] / l, a[2] / l] : [0, 0, 0];
    }
  };

  var state = {
    mesh: null,
    meshBounds: null,
    layer: null,
    layerMeta: [],
    printer: { build_x: 220, build_y: 220, build_z: 250 },
    mode: "3d",
    current: 0,
    yaw: -0.85,
    pitch: 0.42,
    zoom: 1,
    target: [110, 110, 10],
    radius: 80,
    dragging: false,
    lastX: 0,
    lastY: 0,
    raf: 0,
    dirty: false
  };

  var canvas3d, ctx3d, canvas2d, ctx2d, wrap3d, wrap2d;
  var ro = null;

  function resize() {
    [ [canvas3d, ctx3d], [canvas2d, ctx2d] ].forEach(function (pair) {
      var c = pair[0], ctx = pair[1];
      if (!c) return;
      var dpr = window.devicePixelRatio || 1;
      var w = Math.max(2, c.clientWidth | 0);
      var h = Math.max(2, c.clientHeight | 0);
      if (c.width !== Math.round(w * dpr) || c.height !== Math.round(h * dpr)) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    });
    requestDraw();
  }

  function requestDraw() {
    state.dirty = true;
    if (state.raf) return;
    state.raf = window.requestAnimationFrame(function () {
      state.raf = 0;
      if (!state.dirty) return;
      state.dirty = false;
      if (state.mode === "3d") draw3d();
      else if (state.mode === "layer") draw2d();
    });
  }

  function setPrinter(p) {
    if (!p) return;
    // The profile API is camelCase; the renderer uses short build_* names.
    state.printer = {
      build_x: Number(p.build_x !== undefined ? p.build_x : (p.buildX !== undefined ? p.buildX : 220)),
      build_y: Number(p.build_y !== undefined ? p.build_y : (p.buildY !== undefined ? p.buildY : 220)),
      build_z: Number(p.build_z !== undefined ? p.build_z : (p.buildZ !== undefined ? p.buildZ : 250))
    };
    requestDraw();
  }

  function setMesh(vertices, triangles) {
    if (!Array.isArray(vertices) || !Array.isArray(triangles)) return;
    var lo = [Infinity, Infinity, Infinity];
    var hi = [-Infinity, -Infinity, -Infinity];
    for (var i = 0; i < vertices.length; i++) {
      var p = vertices[i];
      if (!p || p.length < 3) continue;
      for (var a = 0; a < 3; a++) {
        if (p[a] < lo[a]) lo[a] = p[a];
        if (p[a] > hi[a]) hi[a] = p[a];
      }
    }
    if (!isFinite(lo[0])) {
      state.mesh = null;
      state.meshBounds = null;
      requestDraw();
      return;
    }
    state.mesh = { vertices: vertices, triangles: triangles };
    state.meshBounds = { lo: lo, hi: hi };
    var center = [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2];
    var size = Math.max(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2], 1);
    state.target = [center[0], center[1], Math.max(hi[2] / 2, center[2])];
    state.radius = Math.max(size, 12);
    state.zoom = 1;
    requestDraw();
  }

  function setLayer(layer) {
    state.layer = layer || null;
    requestDraw();
  }

  function setLayerMeta(meta, current) {
    state.layerMeta = Array.isArray(meta) ? meta : [];
    if (typeof current === "number") state.current = current;
    requestDraw();
  }

  function setCurrent(i) {
    state.current = i;
    requestDraw();
  }

  function setMode(mode) {
    state.mode = mode;
    resize();
  }

  function sceneCenter() {
    if (state.meshBounds) {
      var lo = state.meshBounds.lo, hi = state.meshBounds.hi;
      return [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2];
    }
    return [state.printer.build_x / 2, state.printer.build_y / 2, 0];
  }

  function camera() {
    var target = state.mesh ? state.target : [state.printer.build_x / 2, state.printer.build_y / 2, 2];
    var dist = state.radius * 2.5 / Math.max(0.25, state.zoom);
    var cp = Math.cos(state.pitch), sp = Math.sin(state.pitch);
    var eye = [
      target[0] + dist * cp * Math.cos(state.yaw),
      target[1] + dist * cp * Math.sin(state.yaw),
      target[2] + dist * sp
    ];
    var forward = V3.norm(V3.sub(target, eye));
    var up = [0, 0, 1];
    var right = V3.norm(V3.cross(forward, up));
    if (V3.len(right) < 1e-6) right = [1, 0, 0];
    var realUp = V3.cross(right, forward);
    return { eye: eye, forward: forward, right: right, up: realUp, dist: dist };
  }

  function makeProjector(cam, w, h) {
    var f = Math.min(w, h) * 0.95;
    return function (p) {
      var rel = [p[0] - cam.eye[0], p[1] - cam.eye[1], p[2] - cam.eye[2]];
      var z = V3.dot(rel, cam.forward);
      if (z <= 0.05) return null;
      return {
        x: w / 2 + f * V3.dot(rel, cam.right) / z,
        y: h / 2 - f * V3.dot(rel, cam.up) / z,
        z: z
      };
    };
  }

  function clear(ctx, w, h) {
    var g = ctx.createLinearGradient(0, 0, w, h);
    g.addColorStop(0, "#101a23");
    g.addColorStop(0.5, "#0c141b");
    g.addColorStop(1, "#080d12");
    ctx.fillStyle = g;
    ctx.fillRect(0, 0, w, h);
    // A soft vignette.
    var rg = ctx.createRadialGradient(w * 0.45, h * 0.4, 10, w * 0.45, h * 0.4, Math.max(w, h));
    rg.addColorStop(0, "rgba(72,201,216,0.035)");
    rg.addColorStop(1, "rgba(0,0,0,0)");
    ctx.fillStyle = rg;
    ctx.fillRect(0, 0, w, h);
  }

  function drawBed(ctx, project, cam) {
    var bx = state.printer.build_x || 220;
    var by = state.printer.build_y || 220;
    var step = bx > 300 ? 20 : 10;
    ctx.lineWidth = 1;
    // Grid.
    for (var x = 0; x <= bx + 0.01; x += step) {
      var a = project([x, 0, 0]);
      var b = project([x, by, 0]);
      if (!a || !b) continue;
      var major = Math.abs(x % (step * 5)) < 0.01;
      ctx.strokeStyle = major ? "rgba(90,130,155,0.26)" : "rgba(60,90,110,0.13)";
      ctx.beginPath(); ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.stroke();
    }
    for (var y = 0; y <= by + 0.01; y += step) {
      var c = project([0, y, 0]);
      var d = project([bx, y, 0]);
      if (!c || !d) continue;
      var major2 = Math.abs(y % (step * 5)) < 0.01;
      ctx.strokeStyle = major2 ? "rgba(90,130,155,0.26)" : "rgba(60,90,110,0.13)";
      ctx.beginPath(); ctx.moveTo(c.x, c.y); ctx.lineTo(d.x, d.y); ctx.stroke();
    }
    // Bed border.
    var corners = [[0,0,0],[bx,0,0],[bx,by,0],[0,by,0]];
    ctx.strokeStyle = "rgba(120,160,185,0.45)";
    ctx.lineWidth = 1.4;
    ctx.beginPath();
    var first = null;
    for (var i = 0; i < 4; i++) {
      var q = project(corners[i]);
      if (!q) continue;
      if (!first) { first = q; ctx.moveTo(q.x, q.y); }
      else ctx.lineTo(q.x, q.y);
    }
    if (first) ctx.lineTo(first.x, first.y);
    ctx.stroke();
    // Origin axes.
    drawAxis(ctx, project, [0, 0, 0], [30, 0, 0], "#e07b6a");
    drawAxis(ctx, project, [0, 0, 0], [0, 30, 0], "#78c99a");
    drawAxis(ctx, project, [0, 0, 0], [0, 0, 30], "#6aa9e9");
    void cam;
  }

  function drawAxis(ctx, project, a, b, color) {
    var pa = project(a), pb = project(b);
    if (!pa || !pb) return;
    ctx.strokeStyle = color;
    ctx.lineWidth = 1.5;
    ctx.beginPath(); ctx.moveTo(pa.x, pa.y); ctx.lineTo(pb.x, pb.y); ctx.stroke();
  }

  function draw3d() {
    if (!ctx3d) return;
    var w = canvas3d.clientWidth, h = canvas3d.clientHeight;
    clear(ctx3d, w, h);
    var cam = camera();
    var project = makeProjector(cam, w, h);
    drawBed(ctx3d, project, cam);

    if (!state.mesh) {
      ctx3d.fillStyle = "rgba(143,163,181,0.5)";
      ctx3d.font = "12px ui-monospace, monospace";
      ctx3d.textAlign = "center";
      ctx3d.fillText("no model loaded", w / 2, h - 28);
      return;
    }

    var verts = state.mesh.vertices;
    var tris = state.mesh.triangles;
    var maxTris = 26000;
    var stride = Math.max(1, Math.ceil(tris.length / maxTris));
    var faces = [];
    var light = V3.norm([-0.45, -0.65, 0.75]);
    for (var i = 0; i < tris.length; i += stride) {
      var t = tris[i];
      var a = verts[t[0]], b = verts[t[1]], c = verts[t[2]];
      if (!a || !b || !c) continue;
      var pa = project(a), pb = project(b), pc = project(c);
      if (!pa || !pb || !pc) continue;
      var n = V3.norm(V3.cross(V3.sub(b, a), V3.sub(c, a)));
      var depth = (pa.z + pb.z + pc.z) / 3;
      faces.push({ a: pa, b: pb, c: pc, depth: depth, n: n });
    }
    faces.sort(function (p, q) { return q.depth - p.depth; });
    ctx3d.lineJoin = "round";
    for (var k = 0; k < faces.length; k++) {
      var f = faces[k];
      var l = Math.abs(V3.dot(f.n, light));
      var shade = 0.20 + 0.62 * l;
      var r = Math.round(54 + 66 * shade);
      var g = Math.round(86 + 68 * shade);
      var bl = Math.round(102 * (0.6 + shade));
      ctx3d.fillStyle = "rgb(" + r + "," + g + "," + bl + ")";
      ctx3d.strokeStyle = "rgba(5,10,14,0.25)";
      ctx3d.lineWidth = 0.5;
      ctx3d.beginPath();
      ctx3d.moveTo(f.a.x, f.a.y);
      ctx3d.lineTo(f.b.x, f.b.y);
      ctx3d.lineTo(f.c.x, f.c.y);
      ctx3d.closePath();
      ctx3d.fill();
      ctx3d.stroke();
    }

    drawLayer3d(project);
  }

  function drawLayer3d(project) {
    if (!state.layer) return;
    var layer = state.layer;
    // Part outline.
    if (layer.contours) {
      ctx3d.strokeStyle = "rgba(242,169,74,0.35)";
      ctx3d.lineWidth = 1;
      for (var ci = 0; ci < layer.contours.length; ci++) {
        var pts = layer.contours[ci].points || [];
        if (pts.length < 2) continue;
        ctx3d.beginPath();
        var first = true;
        for (var i = 0; i < pts.length; i++) {
          var q = project([pts[i][0], pts[i][1], layer.z]);
          if (!q) continue;
          if (first) { ctx3d.moveTo(q.x, q.y); first = false; }
          else ctx3d.lineTo(q.x, q.y);
        }
        if (!first) ctx3d.closePath();
        ctx3d.stroke();
      }
    }
    if (!layer.paths) return;
    for (var pi = 0; pi < layer.paths.length; pi++) {
      var p = layer.paths[pi];
      var points = p.points || [];
      if (points.length < 2) continue;
      ctx3d.strokeStyle = colorFor(p.role);
      ctx3d.lineWidth = p.role === "perimeter" ? 1.35 : 1.05;
      ctx3d.beginPath();
      var started = false;
      for (var j = 0; j < points.length; j++) {
        var s = project([points[j][0], points[j][1], layer.z]);
        if (!s) continue;
        if (!started) { ctx3d.moveTo(s.x, s.y); started = true; }
        else ctx3d.lineTo(s.x, s.y);
      }
      if (p.closed && started) ctx3d.closePath();
      ctx3d.stroke();
    }
  }

  function draw2d() {
    if (!ctx2d) return;
    var w = canvas2d.clientWidth, h = canvas2d.clientHeight;
    ctx2d.fillStyle = "#0a1118";
    ctx2d.fillRect(0, 0, w, h);
    var layer = state.layer;
    var lo = [Infinity, Infinity], hi = [-Infinity, -Infinity];
    function expand(p) {
      if (p[0] < lo[0]) lo[0] = p[0];
      if (p[1] < lo[1]) lo[1] = p[1];
      if (p[0] > hi[0]) hi[0] = p[0];
      if (p[1] > hi[1]) hi[1] = p[1];
    }
    if (layer && layer.contours) {
      layer.contours.forEach(function (c) { (c.points || []).forEach(expand); });
    }
    if (layer && layer.paths) {
      layer.paths.forEach(function (p) { (p.points || []).forEach(expand); });
    }
    if (!isFinite(lo[0])) {
      lo = [0, 0]; hi = [state.printer.build_x, state.printer.build_y];
    }
    var bw = Math.max(1e-6, hi[0] - lo[0]);
    var bh = Math.max(1e-6, hi[1] - lo[1]);
    var pad = 34;
    var scale = Math.min((w - pad * 2) / bw, (h - pad * 2) / bh);
    if (!isFinite(scale) || scale <= 0) scale = 1;
    var ox = w / 2 - (lo[0] + hi[0]) / 2 * scale;
    var oy = h / 2 + (lo[1] + hi[1]) / 2 * scale;
    function S(p) { return [ox + p[0] * scale, oy - p[1] * scale]; }

    // Fine grid.
    var stepWorld = scale * 10 >= 28 ? 10 : (scale * 50 >= 24 ? 50 : 100);
    ctx2d.strokeStyle = "rgba(60,90,110,0.14)";
    ctx2d.lineWidth = 1;
    var gx0 = Math.floor(lo[0] / stepWorld) * stepWorld;
    var gy0 = Math.floor(lo[1] / stepWorld) * stepWorld;
    for (var gx = gx0; gx <= hi[0]; gx += stepWorld) {
      var s1 = S([gx, lo[1] - 10]), s2 = S([gx, hi[1] + 10]);
      ctx2d.beginPath(); ctx2d.moveTo(s1[0], s1[1]); ctx2d.lineTo(s2[0], s2[1]); ctx2d.stroke();
    }
    for (var gy = gy0; gy <= hi[1]; gy += stepWorld) {
      var t1 = S([lo[0] - 10, gy]), t2 = S([hi[0] + 10, gy]);
      ctx2d.beginPath(); ctx2d.moveTo(t1[0], t1[1]); ctx2d.lineTo(t2[0], t2[1]); ctx2d.stroke();
    }

    ctx2d.lineJoin = "round";
    if (layer && layer.contours && layer.contours.length) {
      ctx2d.beginPath();
      layer.contours.forEach(function (c) {
        var pts = c.points || [];
        if (pts.length < 2) return;
        for (var i = 0; i < pts.length; i++) {
          var q = S(pts[i]);
          if (i === 0) ctx2d.moveTo(q[0], q[1]);
          else ctx2d.lineTo(q[0], q[1]);
        }
        ctx2d.closePath();
      });
      ctx2d.fillStyle = "rgba(28,42,54,0.86)";
      ctx2d.fill("nonzero");
      ctx2d.strokeStyle = "rgba(242,169,74,0.7)";
      ctx2d.lineWidth = 1.2;
      ctx2d.stroke();
    }

    if (layer && layer.paths) {
      for (var i = 0; i < layer.paths.length; i++) {
        var p = layer.paths[i];
        var pts2 = p.points || [];
        if (pts2.length < 2) continue;
        ctx2d.strokeStyle = colorFor(p.role);
        ctx2d.lineWidth = p.role === "perimeter" ? 1.5 : 1.1;
        ctx2d.beginPath();
        for (var j = 0; j < pts2.length; j++) {
          var q2 = S(pts2[j]);
          if (j === 0) ctx2d.moveTo(q2[0], q2[1]);
          else ctx2d.lineTo(q2[0], q2[1]);
        }
        if (p.closed) ctx2d.closePath();
        ctx2d.stroke();
      }
    }

    // Scale bar.
    var barWorld = stepWorld;
    var barPx = barWorld * scale;
    ctx2d.strokeStyle = "rgba(200,220,235,0.55)";
    ctx2d.lineWidth = 1;
    var bx = 18, by = h - 20;
    ctx2d.beginPath(); ctx2d.moveTo(bx, by); ctx2d.lineTo(bx + barPx, by); ctx2d.stroke();
    ctx2d.fillStyle = "rgba(200,220,235,0.65)";
    ctx2d.font = "10px ui-monospace, monospace";
    ctx2d.fillText(barWorld.toFixed(0) + " mm", bx, by - 5);
  }

  function bindOrbit() {
    canvas3d.addEventListener("pointerdown", function (e) {
      state.dragging = true;
      state.lastX = e.clientX;
      state.lastY = e.clientY;
      canvas3d.classList.add("dragging");
      canvas3d.setPointerCapture && canvas3d.setPointerCapture(e.pointerId);
    });
    canvas3d.addEventListener("pointermove", function (e) {
      if (!state.dragging) return;
      var dx = e.clientX - state.lastX;
      var dy = e.clientY - state.lastY;
      state.lastX = e.clientX;
      state.lastY = e.clientY;
      state.yaw -= dx * 0.008;
      state.pitch += dy * 0.008;
      state.pitch = Math.max(-1.35, Math.min(1.35, state.pitch));
      requestDraw();
    });
    function end() {
      state.dragging = false;
      canvas3d.classList.remove("dragging");
    }
    canvas3d.addEventListener("pointerup", end);
    canvas3d.addEventListener("pointercancel", end);
    canvas3d.addEventListener("wheel", function (e) {
      e.preventDefault();
      var dy = e.deltaY;
      if (Math.abs(dy) < 1) dy = dy > 0 ? 1 : -1;
      state.zoom *= Math.exp(-dy * 0.0012);
      state.zoom = Math.max(0.25, Math.min(7, state.zoom));
      requestDraw();
    }, { passive: false });
    canvas3d.addEventListener("dblclick", function () {
      state.yaw = -0.85;
      state.pitch = 0.42;
      state.zoom = 1;
      requestDraw();
    });
  }

  function init() {
    canvas3d = document.getElementById("canvas3d");
    canvas2d = document.getElementById("canvas2d");
    wrap3d = document.getElementById("view3d");
    wrap2d = document.getElementById("viewLayer");
    if (!canvas3d || !canvas2d) return;
    ctx3d = canvas3d.getContext("2d");
    ctx2d = canvas2d.getContext("2d");
    bindOrbit();
    if (window.ResizeObserver) {
      ro = new ResizeObserver(function () { resize(); });
      ro.observe(wrap3d);
      ro.observe(wrap2d);
    } else {
      window.addEventListener("resize", resize);
    }
    resize();
  }

  window.LayerViewer = {
    init: init,
    setPrinter: setPrinter,
    setMesh: setMesh,
    setLayer: setLayer,
    setLayerMeta: setLayerMeta,
    setCurrent: setCurrent,
    setMode: setMode,
    redraw: requestDraw,
    colors: COLORS,
    debugInfo: function () {
      if (!canvas3d) return null;
      var cam = camera();
      var proj = makeProjector(cam, canvas3d.clientWidth, canvas3d.clientHeight);
      return {
        mode: state.mode,
        hasMesh: !!state.mesh,
        vertices: state.mesh ? state.mesh.vertices.length : 0,
        triangles: state.mesh ? state.mesh.triangles.length : 0,
        target: state.target,
        printer: state.printer,
        radius: state.radius,
        zoom: state.zoom,
        yaw: state.yaw,
        pitch: state.pitch,
        eye: cam.eye,
        forward: cam.forward,
        sample: proj(state.target),
        size: [canvas3d.clientWidth, canvas3d.clientHeight]
      };
    }
  };
})();
