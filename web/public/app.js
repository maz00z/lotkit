import init, {
  replay_ledger,
  what_if_sell,
  sample_au_etf_amit,
  sample_usd_min_cgt,
} from "./pkg/lotkit_wasm.js";

const el = (id) => document.getElementById(id);

const state = {
  ready: false,
  eventsText: "",
  format: "auto",
  fxJson: "",
  ammaCsv: "",
  sourceLabel: "",
  carryForwardLoss: "0",
  redact: false,
  selectedRawSymbol: "",
  symbolMap: new Map(),
  lastReplay: null,
  lastWhatIf: null,
  activeTab: "whatif",
};

function fmtNum(val, dp = 2) {
  if (val === null || val === undefined || val === "") return "—";
  const n = Number(val);
  if (!Number.isFinite(n)) return String(val);
  return n.toLocaleString(undefined, {
    minimumFractionDigits: dp,
    maximumFractionDigits: dp,
  });
}

function fmtUnits(val) {
  if (val === null || val === undefined) return "—";
  const n = Number(val);
  if (!Number.isFinite(n)) return String(val);
  return n.toLocaleString(undefined, {
    minimumFractionDigits: 0,
    maximumFractionDigits: 4,
  });
}

function setStatus(kind, label) {
  const dot = el("status-dot");
  dot.classList.remove("ok", "err");
  if (kind === "ok") dot.classList.add("ok");
  if (kind === "err") dot.classList.add("err");
  el("status-label").textContent = label;
}

function showError(msg) {
  const banner = el("error-banner");
  el("error-text").textContent = msg;
  banner.hidden = false;
}

function clearError() {
  el("error-banner").hidden = true;
}

function methodLabel(m) {
  switch (m) {
    case "fifo": return "FIFO";
    case "lifo": return "LIFO";
    case "hifo": return "HIFO";
    case "min_cgt": return "MIN_CGT (optimal)";
    default: return String(m);
  }
}

function kindLabel(k) {
  switch (k) {
    case "disposal": return "Sale";
    case "amit_zero_floor_e10": return "E10 AMIT";
    case "return_of_capital_excess": return "RoC Excess";
    case "merger_cash_boot": return "Cash Boot";
    default: return String(k);
  }
}

function makeCell(text, label, cls = "") {
  const td = document.createElement("td");
  td.textContent = text;
  if (label) td.dataset.label = label;
  if (cls) td.className = cls;
  return td;
}

function runReplay() {
  if (!state.ready || !state.eventsText.trim()) return;
  clearError();
  try {
    const raw = replay_ledger(
      state.eventsText,
      state.format,
      state.fxJson,
      state.ammaCsv,
      "fifo",
      state.carryForwardLoss || "0",
      state.redact,
    );
    const parsed = JSON.parse(raw);
    state.lastReplay = parsed;
    renderReplay(parsed);
  } catch (err) {
    showError(String(err));
  }
}

function renderReplay(data) {
  const s = data.state;
  const ccy = s.base_currency || "AUD";
  el("workspace").hidden = false;
  el("empty-guide").hidden = true;
  el("btn-clear").hidden = false;
  el("active-source").textContent = state.sourceLabel;

  el("wi-ccy").textContent = ccy;
  el("tax-ccy").textContent = ccy;

  const fyCount = Object.keys(s.fy_summaries || {}).length;
  el("summary-line").textContent =
    `${data.event_count} events · ${s.open_parcels.length} open lots · ${fyCount} financial years · ${ccy} · #${data.blake3_digest.slice(0, 8)}`;

  const sel = el("wi-symbol");
  const prevRaw = state.selectedRawSymbol;
  sel.innerHTML = "";
  const symbols = data.symbols || [];
  const rawSymbols = state.redact
    ? (JSON.parse(
        replay_ledger(state.eventsText, state.format, state.fxJson, state.ammaCsv, "fifo", state.carryForwardLoss || "0", false),
      ).symbols || [])
    : symbols;
  state.symbolMap = new Map();
  const pairs = [];
  if (state.redact && data.state?.open_parcels?.length) {
    const rawState = JSON.parse(
      replay_ledger(state.eventsText, state.format, state.fxJson, state.ammaCsv, "fifo", state.carryForwardLoss || "0", false),
    ).state;
    const seen = new Set();
    for (let i = 0; i < data.state.open_parcels.length; i += 1) {
      const disp = data.state.open_parcels[i].symbol;
      const raw = rawState.open_parcels[i]?.symbol;
      if (raw && !seen.has(disp)) {
        seen.add(disp);
        state.symbolMap.set(disp, raw);
        pairs.push({ raw, display: disp });
      }
    }
  } else {
    for (const sym of rawSymbols) {
      state.symbolMap.set(sym, sym);
      pairs.push({ raw: sym, display: sym });
    }
  }
  for (const pair of pairs) {
    const opt = document.createElement("option");
    opt.value = pair.raw;
    opt.textContent = pair.display;
    sel.appendChild(opt);
  }
  if (prevRaw && pairs.some((p) => p.raw === prevRaw)) {
    sel.value = prevRaw;
  } else if (pairs.length > 0) {
    state.selectedRawSymbol = pairs[0].raw;
    sel.value = pairs[0].raw;
  }

  const pBody = el("parcels-tbody");
  pBody.innerHTML = "";
  const grouped = new Map();
  for (const p of s.open_parcels) {
    if (!grouped.has(p.symbol)) grouped.set(p.symbol, []);
    grouped.get(p.symbol).push(p);
  }
  for (const [sym, lots] of grouped.entries()) {
    let totalUnits = 0;
    let totalCost = 0;
    let totalAmit = 0;
    let totalRoc = 0;
    for (const lot of lots) {
      const u = Number(lot.remaining_units);
      const c = Number(lot.cost_base_base);
      const a = Number(lot.cumulative_amit_adj_base);
      const r = Number(lot.cumulative_roc_base);
      totalUnits += u;
      totalCost += c;
      totalAmit += a;
      totalRoc += r;
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.scope = "row";
      th.textContent = sym;
      tr.appendChild(th);
      tr.appendChild(makeCell(lot.parcel_id, "Parcel ID", "mono"));
      tr.appendChild(makeCell(lot.platform, "Platform"));
      tr.appendChild(makeCell(lot.acquired_date, "Acquired"));
      tr.appendChild(makeCell(fmtUnits(lot.remaining_units), "Units", "num"));
      tr.appendChild(makeCell(fmtNum(lot.cost_base_base), "Cost Base", "num"));
      tr.appendChild(makeCell(u > 0 ? fmtNum(c / u, 4) : "0.0000", "Per Unit", "num"));
      tr.appendChild(makeCell(fmtNum(lot.cumulative_amit_adj_base), "AMIT Adj.", "num"));
      tr.appendChild(makeCell(fmtNum(lot.cumulative_roc_base), "RoC Adj.", "num"));
      pBody.appendChild(tr);
    }
    const sub = document.createElement("tr");
    sub.className = "is-subtotal";
    const th = document.createElement("th");
    th.scope = "row";
    th.textContent = `${sym} total`;
    sub.appendChild(th);
    sub.appendChild(makeCell("—", "Parcel ID"));
    sub.appendChild(makeCell("—", "Platform"));
    sub.appendChild(makeCell("—", "Acquired"));
    sub.appendChild(makeCell(fmtUnits(totalUnits), "Units", "num"));
    sub.appendChild(makeCell(fmtNum(totalCost), "Cost Base", "num"));
    sub.appendChild(makeCell(totalUnits > 0 ? fmtNum(totalCost / totalUnits, 4) : "—", "Per Unit", "num"));
    sub.appendChild(makeCell(fmtNum(totalAmit), "AMIT Adj.", "num"));
    sub.appendChild(makeCell(fmtNum(totalRoc), "RoC Adj.", "num"));
    pBody.appendChild(sub);
  }

  const fyBody = el("fy-tbody");
  fyBody.innerHTML = "";
  const fyKeys = Object.keys(s.fy_summaries || {}).sort();
  if (fyKeys.length === 0) {
    const tr = document.createElement("tr");
    const td = makeCell("No realised CGT events yet.", "Financial Year");
    td.colSpan = 8;
    tr.appendChild(td);
    fyBody.appendChild(tr);
  } else {
    for (const fy of fyKeys) {
      const f = s.fy_summaries[fy];
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.scope = "row";
      th.textContent = fy;
      tr.appendChild(th);
      tr.appendChild(makeCell(fmtNum(f.gross_discountable_gains_base), "Discountable", "num"));
      tr.appendChild(makeCell(fmtNum(f.gross_non_discountable_gains_base), "Non-Disc.", "num"));
      tr.appendChild(makeCell(fmtNum(f.gross_capital_losses_base), "Losses", "num"));
      tr.appendChild(makeCell(fmtNum(f.e10_amit_gains_base), "E10 AMIT", "num"));
      tr.appendChild(makeCell(fmtNum(f.cgt_discount_amount_base), "50% Discount", "num"));
      tr.appendChild(makeCell(fmtNum(f.net_capital_gain_base), "Net Gain", "num"));
      tr.appendChild(makeCell(fmtNum(f.carry_forward_loss_out_base), "Loss Out", "num"));
      fyBody.appendChild(tr);
    }
  }

  const evBody = el("events-tbody");
  evBody.innerHTML = "";
  if (!s.realised_events || s.realised_events.length === 0) {
    const tr = document.createElement("tr");
    const td = makeCell("No realised events recorded.", "Date");
    td.colSpan = 9;
    tr.appendChild(td);
    evBody.appendChild(tr);
  } else {
    for (const ev of s.realised_events) {
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.scope = "row";
      th.textContent = ev.disposal_date;
      tr.appendChild(th);
      tr.appendChild(makeCell(ev.financial_year, "FY"));
      tr.appendChild(makeCell(ev.symbol, "Holding"));
      tr.appendChild(makeCell(kindLabel(ev.kind), "Type"));
      tr.appendChild(makeCell(fmtUnits(ev.units), "Units", "num"));
      tr.appendChild(makeCell(fmtNum(ev.proceeds_base), "Proceeds", "num"));
      tr.appendChild(makeCell(fmtNum(ev.cost_base_base), "Cost Base", "num"));
      tr.appendChild(makeCell(fmtNum(ev.capital_gain_base), "Gain / Loss", "num"));
      tr.appendChild(makeCell(ev.discount_eligible ? "Yes" : "No", ">12m"));
      evBody.appendChild(tr);
    }
  }
}

function runWhatIf(overrideSymbol) {
  if (!state.ready || !state.eventsText.trim()) return;
  clearError();
  const symbol = overrideSymbol || el("wi-symbol").value || state.selectedRawSymbol;
  state.selectedRawSymbol = symbol;
  const date = el("wi-date").value;
  const price = el("wi-price").value;
  const units = el("wi-units").value;
  const raiseAmt = el("wi-raise").value;
  const fee = el("wi-fee").value || "0";
  const rate = el("wi-rate").value || "0.37";

  try {
    const raw = what_if_sell(
      state.eventsText,
      state.format,
      state.fxJson,
      state.ammaCsv,
      symbol,
      date,
      price,
      units,
      raiseAmt,
      fee,
      rate,
      state.redact,
    );
    const parsed = JSON.parse(raw);
    state.lastWhatIf = parsed;
    renderWhatIf(parsed);
  } catch (err) {
    el("wi-headline").hidden = true;
    el("wi-table-region").hidden = true;
    el("wi-picks").hidden = true;
    showError(String(err));
  }
}

function renderWhatIf(data) {
  const cmp = data.comparison;
  const ccy = state.lastReplay?.state?.base_currency || "AUD";
  const saved = Number(cmp.tax_saved_vs_fifo_base);
  const headline = el("wi-headline");
  headline.hidden = false;
  headline.replaceChildren();
  if (saved > 0.005) {
    const s1 = document.createElement("strong");
    s1.textContent = methodLabel(cmp.best_method);
    const s2 = document.createElement("strong");
    s2.textContent = `${ccy} ${fmtNum(saved)}`;
    headline.append(s1, " saves ", s2, ` in estimated tax compared to FIFO on ${cmp.symbol}.`);
  } else {
    const s1 = document.createElement("strong");
    s1.textContent = methodLabel(cmp.best_method);
    headline.append(`Best method for ${cmp.symbol}: `, s1, " (same estimated tax as FIFO for this sale).");
  }

  const tbody = el("wi-tbody");
  tbody.innerHTML = "";
  let bestObj = null;
  for (const m of cmp.comparisons) {
    const isBest = m.method === cmp.best_method;
    if (isBest) bestObj = m;
    const tr = document.createElement("tr");
    if (isBest) tr.className = "is-best";
    const th = document.createElement("th");
    th.scope = "row";
    th.textContent = methodLabel(m.method);
    tr.appendChild(th);
    tr.appendChild(makeCell(fmtUnits(m.units_sold), "Units", "num"));
    tr.appendChild(makeCell(fmtNum(m.total_cost_base), "Cost Base", "num"));
    tr.appendChild(makeCell(fmtNum(m.gross_gain_base), "Gross Gain", "num"));
    tr.appendChild(makeCell(fmtNum(m.net_taxable_gain_base), "Taxable Gain", "num"));
    tr.appendChild(makeCell(fmtNum(m.estimated_tax_base), "Est. Tax", "num"));
    tr.appendChild(makeCell(fmtNum(m.after_tax_proceeds_base), "After-Tax Cash", "num"));
    tbody.appendChild(tr);
  }
  el("wi-table-region").hidden = false;

  if (bestObj && bestObj.picks.length > 0) {
    el("wi-best-name").textContent = methodLabel(bestObj.method);
    const pBody = el("picks-tbody");
    pBody.innerHTML = "";
    for (const pk of bestObj.picks) {
      const tr = document.createElement("tr");
      const th = document.createElement("th");
      th.scope = "row";
      th.className = "mono";
      th.textContent = pk.parcel_id;
      tr.appendChild(th);
      tr.appendChild(makeCell(pk.acquired_date, "Acquired"));
      tr.appendChild(makeCell(fmtUnits(pk.units_to_sell), "Units", "num"));
      tr.appendChild(makeCell(fmtNum(pk.allocated_cost_base), "Cost Base", "num"));
      tr.appendChild(makeCell(fmtNum(pk.gross_gain_base), "Gross Gain", "num"));
      tr.appendChild(makeCell(pk.discount_eligible ? "Yes (50%)" : "No", "12m Discount"));
      tr.appendChild(makeCell(fmtNum(pk.taxable_gain_base), "Taxable", "num"));
      pBody.appendChild(tr);
    }
    el("wi-picks").hidden = false;
  } else {
    el("wi-picks").hidden = true;
  }
}

function loadSample(bundleJson) {
  const b = JSON.parse(bundleJson);
  state.eventsText = b.events_text;
  state.format = b.format;
  state.fxJson = b.fx_json || "";
  state.ammaCsv = "";
  state.sourceLabel = `Sample: ${b.label}`;
  el("amma-label").textContent = "+ AMMA CSV";
  el("fx-label").textContent = b.fx_json ? "FX: built-in AUD/USD" : "+ FX JSON";
  state.selectedRawSymbol = b.default_symbol;
  runReplay();
  el("wi-symbol").value = b.default_symbol;
  el("wi-date").value = b.default_date;
  el("wi-price").value = b.default_price;
  el("wi-units").value = b.default_units;
  el("wi-raise").value = "";
  el("wi-fee").value = b.default_fee;
  el("wi-rate").value = b.default_marginal_rate;
  runWhatIf(b.default_symbol);
}

function selectTab(tabName) {
  state.activeTab = tabName;
  for (const name of ["whatif", "parcels", "tax"]) {
    const active = name === tabName;
    el(`tab-${name}`).setAttribute("aria-selected", active ? "true" : "false");
    el(`panel-${name}`).hidden = !active;
  }
}

async function readFileText(file) {
  return await file.text();
}

async function handleMainFile(file) {
  if (!file) return;
  try {
    state.eventsText = await readFileText(file);
    state.format = "auto";
    state.sourceLabel = `Local file: ${file.name} (kept in browser)`;
    runReplay();
    if (state.lastReplay?.symbols?.length > 0) {
      const today = new Date().toISOString().slice(0, 10);
      if (!el("wi-date").value) el("wi-date").value = today;
      el("wi-headline").hidden = true;
      el("wi-table-region").hidden = true;
      el("wi-picks").hidden = true;
    }
  } catch (err) {
    showError(`Could not read ${file.name}: ${err}`);
  }
}

async function boot() {
  try {
    await init();
    state.ready = true;
    setStatus("ok", "Ready · 100% local");
    el("btn-sample-au").disabled = false;
    el("btn-sample-usd").disabled = false;
  } catch (err) {
    setStatus("err", "Load failed");
    showError(`Could not start calculator engine: ${err}. Refresh the page and try again.`);
    return;
  }

  el("btn-sample-au").addEventListener("click", () => loadSample(sample_au_etf_amit()));
  el("btn-sample-usd").addEventListener("click", () => loadSample(sample_usd_min_cgt()));

  el("btn-clear").addEventListener("click", () => {
    state.eventsText = "";
    state.fxJson = "";
    state.ammaCsv = "";
    state.lastReplay = null;
    state.lastWhatIf = null;
    state.sourceLabel = "";
    el("active-source").textContent = "No portfolio loaded yet — drop a Stake CSV, canonical CSV, or JSONL file here.";
    el("amma-label").textContent = "+ AMMA CSV";
    el("fx-label").textContent = "+ FX JSON";
    el("btn-clear").hidden = true;
    el("workspace").hidden = true;
    el("empty-guide").hidden = false;
    clearError();
  });

  el("file-events").addEventListener("change", (e) => handleMainFile(e.target.files[0]));
  el("file-amma").addEventListener("change", async (e) => {
    const f = e.target.files[0];
    if (!f) return;
    state.ammaCsv = await readFileText(f);
    el("amma-label").textContent = `AMMA: ${f.name}`;
    runReplay();
  });
  el("file-fx").addEventListener("change", async (e) => {
    const f = e.target.files[0];
    if (!f) return;
    state.fxJson = await readFileText(f);
    el("fx-label").textContent = `FX: ${f.name}`;
    runReplay();
  });

  const dz = el("drop-zone");
  for (const evt of ["dragenter", "dragover"]) {
    dz.addEventListener(evt, (e) => {
      e.preventDefault();
      dz.classList.add("dragover");
    });
  }
  for (const evt of ["dragleave", "drop"]) {
    dz.addEventListener(evt, (e) => {
      e.preventDefault();
      dz.classList.remove("dragover");
    });
  }
  dz.addEventListener("drop", (e) => {
    const f = e.dataTransfer?.files?.[0];
    if (f) handleMainFile(f);
  });

  for (const name of ["whatif", "parcels", "tax"]) {
    el(`tab-${name}`).addEventListener("click", () => selectTab(name));
  }

  el("whatif-form").addEventListener("submit", (e) => {
    e.preventDefault();
    runWhatIf();
  });

  el("wi-symbol").addEventListener("change", (e) => {
    state.selectedRawSymbol = e.target.value;
  });

  el("btn-recalc-tax").addEventListener("click", () => {
    state.carryForwardLoss = el("tax-cfl").value || "0";
    runReplay();
  });

  el("toggle-redact").addEventListener("change", (e) => {
    state.redact = Boolean(e.target.checked);
    runReplay();
    if (state.lastWhatIf) runWhatIf();
  });

  el("btn-copy-ai").addEventListener("click", async () => {
    if (!state.lastReplay) return;
    const btn = el("btn-copy-ai");
    const parts = [state.lastReplay.redacted_ai_summary];
    if (state.lastWhatIf?.redacted_ai_summary) {
      parts.push("\n---\n\n" + state.lastWhatIf.redacted_ai_summary);
    }
    try {
      await navigator.clipboard.writeText(parts.join("\n"));
      const orig = btn.textContent;
      btn.textContent = "Copied (tickers anonymized)";
      setTimeout(() => { btn.textContent = orig; }, 2200);
    } catch {
      showError("Clipboard permission was blocked. Allow clipboard access or use the CLI with --redact.");
    }
  });
}

boot();
