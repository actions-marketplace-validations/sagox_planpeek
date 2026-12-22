(() => {
  const PRESETS = {
    "pg-slow": JSON.stringify([
      {
        Plan: {
          "Node Type": "Limit",
          "Startup Cost": 48210.45,
          "Total Cost": 48210.58,
          "Plan Rows": 50,
          "Actual Startup Time": 1812.34,
          "Actual Total Time": 1842.19,
          "Actual Rows": 50,
          "Actual Loops": 1,
          "Shared Hit Blocks": 412,
          "Shared Read Blocks": 18450,
          "Temp Read Blocks": 6420,
          "Temp Written Blocks": 6425,
          Plans: [
            {
              "Node Type": "Sort",
              "Startup Cost": 48210.45,
              "Total Cost": 48565.45,
              "Plan Rows": 142000,
              "Actual Startup Time": 1812.33,
              "Actual Total Time": 1841.91,
              "Actual Rows": 50,
              "Actual Loops": 1,
              "Sort Key": ["orders.created_at DESC"],
              "Sort Method": "external merge",
              "Sort Space Used": 51400,
              "Sort Space Type": "Disk",
              "Shared Hit Blocks": 412,
              "Shared Read Blocks": 18450,
              "Temp Read Blocks": 6420,
              "Temp Written Blocks": 6425,
              Plans: [
                {
                  "Node Type": "Seq Scan",
                  "Relation Name": "orders",
                  "Alias": "orders",
                  "Startup Cost": 0.0,
                  "Total Cost": 39810.0,
                  "Plan Rows": 1,
                  "Actual Startup Time": 0.095,
                  "Actual Total Time": 1590.42,
                  "Actual Rows": 142000,
                  "Actual Loops": 1,
                  "Filter": "((org_id = 42) AND (status = 'pending'::text) AND (created_at >= '2026-11-01'::date))",
                  "Rows Removed by Filter": 1858000,
                  "Shared Hit Blocks": 412,
                  "Shared Read Blocks": 18450
                }
              ]
            }
          ]
        },
        "Planning Time": 0.48,
        "Execution Time": 1842.65
      }
    ], null, 2),
    "pg-after": JSON.stringify([
      {
        Plan: {
          "Node Type": "Limit",
          "Startup Cost": 0.43,
          "Total Cost": 42.18,
          "Plan Rows": 50,
          "Actual Startup Time": 0.084,
          "Actual Total Time": 3.41,
          "Actual Rows": 50,
          "Actual Loops": 1,
          "Shared Hit Blocks": 54,
          "Shared Read Blocks": 0,
          Plans: [
            {
              "Node Type": "Index Scan",
              "Index Name": "idx_orders_org_id_status_created_at",
              "Relation Name": "orders",
              "Alias": "orders",
              "Startup Cost": 0.43,
              "Total Cost": 119200.0,
              "Plan Rows": 141800,
              "Actual Startup Time": 0.081,
              "Actual Total Time": 3.375,
              "Actual Rows": 50,
              "Actual Loops": 1,
              "Index Cond": "((org_id = 42) AND (status = 'pending'::text) AND (created_at >= '2026-11-01'::date))",
              "Shared Hit Blocks": 54,
              "Shared Read Blocks": 0
            }
          ]
        },
        "Planning Time": 0.31,
        "Execution Time": 3.45
      }
    ], null, 2),
    "pg-text": [
      "Limit  (cost=1200.50..1200.75 rows=25 width=64) (actual time=412.100..412.450 rows=25 loops=1)",
      "  Buffers: shared hit=40 read=8200",
      "  ->  Sort  (cost=1200.50..1350.00 rows=59800 width=64) (actual time=412.095..412.300 rows=25 loops=1)",
      "        Sort Key: created_at DESC",
      "        Sort Method: external merge  Disk: 18432kB",
      "        Buffers: shared hit=40 read=8200, temp written=2304",
      "        ->  Seq Scan on orders o  (cost=0.00..900.00 rows=5 width=64) (actual time=0.080..350.200 rows=59800 loops=1)",
      "              Filter: ((status = 'pending'::text) AND (org_id = 42))",
      "              Rows Removed by Filter: 940200",
      "              Buffers: shared hit=40 read=8200",
      "Planning Time: 0.350 ms",
      "Execution Time: 413.100 ms"
    ].join("\n"),
    "sqlite": "QUERY PLAN\n|--SCAN orders\n`--USE TEMP B-TREE FOR ORDER BY",
    "duckdb": JSON.stringify({
      operator_name: "EXPLAIN_ANALYZE",
      latency: 0.145,
      children: [
        {
          operator_name: "SEQ_SCAN",
          operator_timing: 0.128,
          operator_cardinality: 185000,
          extra_info: {
            Table: "events",
            Filters: "event_type = 'checkout' AND org_id = 12",
            "Estimated Cardinality": "~250"
          },
          children: []
        }
      ]
    }, null, 2)
  };

  let wasm = null;
  let currentMode = "analyze";
  let lastSvg = "";

  const elStatus = document.getElementById("wasm-status");
  const elInput = document.getElementById("plan-input");
  const elAfter = document.getElementById("plan-after-input");
  const elDiffPanel = document.getElementById("diff-panel");
  const elGrid = document.getElementById("input-grid");
  const elSummary = document.getElementById("summary-bar");
  const elFlame = document.getElementById("flame-container");
  const elDiags = document.getElementById("diagnostics-list");
  const elIndexes = document.getElementById("index-list");
  const elFlamePanel = document.getElementById("flame-panel");
  const elFlameTitle = document.getElementById("flame-panel-title");

  const encoder = new TextEncoder();
  const decoder = new TextDecoder("utf-8");

  function writeUtf8(str) {
    const bytes = encoder.encode(str);
    const ptr = wasm.alloc(bytes.length);
    new Uint8Array(wasm.memory.buffer, ptr, bytes.length).set(bytes);
    return { ptr, len: bytes.length };
  }

  function readResult() {
    const ptr = wasm.result_ptr();
    const len = wasm.result_len();
    return decoder.decode(new Uint8Array(wasm.memory.buffer, ptr, len));
  }

  function encodeBase64Url(str) {
    const bytes = encoder.encode(str);
    let bin = "";
    for (let i = 0; i < bytes.length; i += 1) {
      bin += String.fromCharCode(bytes[i]);
    }
    return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/g, "");
  }

  function decodeBase64Url(b64) {
    const padded = b64.replace(/-/g, "+").replace(/_/g, "/") + "===".slice((b64.length + 3) % 4);
    const bin = atob(padded);
    const bytes = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i += 1) {
      bytes[i] = bin.charCodeAt(i);
    }
    return decoder.decode(bytes);
  }

  function clearEl(node) {
    while (node.firstChild) {
      node.removeChild(node.firstChild);
    }
  }

  function mountSvgClean(svgText) {
    clearEl(elFlame);
    lastSvg = svgText;
    const doc = new DOMParser().parseFromString(svgText, "image/svg+xml");
    if (doc.documentElement && doc.documentElement.nodeName === "svg") {
      // Standalone SVG keeps <style> in lastSvg; inline DOM copy uses web/style.css under strict style-src 'self'
      doc.documentElement.querySelectorAll("style").forEach((el) => el.remove());
      elFlame.appendChild(document.importNode(doc.documentElement, true));
    }
  }

  function addStat(label, value) {
    const card = document.createElement("div");
    card.className = "stat";
    const k = document.createElement("div");
    k.className = "k";
    k.textContent = label;
    const v = document.createElement("div");
    v.className = "v";
    v.textContent = value;
    card.appendChild(k);
    card.appendChild(v);
    elSummary.appendChild(card);
  }

  function addCard(parent, title, body, severity) {
    const card = document.createElement("div");
    card.className = "card " + (severity || "");
    const t = document.createElement("div");
    t.className = "card-title";
    t.textContent = title;
    const b = document.createElement("div");
    b.className = "card-body";
    b.textContent = body;
    card.appendChild(t);
    card.appendChild(b);
    parent.appendChild(card);
    return card;
  }

  function renderAnalysis(text) {
    elFlamePanel.classList.remove("hidden");
    if (elFlameTitle) elFlameTitle.textContent = "Execution Flamegraph";
    clearEl(elSummary);
    clearEl(elDiags);
    clearEl(elIndexes);

    if (!wasm) return;
    const buf = writeUtf8(text);
    const rc = wasm.analyze_plan(buf.ptr, buf.len, 1000);
    const out = readResult();
    wasm.dealloc(buf.ptr, buf.len);

    if (rc !== 0) {
      addStat("Status", "Parse Error");
      addCard(elDiags, "Could not parse plan", out, "warning");
      clearEl(elFlame);
      return;
    }

    const rep = JSON.parse(out);
    const unit = rep.has_actual ? "ms" : "cost";
    addStat("Engine", rep.engine_display);
    addStat("Total", rep.total_ms.toFixed(2) + " " + unit);
    addStat("Max Row Skew", rep.max_misestimate_ratio.toFixed(1) + "x");
    addStat("Buffers (Hit / Read)", rep.total_shared_hit + " / " + rep.total_shared_read);

    // Render Flamegraph SVG via Rust-WASM
    const fbuf = writeUtf8(text);
    const frc = wasm.render_flamegraph(fbuf.ptr, fbuf.len, 1140);
    const svgOut = readResult();
    wasm.dealloc(fbuf.ptr, fbuf.len);
    if (frc === 0) {
      mountSvgClean(svgOut);
    } else {
      clearEl(elFlame);
    }

    if (rep.diagnostics.length === 0) {
      addCard(elDiags, "No bottlenecks detected", "Plan looks healthy with no major row skew, seq-scan waste, or disk spills.", "");
    } else {
      for (const d of rep.diagnostics) {
        const detail = d.suggestion ? d.detail + " Fix: " + d.suggestion : d.detail;
        addCard(elDiags, "[" + d.severity.toUpperCase() + "] " + d.title, detail, d.severity);
      }
    }

    if (rep.index_suggestions.length === 0) {
      addCard(elIndexes, "No missing index DDL suggested", "No sequential scans with actionable filter/sort predicates found.", "");
    } else {
      for (const s of rep.index_suggestions) {
        const card = addCard(elIndexes, "Table: " + s.table, s.rationale, "warning");
        const box = document.createElement("div");
        box.className = "ddl-box";
        const code = document.createElement("code");
        code.textContent = s.ddl;
        const copyBtn = document.createElement("button");
        copyBtn.type = "button";
        copyBtn.className = "btn small";
        copyBtn.textContent = "Copy SQL";
        copyBtn.addEventListener("click", () => {
          navigator.clipboard?.writeText(s.ddl);
          copyBtn.textContent = "Copied";
          setTimeout(() => { copyBtn.textContent = "Copy SQL"; }, 1200);
        });
        box.appendChild(code);
        box.appendChild(copyBtn);
        card.appendChild(box);
      }
    }
  }

  function renderDiff(beforeText, afterText) {
    clearEl(elSummary);
    clearEl(elDiags);
    clearEl(elIndexes);
    if (!wasm) return;

    const a = writeUtf8(beforeText);
    const b = writeUtf8(afterText);
    const rc = wasm.diff_plans(a.ptr, a.len, b.ptr, b.len);
    const out = readResult();
    wasm.dealloc(a.ptr, a.len);
    wasm.dealloc(b.ptr, b.len);

    if (rc !== 0) {
      elFlamePanel.classList.add("hidden");
      addStat("Diff Status", "Error");
      addCard(elDiags, "Could not diff plans", out, "warning");
      return;
    }

    if (typeof wasm.render_diff_svg === "function") {
      elFlamePanel.classList.remove("hidden");
      if (elFlameTitle) elFlameTitle.textContent = "Before / After Visual Diff";
      const da = writeUtf8(beforeText);
      const db = writeUtf8(afterText);
      const drc = wasm.render_diff_svg(da.ptr, da.len, db.ptr, db.len, 1140);
      const svgOut = readResult();
      wasm.dealloc(da.ptr, da.len);
      wasm.dealloc(db.ptr, db.len);
      if (drc === 0) {
        mountSvgClean(svgOut);
      } else {
        clearEl(elFlame);
      }
    } else {
      elFlamePanel.classList.add("hidden");
    }

    const d = JSON.parse(out);
    addStat("Before", d.before_ms.toFixed(2) + " ms");
    addStat("After", d.after_ms.toFixed(2) + " ms");
    addStat("Delta", (d.delta_pct >= 0 ? "+" : "") + d.delta_pct.toFixed(1) + "%");
    addStat("Shared Read", d.before_shared_read + " -> " + d.after_shared_read);

    addCard(
      elDiags,
      d.summary,
      "Planner cost: " + d.before_cost.toFixed(1) + " -> " + d.after_cost.toFixed(1),
      d.regression_detected ? "critical" : ""
    );

    for (const n of d.node_diffs) {
      addCard(
        elDiags,
        "[" + n.status.toUpperCase() + "] " + n.label,
        "Before: " + (n.before_ms !== null ? n.before_ms.toFixed(2) + " ms" : "-") +
          " | After: " + (n.after_ms !== null ? n.after_ms.toFixed(2) + " ms" : "-") +
          " | Delta: " + (n.delta_ms >= 0 ? "+" : "") + n.delta_ms.toFixed(2) + " ms",
        n.status === "regressed" ? "critical" : n.status === "added" ? "warning" : ""
      );
    }

    if (d.remaining_suggestions.length === 0) {
      addCard(elIndexes, "Clean after-plan", "No remaining sequential scan index candidates on candidate plan.", "");
    } else {
      for (const s of d.remaining_suggestions) {
        addCard(elIndexes, s.table, s.ddl, "warning");
      }
    }
  }

  function runCurrent() {
    if (currentMode === "diff") {
      renderDiff(elInput.value, elAfter.value);
    } else {
      renderAnalysis(elInput.value);
    }
  }

  function setMode(mode) {
    currentMode = mode;
    const isDiff = mode === "diff";
    document.getElementById("mode-analyze").classList.toggle("active", !isDiff);
    document.getElementById("mode-diff").classList.toggle("active", isDiff);
    elDiffPanel.classList.toggle("hidden", !isDiff);
    elGrid.classList.toggle("two-col", isDiff);
    document.getElementById("primary-input-title").textContent = isDiff
      ? "Before Plan (Baseline)"
      : "Paste SQL EXPLAIN (JSON or Text)";
    runCurrent();
  }

  document.getElementById("mode-analyze").addEventListener("click", () => setMode("analyze"));
  document.getElementById("mode-diff").addEventListener("click", () => setMode("diff"));

  document.getElementById("btn-theme").addEventListener("click", () => {
    const html = document.documentElement;
    html.setAttribute("data-theme", html.getAttribute("data-theme") === "dark" ? "light" : "dark");
  });

  document.getElementById("btn-share").addEventListener("click", () => {
    const hash = "#plan=" + encodeBase64Url(elInput.value.trim());
    history.replaceState(null, "", hash);
    navigator.clipboard?.writeText(window.location.href);
    const btn = document.getElementById("btn-share");
    btn.textContent = "Copied #plan= URL";
    setTimeout(() => { btn.textContent = "Copy #plan= Link"; }, 1400);
  });

  document.getElementById("btn-download-svg").addEventListener("click", () => {
    if (!lastSvg) return;
    const blob = new Blob([lastSvg], { type: "image/svg+xml" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = currentMode === "diff" ? "planpeek-diff.svg" : "planpeek-flamegraph.svg";
    a.click();
    URL.revokeObjectURL(url);
  });

  for (const chip of document.querySelectorAll("[data-preset]")) {
    chip.addEventListener("click", () => {
      const key = chip.getAttribute("data-preset");
      if (key === "pg-diff") {
        elInput.value = PRESETS["pg-slow"];
        elAfter.value = PRESETS["pg-after"];
        setMode("diff");
      } else {
        elInput.value = PRESETS[key] || PRESETS["pg-slow"];
        setMode("analyze");
      }
    });
  }

  elInput.addEventListener("input", runCurrent);
  elAfter.addEventListener("input", runCurrent);

  async function initWasm() {
    try {
      const resp = await fetch("planpeek.wasm");
      const bytes = await resp.arrayBuffer();
      const { instance } = await WebAssembly.instantiate(bytes, {});
      wasm = instance.exports;
      elStatus.textContent = "Rust-WASM Ready · Zero Uploads";

      if (window.location.hash.startsWith("#plan=")) {
        try {
          elInput.value = decodeBase64Url(window.location.hash.slice("#plan=".length));
        } catch (_) {
          elInput.value = PRESETS["pg-slow"];
        }
      } else {
        elInput.value = PRESETS["pg-slow"];
      }
      elAfter.value = PRESETS["pg-after"];
      runCurrent();
    } catch (err) {
      elStatus.textContent = "WASM Load Failed";
      addCard(elDiags, "Failed to initialize planpeek.wasm", String(err), "critical");
    }
  }

  initWasm();
})();
