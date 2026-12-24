/* ==========================================================================
   Arca — page logic. No dependencies, no external calls.
   ========================================================================== */

(function () {
  "use strict";

  const $ = (sel, root) => (root || document).querySelector(sel);
  const $$ = (sel, root) => Array.prototype.slice.call((root || document).querySelectorAll(sel));

  const TOKEN_KEY = "arca.token";
  const ADMIN_KEY = "arca.admin";
  const LANG_KEY = "arca.lang";
  const UPDATE_SKIP_KEY = "arca.update.skip";
  const DEFAULT_LANG = "en";
  let lang = readLang();
  let phraseCache = null;
  const I18N_ATTRS = ["title", "placeholder", "aria-label", "alt"];
  const textSource = new WeakMap();
  const textLast = new WeakMap();
  const attrSource = new WeakMap();
  const attrLast = new WeakMap();
  let i18nObserver = null;

  const KIND_LABEL = { model: "model", dataset: "dataset", git: "software", manual: "manual" };
  const DOC_UI_LANGS = ["en", "it"];
  const TIER_ORDER = { core: 0, extended: 1, optional: 2 };
  const KIND_ORDER = { model: 0, dataset: 1, git: 2, manual: 3 };
  const CATEGORY_LABEL = {
    "01_llm": "LLM",
    "01_pretraining": "Pretraining",
    "02_coding": "Coding",
    "02_matematica": "Mathematics",
    "03_codice": "Code",
    "03_ocr": "OCR",
    "04_audio": "Audio",
    "04_istruzione": "Education",
    "05_embedding": "Embedding",
    "05_valutazione": "Evaluation",
    "06_italiano": "Italian",
    software: "Software",
  };

  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
  const dialog = $("#detailDialog");
  const detailBody = $("#detailBody");
  const browseDialog = $("#browseDialog");
  const browseList = $("#browseList");
  const browsePath = $("#browsePath");
  const browseRoot = $("#browseRoot");
  const browseNote = $("#browseNote");
  const browseMeta = $("#browseMeta");
  const gate = $("#tokenGate");
  const gateForm = $("#tokenForm");
  const tokenInput = $("#tokenInput");
  const tokenError = $("#tokenError");
  const tokenClear = $("#tokenClear");
  const gateClose = $("#gateClose");
  const headerP2P = $("#headerP2P");
  const confirmDialog = $("#confirmDialog");
  const volumeDialog = $("#volumeDialog");
  const volumeDetailDialog = $("#volumeDetailDialog");
  const volumeDetailBody = $("#volumeDetailBody");

  let token = readToken();
  let adminToken = readAdminToken();
  let health = null;
  let catalogLoaded = false;
  let toastTimer = null;
  let detailSeq = 0;
  let currentDetailId = null;
  let checkingToken = false;
  let adminRefreshTimer = null;
  let cockpitTimer = null;
  let cockpitJobsBlocked = false;
  let catalogTimer = null;
  let catalogRefreshing = false;
  let catalogSignature = "";
  let catalogSeq = 0;
  // Client-side sampling keeps the dock honest: a rate appears only after two
  // polls with growing byte counts for the same job.
  let cockpitSample = null;
  let cockpitSpeed = null;
  let cockpitActiveIds = null;
  let sharingItems = {};

  const admin = {
    ready: false,
    loading: false,
    tab: "overview",
    planPage: "overview",
    downloadsMode: "web",
    downloadsBusy: false,
    lastAdminError: "",
    status: null,
    control: null,
    trust: null,
    trustError: "",
    trustNotice: "",
    trustBusy: "",
    trustSignId: "",
    trustSignKey: "",
    trustSignName: "",
    sharing: null,
    sharingBusy: "",
    sharingError: "",
    sharingNotice: "",
    sharingId: "",
    sharingMode: "auto",
    sharingPaused: Object.create(null),
    sharingMetrics: "",
    sharingSettings: null,
    sharingSettingsDraft: "",
    sharingSettingsDirty: false,
    sharingSettingsBusy: false,
    sharingSettingsLoading: false,
    sharingSettingsError: "",
    sharingSettingsNotice: "",
    settings: null,
    settingsPage: "access",
    settingsBusy: "",
    settingsError: "",
    settingsNotice: "",
    settingsHfTest: null,
    update: null,
    updateBusy: false,
    updateError: "",
    sharingDownloadMagnet: "",
    sharingDownloadId: "",
    sharingDownloadTarget: "",
    sharingDownloadBusy: false,
    sharingDownloadError: "",
    sharingDownloadNotice: "",
    download: {
      plan: null,
      volume: "",
      planLoading: false,
      lastSource: "",
      inspect: null,
      preview: null,
      pending: null,
      stale: false,
      busy: false,
      phase: "",
      error: "",
      notice: "",
      job: null,
      autoId: "",
      autoTarget: "",
      autoSize: "",
      inspectVariant: "",
      form: {
        source: "",
        kind: "auto",
        id: "",
        repo: "",
        revision: "main",
        variant: "",
        target: "",
        family: "",
        categoryPick: "",
        categoryCustom: "",
        tier: "core",
        format: "",
        role: "",
        size_gb: "",
        license: "",
        gated: false,
        redistributable: true,
        notes: "",
        tags: "",
        allow: "",
        ignore: "",
        selectPattern: "",
        selectCount: 0,
        selectExtra: "",
        selectSpread: true,
        force: false,
      },
    },
    providerBusy: false,
    volumeData: null,
    volumeSha256: "",
    volumeBusy: "",
    volumeError: "",
    volumeNotice: "",
    volumeRestartPending: false,
    volumeCheck: null,
    volumeDetailId: "",
    jobFilter: "all",
    volumeForm: {
      mode: "new",
      id: "",
      root: "",
      archive_name: "",
      create: true,
      read_only: false,
    },
    jobs: [],
    summary: null,
    proposals: [],
    docs: [],
    docsLangs: null,
    docsJob: null,
    docsJobId: "",
    docsJobNotified: "",
    scanJobId: null,
    scanResult: null,
    scanSelected: {},
    scanSelectionFor: "",
    scanMode: "",
    scanVolume: "",
    scanPath: "",
    scanBusy: false,
    importJobId: null,
    importJob: null,
    importResult: null,
    importForm: {},
    browse: { purpose: "", path: "", parent: "", roots: [], entries: [], loading: false, error: "", usage: null, usageLoading: false, usageError: "" },
    importSourceUsage: null,
    importSourceUsageLoading: false,
    importSourceUsageError: "",
    importTargetAuto: "",
    downloadFilter: "",
    selectedDownloads: new Set(),
    currentProposal: null,
    lastRefresh: "",
    plan: null,
    planVolume: "",
    planPreview: null,
    planPending: null,
    planDraft: null,
    planEditing: "",
    planInspect: null,
    planImportText: "",
    planImportReplace: false,
    planDirty: false,
    planBusy: false,
    ops: {
      volume: "",
      tier: "core",
      kind: "",
      category: "",
      only: "",
      includeOptional: false,
      force: false,
      update: false,
      hash: false,
      plan: null,
      busy: false,
      stale: false,
      error: "",
      notice: "",
    },
  };

  const state = {
    items: [],
    volumes: [],
    volumeDetails: null,
    volumeDetailsAt: 0,
    volumeDetailsBusy: false,
    volumeDetailsError: "",
    cockpitJobs: [],
    cockpitJobsLoaded: false,
    totals: {},
    generatedAt: "",
    q: "",
    kinds: new Set(),
    tiers: new Set(),
    category: "",
    volume: "",
    status: "",
    sort: "default",
    view: "",
  };

  /* ------------------------------------------------------------------------
     Startup
     ------------------------------------------------------------------------ */

  init();

  async function init() {
    initI18n();
    bindEvents();
    installProgressWidths();
    paintOrigin();
    paintSkeleton();

    try {
      health = await api("/health");
      paintHealth();
    } catch (err) {
      health = null;
      renderCockpit();
    }

    if (health && health.auth_required && !token) {
      showGate();
      return;
    }

    startCockpit();

    try {
      await loadCatalog();
      route();
      scheduleCatalogRefresh(10000);
    } catch (err) {
      if (err && err.status === 401) {
        handleUnauthorized();
      } else {
        renderCatalogError(err);
      }
    }
  }

  /* ------------------------------------------------------------------------
     Network and token
     ------------------------------------------------------------------------ */

  function readToken() {
    try {
      return sessionStorage.getItem(TOKEN_KEY) || "";
    } catch (err) {
      return "";
    }
  }

  function readAdminToken() {
    try {
      return sessionStorage.getItem(ADMIN_KEY) || "";
    } catch (err) {
      return "";
    }
  }

  function saveAdminToken(value) {
    try {
      if (value) sessionStorage.setItem(ADMIN_KEY, value);
      else sessionStorage.removeItem(ADMIN_KEY);
    } catch (err) {
      /* sessionStorage may be disabled */
    }
  }

  function saveToken(value) {
    try {
      if (value) sessionStorage.setItem(TOKEN_KEY, value);
      else sessionStorage.removeItem(TOKEN_KEY);
    } catch (err) {
      /* sessionStorage may be disabled */
    }
  }

  function takeUrlToken() {
    try {
      const url = new URL(window.location.href);
      const value = url.searchParams.get("token");
      if (!value) return;
      token = value;
      saveToken(value);
      url.searchParams.delete("token");
      history.replaceState(null, "", url.pathname + url.search + url.hash);
    } catch (err) {
      /* ignore invalid URLs */
    }
  }

  async function api(path) {
    const headers = { Accept: "application/json" };
    if (token) headers.Authorization = "Bearer " + token;
    const res = await fetch(path, { headers, cache: "no-store" });
    if (res.status === 401) {
      const error = new Error("token required");
      error.status = 401;
      throw error;
    }
    if (!res.ok) {
      const error = new Error("HTTP " + res.status);
      error.status = res.status;
      throw error;
    }
    return res.json();
  }

  async function adminApi(path, options) {
    const opts = options || {};
    const headers = { Accept: "application/json" };
    if (token) headers.Authorization = "Bearer " + token;
    if (adminToken) headers["X-Arca-Admin"] = adminToken;
    if (opts.body !== undefined) headers["Content-Type"] = "application/json";
    const res = await fetch(path, {
      method: opts.method || "GET",
      headers: headers,
      body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
      cache: "no-store",
    });
    let data = null;
    try {
      data = await res.json();
    } catch (err) {
      data = null;
    }
    if (!res.ok) {
      const error = new Error((data && data.error) || "HTTP " + res.status);
      error.status = res.status;
      error.data = data;
      throw error;
    }
    return data || {};
  }

  async function adminText(path) {
    const headers = { Accept: "text/plain" };
    if (token) headers.Authorization = "Bearer " + token;
    if (adminToken) headers["X-Arca-Admin"] = adminToken;
    const res = await fetch(path, { headers: headers, cache: "no-store" });
    const text = await res.text();
    if (!res.ok) {
      let message = text;
      try {
        const data = JSON.parse(text);
        message = (data && data.error) || text;
      } catch (err) {
        /* keep the raw body */
      }
      const error = new Error(message || "HTTP " + res.status);
      error.status = res.status;
      throw error;
    }
    return text;
  }

  function handleUnauthorized() {
    const hadToken = !!token;
    token = "";
    saveToken("");
    paintAuth();
    showGate(hadToken ? "Wrong token. Check the value and try again." : "");
  }

  function showGate(message) {
    gate.hidden = false;
    document.body.classList.add("is-gated");
    tokenError.hidden = !message;
    tokenError.textContent = message || "Wrong token. Check the value and try again.";
    tokenClear.hidden = !token;
    gateClose.hidden = !token;
    tokenInput.value = "";
    window.setTimeout(function () {
      tokenInput.focus();
    }, 40);
  }

  function hideGate() {
    gate.hidden = true;
    document.body.classList.remove("is-gated");
    tokenError.hidden = true;
  }

  async function onTokenSubmit(event) {
    event.preventDefault();
    if (checkingToken) return;

    const value = tokenInput.value.trim();
    if (!value) {
      tokenError.hidden = false;
      tokenError.textContent = "Enter the access token.";
      tokenInput.focus();
      return;
    }

    checkingToken = true;
    token = value;
    saveToken(value);
    paintAuth();
    paintSkeleton();

    try {
      await loadCatalog();
      hideGate();
      route();
      cockpitJobsBlocked = false;
      startCockpit();
      scheduleCatalogRefresh(10000);
    } catch (err) {
      if (err && err.status === 401) {
        handleUnauthorized();
      } else {
        hideGate();
        renderCatalogError(err);
      }
    } finally {
      checkingToken = false;
    }
  }

  function paintAuth() {
    const required = !!(health && health.auth_required);
    const btn = $("#tokenBtn");
    const apiBtn = $("#apiTokenBtn");
    const authState = $("#apiAuthState");

    if (btn) btn.hidden = !required;
    if (apiBtn) apiBtn.hidden = !required;

    if (authState) {
      authState.classList.toggle("is-open", required && !token);
      if (!required) {
        authState.innerHTML = '<span class="dot"></span> Open access, no token';
      } else if (token) {
        authState.innerHTML = '<span class="dot"></span> Token active in this tab';
      } else {
        authState.innerHTML = '<span class="dot"></span> Token required';
      }
    }
  }

  /* ------------------------------------------------------------------------
     Catalog loading
     ------------------------------------------------------------------------ */

  async function loadCatalog(options) {
    const opts = options || {};
    const seq = ++catalogSeq;
    const data = await api("/api/catalog?lang=" + encodeURIComponent(lang));
    if (seq !== catalogSeq) return false;
    const signature = JSON.stringify(data);
    if (catalogLoaded && !opts.force && signature === catalogSignature) {
      return false;
    }
    catalogSignature = signature;
    state.items = Array.isArray(data.items) ? data.items : [];
    state.volumes = Array.isArray(data.volumes) ? data.volumes : [];
    state.totals = data.totals || {};
    state.generatedAt = data.generated_at || "";
    catalogLoaded = true;

    paintOrigin();
    updateQuickstart();
    populateFilters();
    paintStats();
    paintAuth();
    updateMeta();
    renderCatalog();
    renderVolumes();
    renderCockpit();
    if (!opts.silent) loadSharingSummary();
    return true;
  }

  function scheduleCatalogRefresh(delay) {
    if (catalogTimer) window.clearTimeout(catalogTimer);
    catalogTimer = window.setTimeout(pollCatalog, delay);
  }

  // The catalog is the public status surface: keep it current while it is
  // visible, without replacing the DOM when the server data did not change.
  async function pollCatalog() {
    catalogTimer = null;
    if (document.hidden) {
      scheduleCatalogRefresh(60000);
      return;
    }
    if (!catalogLoaded || !health) {
      scheduleCatalogRefresh(15000);
      return;
    }
    if (state.view === "catalog" && !catalogRefreshing) {
      catalogRefreshing = true;
      try {
        await loadCatalog({ silent: true });
      } catch (err) {
        if (err && err.status === 401) handleUnauthorized();
      } finally {
        catalogRefreshing = false;
      }
    }
    const active = state.view === "catalog" && cockpitJobState().active.length > 0;
    scheduleCatalogRefresh(active ? 3000 : state.view === "catalog" ? 10000 : 30000);
  }

  function paintHealth() {
    if (!health) return;
    paintAuth();
    updateMeta();

    const total = Number(health.items) || 0;
    const complete = Number(health.complete) || 0;
    setStat("items", fmtNum(total));
    setStat("complete", fmtNum(complete));
    setStat("served", fmtBytes(health.bytes));
    const completeLabel = $("#statCompleteLabel");
    if (completeLabel) completeLabel.textContent = "ready out of " + fmtNum(total);
  }

  function paintStats() {
    const items = state.items;
    const total = Number(state.totals.items) || items.length;
    const complete = Number(state.totals.complete);
    const bytes = Number(state.totals.bytes_complete);
    const planned = items.reduce(function (acc, item) {
      return acc + (Number(item.size_bytes) || 0);
    }, 0);

    setStat("items", fmtNum(total));
    setStat("complete", fmtNum(isFinite(complete) ? complete : items.filter(function (i) { return i.complete; }).length));
    setStat("served", fmtBytes(isFinite(bytes) ? bytes : 0));
    setStat("planned", fmtBytes(planned));

    const completeLabel = $("#statCompleteLabel");
    if (completeLabel) completeLabel.textContent = "ready out of " + fmtNum(total);
  }

  function setStat(name, value) {
    $$('[data-stat="' + name + '"]').forEach(function (el) {
      el.textContent = value;
    });
  }

  function paintOrigin() {
    const origin = window.location.origin;
    $$("[data-origin]").forEach(function (el) {
      el.textContent = origin;
    });
    $$("[data-origin-quoted]").forEach(function (el) {
      el.textContent = '"' + origin + '"';
    });
    const endpoint = $("#quickstartEndpoint");
    if (endpoint) endpoint.textContent = '"' + origin + '"';
  }

  function updateQuickstart() {
    const model = state.items.find(function (item) {
      return item.complete && item.kind === "model" && item.repo;
    });
    const repo = $("#quickstartRepo");
    const revision = $("#quickstartRevision");
    const dest = $("#quickstartDest");
    if (repo) repo.textContent = model ? model.repo : "Qwen/Qwen3-Coder-Next-FP8";
    if (revision) {
      revision.textContent = model && model.revision ? model.revision.slice(0, 7) : "main";
    }
    if (dest) dest.textContent = model ? "D:\\models\\" + model.id : "D:\\models\\qwen3";
  }

  function updateMeta() {
    const version = health && health.version ? health.version : "—";
    $$("[data-version]").forEach(function (el) {
      el.textContent = version;
    });

    const generated = state.generatedAt || (health && health.generated_at) || "";
    $$("[data-generated]").forEach(function (el) {
      el.textContent = fmtDate(generated);
    });

    const footer = $("#footerMeta");
    if (footer) {
      const total = Number(state.totals.items) || (health && health.items) || 0;
      const volumes = state.volumes.length || 0;
      footer.textContent =
        "Arca " + version + " · index " + (generated ? fmtDate(generated) : "—") +
        " · " + fmtNum(total) + " items · " + fmtNum(volumes) + " volumes";
    }
  }

  /* ------------------------------------------------------------------------
     Filters
     ------------------------------------------------------------------------ */

  function populateFilters() {
    const kindCounts = {};
    const tierCounts = {};
    state.items.forEach(function (item) {
      kindCounts[item.kind] = (kindCounts[item.kind] || 0) + 1;
      tierCounts[item.tier] = (tierCounts[item.tier] || 0) + 1;
    });

    $$("[data-count-kind]").forEach(function (el) {
      el.textContent = fmtNum(kindCounts[el.dataset.countKind] || 0);
    });
    $$("[data-count-tier]").forEach(function (el) {
      el.textContent = fmtNum(tierCounts[el.dataset.countTier] || 0);
    });

    const select = $("#categorySelect");
    if (select) {
      const current = state.category;
      const counts = new Map();
      state.items.forEach(function (item) {
        if (!item.category) return;
        counts.set(item.category, (counts.get(item.category) || 0) + 1);
      });
      const entries = Array.from(counts.entries())
        .map(function (entry) {
          return { code: entry[0], count: entry[1], label: categoryLabel(entry[0]) };
        })
        .sort(function (a, b) {
          return a.label.localeCompare(b.label, "en");
        });

      select.innerHTML =
        '<option value="">All categories</option>' +
        entries
          .map(function (entry) {
            return '<option value="' + esc(entry.code) + '">' + esc(entry.label) + " (" + entry.count + ")</option>";
          })
          .join("");

      if (current && counts.has(current)) {
        select.value = current;
      } else {
        select.value = "";
        state.category = "";
      }
    }

    const volumeSelect = $("#volumeSelect");
    if (!volumeSelect) return;
    const volumeCounts = new Map();
    state.items.forEach(function (item) {
      if (!item.volume) return;
      volumeCounts.set(item.volume, (volumeCounts.get(item.volume) || 0) + 1);
    });
    const volumeIds = state.volumes.length
      ? state.volumes.map(function (volume) { return volume.id; })
      : Array.from(volumeCounts.keys());
    volumeSelect.innerHTML =
      '<option value="">All volumes</option>' +
      volumeIds
        .sort(function (a, b) { return String(a).localeCompare(String(b), "en"); })
        .map(function (id) {
          return '<option value="' + esc(id) + '">' + esc(id) + " (" + (volumeCounts.get(id) || 0) + ")</option>";
        })
        .join("");
    if (state.volume && volumeIds.indexOf(state.volume) !== -1) {
      volumeSelect.value = state.volume;
    } else {
      volumeSelect.value = "";
      state.volume = "";
    }
  }

  function bindChipGroup(selector, stateKey) {
    const container = $(selector);
    if (!container) return;
    container.addEventListener("click", function (event) {
      const button = event.target.closest("button.chip");
      if (!button) return;
      const value = button.dataset[stateKey === "kinds" ? "kind" : "tier"] || "";
      if (!value) {
        state[stateKey].clear();
      } else if (state[stateKey].has(value)) {
        state[stateKey].delete(value);
      } else {
        state[stateKey].add(value);
      }
      syncChips();
      renderCatalog();
    });
  }

  function syncChips() {
    $$("#kindFilters .chip").forEach(function (button) {
      const value = button.dataset.kind || "";
      const active = value ? state.kinds.has(value) : state.kinds.size === 0;
      button.setAttribute("aria-pressed", active ? "true" : "false");
    });
    $$("#tierFilters .chip").forEach(function (button) {
      const value = button.dataset.tier || "";
      const active = value ? state.tiers.has(value) : state.tiers.size === 0;
      button.setAttribute("aria-pressed", active ? "true" : "false");
    });
  }

  function syncStatusSegments() {
    $$(".seg[data-status-filter]").forEach(function (button) {
      const active = (button.dataset.statusFilter || "") === state.status;
      button.setAttribute("aria-pressed", active ? "true" : "false");
    });
  }

  function normalizeSearch(value) {
    return String(value == null ? "" : value)
      .toLocaleLowerCase("en")
      .normalize("NFD")
      .replace(/[\u0300-\u036f]/g, "");
  }

  function filteredItems() {
    const q = normalizeSearch(state.q.trim());
    const terms = q.split(/\s+/).filter(function (term) { return !!term; });
    return state.items.filter(function (item) {
      if (state.kinds.size && !state.kinds.has(item.kind)) return false;
      if (state.tiers.size && !state.tiers.has(item.tier)) return false;
      if (state.category && item.category !== state.category) return false;
      if (state.volume && item.volume !== state.volume) return false;
      if (state.status === "complete" && !item.complete) return false;
      if (state.status === "planned" && item.complete) return false;

      if (terms.length) {
        const docs = itemDocs(item) || {};
        const haystack = normalizeSearch([
          item.id,
          item.kind,
          KIND_LABEL[item.kind] || "",
          item.family,
          item.repo,
          item.role,
          item.notes,
          item.license,
          item.format,
          item.category,
          categoryLabel(item.category),
          item.volume,
          item.target,
          item.revision,
          item.revision_requested,
          (item.tags || []).join(" "),
          docs.summary,
          docs.description,
          docs.role,
          docs.category,
          docs.family,
          docs.hardware,
          (docs.tags || []).join(" "),
          (docs.highlights || []).join(" "),
          (docs.use_cases || []).join(" "),
        ].join(" "));
        // Every word must match, so "math dataset" finds a dataset whose
        // description mentions both, while accented and plain Italian match
        // each other.
        if (!terms.every(function (term) { return haystack.indexOf(term) !== -1; })) return false;
      }
      return true;
    });
  }

  function activeFilterCount() {
    return (
      (state.q ? 1 : 0) +
      (state.kinds.size ? 1 : 0) +
      (state.tiers.size ? 1 : 0) +
      (state.category ? 1 : 0) +
      (state.volume ? 1 : 0) +
      (state.status ? 1 : 0)
    );
  }

  function resetFilters() {
    state.q = "";
    state.kinds.clear();
    state.tiers.clear();
    state.category = "";
    state.volume = "";
    state.status = "";
    state.sort = "default";

    const search = $("#searchInput");
    if (search) search.value = "";
    const category = $("#categorySelect");
    if (category) category.value = "";
    const volume = $("#volumeSelect");
    if (volume) volume.value = "";
    const sort = $("#sortSelect");
    if (sort) sort.value = "default";

    syncChips();
    syncStatusSegments();
    renderCatalog();
  }

  /* ------------------------------------------------------------------------
     Catalog rendering
     ------------------------------------------------------------------------ */

  function rank(map, value) {
    return Object.prototype.hasOwnProperty.call(map, value) ? map[value] : 9;
  }

  function sortedItems(items) {
    const list = items.slice();
    const size = function (item) {
      return Number(item.size_bytes) || 0;
    };

    if (state.sort === "size-desc") {
      list.sort(function (a, b) { return size(b) - size(a); });
    } else if (state.sort === "size-asc") {
      list.sort(function (a, b) { return size(a) - size(b); });
    } else if (state.sort === "name") {
      list.sort(function (a, b) { return String(a.id).localeCompare(String(b.id), "en"); });
    } else if (state.sort === "recent") {
      list.sort(function (a, b) {
        const da = Date.parse(a.downloaded_at || "") || 0;
        const db = Date.parse(b.downloaded_at || "") || 0;
        return db - da || String(a.id).localeCompare(String(b.id), "en");
      });
    } else {
      list.sort(function (a, b) {
        return (
          Number(b.complete) - Number(a.complete) ||
          rank(TIER_ORDER, a.tier) - rank(TIER_ORDER, b.tier) ||
          rank(KIND_ORDER, a.kind) - rank(KIND_ORDER, b.kind) ||
          size(b) - size(a)
        );
      });
    }
    return list;
  }

  function sharingBadgeHTML(id) {
    const share = sharingItems[id];
    if (!share || !share.enabled) return "";
    const label = share.active ? "live" : "shared";
    const title = "Sharing " + (share.mode || "auto") + (share.active ? " · session active" : " · opted in");
    return '<span class="badge sharing' + (share.active ? " live" : "") + '" title="' + esc(title) + '">' +
      esc(label) + "</span>";
  }

  function trustStateLabel(value) {
    const key = String(value || "").toLowerCase();
    const labels = {
      unsigned: "unsigned",
      unverified: "unverified",
      verified: "verified",
      revoked: "revoked",
      retired: "retired",
      tampered: "tampered",
      quarantined: "quarantined",
      unknown: "unknown",
    };
    return t(labels[key] || "unknown");
  }

  function keyStateLabel(value) {
    const key = String(value || "").toLowerCase();
    const labels = {
      active: "Active key",
      scheduled_retirement: "Scheduled retirement",
      retired: "Retired key",
      scheduled_revocation: "Scheduled revocation",
      revoked: "Revoked key",
      unknown: "unknown",
    };
    return t(labels[key] || "unknown");
  }

  function trustStateClass(value) {
    switch (String(value || "").toLowerCase()) {
      case "verified": return "ok";
      case "unsigned": return "off";
      case "unverified": return "warn";
      case "revoked":
      case "retired":
      case "tampered":
      case "quarantined": return "error";
      default: return "off";
    }
  }

  function trustBadgeHTML(trust) {
    if (!trust || !trust.state) return "";
    const state = String(trust.state);
    const label = t("Trust") + ": " + trustStateLabel(state);
    return '<span class="badge trust ' + trustStateClass(state) + '" data-no-i18n title="' +
      esc(trust.state) + '">' + esc(label) + "</span>";
  }

  function trustWarningText(trust) {
    if (!trust || !trust.state) return "";
    switch (String(trust.state)) {
      case "unsigned":
        return trust.mode === "local_only"
          ? t("Unsigned: no publisher signature. Local-only mode keeps it readable; hash integrity is not labelled verified.")
          : t("Unsigned: no publisher signature. This trust mode hides it from public routes.");
      case "unverified":
        return t("Signed, but the publisher key is not trusted for this scope or mode.");
      case "revoked":
        return t("Publisher key revoked: blocked until explicitly recovered and re-signed.");
      case "retired":
        return t("Publisher key retired: re-sign with an active key.");
      case "tampered":
        return t("Tampered or mismatched signature or content: blocked and quarantined on verification.");
      case "quarantined":
        return t("Quarantined: blocked in every trust mode. Recovery is explicit and audited.");
      default:
        return "";
    }
  }

  function trustMetaRowsHTML(trust) {
    if (!trust) return "";
    const rows = [];
    rows.push('<div><dt>' + esc(t("Trust state")) + '</dt><dd><span class="admin-badge ' +
      trustStateClass(trust.state) + '">' + esc(trustStateLabel(trust.state)) + "</span></dd></div>");
    if (trust.reason) {
      rows.push('<div><dt>' + esc(t("Reason")) + '</dt><dd data-no-i18n><code>' +
        esc(String(trust.reason)) + "</code></dd></div>");
    }
    if (trust.mode) {
      rows.push('<div><dt>' + esc(t("Trust mode")) + '</dt><dd data-no-i18n><code>' +
        esc(String(trust.mode)) + "</code></dd></div>");
    }
    if (trust.key_id) {
      rows.push('<div><dt>' + esc(t("Publisher key id")) + '</dt><dd data-no-i18n><code>' +
        esc(String(trust.key_id)) + "</code></dd></div>");
    }
    if (trust.content_root) {
      rows.push('<div><dt>' + esc(t("Content root")) + '</dt><dd data-no-i18n><code>' +
        esc(String(trust.content_root)) + "</code></dd></div>");
    }
    if (trust.signed_at) {
      rows.push('<div><dt>' + esc(t("Signed at")) + '</dt><dd>' + esc(fmtDate(trust.signed_at)) + "</dd></div>");
    }
    if (trust.checked_at) {
      const source = trust.checked_at_source === "live" ? t("checked live, not persisted") : String(trust.checked_at_source || "");
      rows.push('<div><dt>' + esc(t("Checked at")) + '</dt><dd>' + esc(fmtDate(trust.checked_at)) +
        ' <span class="admin-muted" data-no-i18n>' + esc(source) + "</span></dd></div>");
    }
    if (trust.blocked_at) {
      rows.push('<div><dt>' + esc(t("Blocked at")) + '</dt><dd>' + esc(fmtDate(trust.blocked_at)) + "</dd></div>");
    }
    return '<dl class="meta-list">' + rows.join("") + "</dl>";
  }

  function trustDetailHTML(trust) {
    if (!trust) {
      return '<p class="panel-caption">' + esc(t("Trust status is not available for this item.")) + "</p>";
    }
    const warning = trustWarningText(trust);
    return trustMetaRowsHTML(trust) +
      (warning ? '<p class="warning" data-no-i18n>' + esc(warning) + "</p>" : "") +
      (trust.detail ? '<p class="panel-caption" data-no-i18n>' + esc(String(trust.detail)) + "</p>" : "") +
      '<p class="panel-caption">' + esc(t("Trust signatures cover publisher provenance, not legal redistribution permission.")) + "</p>";
  }

  // The language switch re-renders immediately, before the matching catalog
  // response arrives. Hide metadata generated for the previous language so a
  // card never shows a wrong or missing fallback marker for a moment.
  function itemDocs(item) {
    const docs = item && item.docs;
    if (!docs || !docs.lang) return null;
    if (docs.lang_requested && docs.lang_requested !== lang) return null;
    return docs;
  }

  function docsBadgeHTML(item) {
    const docs = itemDocs(item);
    if (!docs) return "";
    const label = String(docs.lang).toUpperCase();
    const language = docs.lang === "it" ? t("Italian") : t("English");
    const fallback = docs.lang_fallback ? " (" + t("fallback") + ")" : "";
    const title = t("Documentation") + " · " + language + fallback;
    return '<span class="badge docs" title="' + esc(title) + '" data-no-i18n>' +
      esc(t("docs") + " · " + label + fallback) + "</span>";
  }

  function itemTags(item) {
    const meta = itemDocs(item);
    const docs = meta && Array.isArray(meta.tags) ? meta.tags : [];
    const own = Array.isArray(item.tags) ? item.tags : [];
    const out = [];
    docs.concat(own).forEach(function (tag) {
      const value = String(tag == null ? "" : tag).trim();
      if (value && out.indexOf(value) === -1) out.push(value);
    });
    return out;
  }

  function cardHTML(item) {
    const ready = !!item.complete;
    const tags = itemTags(item).slice(0, 3);
    const category = categoryLabel(item.category);
    const tier = item.tier || "";
    const kind = item.kind || "";
    const format = item.format || "";
    const docs = itemDocs(item);
    const summary = docs && (docs.summary || docs.description)
      ? String(docs.summary || docs.description).trim()
      : "";
    const description = summary || item.role || "No description.";
    const zip = ready && kind === "git"
      ? '<a class="card-zip" href="' + esc(zipHref(item)) + '" title="' + esc(t("Download ZIP")) + '">ZIP</a>'
      : "";

    return (
      '<div class="card-cell' + (zip ? " has-zip" : "") + '">' +
      '<a class="card ' + (ready ? "is-ready" : "is-planned") + '" href="#item/' +
      encodeURIComponent(item.id) + '" data-id="' + esc(item.id) + '" aria-label="Open ' + esc(item.id) + '">' +
      '<div class="card-top">' +
      '<span class="state ' + (ready ? "ready" : "planned") + '"><i aria-hidden="true"></i>' +
      (ready ? "Completed" : "planned") + "</span>" +
      (tier ? '<span class="badge tier-' + esc(tier) + '">' + esc(tier) + "</span>" : "") +
      '<span class="badge kind">' + esc(KIND_LABEL[kind] || kind || "item") + "</span>" +
      (/^ollama:\/\//i.test(item.repo || "") ? '<span class="badge">Ollama</span>' : "") +
      (format ? '<span class="badge fmt">' + esc(format) + "</span>" : "") +
      (item.release && item.release.quantization ? '<span class="badge">' + esc(item.release.quantization) + "</span>" : "") +
      (item.release && item.release.parameters ? '<span class="badge">' + esc(item.release.parameters) + "</span>" : "") +
      docsBadgeHTML(item) +
      sharingBadgeHTML(item.id) +
      "</div>" +
      '<div class="card-head"><h3 data-no-i18n>' + esc(item.id) + "</h3>" +
      '<p class="repo">' + esc(item.repo || "—") + "</p></div>" +
      '<p class="role"' + (summary || item.role ? " data-no-i18n" : "") + ">" + esc(description) + "</p>" +
      '<div class="card-tags">' +
      (tags.length
        ? tags.map(function (tag) { return '<span class="tag">' + esc(tag) + "</span>"; }).join("")
        : '<span class="tag cat">' + esc(category) + "</span>") +
      "</div>" +
      '<div class="card-foot">' +
      '<span class="size">' + fmtBytes(item.size_bytes) + "</span>" +
      '<span class="sep">·</span>' +
      "<span>" + (ready ? fmtNum(item.file_count || 0) + " files" : "planned") + "</span>" +
      '<span class="vol">' + esc(item.volume || "—") + "</span>" +
      "</div></a>" + zip + "</div>"
    );
  }

  function renderCatalog() {
    if (!catalogLoaded) return;

    const list = sortedItems(filteredItems());
    const grid = $("#itemsGrid");
    const empty = $("#emptyState");
    const count = $("#resultCount");
    const hint = $("#catalogHint");
    const filters = activeFilterCount();

    if (count) {
      count.innerHTML =
        "<strong>" + fmtNum(list.length) + "</strong> of " + fmtNum(state.items.length) + " items" +
        (filters ? " · " + filters + (filters === 1 ? " active filter" : " active filters") : "");
    }

    if (hint) {
      const ready = state.items.filter(function (item) { return item.complete; }).length;
      hint.textContent = state.items.length === 0
        ? "empty archive · ready for the first import"
        : fmtNum(ready) + " ready · " + fmtNum(state.items.length - ready) + " planned";
    }

    if (grid) {
      grid.innerHTML = list.map(cardHTML).join("");
      grid.hidden = list.length === 0;
      grid.setAttribute("aria-busy", "false");
    }
    if (empty) {
      empty.hidden = list.length !== 0;
      if (empty.hidden) {
        empty.dataset.mode = "";
      } else if (state.items.length === 0) {
        empty.dataset.mode = "welcome";
        empty.innerHTML =
          '<div class="empty-icon" aria-hidden="true">' +
          '<svg viewBox="0 0 32 32"><path d="M8 25V15a8 8 0 0 1 16 0v10h-4V15a4 4 0 0 0-8 0v10z" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M4 25h24" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>' +
          "</div>" +
          "<h3>Arca is empty, and that's fine</h3>" +
          "<p>No model, dataset or repository is in the catalog yet. Import what you already have on disk or plan what to download from Hugging Face or a git repository.</p>" +
          '<div class="empty-actions">' +
          '<button class="btn btn-primary" type="button" data-admin-entry="import">Import from your disks</button>' +
          '<button class="btn btn-ghost" type="button" data-admin-entry="operations">Plan models and datasets</button>' +
          "</div>";
      } else {
        empty.dataset.mode = "filtered";
        empty.innerHTML =
          '<div class="empty-icon" aria-hidden="true">' +
          '<svg viewBox="0 0 32 32"><path d="M8 25V15a8 8 0 0 1 16 0v10h-4V15a4 4 0 0 0-8 0v10z" fill="none" stroke="currentColor" stroke-width="1.5"/><path d="M4 25h24" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>' +
          "</div>" +
          "<h3>No results</h3>" +
          "<p>Try removing a filter or searching for a different term.</p>" +
          '<button class="btn btn-primary" type="button" id="emptyReset">Clear filters</button>';
      }
    }
  }

  function paintSkeleton() {
    const grid = $("#itemsGrid");
    if (!grid) return;
    grid.hidden = false;
    grid.setAttribute("aria-busy", "true");
    grid.innerHTML = new Array(6)
      .fill(0)
      .map(function () {
        return (
          '<div class="skeleton-card" aria-hidden="true">' +
          '<div class="sk w40"></div>' +
          '<div class="sk h18 mt20 w80"></div>' +
          '<div class="sk w60"></div>' +
          '<div class="sk mt20 w80"></div>' +
          '<div class="sk w60"></div>' +
          '<div class="sk mt20 w40"></div>' +
          "</div>"
        );
      })
      .join("");
    const empty = $("#emptyState");
    if (empty) empty.hidden = true;
  }

  function renderCatalogError(error) {
    const grid = $("#itemsGrid");
    if (!grid) return;
    grid.hidden = false;
    grid.setAttribute("aria-busy", "false");
    grid.innerHTML =
      '<div class="empty-state span-all">' +
      '<div class="empty-icon" aria-hidden="true">!</div>' +
      "<h3>Catalog unavailable</h3>" +
      "<p>Arca did not respond correctly" + (error && error.status ? " (HTTP " + esc(error.status) + ")" : "") +
      ". The server may still be starting.</p>" +
      '<button class="btn btn-primary" type="button" data-retry>Retry</button>' +
      "</div>";
    const empty = $("#emptyState");
    if (empty) empty.hidden = true;
    const count = $("#resultCount");
    if (count) count.textContent = "Catalog unavailable";
  }

  async function retryCatalog() {
    paintSkeleton();
    try {
      await loadCatalog();
      renderCatalog();
    } catch (err) {
      if (err && err.status === 401) handleUnauthorized();
      else renderCatalogError(err);
    }
  }

  /* ------------------------------------------------------------------------
     Volumes
     ------------------------------------------------------------------------ */

  function volumesAreDetailed() {
    return Array.isArray(state.volumeDetails) && state.volumeDetails.length > 0;
  }

  function volumeList() {
    if (volumesAreDetailed()) return state.volumeDetails;
    return Array.isArray(state.volumes) ? state.volumes : [];
  }

  function renderVolumes() {
    const summary = $("#volumesSummary");
    const grid = $("#volumesGrid");
    if (!grid) return;

    const detailed = volumesAreDetailed();
    const volumes = volumeList();
    const stamp = $("#volumesUpdated");
    if (stamp) {
      stamp.textContent = state.volumeDetailsAt
        ? t("updated " + new Date(state.volumeDetailsAt).toLocaleTimeString(uiLocale()))
        : state.volumeDetailsBusy
          ? t("loading capacity…")
          : "—";
    }
    if (summary) {
      const notice = state.volumeDetailsError
        ? '<div class="callout volumes-notice"><strong>Capacity unavailable</strong><p>' +
          esc(t(state.volumeDetailsError)) + "</p></div>"
        : "";
      summary.innerHTML = notice + (detailed ? storageOverviewHTML(volumes) : "");
    }

    if (!volumes.length) {
      grid.innerHTML = state.volumeDetailsBusy
        ? '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div></div>'
        : '<div class="empty-state span-all"><h3>' + esc(t("No volumes configured")) + "</h3>" +
          "<p>" + esc(t("Add a volume in")) + " <code>arca.toml</code> " + esc(t("and re-read the index.")) + "</p></div>";
      return;
    }

    grid.innerHTML = volumes.map(publicVolumeCardHTML).join("");
  }

  function publicVolumeCardHTML(volume, index) {
    const capacity = volumeCapacity(volume);
    const analytics = volume.archive_bytes != null && Array.isArray(volume.kinds);
    const total = Number(volume.items) || 0;
    const complete = Number(volume.complete) || 0;
    const pct = total > 0 ? Math.min(100, Math.round((complete / total) * 100)) : 0;
    const space = capacity.hasSpace
      ? fmtBytes(capacity.free) + " " + t("free of") + " " + fmtBytes(capacity.total)
      : t(volume.available === false ? "disk not mounted" : "space unavailable");
    return '<article class="volume-card public-volume-card">' +
      '<div class="volume-head"><span class="volume-icon" aria-hidden="true">' +
      '<svg viewBox="0 0 24 24"><rect x="3.5" y="5" width="17" height="14" rx="2.5" fill="none" stroke="currentColor" stroke-width="1.5"/>' +
      '<path d="M3.5 13h17" fill="none" stroke="currentColor" stroke-width="1.5"/>' +
      '<circle cx="17.2" cy="16" r="1" fill="currentColor"/></svg></span>' +
      '<div class="volume-head-copy"><h3>' + esc(volume.id) +
      (index === 0 ? ' <span class="admin-badge">primary</span>' : "") + "</h3>" +
      '<code title="' + esc(volume.root) + '">' + esc(volume.root) + "</code>" +
      '<div class="volume-stats">' + volumeBadges(volume) +
      (volume.archive_name && volume.archive_name !== volume.id
        ? '<span class="admin-muted">' + esc(volume.archive_name) + "</span>"
        : "") +
      "</div></div></div>" +
      '<div class="volume-metrics">' +
      "<span><strong>" + fmtNum(complete) + "</strong> " + esc(t("ready")) + "</span>" +
      "<span><strong>" + fmtNum(total) + "</strong> " + esc(t("items")) + "</span>" +
      (analytics
        ? "<span><strong>" + esc(fmtBytes(volume.archive_bytes || 0)) + "</strong> " + esc(t("archive")) + "</span>"
        : "") +
      "<span>" + esc(space) + "</span>" +
      "</div>" +
      (analytics
        ? '<div class="volume-capacity">' + capacityBarHTML(volume) + capacityLegendHTML(volume) + "</div>"
        : '<div class="bar" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="' + pct +
          '" aria-label="Volume completion ' + esc(volume.id) + '"><i data-progress="' + pct + '"></i></div>') +
      (analytics && Number(volume.planned_bytes) > 0
        ? '<p class="panel-caption volume-planned">' + esc(t("Planned")) + ": " + esc(fmtBytes(volume.planned_bytes)) + "</p>"
        : "") +
      (volume.error ? '<p class="form-error">' + esc(volume.error) + "</p>" : "") +
      '<div class="volume-public-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-catalog="' + esc(volume.id) + '">' +
      esc(t("Browse items")) + "</button></div></article>";
  }

  async function refreshVolumeDetails(force) {
    if (state.volumeDetailsBusy) return;
    if (!health || health.admin_enabled === false) return;
    const fresh = state.volumeDetailsAt && Date.now() - state.volumeDetailsAt < 30000;
    if (!force && fresh) return;
    state.volumeDetailsBusy = true;
    renderVolumes();
    try {
      const data = await adminApi("/api/admin/volumes");
      state.volumeDetails = Array.isArray(data.volumes) ? data.volumes : [];
      state.volumeDetailsAt = Date.now();
      state.volumeDetailsError = "";
    } catch (err) {
      state.volumeDetailsAt = Date.now();
      state.volumeDetailsError = err && err.status === 401
        ? "Sign in to Admin to see capacity and composition."
        : "Capacity and composition are temporarily unavailable.";
    } finally {
      state.volumeDetailsBusy = false;
      renderVolumes();
      renderCockpit();
    }
  }

  /* ------------------------------------------------------------------------
     Detail
     ------------------------------------------------------------------------ */

  async function openDetail(id) {
    if (currentDetailId === id && dialog.open) return;
    currentDetailId = id;
    const seq = ++detailSeq;

    if (!dialog.open) dialog.showModal();
    detailBody.innerHTML =
      '<div class="detail-loading" aria-hidden="true">' +
      '<div class="sk w40"></div><div class="sk h18 w80"></div><div class="sk w60"></div>' +
      '<div class="sk mt20 w80"></div><div class="sk w60"></div><div class="sk w40"></div>' +
      "</div>";
    detailBody.scrollTop = 0;

    try {
      const item = await api("/api/items/" + encodeURIComponent(id) + "?lang=" + encodeURIComponent(lang));
      if (seq !== detailSeq) return;
      renderDetail(item);
    } catch (err) {
      if (seq !== detailSeq) return;
      if (err && err.status === 401) {
        dialog.close();
        handleUnauthorized();
        return;
      }
      detailBody.innerHTML =
        '<div class="detail-error">' +
        '<div class="empty-icon" aria-hidden="true">!</div>' +
        "<h2>Item unavailable</h2>" +
        "<p>Arca cannot read <code>" + esc(id) + "</code>. Try again shortly.</p>" +
        "</div>";
    }
  }

  function renderDetail(item) {
    const ready = !!item.complete;
    const files = Array.isArray(item.files) ? item.files : [];
    const fileCount = files.length || Number(item.file_count) || 0;
    const revision = String(item.revision || "");
    const revShort = revision ? revision.slice(0, 12) : "";
    const repoUrl = repositoryUrl(item);
    const sourceUrl = externalHref(item.source_url) || externalHref(repoUrl);
    const revisionUrl = externalHref(item.source_revision_url);
    const volumeInfo = volumeList().find(function (volume) { return volume.id === item.volume; });
    const lockPath = volumeInfo && volumeInfo.root
      ? displayPath(volumeInfo.root, "00_meta/locks/" + item.id + ".json")
      : "";
    const itemApiHref = "/api/items/" + encodeURIComponent(item.id);
    const itemFilesHref = "/files/" + encodeURIComponent(item.id) + "/";
    const tier = item.tier || "";
    const kind = item.kind || "";
    const format = item.format || "";
    const category = categoryLabel(item.category);
    const redist = redistInfo(item.redistributable);
    const warnings = [];

    if (!ready) {
      warnings.push("This item is planned: the lock has not been written yet, so Arca does not serve it.");
    }
    if (isTrue(item.gated)) {
      warnings.push("Gated: requires a Hugging Face token and acceptance of the terms. Without credentials the download is skipped.");
    }
    if (redist.key === "conditional") {
      warnings.push("Conditional license: check the terms before commercial use or a public mirror.");
    }
    if (redist.key === "check") {
      warnings.push("License to verify: do not redistribute without an explicit check.");
    }
    if (redist.key === "bad") {
      warnings.push("Non-redistributable license: the files stay in the private store.");
    }

    const badges =
      '<span class="state ' + (ready ? "ready" : "planned") + '"><i aria-hidden="true"></i>' +
      (ready ? "Completed" : "planned") + "</span>" +
      (tier ? '<span class="badge tier-' + esc(tier) + '">' + esc(tier) + "</span>" : "") +
      '<span class="badge kind">' + esc(KIND_LABEL[kind] || kind || "item") + "</span>" +
      (/^ollama:\/\//i.test(item.repo || "") ? '<span class="badge">Ollama</span>' : "") +
      (format ? '<span class="badge fmt">' + esc(format) + "</span>" : "") +
      (item.release && item.release.quantization ? '<span class="badge">' + esc(item.release.quantization) + "</span>" : "") +
      (item.release && item.release.parameters ? '<span class="badge">' + esc(item.release.parameters) + "</span>" : "") +
      trustBadgeHTML(item.trust) +
      '<span id="detailSharingBadge">' + sharingBadgeHTML(item.id) + "</span>";

    const sub = [];
    if (repoUrl) {
      sub.push('<a href="' + esc(repoUrl) + '" target="_blank" rel="noreferrer noopener">' + esc(item.repo) + "</a>");
    } else if (item.repo) {
      sub.push("<span>" + esc(item.repo) + "</span>");
    }
    sub.push("<span>" + esc(KIND_LABEL[kind] || kind || "item") + "</span>");
    if (item.volume) sub.push("<span>" + esc(item.volume) + "</span>");
    if (revShort) sub.push("<span>rev " + esc(revShort) + "</span>");

    const meta =
      metaRow("Type", esc(KIND_LABEL[kind] || kind || "—")) +
      metaRow("Tier", esc(tier || "—")) +
      metaRow("Category", esc(category)) +
      metaRow("Format", item.format ? "<code>" + esc(item.format) + "</code>" : "—") +
      metaRow("Volume", item.volume ? "<code>" + esc(item.volume) + "</code>" : "—") +
      metaRow("Path", item.target ? "<code>" + esc(item.target) + "</code>" : "—") +
      metaRow("Revision", item.revision_requested ? "<code>" + esc(item.revision_requested) + "</code>" : "—") +
      metaRow("Size", fmtBytes(item.size_bytes)) +
      metaRow("Files", fmtNum(fileCount));

    const sourceCell = sourceUrl
      ? '<a class="link-inline" href="' + esc(sourceUrl) + '" target="_blank" rel="noreferrer noopener" title="' +
        esc(sourceUrl) + '">' + esc(item.repo || sourceUrl) + "</a>"
      : item.repo ? "<code>" + esc(item.repo) + "</code>" : "—";
    const revisionCell = revisionUrl
      ? '<a class="link-inline" href="' + esc(revisionUrl) + '" target="_blank" rel="noreferrer noopener" title="' +
        esc(revisionUrl) + '">' + esc(revShort) + "…</a>"
      : revision ? '<code title="' + esc(revision) + '">' + esc(revShort) + "…</code>" : "—";
    const provenance =
      metaRow("Source", sourceCell) +
      metaRow("Revision", revisionCell) +
      metaRow("Commit", revision ? '<code title="' + esc(revision) + '">' + esc(revision) + "</code>" : "—") +
      (item.release && item.release.release
        ? metaRow("Release", '<code title="' + esc(item.release.release) + '">' + esc(item.release.release) + "</code>")
        : "") +
      metaRow("Downloaded", esc(item.downloaded_at ? fmtDate(item.downloaded_at) : "—")) +
      metaRow("Lock", lockPath ? '<code title="' + esc(lockPath) + '">' + esc(lockPath) + "</code>" : "—") +
      metaRow("API", '<a class="link-inline" href="' + esc(itemApiHref) + '" target="_blank" rel="noreferrer noopener">' +
        esc(itemApiHref) + "</a>") +
      metaRow("Files", ready
        ? '<a class="link-inline" href="' + esc(itemFilesHref) + '" target="_blank" rel="noreferrer noopener">' +
          esc(itemFilesHref) + "</a>"
        : "—");

    const licenseFiles = Array.isArray(item.license_files) ? item.license_files : [];
    const licenseSource = item.license_source === "repository"
      ? "source metadata"
      : item.license_source === "manifest" ? "manifest" : "";
    const licenseNotes = [];
    if (licenseSource) licenseNotes.push("License from " + licenseSource + ".");
    if (licenseFiles.length) {
      const shown = licenseFiles.slice(0, 4).join(", ");
      licenseNotes.push("Archived: " + shown + (licenseFiles.length > 4 ? " +" + (licenseFiles.length - 4) + " more" : "") + ".");
    } else if (ready) {
      licenseNotes.push("No README or licence file is listed in the lock.");
    }
    const license =
      '<div class="license-line"><span class="license-badge ' + redist.cls + '">' + esc(redist.label) + "</span>" +
      '<span class="license-name" data-no-i18n>' + esc(item.license || "license n/a") + "</span></div>" +
      (licenseNotes.length ? '<p class="panel-caption" data-no-i18n>' + esc(licenseNotes.join(" ")) + "</p>" : "") +
      warnings.map(function (text) { return '<p class="warning" data-no-i18n>' + esc(text) + "</p>"; }).join("") +
      (item.notes ? '<p class="panel-caption" data-no-i18n>' + esc(item.notes) + "</p>" : "");

    const detailTitle = item.id;
    const detailHTML =
      '<div class="detail-top">' +
      '<div class="detail-badges">' + badges + "</div>" +
      '<h2 id="detailTitle" data-no-i18n>' + esc(detailTitle) + "</h2>" +
      '<div class="detail-sub">' + sub.join('<span class="dot">·</span>') + "</div>" +
      (item.role ? '<p class="detail-role" data-no-i18n>' + esc(item.role) + "</p>" : "") +
      "</div>" +
      '<div class="detail-grid">' +
      '<div class="detail-main">' +
      '<section class="panel detail-panel">' +
      '<div class="panel-head"><h3>Files <span class="count">' + (ready ? fmtNum(files.length) : "—") + "</span></h3>" +
      '<span class="panel-head-actions">' +
      (ready && files.length ? '<span class="panel-note">SHA256 from lock</span>' : "") +
      (ready && kind === "git"
        ? '<a class="btn btn-ghost btn-sm" href="' + esc(zipHref(item)) + '">Download ZIP</a>'
        : "") +
      "</span></div>" +
      (ready && files.length ? filesHTML(item, files) :
        '<div class="empty-files"><strong>' + (ready ? "Lock without a file list" : "Not complete yet") + "</strong>" +
        "<p>" + (ready ? "The lock contains no downloadable files." : "Arca will serve it once the downloader has written the lock.") + "</p></div>") +
      "</section>" +
      '<section class="panel detail-panel">' +
      '<div class="panel-head"><h3>Command</h3>' +
      (ready && (kind === "model" || kind === "dataset")
        ? '<button class="copy-btn" type="button" data-copy-target="#detailCmd">Copy</button>'
        : "") +
      "</div>" +
      commandHTML(item) +
      "</section>" +
      releasePanelHTML(item) +
      '<div id="detailDocsSlot"></div>' +
      "</div>" +
      '<aside class="detail-side">' +
      '<section class="panel detail-panel"><h3>Identity</h3><dl class="meta-list">' + meta + "</dl></section>" +
      '<section class="panel detail-panel"><h3>Provenance</h3><dl class="meta-list">' + provenance + "</dl></section>" +
      '<section class="panel detail-panel"><h3>' + esc(t("Trust status")) + "</h3>" + trustDetailHTML(item.trust) + "</section>" +
      '<section class="panel detail-panel"><h3>License</h3>' + license + "</section>" +
      "</aside>" +
      "</div>";

    detailBody.innerHTML = detailHTML;
    detailBody.scrollTop = 0;

    if (ready && files.length) {
      bindFileFilter(files.length);
    }
    if (ready) {
      loadDetailDoc(item.id);
    }
  }

  function docLangBadgesHTML(doc) {
    const shown = String(doc.lang || "en").toUpperCase();
    const available = Array.isArray(doc.available_langs) ? doc.available_langs : [];
    return '<span class="admin-badge ok">' + esc(shown) + "</span>" +
      (doc.lang_fallback
        ? ' <span class="admin-badge warn">' + esc(t("fallback")) + "</span>"
        : "") +
      (available.length
        ? ' <span class="admin-muted" data-no-i18n>' + esc(available.map(function (code) {
            return String(code).toUpperCase();
          }).join(" · ")) + "</span>"
        : "");
  }

  function docListHTML(title, values) {
    const list = Array.isArray(values)
      ? values.map(function (value) { return String(value || "").trim(); }).filter(function (value) { return !!value; })
      : [];
    if (!list.length) return "";
    return '<div class="doc-section"><h4>' + esc(t(title)) + "</h4><ul>" +
      list.map(function (value) { return "<li data-no-i18n>" + esc(value) + "</li>"; }).join("") +
      "</ul></div>";
  }

  function docsPanelHTML(doc, options) {
    const full = !!(options && options.full);
    const meta = [];
    if (doc.category) meta.push([t("Category"), doc.category]);
    if (doc.role) meta.push([t("Role"), doc.role]);
    if (doc.family) meta.push([t("Family"), doc.family]);
    if (doc.hardware) meta.push([t("Hardware"), doc.hardware]);
    if (full && doc.approved_at) meta.push([t("Approved"), fmtDate(doc.approved_at)]);
    const metaHTML = meta.length
      ? '<dl class="meta-list doc-meta">' + meta.map(function (pair) {
          return "<div><dt>" + esc(pair[0]) + "</dt><dd data-no-i18n>" + esc(pair[1]) + "</dd></div>";
        }).join("") + "</dl>"
      : "";
    const tags = Array.isArray(doc.tags) ? doc.tags : [];
    const warnings = Array.isArray(doc.warnings) ? doc.warnings : [];
    return '<section class="panel detail-panel detail-docs">' +
      '<div class="panel-head"><h3>' + esc(t("Documentation")) + "</h3>" +
      '<span class="panel-note">' + docLangBadgesHTML(doc) + "</span></div>" +
      (doc.summary ? '<p class="detail-doc-summary" data-no-i18n>' + esc(doc.summary) + "</p>" : "") +
      metaHTML +
      (doc.description ? '<div class="doc-section"><h4>' + esc(t("Description")) + "</h4>" +
        '<p data-no-i18n>' + esc(doc.description) + "</p></div>" : "") +
      docListHTML("Highlights", doc.highlights) +
      docListHTML("Use cases", doc.use_cases) +
      (warnings.length
        ? '<div class="doc-section"><h4>' + esc(t("Warnings")) + "</h4>" +
          warnings.map(function (value) {
            return '<p class="warning" data-no-i18n>' + esc(value) + "</p>";
          }).join("") + "</div>"
        : "") +
      (tags.length ? '<div class="tag-cloud">' + tags.map(function (tag) {
        return '<span class="tag">' + esc(tag) + "</span>";
      }).join("") + "</div>" : "") +
      (full
        ? '<details class="doc-details"><summary>' + esc(t("Read the full card")) +
          "</summary><pre class=\"markdown-view\">" + esc(doc.markdown || "") + "</pre></details>"
        : "") +
      "</section>";
  }

  async function loadDetailDoc(id) {
    if (currentDetailId !== id) return;
    const slot = $("#detailDocsSlot");
    const item = state.items.find(function (entry) { return entry.id === id; });
    const docs = itemDocs(item);
    if (slot) {
      if (docs) slot.innerHTML = docsPanelHTML(docs, { full: false });
      else if (item && item.docs) slot.innerHTML = "";
    }
    try {
      const doc = await api("/api/docs/" + encodeURIComponent(id) + "?lang=" + encodeURIComponent(lang));
      if (currentDetailId !== id) return;
      const current = $("#detailDocsSlot");
      if (!current) return;
      current.innerHTML = docsPanelHTML(doc, { full: true });
    } catch (err) {
      /* no documentation published: keep the compact card from the catalog */
    }
  }

  function releaseShort(value) {
    const text = String(value || "");
    return text.length > 22 ? text.slice(0, 20) + "…" : text;
  }

  function releaseStatus(release) {
    return release && release.available ? "available" : "metadata only";
  }

  function releasePanelHTML(item) {
    const current = item.release || null;
    const releases = Array.isArray(item.releases) ? item.releases.slice() : [];
    if (current && !releases.some(function (entry) { return entry.release === current.release; })) {
      releases.unshift(current);
    }
    const aliases = item.aliases && typeof item.aliases === "object"
      ? Object.keys(item.aliases).sort().map(function (name) {
          return { name: name, release: String(item.aliases[name] || "") };
        })
      : [];
    if (!current && !releases.length) {
      return '<section class="panel detail-panel detail-releases">' +
        '<div class="panel-head"><h3>Releases</h3></div>' +
        '<p class="panel-caption">No release descriptor yet. A completed download writes one; the backfill under Settings &gt; Advanced can create it for existing items.</p>' +
        "</section>";
    }
    const head = current || releases[0] || {};
    const sourceUrl = externalHref(head.source_url);
    const sourceCell = sourceUrl
      ? '<a class="link-inline" href="' + esc(sourceUrl) + '" target="_blank" rel="noreferrer noopener">' +
        esc(head.source_type || "source") + "</a>"
      : esc(head.source_type || "—");
    const details =
      metaRow("Release", '<code title="' + esc(head.release || "") + '">' + esc(head.release || "—") + "</code>") +
      metaRow("Source", sourceCell) +
      metaRow("Revision", head.revision ? '<code title="' + esc(head.revision) + '">' + esc(releaseShort(head.revision)) + "</code>" : "—") +
      metaRow("Date", esc(head.created_at ? fmtDate(head.created_at) : "—")) +
      metaRow("Size", fmtBytes(head.total_bytes || 0)) +
      metaRow("Files", fmtNum(head.file_count || 0)) +
      metaRow("Availability", '<span class="release-state ' + (head.available ? "ok" : "meta") + '">' +
        esc(releaseStatus(head)) + "</span>") +
      metaRow("Mode", esc(head.synthetic ? "derived from lock" : (head.materialization || "target"))) +
      (head.target ? metaRow("Path", '<code title="' + esc(head.target) + '">' + esc(head.target) + "</code>") : "");
    const aliasHTML = aliases.length
      ? '<div class="release-aliases"><h4>Aliases</h4><div class="tag-cloud">' +
        aliases.map(function (alias) {
          return '<span class="tag" title="' + esc(alias.release) + '">' + esc(alias.name) +
            " → <code>" + esc(releaseShort(alias.release)) + "</code></span>";
        }).join("") + "</div></div>"
      : "";
    const history = releases.length > 1
      ? '<details class="doc-details release-history"><summary>' + esc(String(releases.length)) + " releases</summary>" +
        '<div class="release-list">' + releases.map(function (release) {
          return '<div class="release-row' + (release.current ? " current" : "") + '">' +
            '<div class="release-row-id"><code title="' + esc(release.release || "") + '">' +
            esc(releaseShort(release.release)) + "</code>" +
            (release.current ? '<span class="badge">current</span>' : "") +
            (release.synthetic ? '<span class="badge">derived</span>' : "") +
            (release.pinned ? '<span class="badge">pinned</span>' : "") + "</div>" +
            '<div class="release-row-meta">' + esc(release.created_at ? fmtDate(release.created_at) : "—") +
            " · " + esc(fmtBytes(release.total_bytes || 0)) +
            " · " + esc(releaseStatus(release)) +
            " · " + esc(release.materialization || "target") +
            (admin.ready && release.available && !release.synthetic
              ? ' <button class="btn btn-ghost btn-xs" type="button" data-release-pin="' +
                (release.pinned ? "false" : "true") + '" data-release-artifact="' + esc(item.id) +
                '" data-release-id="' + esc(release.release || "") + '" data-release-volume="' + esc(release.volume || item.volume) +
                '" data-item-id="' + esc(item.id) + '">' + (release.pinned ? "Unpin" : "Pin") + "</button>"
              : "") +
            "</div></div>";
        }).join("") + "</div></details>"
      : "";
    const warning = item.release_warning
      ? '<p class="warning" data-no-i18n>' + esc(item.release_warning) + "</p>"
      : "";
    const syntheticNote = head.synthetic
      ? '<p class="panel-caption" data-no-i18n>Derived from the lock in memory. The next download or the admin backfill persists a descriptor.</p>'
      : "";
    return '<section class="panel detail-panel detail-releases">' +
      '<div class="panel-head"><h3>Releases <span class="count">' + fmtNum(releases.length) + "</span></h3>" +
      '<span class="panel-note">immutable versions</span></div>' +
      '<dl class="meta-list release-current">' + details + "</dl>" +
      aliasHTML + syntheticNote + warning + history +
      "</section>";
  }

  function filesHTML(item, files) {
    const rows = files
      .map(function (file) {
        const path = String(file.path || "");
        const sha = String(file.sha256 || "");
        const shortSha = sha ? sha.slice(0, 12) + "…" : "sha n/a";
        const isPdf = /\.pdf$/i.test(path);
        return (
          '<div class="file-row" role="listitem" data-path="' + esc(path.toLocaleLowerCase("en")) + '">' +
          '<a class="file-path" href="' + esc(fileHref(item, path)) + '" title="' +
          esc(isPdf ? "Open PDF in a new tab" : "Download " + path) + '"' +
          (isPdf ? ' target="_blank" rel="noopener"' : "") + ">" +
          (isPdf ? '<span class="file-pdf">PDF</span> ' : "") +
          esc(path) + "</a>" +
          '<span class="file-size">' + fmtBytes(file.size) + "</span>" +
          (sha
            ? '<button class="sha-btn" type="button" data-copy-text="' + esc(sha) +
              '" title="Copy full SHA256">' + esc(shortSha) + "</button>"
            : '<span class="sha-btn" title="SHA256 unavailable">' + esc(shortSha) + "</span>") +
          "</div>"
        );
      })
      .join("");

    return (
      '<div class="file-tools">' +
      '<input id="fileFilter" class="file-filter" type="search" placeholder="Filter files…" autocomplete="off" spellcheck="false">' +
      '<span class="file-count" id="fileCount">' + fmtNum(files.length) + " / " + fmtNum(files.length) + "</span>" +
      "</div>" +
      '<div class="file-list" id="fileList" role="list">' + rows + "</div>"
    );
  }

  function bindFileFilter(total) {
    const input = $("#fileFilter");
    const count = $("#fileCount");
    const rows = $$("#fileList .file-row");
    if (!input) return;

    input.addEventListener("input", function () {
      const q = input.value.trim().toLocaleLowerCase("en");
      let shown = 0;
      rows.forEach(function (row) {
        const match = !q || row.dataset.path.indexOf(q) !== -1;
        row.classList.toggle("is-hidden", !match);
        if (match) shown++;
      });
      if (count) count.textContent = fmtNum(shown) + " / " + fmtNum(total);
    });
  }

  function commandHTML(item) {
    if (!item.complete) {
      return '<div class="empty-files"><strong>Command unavailable</strong><p>Appears when the item is complete and verified.</p></div>';
    }
    if (item.kind !== "model" && item.kind !== "dataset") {
      return (
        '<div class="empty-files"><strong>Software repository</strong>' +
        "<p>Arca serves the files via <code>/files/" + esc(item.id) + "/…</code>; it does not expose a Git endpoint.</p></div>"
      );
    }

    const lines = ['$env:HF_ENDPOINT = "' + window.location.origin + '"'];
    if (health && health.auth_required) {
      lines.push('$env:HF_TOKEN = "' + (token || "your-token") + '"');
    }
    const rev = String(item.revision || "").slice(0, 7);
    let command = "hf download " + item.repo;
    if (item.kind === "dataset") command += " --repo-type dataset";
    if (rev) command += " --revision " + rev;
    command += ' --local-dir "D:\\models\\' + item.id + '"';
    lines.push(command);

    return (
      '<pre id="detailCmd" class="cmd"><code>' + esc(lines.join("\n")) + "</code></pre>" +
      '<p class="panel-caption">' +
      (health && health.auth_required ? "HF_TOKEN is the same token as Arca. " : "") +
      "The revision is the commit from the lock: the runner always gets the same bytes." +
      "</p>"
    );
  }

  function metaRow(label, valueHTML) {
    return "<div><dt>" + esc(label) + "</dt><dd>" + valueHTML + "</dd></div>";
  }

  function repositoryUrl(item) {
    const repo = String(item.repo || "");
    if (!repo) return "";
    if (item.kind === "git") {
      return /^https?:\/\//i.test(repo) ? repo : "";
    }
    if (item.kind === "dataset") return "https://huggingface.co/datasets/" + repo;
    if (item.kind === "model") return "https://huggingface.co/" + repo;
    return "";
  }

  // Only http(s) links are rendered as anchors; provenance files are editable
  // on disk and must not be able to inject another scheme into the page.
  function externalHref(value) {
    const text = String(value || "").trim();
    return /^https?:\/\//i.test(text) ? text : "";
  }

  function displayPath(root, rest) {
    const base = String(root || "").replace(/[\\/]+$/, "");
    if (!base) return "";
    const sep = base.indexOf("\\") >= 0 ? "\\" : "/";
    return base + sep + String(rest || "").replace(/[\\/]+/g, sep);
  }

  function fileHref(item, path) {
    const encoded = String(path)
      .split("/")
      .map(function (part) { return encodeURIComponent(part); })
      .join("/");
    let href = "/files/" + encodeURIComponent(item.id) + "/" + encoded;
    if (token) href += "?token=" + encodeURIComponent(token);
    return href;
  }

  function zipHref(item) {
    let href = "/zip/" + encodeURIComponent(item.id);
    if (token) href += "?token=" + encodeURIComponent(token);
    return href;
  }

  function redistInfo(value) {
    if (value === true || value === "true") return { key: "ok", cls: "lic-ok", label: "redistributable" };
    if (value === false || value === "false") return { key: "bad", cls: "lic-bad", label: "not redistributable" };
    if (value === "conditional") return { key: "conditional", cls: "lic-warn", label: "conditional" };
    return { key: "check", cls: "lic-check", label: "to verify" };
  }

  function isTrue(value) {
    if (value === true) return true;
    if (typeof value !== "string") return false;
    const text = value.trim().toLowerCase();
    return text !== "" && text !== "false" && text !== "0" && text !== "no";
  }

  /* ------------------------------------------------------------------------
     Routing and views
     ------------------------------------------------------------------------ */

  function route() {
    const raw = window.location.hash.replace(/^#/, "");

    if (raw.indexOf("item/") === 0) {
      setView("catalog", { scroll: false });
      if (!catalogLoaded) return;
      let id = "";
      try {
        id = decodeURIComponent(raw.slice(5));
      } catch (err) {
        id = "";
      }
      if (id) openDetail(id);
      return;
    }

    if (dialog.open) dialog.close();

    if (raw === "catalog-grid") {
      setView("catalog", { scroll: false });
      const target = $("#catalog-grid");
      if (target) {
        target.scrollIntoView({
          behavior: reduceMotion.matches ? "auto" : "smooth",
          block: "start",
        });
      }
      return;
    }

    if (raw === "downloads" || raw.indexOf("downloads/") === 0) {
      const mode = raw === "downloads" ? "web" : raw.slice("downloads/".length);
      if (mode === "disk" || mode === "queue" || mode === "web") admin.downloadsMode = mode;
      setView("downloads", { scroll: false });
      return;
    }

    if (raw.indexOf("admin/") === 0) {
      const tab = raw.slice("admin/".length);
      // Old acquisition links keep working, but they now open the dedicated
      // workspace instead of reviving the removed admin tabs.
      if (tab === "download" || tab === "jobs" || tab === "import") {
        admin.downloadsMode = tab === "import" ? "disk" : tab === "jobs" ? "queue" : "web";
        window.history.replaceState(null, "", "#downloads/" + admin.downloadsMode);
        setView("downloads", { scroll: false });
        return;
      }
      admin.tab = adminTabAlias(tab);
      if (admin.tab === "plan") {
        if (tab === "manifest") admin.planPage = "manifest";
        else if (tab === "plan" || tab === "operations") admin.planPage = "overview";
      }
      if (tab === "engines") admin.settingsPage = "providers";
      if (tab === "operations" || tab === "engines" || tab === "proposals" || tab === "sources") {
        window.history.replaceState(null, "", "#admin/" + admin.tab);
      }
      setView("admin", { scroll: false });
      if (admin.ready) refreshAdminData(true);
      return;
    }

    setView(raw || "catalog");
  }

  function setView(name, options) {
    const opts = options || {};
    const allowed = ["catalog", "downloads", "volumes", "api", "admin"];
    const view = allowed.indexOf(name) !== -1 ? name : "catalog";
    const changed = state.view !== view;

    $$(".view").forEach(function (section) {
      section.hidden = section.id !== "view-" + view;
    });
    $$(".nav-btn").forEach(function (link) {
      const active = link.dataset.view === view;
      link.classList.toggle("is-active", active);
      if (active) link.setAttribute("aria-current", "page");
      else link.removeAttribute("aria-current");
    });

    state.view = view;
    if (view === "admin") loadAdmin();
    if (view === "downloads") loadDownloads();
    if (view === "volumes") {
      refreshVolumeDetails(false);
      renderVolumes();
    }
    if (view === "catalog") {
      loadSharingSummary();
      if (catalogLoaded) scheduleCatalogRefresh(0);
    }
    if (changed && opts.scroll !== false) {
      window.scrollTo({ top: 0, behavior: "auto" });
    }
  }

  function adminTabAlias(tab) {
    const aliases = {
      operations: "plan",
      manifest: "plan",
      plan: "plan",
      engines: "settings",
      proposals: "docs",
      sharing: "sharing",
      settings: "settings",
      sources: "volumes",
      volumes: "volumes",
      docs: "docs",
      overview: "overview",
    };
    return aliases[tab] || "overview";
  }

  function goToCatalogVolume(volumeId) {
    state.volume = volumeId || "";
    const select = $("#volumeSelect");
    if (select) select.value = state.volume;
    renderCatalog();
    if (window.location.hash !== "#catalog") window.location.hash = "catalog";
    else setView("catalog");
    const section = $("#catalog-grid") || $("#view-catalog");
    if (section) {
      window.setTimeout(function () {
        section.scrollIntoView({ behavior: reduceMotion.matches ? "auto" : "smooth", block: "start" });
      }, 40);
    }
  }

  /* ------------------------------------------------------------------------
     Events
     ------------------------------------------------------------------------ */

  function bindEvents() {
    takeUrlToken();

    const search = $("#searchInput");
    if (search) {
      const onSearch = function () {
        state.q = search.value;
        renderCatalog();
      };
      search.addEventListener("input", onSearch);
      search.addEventListener("search", onSearch);
    }

    const category = $("#categorySelect");
    if (category) {
      category.addEventListener("change", function () {
        state.category = category.value;
        renderCatalog();
      });
    }

    const volume = $("#volumeSelect");
    if (volume) {
      volume.addEventListener("change", function () {
        state.volume = volume.value;
        renderCatalog();
      });
    }

    const sort = $("#sortSelect");
    if (sort) {
      sort.addEventListener("change", function () {
        state.sort = sort.value;
        renderCatalog();
      });
    }

    bindChipGroup("#kindFilters", "kinds");
    bindChipGroup("#tierFilters", "tiers");

    $$(".seg[data-status-filter]").forEach(function (button) {
      button.addEventListener("click", function () {
        state.status = button.dataset.statusFilter || "";
        syncStatusSegments();
        renderCatalog();
      });
    });

    const reset = $("#resetFilters");
    if (reset) reset.addEventListener("click", resetFilters);
    document.addEventListener("click", onCatalogAction);

    gateForm.addEventListener("submit", onTokenSubmit);
    tokenClear.addEventListener("click", function () {
      token = "";
      saveToken("");
      tokenInput.value = "";
      tokenClear.hidden = true;
      gateClose.hidden = true;
      tokenError.hidden = true;
      paintAuth();
      showToast("Token removed from this tab");
      tokenInput.focus();
    });
    gateClose.addEventListener("click", hideGate);

    const tokenBtn = $("#tokenBtn");
    if (tokenBtn) tokenBtn.addEventListener("click", function () { showGate(""); });
    const apiTokenBtn = $("#apiTokenBtn");
    if (apiTokenBtn) apiTokenBtn.addEventListener("click", function () { showGate(""); });

    $("#detailClose").addEventListener("click", function () { dialog.close(); });

    dialog.addEventListener("click", function (event) {
      if (event.target === dialog) dialog.close();
    });

    dialog.addEventListener("close", function () {
      detailSeq++;
      currentDetailId = null;
      if (window.location.hash.indexOf("#item/") === 0) {
        history.replaceState(null, "", window.location.pathname + window.location.search + "#catalog");
        setView("catalog", { scroll: false });
      }
    });

    $("#browseClose").addEventListener("click", function () { browseDialog.close(); });
    $("#browseCancel").addEventListener("click", function () { browseDialog.close(); });
    $("#browsePick").addEventListener("click", pickBrowseFolder);
    $("#browseGo").addEventListener("click", function () {
      loadBrowsePath(browsePath.value.trim());
    });
    browsePath.addEventListener("keydown", function (event) {
      if (event.key === "Enter") {
        event.preventDefault();
        loadBrowsePath(browsePath.value.trim());
      }
    });
    browseRoot.addEventListener("change", function () {
      if (browseRoot.value) loadBrowsePath(browseRoot.value);
    });
    browseList.addEventListener("click", function (event) {
      const row = event.target.closest("[data-browse-path]");
      if (!row || row.dataset.browseDir !== "1") return;
      loadBrowsePath(row.dataset.browsePath);
    });
    browseDialog.addEventListener("click", function (event) {
      if (event.target === browseDialog) browseDialog.close();
    });

    window.addEventListener("hashchange", route);
    document.addEventListener("visibilitychange", function () {
      if (!document.hidden) {
        pollCockpit();
        scheduleCatalogRefresh(0);
      }
    });

    document.addEventListener("click", function (event) {
      const copy = event.target.closest("[data-copy-target], [data-copy-text]");
      if (copy) {
        event.preventDefault();
        let text = copy.getAttribute("data-copy-text") || "";
        const selector = copy.getAttribute("data-copy-target");
        if (selector) {
          const source = document.querySelector(selector);
          text = source ? source.textContent : "";
        }
        copyText(text).then(function (ok) {
          showToast(ok ? "Copied to clipboard" : "Copy unavailable");
        });
        return;
      }

      const retry = event.target.closest("[data-retry]");
      if (retry) {
        event.preventDefault();
        retryCatalog();
      }
    });

    window.addEventListener("storage", function () {
      token = readToken();
      adminToken = readAdminToken();
      paintAuth();
    });

    document.addEventListener("click", onAdminClick);
    if (volumeDetailDialog) {
      volumeDetailDialog.addEventListener("click", function (event) {
        if (event.target === volumeDetailDialog) closeVolumeDetail();
      });
      volumeDetailDialog.addEventListener("close", function () {
        admin.volumeDetailId = "";
      });
    }
    document.addEventListener("submit", onAdminSubmit);
    document.addEventListener("input", onAdminInput);
    document.addEventListener("change", onAdminChange);
  }

  function onCatalogAction(event) {
    const reset = event.target.closest("#emptyReset");
    if (reset) {
      event.preventDefault();
      resetFilters();
      return;
    }
    const entry = event.target.closest("[data-admin-entry]");
    if (!entry) return;
    event.preventDefault();
    openAdminEntry(entry.dataset.adminEntry);
  }

  function openDownloads(mode) {
    admin.downloadsMode = mode === "disk" || mode === "queue" ? mode : "web";
    const target = "#downloads/" + admin.downloadsMode;
    if (window.location.hash === target) setView("downloads");
    else window.location.hash = target;
  }

  function openPlanPage(page) {
    admin.planPage = page === "manifest" ? "manifest" : "overview";
    admin.tab = "plan";
    const target = "#admin/" + (admin.planPage === "manifest" ? "manifest" : "plan");
    if (window.location.hash === target) {
      setView("admin", { scroll: false });
      if (admin.ready) refreshAdminData(true);
    } else {
      window.location.hash = target;
    }
  }

  function openAdminEntry(name) {
    const entry = name === "sources" ? "volumes" : name;
    if (entry === "download" || entry === "jobs" || entry === "import") {
      openDownloads(entry === "import" ? "disk" : entry === "jobs" ? "queue" : "web");
      return;
    }
    if (entry === "operations" || entry === "plan" || entry === "manifest") {
      openPlanPage(entry === "manifest" ? "manifest" : "overview");
      return;
    }
    admin.tab = adminTabAlias(entry);
    if (admin.ready) switchAdminTab(admin.tab);
    const target = "#admin/" + admin.tab;
    if (window.location.hash === target) setView("admin", { scroll: false });
    else window.location.hash = target;
  }

  function onAdminClick(event) {
    const target = event.target;
    const cockpit = target.closest("[data-cockpit-goto]");
    if (cockpit) {
      event.preventDefault();
      const where = cockpit.dataset.cockpitGoto;
      if (where === "downloads") {
        openDownloads(cockpitJobState().current ? "queue" : "web");
      } else if (where === "volumes") {
        if (window.location.hash === "#volumes") setView("volumes");
        else window.location.hash = "volumes";
      } else if (window.location.hash === "#catalog") {
        setView("catalog");
      } else {
        window.location.hash = "catalog";
      }
      return;
    }
    if (target.closest("[data-volumes-refresh]")) {
      event.preventDefault();
      refreshVolumeDetails(true);
      return;
    }
    const tab = target.closest("[data-admin-tab]");
    if (tab) {
      event.preventDefault();
      switchAdminTab(tab.dataset.adminTab);
      return;
    }
    const downloadsMode = target.closest("[data-downloads-mode]");
    if (downloadsMode) {
      event.preventDefault();
      const mode = downloadsMode.dataset.downloadsMode || "web";
      admin.downloadsMode = mode === "disk" || mode === "queue" ? mode : "web";
      window.history.replaceState(null, "", "#downloads/" + admin.downloadsMode);
      renderDownloads();
      refreshAdminData(true);
      return;
    }
    const planPage = target.closest("[data-plan-page]");
    if (planPage) {
      event.preventDefault();
      const page = planPage.dataset.planPage === "manifest" ? "manifest" : "overview";
      if (admin.planPage === page) return;
      admin.planPage = page;
      window.history.replaceState(null, "", "#admin/" + (page === "manifest" ? "manifest" : "plan"));
      renderAdmin();
      refreshAdminData(true);
      return;
    }
    const goto = target.closest("[data-admin-goto]");
    if (goto) {
      event.preventDefault();
      const destination = goto.dataset.adminGoto;
      const volumeId = goto.dataset.volumeDownload || "";
      if (volumeDetailDialog && volumeDetailDialog.open) closeVolumeDetail();
      if (volumeId) {
        admin.download.volume = volumeId;
        admin.download.form.volume = volumeId;
        loadDownloadPlan(volumeId);
      }
      if (goto.dataset.settingsPage) admin.settingsPage = goto.dataset.settingsPage;
      if (destination === "download" || destination === "jobs" || destination === "import") {
        openDownloads(destination === "import" ? "disk" : destination === "jobs" ? "queue" : "web");
        return;
      }
      if (destination === "operations" || destination === "plan" || destination === "manifest") {
        openPlanPage(destination === "manifest" ? "manifest" : "overview");
        return;
      }
      if (state.view !== "admin") {
        window.location.hash = "#admin/" + adminTabAlias(destination);
        return;
      }
      switchAdminTab(destination);
      return;
    }
    const settingsPage = target.closest("[data-settings-page]");
    if (settingsPage) {
      event.preventDefault();
      const page = settingsPage.dataset.settingsPage || "access";
      if (admin.settingsPage === page) return;
      admin.settingsPage = page;
      admin.settingsError = "";
      admin.settingsNotice = "";
      admin.settingsHfTest = null;
      if (page === "advanced") loadSharingSettings().then(renderAdmin);
      renderAdmin();
      return;
    }
    if (target.closest("[data-settings-hf-test]")) {
      event.preventDefault();
      testHfSettings();
      return;
    }
    if (target.closest("[data-admin-refresh-settings]")) {
      event.preventDefault();
      loadSettings().then(function () {
        if (admin.settingsPage === "advanced") return loadSharingSettings();
        return null;
      }).catch(function () {}).then(renderAdmin);
      return;
    }
    if (target.closest("[data-settings-hf-clear]")) {
      event.preventDefault();
      const clear = $("#settingsHfClear");
      if (clear) clear.checked = true;
      const token = $("#settingsHfToken");
      if (token) token.value = "";
      return;
    }
    if (target.closest("[data-update-check]")) {
      event.preventDefault();
      loadUpdateStatus(true);
      return;
    }
    if (target.closest("[data-update-dismiss]")) {
      event.preventDefault();
      const latest = admin.update && admin.update.latest ? String(admin.update.latest) : "";
      try {
        if (latest) window.localStorage.setItem(UPDATE_SKIP_KEY, latest);
      } catch (err) {
        /* private mode: the banner simply stays visible */
      }
      renderAdminUpdate();
      return;
    }
    if (target.closest("[data-settings-share-link]")) {
      event.preventDefault();
      admin.settingsPage = "sharing";
      switchAdminTab("settings");
      return;
    }
    const jobFilter = target.closest("[data-job-filter]");
    if (jobFilter) {
      event.preventDefault();
      admin.jobFilter = jobFilter.dataset.jobFilter || "all";
      renderAdmin();
      return;
    }
    if (target.closest("[data-ops-preview]")) {
      event.preventDefault();
      previewOpsPlan(false);
      return;
    }
    if (target.closest("[data-ops-download]")) {
      event.preventDefault();
      queueOpsJob("download");
      return;
    }
    if (target.closest("[data-ops-verify]")) {
      event.preventDefault();
      queueOpsJob("verify");
      return;
    }
    const manifestEdit = target.closest("[data-manifest-edit]");
    if (manifestEdit) {
      event.preventDefault();
      editManifestItem(manifestEdit.dataset.manifestEdit);
      return;
    }
    const manifestRemove = target.closest("[data-manifest-remove]");
    if (manifestRemove) {
      event.preventDefault();
      removeManifestItem(manifestRemove.dataset.manifestRemove);
      return;
    }
    if (target.closest("[data-manifest-apply]")) {
      event.preventDefault();
      applyManifest();
      return;
    }
    if (target.closest("[data-manifest-inspect]")) {
      event.preventDefault();
      inspectManifest();
      return;
    }
    if (target.closest("[data-manifest-cancel]")) {
      event.preventDefault();
      cancelManifest();
      return;
    }
    if (target.closest("[data-manifest-new]")) {
      event.preventDefault();
      startNewManifestItem();
      return;
    }
    if (target.closest("[data-manifest-reload]")) {
      event.preventDefault();
      reloadPlan(admin.planVolume).then(renderAdmin).catch(function (err) {
        showToast((err && err.message) || "Reload failed");
      });
      return;
    }
    if (target.closest("[data-sharing-settings-save]")) {
      event.preventDefault();
      saveSharingSettings();
      return;
    }
    const releaseBackfill = target.closest("[data-release-backfill]");
    if (releaseBackfill) {
      event.preventDefault();
      runReleaseBackfill(releaseBackfill.dataset.releaseBackfill === "apply");
      return;
    }
    const releasePin = target.closest("[data-release-pin]");
    if (releasePin) {
      event.preventDefault();
      toggleReleasePin(releasePin);
      return;
    }
    const releasePrune = target.closest("[data-release-prune]");
    if (releasePrune) {
      event.preventDefault();
      runReleasePrune(releasePrune.dataset.releasePrune === "apply");
      return;
    }
    const objectsAction = target.closest("[data-objects-action]");
    if (objectsAction) {
      event.preventDefault();
      runObjectsAction(objectsAction.dataset.objectsAction);
      return;
    }
    if (target.closest("[data-sharing-settings-reload]")) {
      event.preventDefault();
      reloadSharingSettings();
      return;
    }
    const sharing = target.closest("[data-sharing-action]");
    if (sharing) {
      event.preventDefault();
      shareAction(sharing.dataset.sharingAction, sharing.dataset.sharingId || "", sharing.dataset.sharingMode || "");
      return;
    }
    const trustActionEl = target.closest("[data-trust-action]");
    if (trustActionEl) {
      event.preventDefault();
      trustAction(
        trustActionEl.dataset.trustAction,
        trustActionEl.dataset.trustId || "",
        trustActionEl.dataset.trustRestore === "true"
      );
      return;
    }
    const trustKeyActionEl = target.closest("[data-trust-key-action]");
    if (trustKeyActionEl) {
      event.preventDefault();
      trustAction(
        trustKeyActionEl.dataset.trustKeyAction,
        trustKeyActionEl.dataset.trustKeyId || "",
        false
      );
      return;
    }
    const downloadAction = target.closest("[data-download-action]");
    if (downloadAction) {
      event.preventDefault();
      handleDownloadAction(downloadAction.dataset.downloadAction);
      return;
    }
    const action = target.closest("[data-admin-action]");
    if (action && action.dataset.adminAction === "index") {
      event.preventDefault();
      rebuildIndex();
      return;
    }
    const start = target.closest("[data-job-start]");
    if (start) {
      event.preventDefault();
      startDownloadJob();
      return;
    }
    if (target.closest("[data-job-verify-all]")) {
      event.preventDefault();
      verifyAllComplete();
      return;
    }
    const jobActionEl = target.closest("[data-job-action]");
    if (jobActionEl) {
      event.preventDefault();
      jobAction(jobActionEl.dataset.jobId, jobActionEl.dataset.jobAction);
      return;
    }
    const log = target.closest("[data-job-log]");
    if (log) {
      event.preventDefault();
      openJobLog(log.dataset.jobLog);
      return;
    }
    const proposalOpen = target.closest("[data-proposal-open]");
    if (proposalOpen) {
      event.preventDefault();
      openProposal(proposalOpen.dataset.proposalOpen);
      return;
    }
    const approve = target.closest("[data-proposal-approve]");
    if (approve) {
      event.preventDefault();
      approveProposal(approve.dataset.proposalApprove);
      return;
    }
    const reject = target.closest("[data-proposal-reject]");
    if (reject) {
      event.preventDefault();
      rejectProposal(reject.dataset.proposalReject);
      return;
    }
    const docGenerate = target.closest("[data-doc-generate]");
    if (docGenerate) {
      event.preventDefault();
      generateDoc(docGenerate.dataset.docGenerate);
      return;
    }
    if (target.closest("[data-doc-generate-all]")) {
      event.preventDefault();
      askConfirm({
        title: "Generate documentation",
        message: "Generate documentation for all complete items in the selected languages?",
        confirmLabel: "Generate",
      }).then(function (confirmed) {
        if (confirmed) generateDoc(null);
      });
      return;
    }
    const docOpen = target.closest("[data-doc-open]");
    if (docOpen) {
      event.preventDefault();
      openDoc(docOpen.dataset.docOpen, docOpen.dataset.docLang);
      return;
    }
    const sourceRemove = target.closest("[data-source-remove]");
    if (sourceRemove) {
      event.preventDefault();
      removeSource(Number(sourceRemove.dataset.sourceRemove));
      return;
    }
    if (target.closest("[data-volume-add]")) {
      event.preventDefault();
      openVolumeDialog();
      return;
    }
    if (target.closest("[data-volume-close]")) {
      event.preventDefault();
      closeVolumeDialog();
      return;
    }
    if (target.closest("[data-volume-browse]")) {
      event.preventDefault();
      openBrowseDialog("volume");
      return;
    }
    if (target.closest("[data-volume-check]")) {
      event.preventDefault();
      checkVolumeFolder();
      return;
    }
    if (target.closest("[data-volume-reload]")) {
      event.preventDefault();
      window.location.reload();
      return;
    }
    const volumeToggle = target.closest("[data-volume-toggle]");
    if (volumeToggle) {
      event.preventDefault();
      toggleVolumeReadOnly(volumeToggle.dataset.volumeToggle, volumeToggle.dataset.volumeReadOnly === "true");
      return;
    }
    const volumeDetails = target.closest("[data-volume-details]");
    if (volumeDetails) {
      event.preventDefault();
      openVolumeDetail(volumeDetails.dataset.volumeDetails);
      return;
    }
    if (target.closest("[data-volume-detail-close]")) {
      event.preventDefault();
      closeVolumeDetail();
      return;
    }
    const volumeCatalog = target.closest("[data-volume-catalog]");
    if (volumeCatalog) {
      event.preventDefault();
      closeVolumeDetail();
      goToCatalogVolume(volumeCatalog.dataset.volumeCatalog);
      return;
    }
    const volumePlan = target.closest("[data-volume-plan]");
    if (volumePlan) {
      event.preventDefault();
      const planVolume = volumePlan.dataset.volumePlan || "";
      closeVolumeDetail();
      admin.ops.volume = planVolume;
      admin.ops.plan = null;
      admin.ops.stale = false;
      openPlanPage("overview");
      return;
    }
    if (target.closest("[data-scan-focus]")) {
      event.preventDefault();
      const scan = $("#scanPath");
      if (scan) {
        scan.focus();
        scan.scrollIntoView({ behavior: reduceMotion.matches ? "auto" : "smooth", block: "center" });
      }
      return;
    }
    if (target.closest("[data-import-browse]")) {
      event.preventDefault();
      openBrowseDialog("source");
      return;
    }
    if (target.closest("[data-scan-browse]")) {
      event.preventDefault();
      openBrowseDialog("scan");
      return;
    }
    if (target.closest("[data-source-browse]")) {
      event.preventDefault();
      openBrowseDialog("source-path");
      return;
    }
    if (target.closest("[data-import-size]")) {
      event.preventDefault();
      loadImportSourceUsage((admin.importForm || {}).source || "", true);
      return;
    }
    if (target.closest("[data-import-preview]")) {
      event.preventDefault();
      startImport(true);
      return;
    }
    if (target.closest("[data-import-apply]")) {
      event.preventDefault();
      startImport(false);
      return;
    }
    if (target.closest("[data-import-refresh]")) {
      event.preventDefault();
      refreshAdminData(true);
      return;
    }
    const scanImport = target.closest("[data-scan-import]");
    if (scanImport) {
      event.preventDefault();
      importFromScan(Number(scanImport.dataset.scanImport));
      return;
    }
    if (target.closest("[data-scan-import-selected]")) {
      event.preventDefault();
      importSelectedFromScan();
      return;
    }
    if (target.closest("[data-provider-add]")) {
      event.preventDefault();
      addProviderCard();
      return;
    }
    const removeProvider = target.closest("[data-provider-remove]");
    if (removeProvider) {
      event.preventDefault();
      removeProviderCard(removeProvider);
      return;
    }
    const testProviderBtn = target.closest("[data-provider-test]");
    if (testProviderBtn) {
      event.preventDefault();
      testProvider(testProviderBtn);
      return;
    }
    const connectBtn = target.closest("[data-provider-connect]");
    if (connectBtn) {
      event.preventDefault();
      connectProvider(connectBtn);
      return;
    }
    const testTaskBtn = target.closest("[data-task-test]");
    if (testTaskBtn) {
      event.preventDefault();
      testTask(testTaskBtn);
      return;
    }
    const downloadsRefresh = target.closest("#downloadsRefresh");
    if (downloadsRefresh) {
      event.preventDefault();
      loadDownloads(true);
      return;
    }
    const refresh = target.closest("#adminRefresh");
    if (refresh) {
      event.preventDefault();
      refreshAdminData(false);
    }
  }

  function onAdminSubmit(event) {
    if (event.target.id === "downloadsTokenForm") {
      event.preventDefault();
      const input = $("#downloadsTokenInput");
      const value = input ? input.value.trim() : "";
      const error = $("#downloadsTokenError");
      if (!value) {
        if (error) {
          error.hidden = false;
          error.textContent = "Enter the admin token.";
        }
        return;
      }
      adminToken = value;
      saveAdminToken(value);
      admin.ready = false;
      admin.lastAdminError = "";
      state.volumeDetails = null;
      state.volumeDetailsAt = 0;
      state.volumeDetailsError = "";
      state.cockpitJobs = [];
      state.cockpitJobsLoaded = false;
      cockpitJobsBlocked = false;
      loadAdmin(true).then(function () {
        renderDownloads();
      });
      return;
    }
    if (event.target.id === "adminTokenForm") {
      event.preventDefault();
      const input = $("#adminTokenInput");
      const value = input ? input.value.trim() : "";
      const error = $("#adminTokenError");
      if (!value) {
        if (error) {
          error.hidden = false;
          error.textContent = "Enter the admin token.";
        }
        return;
      }
      adminToken = value;
      saveAdminToken(value);
      admin.ready = false;
      admin.lastAdminError = "";
      state.volumeDetails = null;
      state.volumeDetailsAt = 0;
      state.volumeDetailsError = "";
      state.cockpitJobs = [];
      state.cockpitJobsLoaded = false;
      cockpitJobsBlocked = false;
      loadAdmin(true);
      return;
    }
    if (event.target.id === "sharingEnableForm") {
      event.preventDefault();
      const field = $("#sharingItemId");
      if (field) admin.sharingId = field.value.trim();
      shareAction("enable", "");
      return;
    }
    if (event.target.id === "sharingDownloadForm") {
      submitSharingDownload(event);
      return;
    }
    if (event.target.id === "trustSignForm") {
      submitTrustSign(event);
      return;
    }
    if (event.target.id === "downloadForm") {
      event.preventDefault();
      reviewDownload();
      return;
    }
    if (event.target.id === "enginesForm") {
      saveEngines(event);
      return;
    }
    if (event.target.id === "settingsAccessForm") {
      saveAccessSettings(event);
      return;
    }
    if (event.target.id === "settingsHfForm") {
      saveHfSettings(event);
      return;
    }
    if (event.target.id === "settingsEngineForm") {
      saveEngineSettings(event);
      return;
    }
    if (event.target.id === "settingsDocsForm") {
      saveDocsSettings(event);
      return;
    }
    if (event.target.id === "settingsSharingForm") {
      saveSharingStructured(event);
      return;
    }
    if (event.target.id === "settingsAdvancedForm") {
      saveAdvancedSettings(event);
      return;
    }
    if (event.target.id === "sourceForm") {
      addSource(event);
      return;
    }
    if (event.target.id === "volumeForm") {
      event.preventDefault();
      addVolume();
      return;
    }
    if (event.target.id === "manifestForm") {
      previewManifestItem(event);
      return;
    }
    if (event.target.id === "manifestImportForm") {
      previewManifestImport(event);
      return;
    }
    if (event.target.id === "opsForm") {
      event.preventDefault();
      previewOpsPlan(false);
      return;
    }
    if (event.target.id === "scanForm") {
      scanSource(event);
      return;
    }
    if (event.target.id === "importForm") {
      event.preventDefault();
      startImport(true);
    }
  }

  function onAdminInput(event) {
    if (event.target.id === "adminDownloadFilter") {
      admin.downloadFilter = event.target.value || "";
      filterDownloadRows();
      return;
    }
    if (event.target.id === "scanPath") {
      admin.scanPath = event.target.value || "";
      return;
    }
    if (event.target.id === "sharingItemId") {
      admin.sharingId = event.target.value || "";
      return;
    }
    if (event.target.id === "trustSignId") {
      admin.trustSignId = event.target.value || "";
      return;
    }
    if (event.target.id === "trustSignKey") {
      admin.trustSignKey = event.target.value || "";
      return;
    }
    if (event.target.id === "trustSignName") {
      admin.trustSignName = event.target.value || "";
      return;
    }
    if (event.target.id === "sharingSettingsToml") {
      admin.sharingSettingsDraft = event.target.value || "";
      admin.sharingSettingsDirty = true;
      admin.sharingSettingsNotice = "";
      const save = document.querySelector("[data-sharing-settings-save]");
      if (save) save.disabled = false;
      return;
    }
    if (event.target.id === "sharingMagnet") {
      admin.sharingDownloadMagnet = event.target.value || "";
      suggestSharingDownloadFields(true);
      return;
    }
    if (event.target.id === "sharingDownloadId") {
      admin.sharingDownloadId = event.target.value || "";
      suggestSharingDownloadFields(false);
      return;
    }
    if (event.target.id === "sharingDownloadTarget") {
      admin.sharingDownloadTarget = event.target.value || "";
      return;
    }
    if (event.target.id === "settingsRunnerToken" && event.target.value) {
      const clear = $("#settingsClearRunnerToken");
      if (clear) clear.checked = false;
      return;
    }
    if (event.target.id === "settingsAdminToken" && event.target.value) {
      const clear = $("#settingsClearAdminToken");
      if (clear) clear.checked = false;
      return;
    }
    if (event.target.id === "settingsHfToken" && event.target.value) {
      const clear = $("#settingsHfClear");
      if (clear) clear.checked = false;
      return;
    }
    if (event.target.closest("#volumeForm")) {
      rememberVolumeField(event.target);
      return;
    }
    if (event.target.closest("#downloadForm")) {
      rememberDownloadField(event.target);
      return;
    }
    if (event.target.closest("#manifestForm, #manifestImportForm")) {
      markManifestDirty();
    }
    if (event.target.closest("#importForm")) {
      rememberImportField(event.target);
    }
    if (isOpsField(event.target)) {
      rememberOpsField(event.target);
    }
    if (event.target.id === "manifestImportText") {
      admin.planImportText = event.target.value || "";
    }
  }

  function onAdminChange(event) {
    if (event.target.matches && event.target.matches("[data-doc-lang]")) {
      const code = event.target.dataset.docLang;
      const selected = new Set(Array.isArray(admin.docsLangs) ? admin.docsLangs : []);
      if (event.target.checked) selected.add(code); else selected.delete(code);
      admin.docsLangs = DOC_UI_LANGS.filter(function (value) { return selected.has(value); });
      const button = document.querySelector("[data-doc-generate-all]");
      if (button) button.disabled = admin.docsLangs.length === 0;
      return;
    }
    if (event.target.id === "manifestVolume") {
      loadManifestVolume(event.target.value);
      return;
    }
    if (event.target.id === "settingsClearRunnerToken" && event.target.checked) {
      const field = $("#settingsRunnerToken");
      if (field) field.value = "";
      return;
    }
    if (event.target.id === "settingsClearAdminToken" && event.target.checked) {
      const field = $("#settingsAdminToken");
      if (field) field.value = "";
      return;
    }
    if (event.target.id === "settingsHfClear" && event.target.checked) {
      const field = $("#settingsHfToken");
      if (field) field.value = "";
      return;
    }
    if (event.target.id === "sharingMode") {
      admin.sharingMode = event.target.value || "auto";
      return;
    }
    if (event.target.id === "sharingMaster") {
      setSharingMaster(!!event.target.checked);
      return;
    }
    if (event.target.closest("#volumeForm")) {
      rememberVolumeField(event.target);
      return;
    }
    if (event.target.id === "manifestRepo") {
      normaliseManifestRepoField();
      markManifestDirty();
      return;
    }
    if (event.target.closest("#downloadForm")) {
      rememberDownloadField(event.target);
      if (event.target.id === "downloadSource") {
        applyDownloadSource();
        return;
      }
      if (event.target.id === "downloadVolume") {
        loadDownloadPlan(event.target.value);
        return;
      }
      if (event.target.id === "downloadKind") {
        admin.download.inspect = null;
        if (!String(admin.download.form.id || "").trim()) suggestDownloadIdentity();
        refreshDownloadTarget();
        return;
      }
      if (event.target.id === "downloadCategoryPick") {
        refreshDownloadCategoryField();
        refreshDownloadTarget();
        return;
      }
      if (event.target.id === "downloadCategoryCustom") {
        refreshDownloadTarget();
        return;
      }
      return;
    }
    const taskField = event.target.closest("[data-task][data-task-field]");
    if (taskField) {
      if (taskField.dataset.taskField === "provider") {
        updateTaskModelRow(taskField);
      } else if (taskField.dataset.taskField === "model") {
        updateTaskModelCaps(taskField.dataset.task);
      }
    }
    if (event.target.id === "manifestImportReplace") {
      admin.planImportReplace = !!event.target.checked;
    }
    if (event.target.closest("#manifestForm, #manifestImportForm")) {
      markManifestDirty();
    }
    if (event.target.id === "importMode" || event.target.id === "importVolume") {
      rememberImportField(event.target);
      if (event.target.id === "importMode") suggestImportTarget();
      renderAdmin();
      return;
    }
    if (event.target.closest("#importForm")) {
      rememberImportField(event.target);
    }
    // Import destination: propose a path from the source folder name and its
    // category segment. A manually edited target is never overwritten.
    if (event.target.id === "importSource") {
      suggestImportTarget();
      loadImportSourceUsage(event.target.value);
    }
    if (event.target.id === "importKind") {
      suggestImportTarget();
    }
    if (event.target.matches("[data-scan-select]")) {
      if (!admin.scanSelected) admin.scanSelected = {};
      const key = event.target.dataset.scanSelect;
      if (event.target.checked) admin.scanSelected[key] = true;
      else delete admin.scanSelected[key];
      updateScanSelectionUI();
      return;
    }
    if (event.target.matches("[data-scan-select-all]")) {
      if (!admin.scanSelected) admin.scanSelected = {};
      const checked = !!event.target.checked;
      document.querySelectorAll("[data-scan-select]").forEach(function (box) {
        if (box.disabled) return;
        box.checked = checked;
        const key = box.dataset.scanSelect;
        if (checked) admin.scanSelected[key] = true;
        else delete admin.scanSelected[key];
      });
      updateScanSelectionUI();
      return;
    }
    if (event.target.id === "scanImportMode") {
      admin.scanMode = event.target.value || "";
      return;
    }
    if (event.target.id === "scanImportVolume") {
      admin.scanVolume = event.target.value || "";
      return;
    }
    if (isOpsField(event.target)) {
      rememberOpsField(event.target);
      if (event.target.id === "opsForce") renderAdmin();
    }
    const checkbox = event.target.closest("[data-download-id]");
    if (!checkbox) return;
    if (!admin.selectedDownloads) admin.selectedDownloads = new Set();
    if (checkbox.checked) admin.selectedDownloads.add(checkbox.dataset.downloadId);
    else admin.selectedDownloads.delete(checkbox.dataset.downloadId);
    updateDownloadSelection();
  }

  function filterDownloadRows() {
    const query = String(admin.downloadFilter || "").toLowerCase();
    $$("[data-download-row]").forEach(function (row) {
      row.hidden = !!query && String(row.dataset.search || "").indexOf(query) === -1;
    });
  }

  /* ------------------------------------------------------------------------
     Admin console
     ------------------------------------------------------------------------ */

  async function loadAdmin(force) {
    if (admin.loading) return;
    if (admin.ready && !force) {
      renderAdmin();
      return;
    }
    admin.loading = true;
    const notice = $("#adminNotice");
    if (notice) notice.hidden = true;
    try {
      if (!catalogLoaded) {
        try {
          await loadCatalog();
        } catch (err) {
          /* the catalog does not block the admin */
        }
      }
      admin.status = await adminApi("/api/admin/status");
      if (admin.status && admin.status.sharing) applySharingStatus(admin.status.sharing);
      admin.ready = true;
      admin.lastAdminError = "";
      const controlRes = await adminApi("/api/admin/control");
      admin.control = controlRes.control || null;
      $("#adminLock").hidden = true;
      $("#adminBody").hidden = false;
      loadUpdateStatus(false).catch(function () {});
      await refreshAdminData(true);
      renderAdmin();
      startAdminRefresh();
    } catch (err) {
      admin.ready = false;
      admin.lastAdminError = err && err.status === 401 && err.data && err.data.admin_token_required
        ? (adminToken ? "Wrong admin token. Try again." : "")
        : (err && err.message) || "Admin unreachable.";
      $("#adminBody").hidden = true;
      if (err && err.status === 401 && err.data && err.data.admin_token_required) {
        showAdminLock(admin.lastAdminError);
      } else if (err && err.status === 401) {
        handleUnauthorized();
      } else if (err && err.status === 403) {
        showAdminNotice(err.message || "Admin console disabled.");
      } else {
        showAdminNotice((err && err.message) || "Admin unreachable.");
      }
      if (state.view === "downloads") renderDownloads();
    } finally {
      admin.loading = false;
    }
  }

  function showAdminLock(message) {
    $("#adminNotice").hidden = true;
    $("#adminBody").hidden = true;
    $("#adminLock").hidden = false;
    const mode = $("#adminLockMode");
    if (mode) mode.textContent = admin.status && admin.status.loopback_only ? "localhost only" : "dedicated token";
    const error = $("#adminTokenError");
    if (error) {
      error.hidden = !message;
      error.textContent = message || "";
    }
    window.setTimeout(function () {
      const input = $("#adminTokenInput");
      if (input) input.focus();
    }, 40);
  }

  function showAdminNotice(message, disabled) {
    const notice = $("#adminNotice");
    if (!notice) return;
    notice.hidden = false;
    notice.innerHTML = "<strong>Admin</strong><p>" + esc(message) + "</p>";
    if (disabled) {
      $("#adminBody").hidden = true;
      $("#adminLock").hidden = true;
    }
  }

  function startAdminRefresh() {
    if (adminRefreshTimer) window.clearInterval(adminRefreshTimer);
    adminRefreshTimer = window.setInterval(function () {
      if ((state.view !== "admin" && state.view !== "downloads") || !admin.ready) return;
      if (document.hidden) return;
      const inDownloads = state.view === "downloads";
      const downloadsMode = admin.downloadsMode;
      const monitorScan = inDownloads && downloadsMode === "disk" && !!admin.scanJobId;
      const monitorImport = inDownloads && downloadsMode === "disk" && !!admin.importJobId;
      const monitorQueue = inDownloads && downloadsMode === "queue";
      const monitorWeb = inDownloads && downloadsMode === "web" &&
        (admin.jobs || []).some(function (job) { return isJobActive(job); });
      const monitorSharing = !inDownloads && admin.tab === "sharing";
      const monitorDocs = !inDownloads && admin.tab === "docs" && !!admin.docsJob &&
        (admin.docsJob.status === "queued" || admin.docsJob.status === "running" || admin.docsJob.status === "paused");
      if (!inDownloads && admin.tab !== "overview" && !monitorDocs && !monitorSharing) return;
      if (inDownloads && !monitorScan && !monitorImport && !monitorQueue && !monitorWeb) return;
      if (monitorSharing && (admin.sharingBusy || admin.sharingSettingsBusy ||
          admin.sharingSettingsDirty || admin.sharingDownloadBusy)) return;
      const active = document.activeElement;
      const content = inDownloads ? $("#downloadsContent") : $("#adminContent");
      if (!admin.scanJobId && active && content && content.contains(active) &&
          /^(INPUT|SELECT|TEXTAREA)$/.test(active.tagName)) {
        return;
      }
      refreshAdminData(true);
    }, 1500);
  }

  async function refreshAdminData(silent) {
    if (!admin.ready) return;
    const calls = [];
    const inDownloads = state.view === "downloads";
    const downloadsMode = admin.downloadsMode;
    const jobsLike = inDownloads || admin.tab === "overview";
    if (jobsLike) {
      calls.push(adminApi("/api/admin/status").then(function (value) {
        admin.status = value;
        if (value.sharing) applySharingStatus(value.sharing);
      }));
      calls.push(adminApi("/api/admin/jobs").then(function (value) {
        admin.jobs = Array.isArray(value.jobs) ? value.jobs : [];
        admin.summary = value.summary || null;
        state.cockpitJobs = admin.jobs;
        state.cockpitJobsLoaded = true;
        updateDownloadsBadge();
        renderCockpit();
        if (inDownloads && admin.download.job) {
          const latest = admin.jobs.find(function (job) { return job.id === admin.download.job.id; });
          if (latest) admin.download.job = latest;
        }
      }));
    }
    if (!inDownloads && admin.tab === "sharing") {
      calls.push(adminApi("/api/admin/sharing/status").then(function (value) {
        applySharingStatus(value.sharing || null);
        admin.sharingError = "";
      }).catch(function (err) {
        admin.sharingError = (err && err.message) || "Sharing status unavailable";
        throw err;
      }));
      if (!admin.sharingSettings && !admin.sharingSettingsLoading && !admin.sharingSettingsError) {
        calls.push(loadSharingSettings());
      }
    }
    if (!inDownloads && (admin.tab === "overview" || admin.tab === "sharing")) {
      calls.push(adminApi("/api/admin/trust").then(function (value) {
        admin.trust = value || null;
        admin.trustError = "";
      }).catch(function (err) {
        admin.trustError = (err && err.message) || "Trust status unavailable";
      }));
    }
    if (!inDownloads && admin.tab === "settings") {
      calls.push(loadSettings());
      if (admin.settingsPage === "advanced") calls.push(loadSharingSettings());
      if (admin.settingsPage === "sharing") calls.push(loadSharingSettings());
    }
    if (!inDownloads && admin.tab === "overview") {
      calls.push(loadSettings());
      if (!admin.volumeBusy) calls.push(loadVolumeData(true, true));
    }
    if (inDownloads && downloadsMode === "web" && !admin.download.plan &&
        !admin.download.busy && !admin.download.planLoading) {
      calls.push(fetchDownloadPlan(admin.download.volume).then(function () {
        admin.download.error = "";
      }).catch(function (err) {
        if (!admin.download.plan) admin.download.error = (err && err.message) || "Cannot load the volumes";
        throw err;
      }));
    }
    if ((!inDownloads && admin.tab === "settings") || (inDownloads && downloadsMode === "disk")) {
      calls.push(adminApi("/api/admin/control").then(function (value) { admin.control = value.control || admin.control; }));
      calls.push(adminApi("/api/admin/status").then(function (value) { admin.status = value; }));
    }
    if (((!inDownloads && admin.tab === "volumes") || (inDownloads && downloadsMode === "disk")) && !admin.volumeBusy) {
      calls.push(loadVolumeData(true, true));
    }
    if (!inDownloads && admin.tab === "plan") {
      if (admin.planPage === "manifest") {
        if (!admin.planDirty && !admin.planPreview) {
          calls.push(reloadPlan(admin.planVolume));
        }
      } else if (!admin.ops.plan && !admin.ops.busy) {
        calls.push(previewOpsPlan(true));
      }
    }
    if (!inDownloads && admin.tab === "docs") {
      calls.push(adminApi("/api/admin/docs").then(function (value) {
        admin.docs = Array.isArray(value.items) ? value.items : [];
      }));
      calls.push(adminApi("/api/admin/proposals").then(function (value) {
        admin.proposals = Array.isArray(value.proposals) ? value.proposals : [];
      }));
      calls.push(adminApi("/api/admin/jobs").then(function (value) {
        const jobs = Array.isArray(value.jobs) ? value.jobs : [];
        const latest = jobs.find(function (job) { return job.kind === "docs"; }) || null;
        admin.docsJob = latest;
        if (latest && (latest.status === "failed" || latest.status === "done") &&
            latest.id === admin.docsJobId && admin.docsJobNotified !== latest.id) {
          admin.docsJobNotified = latest.id;
          if (latest.status === "failed") {
            showToast("Documentation failed: " + (latest.message || "unknown error"));
          } else {
            const errors = latest.result && Array.isArray(latest.result.errors) ? latest.result.errors : [];
            showToast(errors.length
              ? "Documentation finished with " + errors.length + " error(s)"
              : "Documentation proposals ready");
          }
        }
      }));
      calls.push(adminApi("/api/admin/status").then(function (value) { admin.status = value; }));
    }
    if (admin.scanJobId) {
      calls.push(adminApi("/api/admin/jobs/" + encodeURIComponent(admin.scanJobId)).then(function (value) {
        const job = value.job;
        if (job && (job.status === "done" || job.status === "failed")) {
          if (job.status === "failed") {
            showToast("Scan failed: " + (job.message || "unknown error"));
          }
          const result = job.result || null;
          if (result && admin.scanSelectionFor !== job.id) {
            admin.scanSelected = {};
            scanRows(result).forEach(function (row) {
              if (row.defaultSelected) admin.scanSelected[row.key] = true;
            });
            admin.scanSelectionFor = job.id;
          }
          admin.scanResult = result;
          admin.scanJobId = null;
        }
      }).catch(function () {}));
    }
    if (admin.importJobId) {
      calls.push(adminApi("/api/admin/jobs/" + encodeURIComponent(admin.importJobId)).then(function (value) {
        const job = value.job;
        if (!job) return;
        admin.importJob = job;
        admin.importResult = job.result || null;
        if (job.status === "done" || job.status === "failed" || job.status === "cancelled") {
          admin.importJobId = null;
        }
      }).catch(function () {}));
    }
    if (inDownloads && downloadsMode === "disk" &&
        admin.importForm && admin.importForm.source &&
        !admin.importSourceUsage && !admin.importSourceUsageLoading && !admin.importSourceUsageError) {
      loadImportSourceUsage(admin.importForm.source);
    }
    const results = await Promise.allSettled(calls);
    for (let i = 0; i < results.length; i++) {
      const result = results[i];
      if (result.status === "rejected") {
        const err = result.reason;
        if (err && err.status === 401 && err.data && err.data.admin_token_required) {
          admin.ready = false;
          admin.lastAdminError = "Wrong or missing admin token.";
          showAdminLock(admin.lastAdminError);
          if (state.view === "downloads") renderDownloads();
          return;
        }
        if (err && err.status === 401) {
          handleUnauthorized();
          return;
        }
        if (!silent) showToast((err && err.message) || "Admin refresh failed");
      }
    }
    admin.lastRefresh = new Date().toISOString();
    if (inDownloads && downloadsMode === "disk" && admin.scanJobId) {
      // Keep the form stable while the scan runs; the next poll renders the result.
      return;
    }
    renderAdmin();
    if (admin.volumeDetailId && volumeDetailDialog && volumeDetailDialog.open) {
      renderVolumeDetail();
    }
  }

  function switchAdminTab(tab) {
    if (tab === "sources") tab = "volumes";
    if (tab === "download" || tab === "jobs" || tab === "import") {
      openDownloads(tab === "import" ? "disk" : tab === "jobs" ? "queue" : "web");
      return;
    }
    if (tab === "operations" || tab === "manifest") {
      admin.planPage = tab === "manifest" ? "manifest" : "overview";
      tab = "plan";
    }
    if (tab === "engines") {
      admin.settingsPage = "providers";
      tab = "settings";
    }
    if (admin.tab === tab) {
      // Same tab: a redirect such as Engines still needs to show its page.
      if (tab === "settings" || tab === "plan") renderAdmin();
      return;
    }
    admin.tab = tab;
    admin.sharingError = "";
    admin.sharingNotice = "";
    admin.settingsError = "";
    admin.settingsNotice = "";
    admin.settingsHfTest = null;
    const content = $("#adminContent");
    if (content) {
      content.innerHTML = '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    }
    refreshAdminData(true).then(function () {
      renderAdmin();
    });
  }

  function renderAdmin() {
    if (!admin.ready) return;
    renderAdminUpdate();
    if (state.view === "downloads") {
      renderDownloads();
      return;
    }
    $$("#adminTabs .admin-tab").forEach(function (button) {
      const active = button.dataset.adminTab === admin.tab;
      button.classList.toggle("is-active", active);
      button.setAttribute("aria-selected", active ? "true" : "false");
    });
    const stamp = $("#adminRefreshState");
    if (stamp) {
      stamp.textContent = admin.lastRefresh ? "updated " + new Date(admin.lastRefresh).toLocaleTimeString(uiLocale()) : "—";
    }
    const content = $("#adminContent");
    if (!content) return;
    if (admin.tab === "plan") content.innerHTML = adminPlanPageHTML();
    else if (admin.tab === "sharing") content.innerHTML = adminSharingHTML();
    else if (admin.tab === "settings") content.innerHTML = adminSettingsHTML();
    else if (admin.tab === "docs") content.innerHTML = adminDocsHTML();
    else if (admin.tab === "volumes" || admin.tab === "sources") content.innerHTML = adminVolumesHTML();
    else content.innerHTML = adminOverviewHTML();
    updateDownloadsBadge();
  }

  function adminPlanPageHTML() {
    const page = admin.planPage === "manifest" ? "manifest" : "overview";
    return '<div class="admin-toolbar plan-toolbar">' +
      '<div class="admin-tabs" role="tablist" aria-label="Plan sections">' +
      '<button class="admin-tab' + (page === "overview" ? " is-active" : "") + '" type="button" data-plan-page="overview" role="tab" aria-selected="' + (page === "overview" ? "true" : "false") + '">Capacity &amp; queue</button>' +
      '<button class="admin-tab' + (page === "manifest" ? " is-active" : "") + '" type="button" data-plan-page="manifest" role="tab" aria-selected="' + (page === "manifest" ? "true" : "false") + '">Manifest</button>' +
      "</div>" +
      '<span class="panel-note">' + (page === "manifest" ? "entries, not downloaded files" : "selection, space and jobs") + "</span>" +
      "</div>" +
      (page === "manifest" ? adminPlanHTML() : adminOperationsHTML());
  }

  function renderDownloads() {
    const body = $("#downloadsBody");
    if (!body) return;
    const lock = $("#downloadsLock");
    if (!admin.ready) {
      body.hidden = true;
      if (lock) lock.hidden = false;
      const lockMode = $("#downloadsLockMode");
      if (lockMode) lockMode.textContent = admin.status && admin.status.loopback_only ? "localhost only" : "dedicated token";
      const error = $("#downloadsTokenError");
      if (error) {
        error.hidden = !admin.lastAdminError;
        error.textContent = admin.lastAdminError || "";
      }
      return;
    }
    if (lock) lock.hidden = true;
    body.hidden = false;
    $$("#downloadsModes .admin-tab").forEach(function (button) {
      const active = button.dataset.downloadsMode === admin.downloadsMode;
      button.classList.toggle("is-active", active);
      button.setAttribute("aria-selected", active ? "true" : "false");
    });
    const stamp = $("#downloadsRefreshState");
    if (stamp) {
      stamp.textContent = admin.lastRefresh ? "updated " + new Date(admin.lastRefresh).toLocaleTimeString(uiLocale()) : "—";
    }
    const content = $("#downloadsContent");
    if (content) {
      if (admin.downloadsMode === "disk") {
        content.innerHTML = adminImportHTML();
        suggestImportTarget();
      } else if (admin.downloadsMode === "queue") {
        content.innerHTML = adminJobsHTML();
      } else {
        content.innerHTML = adminDownloadHTML();
      }
    }
    updateDownloadSelection();
    updateScanSelectionUI();
    filterDownloadRows();
    updateDownloadsBadge();
  }

  async function loadDownloads(force) {
    if (state.view !== "downloads") return;
    if (!admin.ready) {
      if (admin.loading) return;
      await loadAdmin(force);
    }
    if (!admin.ready) {
      renderDownloads();
      return;
    }
    if (admin.downloadsBusy) return;
    admin.downloadsBusy = true;
    try {
      await refreshAdminData(true);
    } finally {
      admin.downloadsBusy = false;
    }
    renderDownloads();
    startAdminRefresh();
  }

  /* ------------------------------------------------------------------------
     Cockpit — the always-visible status dock
     ------------------------------------------------------------------------ */

  function cockpitJobs() {
    if (state.cockpitJobsLoaded) return state.cockpitJobs;
    if (admin.ready && Array.isArray(admin.jobs)) return admin.jobs;
    return Array.isArray(state.cockpitJobs) ? state.cockpitJobs : [];
  }

  function cockpitJobState() {
    const jobs = cockpitJobs();
    const active = jobs.filter(isJobActive);
    const running = active.filter(function (job) { return job.status === "running"; });
    const queued = active.filter(function (job) { return job.status === "queued"; });
    return {
      active: active,
      running: running,
      queued: queued,
      current: running[0] || queued[0] || active[0] || jobs[0] || null,
    };
  }

  function fmtClock(value) {
    if (!value) return "";
    const date = new Date(value);
    if (isNaN(date.getTime())) return "";
    try {
      return new Intl.DateTimeFormat(uiLocale(), { timeStyle: "short" }).format(date);
    } catch (err) {
      return "";
    }
  }

  function fmtEta(seconds) {
    const value = Math.max(0, Math.round(Number(seconds) || 0));
    if (value < 60) return value + "s";
    const minutes = Math.round(value / 60);
    if (minutes < 60) return minutes + " min";
    const hours = Math.floor(minutes / 60);
    const rest = minutes % 60;
    return rest ? hours + " h " + rest + " min" : hours + " h";
  }

  // Older jobs were saved with a generic title. One-item jobs can still use
  // the item name without rewriting the stored job list.
  function jobDisplayTitle(job) {
    if (!job) return "";
    const title = String(job.title || "");
    const ids = Array.isArray(job.item_ids) ? job.item_ids : [];
    if (ids.length === 1) {
      if (/^Download of 1 items?$/.test(title)) return "Download " + ids[0];
      if (/^Verification of 1 items?$/.test(title)) return "Verification " + ids[0];
      if (/^Documentation for 1 items?$/.test(title)) return "Documentation " + ids[0];
    }
    return title || job.kind || t("Job");
  }

  function sampleCockpit(current) {
    const now = Date.now();
    if (!health || !current || current.status !== "running") {
      cockpitSample = null;
      cockpitSpeed = null;
      return;
    }
    const progress = current.progress || {};
    const bytes = Number(progress.bytes_done) || 0;
    const total = Number(progress.bytes_total) || 0;
    if (!(bytes > 0) || !(total > bytes)) {
      cockpitSample = null;
      cockpitSpeed = null;
      return;
    }
    if (!cockpitSample || cockpitSample.id !== current.id || bytes < cockpitSample.bytes) {
      cockpitSample = { id: current.id, bytes: bytes, at: now };
      cockpitSpeed = null;
      return;
    }
    const seconds = (now - cockpitSample.at) / 1000;
    if (seconds < 1.5) return;
    const delta = bytes - cockpitSample.bytes;
    const rate = delta / seconds;
    cockpitSample = { id: current.id, bytes: bytes, at: now };
    cockpitSpeed = {
      id: current.id,
      rate: rate,
      eta: rate > 0 ? (total - bytes) / rate : 0,
    };
  }

  function cockpitSpeedText(current) {
    if (!cockpitSpeed || !current || cockpitSpeed.id !== current.id) return "";
    if (!(cockpitSpeed.rate > 0)) return "";
    const parts = [fmtBytes(cockpitSpeed.rate) + "/s"];
    if (cockpitSpeed.eta > 0) {
      parts.push(fmtEta(cockpitSpeed.eta) + " " + t("remaining"));
    }
    return parts.join(" · ");
  }

  // A paused download only shows a bar when byte progress exists: older jobs
  // report completed file counts, which would overstate a large shard download.
  function cockpitProgressVisible(job) {
    if (!job) return false;
    if (job.status === "running") return true;
    if (job.status !== "paused") return false;
    return (Number((job.progress || {}).bytes_total) || 0) > 0;
  }

  function renderCockpit() {
    const ready = $("#cockpitReady");
    if (!ready) return;

    const servedEl = $("#cockpitServed");
    const dot = $("#cockpitDot");
    const badge = $("#cockpitJobBadge");
    const title = $("#cockpitJobTitle");
    const detail = $("#cockpitJobDetail");
    const bar = $("#cockpitBar");
    const fill = $("#cockpitBarFill");
    const pctEl = $("#cockpitJobPct");
    const jobButton = $("#cockpitJob");
    const freeEl = $("#cockpitFree");
    const diskEl = $("#cockpitDisk");
    const capacityFill = $("#cockpitCapacityFill");

    // The dock is the only status surface: when /health is unavailable it says
    // so instead of leaving a stale "ready" count on screen.
    if (!health) {
      cockpitSample = null;
      cockpitSpeed = null;
      ready.textContent = t("server unreachable");
      servedEl.textContent = t("retrying automatically");
      dot.className = "cockpit-dot is-down";
      badge.className = "admin-badge error";
      badge.textContent = t("offline");
      title.textContent = t("Job state unavailable");
      detail.textContent = t("waiting for the server");
      bar.hidden = true;
      pctEl.hidden = true;
      bar.classList.remove("indeterminate");
      fill.style.width = "0%";
      pctEl.textContent = "";
      if (jobButton) jobButton.title = t("Open jobs and queue");
      freeEl.textContent = "—";
      diskEl.textContent = t("space unavailable");
      capacityFill.style.width = "0%";
      return;
    }

    const totals = state.totals || {};
    const total = Number(totals.items) || state.items.length || Number(health.items) || 0;
    const complete = Number(totals.complete);
    const completeCount = isFinite(complete)
      ? complete
      : state.items.filter(function (item) { return item.complete; }).length;
    const served = Number(totals.bytes_complete) || Number(health.bytes) || 0;

    ready.textContent = t(fmtNum(completeCount) + " / " + fmtNum(total) + " ready");
    servedEl.textContent = t(fmtBytes(served) + " served");
    const state_ = cockpitJobState();
    dot.className = "cockpit-dot " + (state_.running.length ? "is-busy" : "is-ok");
    const current = state_.current;
    const waiting = state_.active.filter(function (job) {
      return !current || job.id !== current.id;
    });
    const queued = waiting.filter(function (job) { return job.status === "queued"; });
    const nextUp = queued[0] || waiting[0];

    if (jobButton) {
      if (nextUp) {
        const next = nextUp;
        jobButton.title = t("Next") + ": " + jobDisplayTitle(next) +
          " (" + t(jobStatusLabel(next.status)) + ")" +
          (waiting.length > 1 ? " · +" + fmtNum(waiting.length - 1) : "");
      } else {
        jobButton.title = t("Open jobs and queue");
      }
    }

    const name = current ? jobDisplayTitle(current) : "";
    if (!current) {
      badge.className = "admin-badge off";
      badge.textContent = t("idle");
      title.textContent = t("No active jobs");
      detail.textContent = "";
      bar.hidden = true;
      pctEl.hidden = true;
      bar.classList.remove("indeterminate");
      fill.style.width = "0%";
      pctEl.textContent = "";
    } else if (!state_.active.length) {
      // Last finished job: show the outcome, but not its progress as if it were live.
      badge.className = "admin-badge " + jobStatusClass(current.status);
      badge.textContent = t(jobStatusLabel(current.status));
      title.textContent = t("Last job") + " · " + name;
      const parts = [];
      if (current.message) parts.push(current.message);
      else if (current.stage) parts.push(current.stage);
      if (current.finished_at) parts.push(t("finished") + " " + fmtClock(current.finished_at));
      detail.textContent = parts.filter(Boolean).join(" · ");
      bar.hidden = true;
      pctEl.hidden = true;
      bar.classList.remove("indeterminate");
      fill.style.width = "0%";
      pctEl.textContent = "";
    } else {
      const pct = jobProgressPct(current);
      const measured = jobProgressMeasured(current);
      const running = current.status === "running";
      const progressDetail = jobProgressDetail(current);
      const showProgress = cockpitProgressVisible(current);
      badge.className = "admin-badge " + jobStatusClass(current.status);
      badge.textContent = t(jobStatusLabel(current.status));
      title.textContent = name;
      bar.hidden = !showProgress;
      pctEl.hidden = !showProgress;
      bar.classList.toggle("indeterminate", running && !measured);
      fill.style.width = (showProgress ? (running && !measured ? 40 : pct) : 0) + "%";
      pctEl.textContent = showProgress ? (running && !measured ? "" : pct + "%") : "";
      const parts = [];
      if (current.message) parts.push(current.message);
      else if (current.stage) parts.push(current.stage);
      if (progressDetail) parts.push(progressDetail);
      const speedText = cockpitSpeedText(current);
      if (speedText) parts.push(speedText);
      if (queued.length) {
        parts.push(fmtNum(queued.length) + " " + t("in queue"));
      }
      detail.textContent = parts.filter(Boolean).join(" · ");
    }

    const volumes = volumeList();
    const primary = volumes.find(function (volume) {
      return volume.available !== false && Number(volume.total_bytes) > 0;
    }) || volumes[0] || null;
    if (primary) {
      const capacity = volumeCapacity(primary);
      freeEl.textContent = capacity.hasSpace
        ? t(fmtBytes(capacity.free) + " free")
        : t(primary.available === false ? "disk not mounted" : "space unavailable");
      diskEl.textContent = capacity.hasSpace
        ? primary.id + " · " + fmtBytes(capacity.total)
        : primary.id;
      capacityFill.style.width = (capacity.hasSpace ? capacity.free / capacity.total * 100 : 0) + "%";
      const space = $(".cockpit-space");
      if (space) {
        space.title = volumes.map(function (volume) {
          const cap = volumeCapacity(volume);
          return volume.id + ": " + (cap.hasSpace ? fmtBytes(cap.free) + " " + t("free") : t("space unavailable"));
        }).join(" · ");
      }
    } else {
      freeEl.textContent = "—";
      diskEl.textContent = t("space unavailable");
      capacityFill.style.width = "0%";
    }
  }

  function startCockpit() {
    renderCockpit();
    pollCockpit();
  }

  async function pollCockpit() {
    if (cockpitTimer) {
      window.clearTimeout(cockpitTimer);
      cockpitTimer = null;
    }
    if (document.hidden) {
      scheduleCockpit(10000);
      return;
    }
    if (!health) {
      // A cold start or a short outage must not leave the dock offline forever.
      try {
        health = await api("/health");
        paintHealth();
      } catch (err) {
        renderCockpit();
        scheduleCockpit(10000);
        return;
      }
    }
    if (health.admin_enabled === false || cockpitJobsBlocked) {
      scheduleCockpit(15000);
      return;
    }
    const calls = [];
    calls.push(adminApi("/api/admin/jobs").then(function (value) {
      state.cockpitJobs = Array.isArray(value.jobs) ? value.jobs : [];
      state.cockpitJobsLoaded = true;
    }).catch(function (err) {
      if (err && (err.status === 401 || err.status === 403)) cockpitJobsBlocked = true;
    }));
    calls.push(refreshVolumeDetails(false));
    await Promise.allSettled(calls);
    sampleCockpit(cockpitJobState().current);
    renderCockpit();
    updateDownloadsBadge();
    // A finished job usually changes completion state or publishes docs, so
    // refresh the catalog now instead of waiting for the next idle poll.
    const activeJobs = cockpitJobState().active;
    const activeIds = activeJobs.map(function (job) { return job.id; });
    if (cockpitActiveIds) {
      const finished = cockpitActiveIds.some(function (id) {
        return activeIds.indexOf(id) === -1;
      });
      if (finished) scheduleCatalogRefresh(0);
    }
    cockpitActiveIds = activeIds;
    const active = activeJobs.length > 0 ||
      (admin.ready && (admin.jobs || []).some(isJobActive));
    scheduleCockpit(active ? 2000 : 15000);
  }

  function scheduleCockpit(delay) {
    if (cockpitTimer) window.clearTimeout(cockpitTimer);
    cockpitTimer = window.setTimeout(pollCockpit, delay);
  }

  function updateDownloadsBadge() {
    const badge = $("#downloadsBadge");
    if (!badge) return;
    const active = cockpitJobs().filter(isJobActive);
    if (!active.length) {
      badge.hidden = true;
      badge.textContent = "";
      badge.removeAttribute("title");
      return;
    }
    const running = active.filter(function (job) { return job.status === "running"; }).length;
    badge.hidden = false;
    badge.textContent = String(active.length);
    badge.title = fmtNum(active.length) + " " + t("active") + " · " + fmtNum(running) + " " + t("running");
  }

  function adminSetupChecklistHTML() {
    const volumes = Array.isArray(state.volumes) ? state.volumes : [];
    const index = (admin.status && admin.status.index) || {};
    const control = admin.control || {};
    const providers = (Array.isArray(control.providers) ? control.providers : []).filter(function (p) { return p.enabled !== false && p.id; });
    const tasks = control.tasks || {};
    const providerReady = providers.some(function (p) {
      return Array.isArray(p.models) && p.models.length > 0;
    }) || ["docs", "tags", "curator"].some(function (name) {
      return !!(tasks[name] && tasks[name].enabled);
    });
    const settings = admin.settings || {};
    const hf = settings.hf || {};
    const masterOn = !!(admin.sharing && (admin.sharing.master_enabled || admin.sharing.enabled));
    const steps = [
      {
        title: "Create a volume",
        done: volumes.length > 0,
        optional: false,
        text: "A volume is a folder Arca owns. Start with the archive root on the largest disk.",
        label: volumes.length ? "Manage volumes" : "Add a volume",
        goto: "volumes",
      },
      {
        title: "Connect Hugging Face",
        done: !!hf.token_set,
        optional: true,
        text: "Only needed for private or gated repositories. Public downloads work without a token.",
        label: hf.token_set ? "Review" : "Add a token",
        goto: "settings",
        page: "hf",
      },
      {
        title: "Choose an AI engine",
        done: providerReady,
        optional: false,
        text: "Ollama or any OpenAI-compatible endpoint writes documentation proposals and tags. Discovery fills the model list.",
        label: providerReady ? "Review" : "Configure",
        goto: "settings",
        page: "providers",
      },
      {
        title: "Turn on sharing",
        done: masterOn,
        optional: true,
        text: "Opt-in peer-to-peer sharing. Off by default; each item is opted in separately.",
        label: masterOn ? "Live sessions" : "Open settings",
        goto: masterOn ? "sharing" : "settings",
        page: masterOn ? "" : "sharing",
      },
      {
        title: "Add the first item",
        done: Number(index.items) > 0,
        optional: false,
        text: "Download from Hugging Face or a git repository, then import a folder you already have if you need it.",
        label: Number(index.items) > 0 ? "Add another" : "Open Downloads",
        goto: "download",
      },
    ];
    const rows = steps.map(function (step, position) {
      const badge = step.done
        ? '<span class="admin-badge ok">done</span>'
        : step.optional
          ? '<span class="admin-badge warn">optional</span>'
          : '<span class="admin-badge off">to do</span>';
      return '<div class="setup-step' + (step.done ? " is-done" : "") + '">' +
        '<span class="setup-index">' + (step.done ? "&#10003;" : String(position + 1)) + "</span>" +
        '<div class="setup-copy"><div class="admin-line"><strong>' + esc(step.title) + "</strong>" + badge + "</div>" +
        '<p class="panel-caption">' + esc(step.text) + "</p></div>" +
        '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="' + step.goto + '"' +
        (step.page ? ' data-settings-page="' + step.page + '"' : "") + ">" + esc(step.label) + "</button></div>";
    }).join("");
    return '<section class="panel setup-panel"><div class="panel-head"><h2>Setup</h2><span class="panel-note">' +
      fmtNum(steps.filter(function (step) { return step.done; }).length) + " of " + fmtNum(steps.length) + " complete</span></div>" +
      '<p class="panel-caption">Work down the list once. Steps marked optional can wait; nothing here changes the store silently.</p>' +
      '<div class="setup-list">' + rows + "</div></section>";
  }

  function adminOverviewHTML() {
    const s = admin.status || {};
    const index = s.index || {};
    const engine = s.engine || {};
    const summary = (s.jobs || admin.summary || {});
    const running = Array.isArray(summary.running) ? summary.running : [];
    const providers = (admin.control && admin.control.providers) || [];
    const providersHTML = providers.length
      ? providers.map(function (p) {
          return '<div class="admin-line"><span class="admin-dot ' + (p.enabled ? "on" : "off") + '"></span><code>' + esc(p.id) + "</code><span>" + esc(p.name || p.id) + "</span><span class=\"admin-muted\">" + esc(p.base_url) + "</span></div>";
        }).join("")
      : '<p class="panel-caption">No providers configured. Open <strong>Settings &gt; AI providers</strong> to add one.</p>';
    const activeHTML = running.length
      ? running.map(function (job) {
          const pct = jobProgressPct(job);
          return '<div class="admin-active">' +
            '<div class="admin-line"><strong>' + esc(jobDisplayTitle(job)) + '</strong><span class="admin-badge running">' + esc(job.stage || "running") + "</span></div>" +
            jobProgressBarHTML(job) +
            '<p class="panel-caption">' + esc(job.kind) + " · " + esc(jobProgressDetail(job) || pct + "%") + "</p>" +
            "</div>";
        }).join("")
      : '<div class="empty-files"><strong>No active jobs</strong><p>The queue is empty.</p></div>';
    return adminSetupChecklistHTML() + '<div class="admin-grid">' +
      '<section class="panel"><div class="panel-head"><h2>Store</h2><span class="panel-note">' + esc(s.version || "") + "</span></div>" +
      '<dl class="meta-list">' +
      '<div><dt>Items</dt><dd>' + fmtNum(index.items) + "</dd></div>" +
      '<div><dt>Complete</dt><dd>' + fmtNum(index.complete) + "</dd></div>" +
      '<div><dt>Bytes served</dt><dd>' + fmtBytes(index.bytes) + "</dd></div>" +
      '<div><dt>Index</dt><dd>' + esc(index.generated_at ? fmtDate(index.generated_at) : "—") + "</dd></div>" +
      '<div><dt>Admin status</dt><dd>' + (s.admin_enabled ? "enabled" : "disabled") + (s.admin_token_required ? " · token" : " · localhost") + "</dd></div>" +
      "</dl></section>" +
      '<section class="panel"><div class="panel-head"><h2>Engine</h2><span class="panel-note">native Rust</span></div>' +
      '<dl class="meta-list">' +
      '<div><dt>Mode</dt><dd><span class="admin-badge ok">built-in (Rust)</span></dd></div>' +
      '<div><dt>Reserve</dt><dd>' + esc(engine.reserve_gb == null ? "—" : engine.reserve_gb + " GB") + "</dd></div>" +
      '<div><dt>Downloads</dt><dd>' + esc(engine.download_jobs || "—") + " parallel</dd></div>" +
      "</dl></section>" +
      '<section class="panel"><div class="panel-head"><h2>Active work</h2><span class="panel-note">' + fmtNum(summary.queued || 0) + " queued</span></div>" + activeHTML + "</section>" +
      adminTrustSummaryHTML() +
      "</div>" +
      '<div class="admin-grid">' +
      '<section class="panel"><div class="panel-head"><h2>LLM engines</h2><button class="link-btn" type="button" data-admin-goto="settings" data-settings-page="providers">Configure</button></div>' + providersHTML +
      '<p class="panel-caption">Docs task: ' + (s.tasks_enabled && s.tasks_enabled.docs ? '<span class="admin-badge ok">enabled</span>' : '<span class="admin-badge warn">disabled</span>') +
      " · Pending proposals: " + fmtNum(s.proposals_pending) + " · Documents: " + fmtNum(s.docs) + "</p></section>" +
      '<section class="panel"><div class="panel-head"><h2>Quick actions</h2></div>' +
      '<div class="admin-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="volumes">' + esc(t("Manage volumes")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="download">' + esc(t("Add from the web")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="import">' + esc(t("Import from disk")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="operations">' + esc(t("Open plan")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="jobs">' + esc(t("Open jobs")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="docs">' + esc(t("Generate documentation")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-action="index">' + esc(t("Rebuild index")) + "</button>" +
      "</div>" +
      '<p class="panel-caption">Plan changes always require a preview and approval.</p></section>' +
      "</div>";
  }

  async function loadVolumeData(silent, keepNotice) {
    try {
      const data = await adminApi("/api/admin/volumes");
      admin.volumeData = data;
      admin.volumeError = "";
      if (Array.isArray(data.volumes)) {
        state.volumeDetails = data.volumes;
        state.volumeDetailsAt = Date.now();
        state.volumeDetailsError = "";
      }
      return data;
    } catch (err) {
      admin.volumeError = (err && err.message) || "Volume list unavailable";
      if (!silent) throw err;
      return null;
    }
  }

  async function loadSharingSummary() {
    try {
      const value = await adminApi("/api/admin/sharing/status");
      applySharingStatus(value.sharing || null);
    } catch (err) {
      /* The admin surface is optional for the public catalog: a disabled
         console or a missing token simply hides the sharing badges. */
    }
  }

  function applySharingStatus(status) {
    admin.sharing = status || null;
    const masterOn = !!(status && (status.master_enabled || status.enabled));
    if (headerP2P) headerP2P.hidden = !masterOn;
    const map = Object.create(null);
    const pausedMap = Object.create(null);
    const items = status && Array.isArray(status.items) ? status.items : [];
    items.forEach(function (item) {
      if (!item || !item.enabled) return;
      map[item.id] = {
        enabled: true,
        active: !!item.active,
        paused: !!item.paused,
        mode: item.mode || "auto",
      };
      if (item.paused) pausedMap[item.id] = true;
    });
    sharingItems = map;
    admin.sharingPaused = pausedMap;
    if (catalogLoaded) renderCatalog();
    const detailBadge = $("#detailSharingBadge");
    if (detailBadge && currentDetailId) {
      detailBadge.innerHTML = sharingBadgeHTML(currentDetailId);
    }
  }

  async function loadSettings() {
    try {
      const data = await adminApi("/api/admin/settings");
      admin.settings = data;
      admin.settingsError = "";
    } catch (err) {
      admin.settingsError = (err && err.message) || "Settings unavailable";
      throw err;
    }
  }

  async function loadSharingSettings() {
    if (admin.sharingSettingsLoading) return;
    admin.sharingSettingsLoading = true;
    try {
      const data = await adminApi("/api/admin/sharing/settings");
      if (!admin.sharingSettingsDirty && data && data.settings) {
        admin.sharingSettings = data.settings;
        admin.sharingSettingsDraft = data.settings.toml || "";
        admin.sharingSettingsDirty = false;
      }
      admin.sharingSettingsError = "";
    } catch (err) {
      admin.sharingSettingsError = (err && err.message) || "Sharing configuration unavailable";
    } finally {
      admin.sharingSettingsLoading = false;
    }
  }

  async function loadUpdateStatus(force) {
    if (admin.updateBusy) return;
    admin.updateBusy = true;
    admin.updateError = "";
    refreshUpdateCard();
    renderAdminUpdate();
    try {
      const data = await adminApi(force ? "/api/admin/update/check" : "/api/admin/update",
        force ? { method: "POST" } : undefined);
      admin.update = data || null;
    } catch (err) {
      admin.updateError = (err && err.message) || "Update check unavailable";
    } finally {
      admin.updateBusy = false;
      refreshUpdateCard();
      renderAdminUpdate();
    }
  }

  function updateSkippedVersion() {
    try {
      return window.localStorage.getItem(UPDATE_SKIP_KEY) || "";
    } catch (err) {
      return "";
    }
  }

  function renderAdminUpdate() {
    const host = $("#adminUpdate");
    if (!host) return;
    const update = admin.update;
    const latest = update && update.latest ? String(update.latest) : "";
    if (!update || !update.available || !latest || updateSkippedVersion() === latest) {
      host.hidden = true;
      host.innerHTML = "";
      return;
    }
    const asset = update.asset || null;
    host.hidden = false;
    host.innerHTML = '<div class="callout admin-notice admin-update">' +
      "<strong>Update available</strong>" +
      "<p>Arca " + esc(latest) + " is available. This instance runs " + esc(update.current || "") + ".</p>" +
      '<div class="admin-actions">' +
      '<a class="btn btn-primary btn-sm" href="' + esc(update.release_url || "") + '" target="_blank" rel="noopener noreferrer">View release</a>' +
      (asset ? '<a class="btn btn-ghost btn-sm" href="' + esc(asset.url || "") + '" target="_blank" rel="noopener noreferrer">Download for ' + esc(update.platform || "this platform") + "</a>" : "") +
      '<button class="link-btn" type="button" data-update-dismiss>Dismiss</button>' +
      "</div></div>";
  }

  function refreshUpdateCard() {
    const card = $("#updateCard");
    if (card) card.outerHTML = updateCardHTML();
  }

  function updateCardHTML() {
    const update = admin.update;
    const busy = admin.updateBusy;
    const error = admin.updateError || (update && update.error) || "";
    if (!update && !error) {
      return '<section class="panel update-card" id="updateCard"><div class="panel-head"><h2>Updates</h2><span class="panel-note">manual</span></div>' +
        '<div class="admin-loading"><div class="sk w40"></div><div class="sk w70"></div></div></section>';
    }
    const current = update && update.current ? String(update.current) : "";
    const latest = update && update.latest ? String(update.latest) : "";
    const available = !!(update && update.available);
    const stale = !!(update && update.stale);
    const platform = update && update.platform ? String(update.platform) : "";
    const asset = (update && update.asset) || null;
    const installer = (update && update.installer) || null;
    const releaseUrl = (update && update.release_url) || "";
    let status;
    if (available) {
      status = '<div class="callout admin-notice"><strong>Update available</strong><p>Arca ' +
        esc(latest) + " is available. This instance runs " + esc(current) + ".</p></div>";
    } else if (latest) {
      status = '<div class="update-state"><strong>Up to date</strong><p class="panel-caption">The latest published release is ' +
        esc(latest) + ".</p></div>";
    } else {
      status = '<div class="update-state"><strong>No release information</strong><p class="panel-caption">Arca has not read the GitHub release feed yet.</p></div>';
    }
    const errorHTML = error
      ? '<div class="callout admin-notice"><strong>' + (stale ? "Using the last cached result" : "Update check failed") +
        "</strong><p>" + esc(error) + "</p></div>"
      : "";
    const checked = update && update.checked_at
      ? new Date(update.checked_at).toLocaleString(uiLocale())
      : "never";
    const published = update && update.published_at
      ? new Date(update.published_at).toLocaleDateString(uiLocale())
      : "";
    const assetHTML = asset
      ? '<div class="admin-line"><strong>Platform asset</strong>' +
        '<a href="' + esc(asset.url || "") + '" target="_blank" rel="noopener noreferrer"><code>' + esc(asset.name || "") + "</code></a>" +
        '<span class="admin-muted">' + esc(fmtBytes(asset.size || 0)) + "</span></div>"
      : '<div class="admin-line"><strong>Platform asset</strong><span class="admin-muted">not published for this platform</span></div>';
    const checksumHTML = asset && asset.sha256_url
      ? '<div class="admin-line"><strong>SHA-256</strong><a href="' + esc(asset.sha256_url) + '" target="_blank" rel="noopener noreferrer"><code>' +
        esc(String(asset.name || "") + ".sha256") + "</code></a>" +
        (update.sums_url ? '<a href="' + esc(update.sums_url) + '" target="_blank" rel="noopener noreferrer"><code>SHA256SUMS</code></a>' : "") +
        "</div>"
      : "";
    const installerHTML = installer
      ? '<div class="admin-line"><strong>Installer</strong><a href="' + esc(installer.url || "") + '" target="_blank" rel="noopener noreferrer"><code>' +
        esc(installer.name || "") + "</code></a></div>"
      : "";
    const windows = platform.indexOf("windows") === 0;
    const stateDir = admin.settings && admin.settings.advanced
      ? String(admin.settings.advanced.state_dir || "")
      : "";
    const cacheFile = stateDir
      ? stateDir.replace(/[\\/]+$/, "") + (stateDir.indexOf("\\") !== -1 ? "\\" : "/") + "update.json"
      : "state/update.json";
    const verify = windows
      ? "<code>Get-FileHash .\\" + esc(asset ? asset.name : "arcad-<version>-x86_64-pc-windows-msvc.zip") + " -Algorithm SHA256</code>"
      : "<code>sha256sum -c " + esc(asset ? String(asset.name || "") + ".sha256" : "arcad-<version>-<target>.tar.gz.sha256") + "</code>";
    const guide = (asset || installer)
      ? '<div class="update-guide"><h3>Manual upgrade</h3>' +
        '<p class="panel-caption">Arca never downloads, replaces or runs the binary. Release assets are checksummed but not signed: verify the archive before running it.</p>' +
        '<ol class="update-steps">' +
        "<li>Download the platform asset and its SHA-256 sidecar.</li>" +
        "<li>Verify the archive with " + verify + ".</li>" +
        (windows
          ? "<li>Stop arcad, replace <code>arcad.exe</code> in its folder, and start it again. Configuration, volumes and state stay unchanged.</li>"
          : "<li>Stop arcad, extract the archive over the installed binary (or use the installer asset), and start it again. Configuration, volumes and state stay unchanged.</li>") +
        "</ol></div>"
      : "";
    return '<section class="panel update-card" id="updateCard">' +
      '<div class="panel-head"><h2>Updates</h2><span class="panel-note">manual - no self-update</span></div>' +
      status + errorHTML +
      '<div class="admin-line"><strong>Current version</strong><code>' + esc(current) + "</code></div>" +
      '<div class="admin-line"><strong>Latest release</strong>' + (latest ? "<code>" + esc(latest) + "</code>" : '<span class="admin-muted">unknown</span>') + "</div>" +
      (published ? '<div class="admin-line"><strong>Published</strong><span class="panel-caption">' + esc(published) + "</span></div>" : "") +
      '<div class="admin-line"><strong>Platform</strong><code>' + esc(platform) + "</code></div>" +
      '<div class="admin-line"><strong>Last check</strong><span class="panel-caption">' + esc(checked) + (stale ? ' - <span>cached result</span>' : "") + "</span></div>" +
      assetHTML + checksumHTML + installerHTML +
      '<div class="admin-actions">' +
      '<button class="btn btn-primary btn-sm" type="button" data-update-check' + (busy ? " disabled" : "") + ">" +
      (busy ? "Checking..." : "Check now") + "</button>" +
      (releaseUrl ? '<a class="btn btn-ghost btn-sm" href="' + esc(releaseUrl) + '" target="_blank" rel="noopener noreferrer">Open release page</a>' : "") +
      "</div>" +
      '<p class="panel-caption">The check reads the public GitHub release feed and caches the result for 24 hours in <code>' +
      esc(cacheFile) + "</code>. Offline checks keep the last known result.</p>" +
      guide +
      "</section>";
  }

  async function saveSharingSettings() {
    const settings = admin.sharingSettings;
    if (!settings || admin.sharingSettingsBusy || !admin.sharingSettingsDirty) return;
    admin.sharingSettingsBusy = true;
    admin.sharingSettingsError = "";
    admin.sharingSettingsNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/sharing/settings", {
        method: "PUT",
        body: { toml: admin.sharingSettingsDraft, base_sha256: settings.sha256 },
      });
      const saved = data.settings || {};
      admin.sharingSettings = {
        path: saved.path || settings.path,
        sha256: saved.sha256 || "",
        toml: saved.toml || admin.sharingSettingsDraft,
        restart_required: !!data.restart_required,
      };
      admin.sharingSettingsDraft = admin.sharingSettings.toml;
      admin.sharingSettingsDirty = false;
      admin.sharingSettingsNotice = "Saved. Restart arcad to apply the new [sharing] configuration." +
        (saved.backup ? " Backup: " + saved.backup : "");
      try {
        await loadSettings();
      } catch (err) {
        /* The raw block is saved; the structured view refreshes on the next load. */
      }
    } catch (err) {
      const conflict = err && err.status === 409;
      admin.sharingSettingsError = ((err && err.message) || "Cannot save the sharing configuration") +
        (conflict ? " Reload the settings, reapply your edits, then save again." : "");
    } finally {
      admin.sharingSettingsBusy = false;
      renderAdmin();
    }
  }

  async function reloadSharingSettings() {
    if (admin.sharingSettingsDirty) {
      const confirmed = await askConfirm({
        title: "Reload from disk?",
        message: "Discard the unsaved [sharing] changes and reload from disk?",
        confirmLabel: "Discard and reload",
        danger: true,
      });
      if (!confirmed) return;
    }
    admin.sharingSettingsDirty = false;
    admin.sharingSettingsError = "";
    admin.sharingSettingsNotice = "";
    admin.sharingSettingsLoading = true;
    renderAdmin();
    await loadSharingSettings();
    renderAdmin();
  }

  function sharingMagnetName(value) {
    const match = /[?&]dn=([^&]+)/i.exec(String(value || ""));
    if (!match) return "";
    try {
      return decodeURIComponent(match[1].replace(/\+/g, " "));
    } catch (err) {
      return match[1];
    }
  }

  function suggestSharingDownloadFields(fromMagnet) {
    const idField = $("#sharingDownloadId");
    const targetField = $("#sharingDownloadTarget");
    if (fromMagnet && idField && !String(idField.value || "").trim()) {
      const name = sharingMagnetName(admin.sharingDownloadMagnet);
      if (name) {
        admin.sharingDownloadId = downloadSlug(name);
        idField.value = admin.sharingDownloadId;
      }
    }
    if (targetField && !String(targetField.value || "").trim()) {
      const id = String((idField && idField.value) || admin.sharingDownloadId || "").trim();
      admin.sharingDownloadTarget = id ? "01_modelli/" + id : "";
      if (admin.sharingDownloadTarget) targetField.value = admin.sharingDownloadTarget;
    }
  }

  async function submitSharingDownload(event) {
    event.preventDefault();
    if (admin.sharingDownloadBusy) return;
    const magnetField = $("#sharingMagnet");
    const idField = $("#sharingDownloadId");
    const targetField = $("#sharingDownloadTarget");
    const magnet = (magnetField ? magnetField.value : admin.sharingDownloadMagnet).trim();
    const id = (idField ? idField.value : admin.sharingDownloadId).trim();
    let target = (targetField ? targetField.value : admin.sharingDownloadTarget).trim();
    admin.sharingDownloadMagnet = magnet;
    admin.sharingDownloadId = id;
    admin.sharingDownloadTarget = target;
    if (!magnet) {
      admin.sharingDownloadError = "Paste a magnet link or a 40-character info hash.";
      renderAdmin();
      return;
    }
    if (!id) {
      admin.sharingDownloadError = "Enter the item id to create.";
      renderAdmin();
      return;
    }
    if (!target) {
      target = "01_modelli/" + id;
      admin.sharingDownloadTarget = target;
    }
    admin.sharingDownloadBusy = true;
    admin.sharingDownloadError = "";
    admin.sharingDownloadNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/sharing/download", {
        method: "POST",
        body: { magnet: magnet, id: id, target: target },
      });
      const report = data.download || {};
      admin.sharingDownloadNotice = "Download started for " + (report.id || id) + " → " +
        (report.target || target) + " on volume " + (report.volume || "?") + ": " +
        fmtNum(report.metadata_bytes) + " metadata bytes, " + fmtNum(report.pieces) + " pieces, " +
        fmtNum(report.endpoints) + " endpoint(s).";
      admin.sharingDownloadMagnet = "";
      admin.sharingDownloadId = "";
      admin.sharingDownloadTarget = "";
      if (data.sharing) applySharingStatus(data.sharing);
      showToast("Sharing download started: " + (report.id || id));
      await refreshAdminData(true);
    } catch (err) {
      admin.sharingDownloadError = (err && err.message) || "Sharing download failed";
    } finally {
      admin.sharingDownloadBusy = false;
      renderAdmin();
    }
  }

  /* ------------------------------------------------------------------------
     Add & download wizard
     ------------------------------------------------------------------------ */

  function blankDownloadForm(volume) {
    return {
      source: "",
      kind: "auto",
      id: "",
      repo: "",
      revision: "main",
      variant: "",
      target: "",
      family: "",
      categoryPick: "",
      categoryCustom: "",
      tier: "core",
      format: "",
      role: "",
      size_gb: "",
      license: "",
      gated: false,
      redistributable: true,
      notes: "",
      tags: "",
      allow: "",
      ignore: "",
      selectPattern: "",
      selectCount: 0,
      selectExtra: "",
      selectSpread: true,
      force: false,
      volume: volume || "",
    };
  }

  const HF_HOST_RE = /(^|\.)huggingface\.co$/i;
  const OLLAMA_SITE_RE = /^(www\.)?ollama\.com$/i;
  const OLLAMA_REGISTRY_RE = /^registry\.ollama\.ai$/i;
  const GIT_HOST_RE = /(^|\.)(github\.com|gitlab\.com|bitbucket\.org|codeberg\.org|git\.sr\.ht)$/i;
  const WINDOWS_RESERVED_RE = /^(con|prn|aux|nul|conin\$|conout\$|clock\$)(\..*)?$/i;

  // Split the trailing `:tag` without confusing a registry host:port.
  function splitOllamaTag(value) {
    const raw = String(value || "");
    const colon = raw.lastIndexOf(":");
    const slash = raw.lastIndexOf("/");
    if (colon > slash && colon < raw.length - 1) {
      return { repo: raw.slice(0, colon), tag: raw.slice(colon + 1) };
    }
    return { repo: raw, tag: "" };
  }

  function ollamaSourceParts(repoPath, tag) {
    let repository = String(repoPath || "").trim().replace(/^\/+|\/+$/g, "");
    let revision = String(tag || "").trim();
    if (!repository) return { error: "The Ollama link has no model name." };
    const split = splitOllamaTag(repository);
    repository = split.repo;
    if (!revision && split.tag) revision = split.tag;
    if (!repository) return { error: "The Ollama link has no model name." };
    if (repository.indexOf("/") === -1) repository = "library/" + repository;
    if (/\s/.test(repository) || !/^[A-Za-z0-9][A-Za-z0-9._\/:-]*$/.test(repository)) {
      return { error: "This Ollama reference is not valid." };
    }
    return {
      repo: "ollama://" + repository,
      kind: "model",
      revision: revision,
      network: true,
      hf: false,
      git: false,
      ollama: true,
    };
  }

  /**
   * Accepts a Hugging Face link, an `org/model` shorthand, a git remote or an
   * Ollama reference and returns the canonical fields the manifest needs. A
   * leading sentence with a URL is deliberately rejected: silently choosing
   * one of several links would make the download unpredictable.
   */
  function downloadSourceParts(value, hint) {
    const raw = String(value == null ? "" : value).trim();
    if (!raw) return { error: "" };
    const kindHint = String(hint || "auto").toLowerCase();
    let candidate = raw;
    if (/^hf\.co\//i.test(candidate)) candidate = "https://huggingface.co/" + candidate.slice(6);
    if (/^huggingface\.co\//i.test(candidate)) candidate = "https://" + candidate;

    if (/^ollama:\/\//i.test(candidate)) {
      return ollamaSourceParts(candidate.replace(/^ollama:\/\//i, ""), "");
    }

    if (/^https?:\/\//i.test(candidate)) {
      let url;
      try {
        url = new URL(candidate);
      } catch (err) {
        return { error: "This link is not a valid URL." };
      }
      const host = url.hostname.toLowerCase();
      if (OLLAMA_SITE_RE.test(host) || OLLAMA_REGISTRY_RE.test(host)) {
        let repository = url.pathname;
        let tag = "";
        const parts = repository.split("/").filter(Boolean);
        if (parts[0] === "v2") {
          const index = parts.indexOf("manifests");
          if (index < 2 || index === parts.length - 1) {
            return { error: "This registry link needs /manifests/<tag>." };
          }
          tag = parts.slice(index + 1).join("/");
          repository = parts.slice(1, index).join("/");
        } else {
          repository = parts.join("/");
        }
        return ollamaSourceParts(repository, tag);
      }
      if (HF_HOST_RE.test(host)) {
        const parts = url.pathname.split("/").filter(Boolean);
        let kind = kindHint === "dataset" ? "dataset" : "model";
        if (parts[0] === "datasets") {
          kind = "dataset";
          parts.shift();
        } else if (parts[0] === "spaces") {
          return { error: "Hugging Face Spaces are not supported: Arca stores models, datasets and git repositories." };
        } else if (parts[0] === "models") {
          parts.shift();
        }
        if (parts.length < 2) {
          return { error: "The link must contain the organisation and repository, for example huggingface.co/Qwen/Qwen3-8B." };
        }
        const repo = parts[0] + "/" + parts[1];
        let revision = "";
        if (parts[2] === "tree" || parts[2] === "blob" || parts[2] === "resolve") {
          // The revision is exactly the first segment after the verb. A file
          // path (blob/main/model.gguf) must not become "main/model.gguf".
          revision = parts[3] || "";
        }
        return { repo: repo, kind: kind, revision: revision, network: true, hf: true, git: false };
      }
      return { repo: candidate, kind: "git", revision: "", network: false, hf: false, git: true };
    }

    if (/^(git@|ssh:\/\/|git:\/\/|git\+)/i.test(raw)) {
      return { repo: raw, kind: "git", revision: "", network: false, hf: false, git: true };
    }
    const bareHost = /^(www\.)?(github\.com|gitlab\.com|bitbucket\.org|codeberg\.org|git\.sr\.ht)\//i.exec(raw);
    if (bareHost) {
      return { repo: "https://" + raw, kind: "git", revision: "", network: false, hf: false, git: true };
    }
    if (/\.git(?:[#?].*)?$/i.test(raw)) {
      return { repo: raw, kind: "git", revision: "", network: false, hf: false, git: true };
    }

    if (/^[A-Za-z0-9][A-Za-z0-9._-]*:[A-Za-z0-9][A-Za-z0-9._-]*$/.test(raw)) {
      return ollamaSourceParts(raw, "");
    }
    const repo = raw.replace(/^\/+|\/+$/g, "");
    if (/\s/.test(repo) || !/^[A-Za-z0-9][A-Za-z0-9._-]*\/[A-Za-z0-9][A-Za-z0-9._-]*$/.test(repo)) {
      return { error: "Paste a Hugging Face link, an org/model, a git repository URL or an Ollama reference." };
    }
    if (kindHint === "git") {
      return { repo: "https://github.com/" + repo, kind: "git", revision: "", network: false, hf: false, git: true };
    }
    return {
      repo: repo,
      kind: kindHint === "dataset" ? "dataset" : "model",
      revision: "",
      network: true,
      hf: true,
      git: false,
    };
  }

  function downloadSlug(value) {
    let slug = String(value || "")
      .toLowerCase()
      .replace(/^https?:\/\//, "")
      .replace(/^git@/, "")
      .replace(/\.git$/i, "")
      .replace(/[^a-z0-9._-]+/g, "-")
      .replace(/^[^a-z0-9]+|[^a-z0-9]+$/g, "");
    if (!slug) slug = "item";
    if (WINDOWS_RESERVED_RE.test(slug)) slug += "-item";
    return slug.slice(0, 72).replace(/[^a-z0-9]+$/g, "") || "item";
  }

  function downloadRepoParts(repo) {
    let raw = String(repo || "").trim()
      .replace(/^git@([^:]+):/i, "https://$1/")
      .replace(/\.git$/i, "")
      .replace(/[?#].*$/, "");
    if (/^ollama:\/\//i.test(raw)) {
      const rest = raw.replace(/^ollama:\/\//i, "").replace(/^\/+|\/+$/g, "");
      const parts = rest.split("/").filter(Boolean);
      const tail = parts.length ? parts[parts.length - 1] : "";
      const org = parts.length > 1 ? parts[parts.length - 2] : "";
      return { org: org, tail: tail, repo: parts.join("/") };
    }
    const parts = [];
    if (/^[a-z]+:\/\//i.test(raw)) {
      try {
        const url = new URL(raw);
        parts.push.apply(parts, url.pathname.split("/").filter(Boolean));
      } catch (err) {
        raw = raw.replace(/^[a-z]+:\/\//i, "");
      }
    }
    if (!parts.length) {
      raw.split("/").filter(Boolean).forEach(function (part) { parts.push(part); });
    }
    const tail = parts.length ? parts[parts.length - 1] : "";
    const org = parts.length > 1 ? parts[parts.length - 2] : "";
    return { org: org, tail: tail, repo: org ? org + "/" + tail : tail };
  }

  function downloadRepoKey(repo) {
    return downloadRepoParts(repo).repo.toLowerCase();
  }

  function downloadIdFor(repo, kind) {
    const parts = downloadRepoParts(repo);
    return downloadSlug(parts.tail || parts.repo || "item");
  }

  function downloadManifestItems() {
    const plan = admin.download.plan || {};
    const manifest = plan.manifest || {};
    return Array.isArray(manifest.items) ? manifest.items : [];
  }

  function downloadUniqueId(repo, kind) {
    const base = downloadIdFor(repo, kind);
    const items = downloadManifestItems();
    const key = downloadRepoKey(repo);
    const sameSource = items.filter(function (item) {
      return item && item.repo && downloadRepoKey(item.repo) === key;
    });
    if (sameSource.length) return sameSource[0].id;
    const used = Object.create(null);
    items.forEach(function (item) { if (item && item.id) used[item.id] = true; });
    if (!used[base]) return base;
    const parts = downloadRepoParts(repo);
    const stem = (parts.org ? parts.org + "-" : "") + parts.tail;
    let candidate = downloadSlug(stem);
    let suffix = 2;
    while (used[candidate]) {
      candidate = downloadSlug(stem + "-" + suffix);
      suffix += 1;
    }
    return candidate;
  }

  function downloadCategoryFor(item) {
    if (!item) return "";
    const declared = String(item.category || "").trim();
    if (declared) return declared;
    const match = /^01_modelli\/([^/]+)\/[^/]+$/.exec(String(item.target || ""));
    return match ? match[1] : "";
  }

  function downloadCategories() {
    const seen = Object.create(null);
    downloadManifestItems().forEach(function (item) {
      if (!item || item.kind === "dataset" || item.kind === "git") return;
      const category = downloadCategoryFor(item);
      if (category) seen[category] = true;
    });
    return Object.keys(seen).sort();
  }

  function selectedDownloadCategory(form) {
    const pick = String(form.categoryPick || "").trim();
    return pick === "__custom" ? String(form.categoryCustom || "").trim() : pick;
  }

  function cleanDownloadCategory(value) {
    const category = String(value || "").trim().replace(/^\/+|\/+$/g, "");
    if (!category) return "";
    const parts = category.split("/");
    for (let i = 0; i < parts.length; i++) {
      if (!/^[A-Za-z0-9._-]+$/.test(parts[i]) || parts[i] === "." || parts[i] === "..") {
        return null;
      }
    }
    return category;
  }

  function downloadTargetFor(id, kind, category) {
    if (kind === "git") return "03_software/" + id;
    if (kind === "dataset") return "02_dataset/" + id;
    const clean = String(category || "").trim().replace(/^\/+|\/+$/g, "");
    return "01_modelli/" + (clean ? clean + "/" : "") + id;
  }

  function suggestDownloadIdentity() {
    const form = admin.download.form;
    const parsed = downloadSourceParts(form.source, form.kind);
    if (parsed.error || !parsed.repo) return;
    const kind = parsed.kind === "git" ? "git" :
      (form.kind === "auto" ? (parsed.kind || "model") : form.kind);
    const id = downloadUniqueId(parsed.repo, kind);
    const category = selectedDownloadCategory(form);
    const target = downloadTargetFor(id, kind, category);
    const previousId = admin.download.autoId;
    const previousTarget = admin.download.autoTarget;
    if (!String(form.id || "").trim() || form.id === previousId) {
      form.id = id;
      admin.download.autoId = id;
      const field = $("#downloadId");
      if (field && (!field.value.trim() || field.value === previousId)) field.value = id;
    }
    if (!String(form.target || "").trim() || form.target === previousTarget) {
      form.target = target;
      admin.download.autoTarget = target;
      const field = $("#downloadTarget");
      if (field && (!field.value.trim() || field.value === previousTarget)) field.value = target;
    }
  }

  function setDownloadField(id, value) {
    const field = $("#" + id);
    if (field) field.value = value == null ? "" : String(value);
  }

  function applyDownloadSource() {
    const form = admin.download.form;
    const parsed = downloadSourceParts(form.source, form.kind);
    if (parsed.error) {
      admin.download.error = parsed.error;
      return false;
    }
    if (!parsed.repo) {
      if (!String(form.source || "").trim()) {
        if (!form.id || form.id === admin.download.autoId) form.id = "";
        if (!form.target || form.target === admin.download.autoTarget) form.target = "";
        admin.download.autoId = "";
        admin.download.autoTarget = "";
        admin.download.lastSource = "";
        admin.download.inspect = null;
      }
      admin.download.error = "";
      return true;
    }
    const source = String(form.source || "").trim();
    const changed = source !== admin.download.lastSource;
    admin.download.lastSource = source;
    form.repo = parsed.repo;
    setDownloadField("downloadRepo", parsed.repo);
    if (changed) {
      // A new source is a new intent: never keep a revision, gated flag or
      // size/licence estimate picked for the previous repository.
      form.revision = parsed.revision || "";
      setDownloadField("downloadRevision", form.revision);
      if (parsed.kind) {
        form.kind = parsed.kind;
        const field = $("#downloadKind");
        if (field) field.value = parsed.kind;
      }
      form.gated = false;
      form.size_gb = "";
      form.license = "";
      form.format = "";
      form.variant = "";
      admin.download.autoSize = "";
      admin.download.inspectVariant = "";
      const gated = $("#downloadGated");
      if (gated) gated.checked = false;
      setDownloadField("downloadSize", "");
      setDownloadField("downloadLicense", "");
      setDownloadField("downloadFormat", "");
      admin.download.inspect = null;
      admin.download.preview = null;
      admin.download.pending = null;
      admin.download.stale = false;
    }
    admin.download.error = "";
    suggestDownloadIdentity();
    markDownloadStale();
    return true;
  }

  function normaliseManifestRepoField() {
    const field = $("#manifestRepo");
    if (!field) return;
    const kindField = $("#manifestKind");
    const parsed = downloadSourceParts(field.value, kindField ? kindField.value : "model");
    if (parsed.error) {
      showToast(parsed.error);
      return;
    }
    if (!parsed.repo) return;
    if (parsed.repo !== field.value.trim()) {
      field.value = parsed.repo;
      showToast("Repository normalised to " + parsed.repo);
    }
    if (kindField) {
      if (parsed.git) kindField.value = "git";
      else if (parsed.kind === "dataset" && kindField.value === "model") kindField.value = "dataset";
      else if (parsed.kind === "model" && kindField.value === "auto") kindField.value = "model";
    }
    if (parsed.revision) {
      const revision = $("#manifestRevision");
      if (revision && (!revision.value.trim() || revision.value.trim() === "main")) revision.value = parsed.revision;
    }
  }

  function rememberDownloadField(target) {
    const key = target && target.dataset ? target.dataset.downloadField : "";
    if (!key) return;
    const form = admin.download.form;
    form[key] = target.type === "checkbox" ? !!target.checked : target.value;
    if (key === "source" || key === "kind" || key === "volume") admin.download.inspect = null;
    if (key === "volume") admin.download.volume = String(target.value || "");
    markDownloadStale();
  }

  function syncDownloadForm() {
    const root = $("#downloadForm");
    if (!root) return;
    const fields = root.querySelectorAll("[data-download-field]");
    for (let i = 0; i < fields.length; i++) {
      const field = fields[i];
      const key = field.dataset.downloadField;
      if (!key) continue;
      admin.download.form[key] = field.type === "checkbox" ? !!field.checked : field.value;
    }
  }

  function refreshDownloadCategoryField() {
    const form = admin.download.form;
    const field = $("#downloadCategoryCustomField");
    if (field) field.hidden = String(form.categoryPick || "") !== "__custom";
  }

  function refreshDownloadTarget() {
    const form = admin.download.form;
    const category = cleanDownloadCategory(selectedDownloadCategory(form));
    if (category === null) return;
    const parsed = downloadSourceParts(form.source, form.kind);
    let kind = String(form.kind || "auto");
    if (parsed.git) kind = "git";
    else if (kind === "auto") kind = parsed.kind || "model";
    if (kind !== "git" && kind !== "dataset" && kind !== "model") kind = "model";
    let id = String(form.id || "").trim();
    if (!id || id === admin.download.autoId) {
      id = downloadUniqueId(parsed.repo || form.repo, kind);
      form.id = id;
      const idField = $("#downloadId");
      if (idField) idField.value = id;
    }
    const target = downloadTargetFor(id, kind, category);
    if (!String(form.target || "").trim() || form.target === admin.download.autoTarget) {
      form.target = target;
      admin.download.autoTarget = target;
      const field = $("#downloadTarget");
      if (field) field.value = target;
    }
    markDownloadStale();
  }

  function markDownloadStale() {
    if (!admin.download.preview && !admin.download.pending) return;
    admin.download.stale = true;
    const buttons = document.querySelectorAll("[data-download-apply]");
    for (let i = 0; i < buttons.length; i++) buttons[i].disabled = true;
    const note = $("#downloadPreviewState");
    if (note) note.textContent = t("The form changed after the review: review it again before applying.");
  }

  function downloadItemFromForm(requireIdentity) {
    const form = admin.download.form;
    const parsed = downloadSourceParts(form.source, form.kind);
    let repo = String(form.repo || "").trim();
    if (!repo) repo = parsed.repo || "";
    let kind = String(form.kind || "auto");
    if (parsed.git) kind = "git";
    else if (kind === "auto") kind = parsed.kind || "model";
    if (kind !== "git" && kind !== "dataset" && kind !== "model") kind = "model";
    if (!repo) return { error: "Paste a source or enter the repository." };
    if (kind !== "git" && repo.indexOf("/") === -1) {
      return { error: "A Hugging Face repository must use the org/model form." };
    }
    const category = cleanDownloadCategory(selectedDownloadCategory(form));
    if (category === null) {
      return { error: "Category may only contain letters, numbers, dot, hyphen, underscore or path separators." };
    }
    const autoId = downloadUniqueId(repo, kind);
    const autoTarget = downloadTargetFor(autoId, kind, category);
    let id = String(form.id || "").trim();
    let target = String(form.target || "").trim();
    if (!id || id === admin.download.autoId) id = autoId;
    if (!target || target === admin.download.autoTarget) target = downloadTargetFor(id, kind, category);
    if (!id || !target) return { error: "Enter an item id and a target folder." };
    const existing = downloadManifestItems().find(function (item) { return item && item.id === id; });
    if (existing && (!existing.repo || downloadRepoKey(existing.repo) !== downloadRepoKey(repo))) {
      return {
        error: "Item id " + id + " already belongs to " + (existing.repo || "another item") +
          ". Choose a different id or edit the existing entry in the manifest.",
        conflictId: id,
      };
    }
    if (/^([A-Za-z]:[\\/]|[\\/])/.test(target) ||
        target.split(/[\\/]/).some(function (part) { return part === ".."; })) {
      return { error: "The target folder must stay inside the volume: use a relative path without '..'." };
    }
    const item = {
      id: id,
      kind: kind,
      repo: repo,
      revision: kind === "git" ? (String(form.revision || "").trim() || "main") :
        (String(form.revision || "").trim() || parsed.revision || "main"),
      variant: String(form.variant || "").trim(),
      target: target,
      family: String(form.family || "").trim(),
      category: category,
      tier: String(form.tier || "core"),
      format: String(form.format || "").trim(),
      role: String(form.role || "").trim(),
      size_gb: Math.max(0, Number(form.size_gb) || 0),
      license: String(form.license || "").trim(),
      gated: isTrue(form.gated),
      redistributable: !!form.redistributable,
      notes: String(form.notes || "").trim(),
      tags: splitManifestList(form.tags),
    };
    const allow = splitManifestList(form.allow);
    if (allow.length) item.allow = allow;
    const ignore = splitManifestList(form.ignore);
    if (ignore.length) item.ignore = ignore;
    const pattern = String(form.selectPattern || "").trim();
    if (pattern) {
      item.select = {
        pattern: pattern,
        count: Math.max(0, Math.round(Number(form.selectCount) || 0)),
        spread: !!form.selectSpread,
        extra: splitManifestList(form.selectExtra),
      };
    }
    return { item: item, parsed: parsed, autoId: autoId, autoTarget: autoTarget };
  }

  function downloadVolumeInfo(id) {
    const volumes = (admin.download.plan && admin.download.plan.volumes) || [];
    return volumes.find(function (volume) { return volume.id === id; }) || null;
  }

  async function fetchDownloadPlan(volume) {
    const suffix = volume ? "?volume=" + encodeURIComponent(volume) : "";
    const data = await adminApi("/api/admin/manifest" + suffix);
    admin.download.plan = data;
    admin.download.volume = data.volume ? data.volume.id : volume;
    admin.download.form.volume = admin.download.volume;
    return data;
  }

  async function loadDownloadPlan(volume, force) {
    if (admin.download.planLoading) return;
    const selected = volume != null ? volume : (admin.download.volume || "");
    if (!force && admin.download.plan &&
        ((admin.download.plan.volume && admin.download.plan.volume.id) === selected || !selected)) {
      return;
    }
    admin.download.planLoading = true;
    try {
      await fetchDownloadPlan(selected);
      admin.download.error = "";
    } catch (err) {
      if (!admin.download.plan) admin.download.error = (err && err.message) || "Cannot load the volumes";
    } finally {
      admin.download.planLoading = false;
      renderAdmin();
    }
  }

  function applyDownloadInspectInfo(info) {
    if (!info) return;
    const form = admin.download.form;
    if (info.repo) {
      form.repo = info.repo;
      setDownloadField("downloadRepo", info.repo);
    }
    if (info.kind) {
      form.kind = info.kind === "git" ? "git" : info.kind;
      setDownloadField("downloadKind", form.kind);
    }
    if (info.revision_requested) {
      form.revision = info.revision_requested;
      setDownloadField("downloadRevision", info.revision_requested);
    }
    if (info.license && !String(form.license || "").trim()) {
      form.license = info.license;
      setDownloadField("downloadLicense", info.license);
    }
    if (info.format && !String(form.format || "").trim()) {
      form.format = info.format;
      setDownloadField("downloadFormat", info.format);
    }
    if (info.family && !String(form.family || "").trim()) {
      form.family = info.family;
      setDownloadField("downloadFamily", info.family);
    }
    form.gated = isTrue(info.gated);
    const gated = $("#downloadGated");
    if (gated) gated.checked = form.gated;
    if (info.suggested_size_gb != null) {
      // Re-inspecting after a variant change must refresh the estimate without
      // overwriting a size the operator typed by hand.
      const autoSize = admin.download.autoSize;
      if (!String(form.size_gb || "").trim() || String(form.size_gb) === String(autoSize)) {
        form.size_gb = info.suggested_size_gb;
        admin.download.autoSize = String(info.suggested_size_gb);
        setDownloadField("downloadSize", info.suggested_size_gb);
      }
    }
  }

  async function inspectDownload() {
    if (admin.download.busy) return;
    syncDownloadForm();
    if (!applyDownloadSource()) {
      renderAdmin();
      return;
    }
    const form = admin.download.form;
    const built = downloadItemFromForm(false);
    if (built.error) {
      admin.download.error = built.error;
      renderAdmin();
      return;
    }
    const volume = String(form.volume || admin.download.volume || "").trim();
    if (!volume) {
      admin.download.error = "Choose a volume first.";
      renderAdmin();
      return;
    }
    admin.download.busy = true;
    admin.download.phase = "inspect";
    admin.download.error = "";
    admin.download.notice = "";
    renderAdmin();
    try {
      let info;
      if (built.item.kind === "git") {
        info = {
          network: false,
          kind: "git",
          repo: built.item.repo,
          message: "Git repository: Arca will clone it during the download job.",
        };
      } else {
        info = await adminApi("/api/admin/manifest/inspect", {
          method: "POST",
          body: { volume: volume, item: built.item },
        });
      }
      admin.download.inspect = info;
      admin.download.inspectVariant = built.item.variant || "";
      applyDownloadInspectInfo(info);
      suggestDownloadIdentity();
      admin.download.notice = info && info.network
        ? "Source inspected at commit " + (info.commit ? info.commit.slice(0, 12) : "unknown") + "."
        : "Source accepted. Review the fields and add it to the manifest.";
      markDownloadStale();
    } catch (err) {
      admin.download.inspect = null;
      admin.download.inspectVariant = "";
      admin.download.error = (err && err.message) || "Inspection failed";
    } finally {
      admin.download.busy = false;
      admin.download.phase = "";
      renderAdmin();
    }
  }

  async function reviewDownload() {
    if (admin.download.busy) return;
    syncDownloadForm();
    if (!applyDownloadSource()) {
      renderAdmin();
      return;
    }
    const form = admin.download.form;
    const volume = String(form.volume || admin.download.volume || "").trim();
    if (!volume) {
      admin.download.error = "Choose a volume first.";
      renderAdmin();
      return;
    }
    const info = downloadVolumeInfo(volume);
    if (info && info.read_only) {
      admin.download.error = "Volume " + volume + " is read-only: choose a writable volume.";
      renderAdmin();
      return;
    }
    const built = downloadItemFromForm(true);
    if (built.error) {
      admin.download.error = built.error;
      renderAdmin();
      return;
    }
    form.id = built.item.id;
    form.target = built.item.target;
    form.repo = built.item.repo;
    form.kind = built.item.kind;
    admin.download.busy = true;
    admin.download.phase = "preview";
    admin.download.error = "";
    admin.download.notice = "";
    admin.download.stale = false;
    renderAdmin();
    try {
      let item = built.item;
      const inspected = admin.download.inspect;
      const inspectVariant = admin.download.inspectVariant || "";
      const variantChanged = String(item.variant || "") !== inspectVariant;
      if (item.kind !== "git" &&
          (!inspected || !inspected.repo || downloadRepoKey(inspected.repo) !== downloadRepoKey(item.repo) || variantChanged)) {
        admin.download.phase = "inspect";
        updateDownloadPhase();
        try {
          const info = await adminApi("/api/admin/manifest/inspect", {
            method: "POST",
            body: { volume: volume, item: item },
          });
          admin.download.inspect = info;
          admin.download.inspectVariant = item.variant || "";
          applyDownloadInspectInfo(info);
          const rebuilt = downloadItemFromForm(true);
          if (!rebuilt.error) item = rebuilt.item;
        } catch (inspectErr) {
          admin.download.inspect = null;
          admin.download.inspectVariant = "";
        }
        admin.download.phase = "preview";
        updateDownloadPhase();
      }
      const preview = await adminApi("/api/admin/manifest/preview", {
        method: "POST",
        body: { volume: volume, action: "upsert", item: item },
      });
      admin.download.preview = preview;
      admin.download.pending = { volume: volume, action: "upsert", item: item };
      admin.download.stale = false;
      admin.download.error = preview && preview.ok ? "" : "The preview found problems: fix them and review again.";
      if (preview && preview.ok) {
        admin.download.notice = preview.will_replace
          ? "Review ready: this will update the existing item " + item.id + ". Nothing has been saved yet."
          : "Review ready: the manifest change is shown below. Nothing has been saved yet.";
      }
    } catch (err) {
      admin.download.preview = null;
      admin.download.pending = null;
      admin.download.error = (err && err.message) || "Preview failed";
    } finally {
      admin.download.busy = false;
      admin.download.phase = "";
      renderAdmin();
      const panel = $("#downloadPreviewPanel");
      if (panel) panel.scrollIntoView({ behavior: "smooth", block: "start" });
    }
  }

  async function applyDownload(withJob) {
    const preview = admin.download.preview;
    const pending = admin.download.pending;
    if (!preview || !pending || !preview.ok) return;
    if (admin.download.busy) return;
    if (admin.download.stale) {
      admin.download.error = "The form changed after the review: review it again before applying.";
      renderAdmin();
      return;
    }
    const volume = pending.volume;
    const itemId = pending.item.id;
    const readable = downloadVolumeInfo(volume);
    if (readable && readable.read_only) {
      admin.download.error = "Volume " + volume + " is read-only.";
      renderAdmin();
      return;
    }
    if (preview.will_replace) {
      const confirmed = await askConfirm({
        title: "Replace the existing item?",
        message: "Item " + itemId + " already exists on volume " + volume +
          ". The manifest entry will be updated and the existing files stay on disk." +
          "\n\nContinue?",
        confirmLabel: "Replace item",
        danger: true,
      });
      if (!confirmed) return;
    }
    admin.download.busy = true;
    admin.download.phase = "apply";
    admin.download.error = "";
    admin.download.notice = "";
    admin.download.job = null;
    renderAdmin();
    try {
      await adminApi("/api/admin/manifest/apply", {
        method: "POST",
        body: Object.assign({}, pending, {
          base_sha256: preview.base_sha256,
          confirm_replace: !!preview.will_replace,
        }),
      });
      admin.download.preview = null;
      admin.download.pending = null;
      admin.download.inspect = null;
      admin.download.stale = false;
      const form = admin.download.form;
      const force = !!form.force;
      admin.download.notice = "Added " + itemId + " to the manifest on volume " + volume + ".";
      if (withJob) {
        try {
          const data = await adminApi("/api/admin/jobs", {
            method: "POST",
            body: {
              kind: "download",
              item_ids: [itemId],
              params: { volume: volume, force: force },
            },
          });
          admin.download.job = (data && data.job) || null;
          admin.download.notice = "Added " + itemId + " to the manifest and queued download job " +
            ((admin.download.job && admin.download.job.id) || "") + ".";
          showToast("Download queued");
        } catch (jobErr) {
          admin.download.error = "Added " + itemId + " to the manifest, but the download could not be queued: " +
            ((jobErr && jobErr.message) || "unknown error");
        }
      }
      admin.download.form = blankDownloadForm(volume);
      admin.download.autoId = "";
      admin.download.autoTarget = "";
      admin.download.autoSize = "";
      admin.download.inspectVariant = "";
      admin.download.lastSource = "";
      try {
        await fetchDownloadPlan(volume);
      } catch (err) {
        /* the manifest change is already applied; the plan refreshes later */
      }
      try {
        await loadCatalog();
      } catch (err) {
        /* the catalog refreshes with the server interval */
      }
    } catch (err) {
      if (err && err.status === 409) {
        admin.download.preview = null;
        admin.download.pending = null;
        admin.download.stale = false;
        admin.download.error = err.data && err.data.error === "replace_required"
          ? "The item already exists: review again and confirm the replacement."
          : "The manifest changed on disk after the review: review again for a fresh preview.";
      } else {
        admin.download.error = (err && err.message) || "Cannot apply the manifest change";
      }
    } finally {
      admin.download.busy = false;
      admin.download.phase = "";
      renderAdmin();
    }
  }

  async function resetDownload() {
    if (admin.download.busy) return;
    if (admin.download.preview || admin.download.pending) {
      const confirmed = await askConfirm({
        title: "Clear the review?",
        message: "Discard this review and clear the form?",
        confirmLabel: "Discard review",
        danger: true,
      });
      if (!confirmed) return;
    }
    const volume = admin.download.volume;
    admin.download.form = blankDownloadForm(volume);
    admin.download.inspect = null;
    admin.download.preview = null;
    admin.download.pending = null;
    admin.download.stale = false;
    admin.download.autoId = "";
    admin.download.autoTarget = "";
    admin.download.lastSource = "";
    admin.download.error = "";
    admin.download.notice = "";
    admin.download.job = null;
    renderAdmin();
  }

  function handleDownloadAction(action) {
    if (action === "inspect") inspectDownload();
    else if (action === "review") reviewDownload();
    else if (action === "apply-run") applyDownload(true);
    else if (action === "apply-only") applyDownload(false);
    else if (action === "reset") resetDownload();
    else if (action === "reload") loadDownloadPlan(admin.download.volume, true);
  }

  function downloadInspectHTML() {
    const info = admin.download.inspect;
    if (!info) return "";
    return '<section class="panel"><div class="panel-head"><h2>Source preview</h2><span class="panel-note">read-only</span></div>' +
      manifestInspectHTML(info) + "</section>";
  }

  function downloadPreviewHTML() {
    const preview = admin.download.preview;
    if (!preview) return "";
    const diff = preview.diff || {};
    const added = diff.added || [];
    const changed = diff.changed || [];
    const errors = preview.errors || [];
    const warnings = preview.warnings || [];
    const selections = preview.selections || [];
    const pending = admin.download.pending || {};
    const item = pending.item || {};
    const readOnly = !!(downloadVolumeInfo(pending.volume) && downloadVolumeInfo(pending.volume).read_only);
    const disabled = admin.download.busy || admin.download.stale || !preview.ok || readOnly;
    const replacing = !!preview.will_replace;
    const changes = changed.map(function (entry) {
      const fields = (entry.fields || []).map(function (field) {
        return field.field + ": " + manifestValue(field.from) + " → " + manifestValue(field.to);
      }).join(" · ");
      return '<div class="admin-line"><strong>' + esc(entry.id) + "</strong><span>" +
        esc(fields || "changed fields") + "</span></div>";
    }).join("");
    const selected = selections.map(function (info) {
      if (!info.network) {
        return '<div class="admin-line"><strong>' + esc(info.id || item.id) + '</strong><span>' +
          esc(info.message || "no file preview") + "</span></div>";
      }
      return '<div class="admin-line"><strong>' + esc(info.id || item.id) + "</strong><span>" +
        esc(info.commit ? info.commit.slice(0, 12) : "") + " · " + fmtNum(info.selected_files) +
        " files · " + esc(info.selected_human || "0 B") + "</span></div>";
    }).join("");
    return '<section class="panel" id="downloadPreviewPanel"><div class="panel-head"><h2>Review the new item</h2>' +
      '<span class="panel-note">' + (preview.ok ? "ready" : "needs fixes") + "</span></div>" +
      '<dl class="meta-list">' +
      "<div><dt>Volume</dt><dd>" + esc(pending.volume || "—") + "</dd></div>" +
      "<div><dt>Item</dt><dd><code>" + esc(item.id || "—") + "</code> · " + esc(item.kind || "model") + "</dd></div>" +
      "<div><dt>Repository</dt><dd>" + esc(item.repo || "—") + "</dd></div>" +
      "<div><dt>Category</dt><dd>" + esc(item.category || "—") + "</dd></div>" +
      "<div><dt>Target</dt><dd><code>" + esc(item.target || "—") + "</code></dd></div>" +
      "<div><dt>Declared size</dt><dd>" + esc(item.size_gb == null ? "—" : item.size_gb + " GB") + "</dd></div>" +
      "<div><dt>License</dt><dd>" + esc(item.license || "not declared") + (item.gated ? " · gated" : "") + "</dd></div>" +
      "</dl>" +
      (replacing ? '<div class="callout admin-notice"><strong>Existing manifest entry</strong><p>This review updates the manifest entry <code>' +
        esc(item.id || "") + '</code> instead of creating a second one. It does not copy files; any files already on disk stay where they are.</p></div>' : "") +
      (added.length ? '<p class="panel-caption"><strong>Added:</strong> ' + esc(added.join(", ")) + "</p>" : "") +
      changes + selected +
      (errors.length ? '<div class="callout admin-notice"><strong>Errors</strong><p>' + esc(errors.join(" · ")) + "</p></div>" : "") +
      (warnings.length ? '<div class="callout admin-notice"><strong>Warnings</strong><p>' + esc(warnings.join(" · ")) + "</p></div>" : "") +
      downloadBusyHTML(admin.download.phase) +
      '<div class="admin-actions">' +
      '<button class="btn btn-primary" type="button" data-download-action="apply-run" data-download-apply' + (disabled ? " disabled" : "") + ">" +
        (replacing ? "Update &amp; download" : "Add &amp; download") + "</button>" +
      '<button class="btn btn-ghost" type="button" data-download-action="apply-only" data-download-apply' + (disabled ? " disabled" : "") + ">" +
        (replacing ? "Update list" : "Add to list") + "</button>" +
      '<button class="btn btn-ghost" type="button" data-download-action="reset">Cancel</button>' +
      "</div>" +
      (!preview.ok ? '<p class="panel-caption">Fix the errors above, then review again. Nothing was saved.</p>' : "") +
      (readOnly ? '<p class="panel-caption">The volume is read-only: apply is disabled.</p>' : "") +
      '<p class="panel-caption" id="downloadPreviewState">' +
      (admin.download.stale ? "The form changed after the review: review it again before applying." :
        "Base: " + esc((preview.base_sha256 || "").slice(0, 12)) + " · nothing has been saved yet") +
      "</p></section>";
  }

  function downloadVariantFieldHTML() {
    const form = admin.download.form;
    const info = admin.download.inspect;
    const variants = info && Array.isArray(info.variants) ? info.variants : [];
    if (!variants.length) {
      return '<label class="field"><span>Ollama platform</span><input class="form-input" id="downloadVariant" data-download-field="variant" value="' +
        esc(form.variant) + '" spellcheck="false" placeholder="automatic or linux/arm64"></label>';
    }
    const current = String(form.variant || "");
    const options = ['<option value=""' + (current ? "" : " selected") + ">Automatic (prefer linux/amd64)</option>"];
    variants.forEach(function (entry) {
      const platform = [entry.os, entry.architecture, entry.variant].filter(Boolean).join("/");
      const label = (platform || "manifest") + " · " + fmtBytes(entry.total_bytes) + (entry.selected ? " · selected" : "");
      options.push('<option value="' + esc(entry.digest) + '"' + (current === entry.digest ? " selected" : "") + ">" +
        esc(label) + "</option>");
    });
    return '<label class="field"><span>Ollama platform</span><select class="form-input" id="downloadVariant" data-download-field="variant">' +
      options.join("") + "</select></label>";
  }

  function downloadFormHTML() {
    const plan = admin.download.plan || {};
    const form = admin.download.form;
    const volumes = Array.isArray(plan.volumes) ? plan.volumes : [];
    const volumeOptions = volumes.map(function (volume) {
      const disabled = volume.read_only ? " disabled" : "";
      const selected = volume.id === (form.volume || admin.download.volume) ? " selected" : "";
      return '<option value="' + esc(volume.id) + '"' + selected + disabled + ">" + esc(volume.id) +
        (volume.read_only ? " (read-only)" : "") + "</option>";
    }).join("");
    const kindOption = function (value, label) {
      return '<option value="' + value + '"' + (String(form.kind || "auto") === value ? " selected" : "") + ">" +
        esc(label) + "</option>";
    };
    const tierOption = function (value) {
      return '<option value="' + value + '"' + (String(form.tier || "core") === value ? " selected" : "") + ">" +
        esc(value) + "</option>";
    };
    const categories = downloadCategories();
    const pick = String(form.categoryPick || "");
    const categoryOptions = ['<option value="">No category</option>']
      .concat(categories.map(function (category) {
        return '<option value="' + esc(category) + '"' + (pick === category ? " selected" : "") + ">" +
          esc(category) + "</option>";
      }))
      .concat(['<option value="__custom"' + (pick === "__custom" ? " selected" : "") + ">Custom…</option>"])
      .join("");
    return '<form id="downloadForm" autocomplete="off">' +
      (volumes.length ? "" :
        '<div class="callout admin-notice"><strong>No volume configured</strong>' +
        "<p>A download needs a writable volume. Add one now; arcad must be restarted before the volume appears here.</p>" +
        '<button class="btn btn-primary btn-sm" type="button" data-volume-add>Add volume</button></div>') +
      '<div class="admin-form-grid">' +
      '<label class="field wide"><span>Source</span>' +
      '<input class="form-input" id="downloadSource" data-download-field="source" value="' + esc(form.source) +
      '" spellcheck="false" placeholder="https://huggingface.co/Qwen/Qwen3-8B · https://ollama.com/library/qwen3 · https://github.com/org/repo"></label>' +
      '<label class="field"><span>Volume</span><select class="form-input" id="downloadVolume" data-download-field="volume">' + volumeOptions + "</select></label>" +
      '<label class="field"><span>Type</span><select class="form-input" id="downloadKind" data-download-field="kind">' +
      kindOption("auto", "Auto-detect") + kindOption("model", "Model") + kindOption("dataset", "Dataset") + kindOption("git", "Git repository") +
      "</select></label>" +
      '<label class="field"><span>Item id</span><input class="form-input" id="downloadId" data-download-field="id" value="' +
      esc(form.id) + '" spellcheck="false" placeholder="qwen3-8b"></label>' +
      '<label class="field"><span>Category</span><select class="form-input" id="downloadCategoryPick" data-download-field="categoryPick">' +
      categoryOptions + "</select></label>" +
      '<label class="field wide" id="downloadCategoryCustomField"' + (pick === "__custom" ? "" : " hidden") + '><span>Custom category</span>' +
      '<input class="form-input" id="downloadCategoryCustom" data-download-field="categoryCustom" value="' + esc(form.categoryCustom) +
      '" spellcheck="false" placeholder="vision"></label>' +
      "</div>" +
      '<details class="doc-details"><summary>Advanced fields</summary><div class="admin-form-grid">' +
      '<label class="field"><span>Revision</span><input class="form-input" id="downloadRevision" data-download-field="revision" value="' +
      esc(form.revision) + '" placeholder="main"></label>' +
      downloadVariantFieldHTML() +
      '<label class="field wide"><span>Repository</span><input class="form-input" id="downloadRepo" data-download-field="repo" value="' +
      esc(form.repo) + '" spellcheck="false" placeholder="Qwen/Qwen3-8B"></label>' +
      '<label class="field wide"><span>Target folder</span><input class="form-input" id="downloadTarget" data-download-field="target" value="' +
      esc(form.target) + '" spellcheck="false" placeholder="01_modelli/qwen3-8b"></label>' +
      '<label class="field"><span>Family</span><input class="form-input" id="downloadFamily" data-download-field="family" value="' + esc(form.family) + '"></label>' +
      '<label class="field"><span>Tier</span><select class="form-input" id="downloadTier" data-download-field="tier">' +
      tierOption("core") + tierOption("extended") + tierOption("optional") + "</select></label>" +
      '<label class="field"><span>Size (GB)</span><input class="form-input" type="number" min="0" step="0.000001" id="downloadSize" data-download-field="size_gb" value="' +
      esc(form.size_gb) + '"></label>' +
      '<label class="field"><span>License</span><input class="form-input" id="downloadLicense" data-download-field="license" value="' + esc(form.license) + '"></label>' +
      '<label class="field"><span>Format</span><input class="form-input" id="downloadFormat" data-download-field="format" value="' +
      esc(form.format) + '" placeholder="safetensors"></label>' +
      '<div class="field wide"><span>Flags</span>' +
      '<label class="checkline"><input type="checkbox" id="downloadGated" data-download-field="gated"' + (form.gated ? " checked" : "") + "> Gated repository</label>" +
      '<label class="checkline"><input type="checkbox" id="downloadRedistributable" data-download-field="redistributable"' + (form.redistributable ? " checked" : "") + "> Redistributable</label></div>" +
      '<label class="field"><span>Role</span><input class="form-input" id="downloadRole" data-download-field="role" value="' + esc(form.role) + '"></label>' +
      '<label class="field"><span>Tags</span><input class="form-input" id="downloadTags" data-download-field="tags" value="' + esc(form.tags) + '" placeholder="chat, italian"></label>' +
      '<label class="field wide"><span>Notes</span><textarea class="form-input" id="downloadNotes" data-download-field="notes" rows="2">' + esc(form.notes) + "</textarea></label>" +
      '<label class="field"><span>Allow patterns</span><textarea class="form-input" id="downloadAllow" data-download-field="allow" rows="2" spellcheck="false">' + esc(form.allow) + "</textarea></label>" +
      '<label class="field"><span>Ignore patterns</span><textarea class="form-input" id="downloadIgnore" data-download-field="ignore" rows="2" spellcheck="false">' + esc(form.ignore) + "</textarea></label>" +
      '<label class="field"><span>Selection pattern</span><input class="form-input" id="downloadSelectPattern" data-download-field="selectPattern" value="' +
      esc(form.selectPattern) + '" placeholder="train-*.parquet"></label>' +
      '<label class="field"><span>Selection count (0 = all)</span><input class="form-input" type="number" min="0" step="1" id="downloadSelectCount" data-download-field="selectCount" value="' +
      esc(form.selectCount) + '"></label>' +
      '<label class="field"><span>Extra selection patterns</span><input class="form-input" id="downloadSelectExtra" data-download-field="selectExtra" value="' +
      esc(form.selectExtra) + '" placeholder="*.json, tokenizer*"></label>' +
      '<label class="checkline"><input type="checkbox" id="downloadSelectSpread" data-download-field="selectSpread"' + (form.selectSpread ? " checked" : "") + "> Spread the matches</label>" +
      '<label class="checkline"><input type="checkbox" id="downloadForce" data-download-field="force"' + (form.force ? " checked" : "") + "> Force a new download if the item is already complete</label>" +
      "</div></details>" +
      downloadBusyHTML(admin.download.phase) +
      '<div class="admin-actions">' +
      '<button class="btn btn-primary" type="submit"' + (admin.download.busy ? " disabled" : "") + ">Review &amp; add</button>" +
      '<button class="btn btn-ghost" type="button" data-download-action="reset"' + (admin.download.busy ? " disabled" : "") + ">Reset</button>" +
      "</div>" +
      '<p class="form-note">Arca fetches the repository metadata, builds a manifest preview and checks budget, licenses and locks. Nothing is written until you approve the review.</p>' +
      "</form>";
  }

  function downloadPhaseText(phase) {
    if (phase === "inspect") return "Contacting the source and reading the file list…";
    if (phase === "preview") return "Building the manifest preview…";
    if (phase === "apply") return "Writing the manifest change…";
    return "";
  }

  function downloadBusyHTML(phase) {
    const text = downloadPhaseText(phase);
    return '<div class="download-busy" role="status"' + (text ? "" : " hidden") + ">" +
      '<span class="spinner" aria-hidden="true"></span>' +
      '<span data-download-phase>' + esc(t(text)) + "</span></div>";
  }

  function updateDownloadPhase() {
    const text = downloadPhaseText(admin.download.phase);
    $$(".download-busy").forEach(function (box) {
      box.hidden = !text;
      const label = box.querySelector("[data-download-phase]");
      if (label) label.textContent = t(text);
    });
  }

  function adminDownloadHTML() {
    const d = admin.download;
    const notice = d.error
      ? '<div class="callout admin-notice"><strong>Add &amp; download</strong><p>' + esc(d.error) + "</p></div>"
      : d.notice
        ? '<div class="callout admin-notice"><strong>Add &amp; download</strong><p>' + esc(d.notice) + "</p></div>"
        : "";
    if (!d.plan) {
      const busy = downloadBusyHTML(d.phase);
      if (d.error) {
        return notice + busy + '<div class="empty-files"><strong>Volumes unavailable</strong><p>Use Refresh to retry.</p>' +
          '<button class="btn btn-ghost btn-sm" type="button" data-download-action="reload">Retry</button></div>';
      }
      return notice + busy + '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    }
    const job = d.job;
    const jobHTML = job
      ? '<section class="panel"><div class="panel-head"><h2>Download queued</h2><span class="panel-note">' +
        esc(job.status || "queued") + "</span></div>" +
        '<div class="admin-line"><strong>' + esc(job.id || "") + "</strong><span>" + esc(jobDisplayTitle(job) || "download") +
        '</span><button class="link-btn" type="button" data-admin-goto="jobs">Open jobs &amp; queue</button></div>' +
        '<p class="panel-caption">The job is in the queue below. Pause, resume, cancel or read its log from <strong>Jobs &amp; queue</strong>.</p></section>'
      : "";
    const plan = d.plan;
    const manifestItems = (plan.manifest && plan.manifest.items) || [];
    const volume = plan.volume || {};
    return notice + jobHTML +
      '<div class="admin-grid two">' +
      '<section class="panel"><div class="panel-head"><h2>Add a model, dataset or repository</h2><span class="panel-note">' +
      esc(volume.id || "") + (volume.read_only ? " · read-only" : "") + "</span></div>" +
      '<p class="panel-caption">Paste a Hugging Face model or dataset link, an Ollama model link, or a git repository URL. The normal path is guided: inspect, review the manifest diff, then choose whether to download now.</p>' +
      '<p class="panel-caption">The JSON manifest box remains available under <strong>Admin &gt; Plan &gt; Manifest</strong> for bulk edits.</p>' +
      downloadFormHTML() +
      "</section>" +
      '<section class="panel"><div class="panel-head"><h2>How it works</h2><span class="panel-note">safe by default</span></div>' +
      '<ol class="steps-list">' +
      '<li><span class="step-index">1</span><div><strong>Inspect</strong><p>The Hugging Face API reports the commit, licence, gated flag and a size estimate. Ollama links resolve the manifest and its platform variants. Git repositories skip the network estimate.</p></div></li>' +
      '<li><span class="step-index">2</span><div><strong>Review</strong><p>Arca computes the manifest diff and the budget impact. Nothing is written before you confirm.</p></div></li>' +
      '<li><span class="step-index">3</span><div><strong>Add</strong><p><strong>Add &amp; download</strong> writes the manifest entry and queues a job. <strong>Add to list</strong> writes only the manifest entry: nothing is copied.</p></div></li>' +
      '<li><span class="step-index">4</span><div><strong>Verify</strong><p>The job downloads and verifies each file; only then is a lock written. A manifest entry alone is not downloaded content.</p></div></li>' +
      "</ol>" +
      '<p class="panel-caption">Manifest entries: <strong>' + fmtNum(manifestItems.length) + '</strong>.</p>' +
      '<p class="panel-caption">Use <button class="link-btn" type="button" data-admin-goto="manifest">Plan &gt; Manifest</button> to edit or remove them.</p></section>' +
      "</div>" +
      downloadInspectHTML() +
      downloadPreviewHTML();
  }

  function sessionDetailHTML(progress) {
    const peers = Array.isArray(progress.peer_details) ? progress.peer_details : [];
    const endpoints = Array.isArray(progress.endpoint_details) ? progress.endpoint_details : [];
    if (!peers.length && !endpoints.length) {
      return '<p class="panel-caption">No peer or endpoint detail yet.</p>';
    }
    const peerRows = peers.map(function (peer) {
      return '<div class="table-detail-line"><code>' + esc(peer.addr) + "</code><span>" +
        esc(peer.state || "—") + " · " + fmtNum(peer.blocks_verified) + " blocks · quality " +
        fmtNum(peer.quality) + (peer.peer_choking ? " · choking us" : "") + "</span></div>";
    }).join("");
    const endpointRows = endpoints.map(function (endpoint) {
      return '<div class="table-detail-line"><code>' + esc(endpoint.addr) + "</code><span>" +
        esc(endpoint.source || "—") + "</span></div>";
    }).join("");
    return '<details class="table-details"><summary>' + fmtNum(peers.length) + " peer detail · " +
      fmtNum(endpoints.length) + " endpoint detail</summary>" +
      (peerRows ? "<strong>Peers</strong>" + peerRows : "") +
      (endpointRows ? "<strong>Known endpoints</strong>" + endpointRows : "") +
      "</details>";
  }

  function sharingModeLabel(mode) {
    const value = String(mode || "auto");
    return value.charAt(0).toUpperCase() + value.slice(1);
  }

  function sharingButton(action, id, label, tone, disabled) {
    const off = !!admin.sharingBusy || !!disabled;
    return '<button class="btn btn-ghost btn-sm' + (tone ? " " + tone : "") + '" type="button" data-sharing-action="' +
      esc(action) + '"' + (id ? ' data-sharing-id="' + esc(id) + '"' : "") + (off ? " disabled" : "") + ">" +
      esc(label) + "</button>";
  }

  function sharingLink(action, id, label, danger, mode, disabled) {
    return '<button class="link-btn' + (danger ? " danger" : "") + '" type="button" data-sharing-action="' +
      esc(action) + '"' + (id ? ' data-sharing-id="' + esc(id) + '"' : "") +
      (mode ? ' data-sharing-mode="' + esc(mode) + '"' : "") +
      (admin.sharingBusy || disabled ? " disabled" : "") + ">" + esc(label) + "</button>";
  }

  async function setSharingMaster(enabled) {
    if (admin.sharingBusy) return;
    const s = admin.sharing || {};
    const sessions = Array.isArray(s.sessions) ? s.sessions : [];
    const active = sessions.filter(function (session) { return !session.finished; }).length;
    if (!enabled && active > 0) {
      const confirmed = await askConfirm({
        title: "Turn off peer-to-peer sharing?",
        message: "This stops " + fmtNum(active) + " active session" + (active === 1 ? "" : "s") +
          ". Partial downloads stay on disk and resumable. Item opt-ins are preserved.\n\nContinue?",
        confirmLabel: "Turn off sharing",
        danger: true,
      });
      if (!confirmed) {
        renderAdmin();
        return;
      }
    }
    admin.sharingBusy = "master";
    admin.sharingError = "";
    admin.sharingNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/sharing/master", {
        method: "POST",
        body: { enabled: !!enabled },
      });
      if (data && data.sharing) applySharingStatus(data.sharing);
      const message = enabled
        ? "Peer-to-peer sharing enabled. No session starts by itself."
        : data && data.timed_out
          ? "Peer-to-peer sharing disabled; some sessions are still stopping."
          : "Peer-to-peer sharing disabled.";
      admin.sharingNotice = message;
      showToast(message, enabled ? "success" : data && data.timed_out ? "error" : "success");
      await refreshAdminData(true);
    } catch (err) {
      admin.sharingError = (err && err.message) || "Cannot change the global sharing switch";
      showToast(admin.sharingError, "error");
    } finally {
      admin.sharingBusy = "";
      renderAdmin();
    }
  }

  async function shareAction(action, id, mode) {
    if (admin.sharingBusy) return;
    if (action === "metrics") {
      admin.sharingBusy = "metrics";
      admin.sharingError = "";
      admin.sharingNotice = "";
      renderAdmin();
      try {
        admin.sharingMetrics = await adminText("/api/admin/sharing/metrics");
        admin.sharingNotice = "OpenMetrics refreshed.";
      } catch (err) {
        admin.sharingError = (err && err.message) || "Cannot load sharing metrics";
      } finally {
        admin.sharingBusy = "";
        renderAdmin();
      }
      return;
    }

    const targetId = String(id || "").trim();
    if (action === "enable" && !targetId && !String(admin.sharingId || "").trim()) {
      admin.sharingError = "Enter an item id to opt in.";
      renderAdmin();
      return;
    }
    if (action === "cancel") {
      const confirmed = await askConfirm({
        title: "Cancel the selected sessions?",
        message: "Cancel the selected sharing sessions? Partial downloads stay resumable.",
        confirmLabel: "Cancel sessions",
        cancelLabel: "Keep running",
        danger: true,
      });
      if (!confirmed) return;
    }
    if (action === "disable" && targetId && sharingItems[targetId] && sharingItems[targetId].active) {
      const confirmed = await askConfirm({
        title: "Opt out and stop?",
        message: "Opt out " + targetId + " and stop its sharing session?",
        confirmLabel: "Opt out",
        danger: true,
      });
      if (!confirmed) return;
    }
    const paths = {
      enable: "/api/admin/sharing/enable",
      disable: "/api/admin/sharing/disable",
      start: "/api/admin/sharing/start",
      stop: "/api/admin/sharing/stop",
      pause: "/api/admin/sharing/pause",
      cancel: "/api/admin/sharing/cancel",
      resume: "/api/admin/sharing/resume",
      backfill: "/api/admin/sharing/backfill",
      reprobe: "/api/admin/sharing/reachability/reprobe",
      cleanup: "/api/admin/sharing/reachability/cleanup",
    };
    if (!paths[action]) return;

    const body = {};
    const pausedIds = action === "pause"
      ? (targetId ? [targetId] : Object.keys(sharingItems).filter(function (key) { return sharingItems[key].active; }))
      : [];
    if (action === "enable") {
      body.id = targetId || String(admin.sharingId || "").trim();
      body.mode = String(mode || admin.sharingMode || "auto");
    } else if (action === "disable") {
      body.id = targetId || String(admin.sharingId || "").trim();
    } else if (targetId) {
      if (action === "backfill") body.ids = [targetId];
      else body.id = targetId;
    }

    admin.sharingBusy = action;
    admin.sharingError = "";
    admin.sharingNotice = "";
    renderAdmin();
    const send = function (payload) {
      return adminApi(paths[action], { method: "POST", body: payload });
    };
    try {
      let data;
      try {
        data = await send(body);
      } catch (err) {
        if (action !== "enable" || !err || err.status !== 409 || !err.data ||
            err.data.error !== "license_ack_required") {
          throw err;
        }
        const info = err.data.item || {};
        const warnings = Array.isArray(info.warnings) ? info.warnings : [];
        const details = warnings.length ? "\n\n" + warnings.join("\n") : "";
        const confirmed = await askConfirm({
          title: "Confirm the licence risk",
          message: "Sharing " + body.id + " may conflict with its license or access terms." + details +
            "\n\nConfirm that you have the right to redistribute this item?",
          confirmLabel: "Confirm and enable",
          danger: true,
        });
        if (!confirmed) {
          admin.sharingError = "Opt-in cancelled: the license risk was not accepted.";
          return;
        }
        body.accept_license_risk = true;
        data = await send(body);
      }
      if (action === "pause" && Number(data.paused || 0) > 0) {
        pausedIds.forEach(function (key) { admin.sharingPaused[key] = true; });
      } else if (action === "start" || action === "resume" || action === "stop" || action === "cancel") {
        if (targetId) delete admin.sharingPaused[targetId];
        else admin.sharingPaused = Object.create(null);
      } else if (action === "enable" || action === "disable") {
        delete admin.sharingPaused[body.id];
      }
      let message = "";
      if (action === "start" || action === "resume") {
        const results = Array.isArray(data.results) ? data.results : [];
        const failed = results.filter(function (result) { return !result.started; });
        if (failed.length) {
          message = failed.map(function (result) {
            return result.id + ": " + (result.error || "not started");
          }).join("; ");
        } else if (results.length) {
          message = (action === "resume" ? "Resumed " : "Started ") + results.length + " session" +
            (results.length === 1 ? "" : "s") + ".";
        }
      } else if (action === "enable") {
        message = "Opted in " + body.id + " (" + body.mode + ").";
        admin.sharingId = "";
      } else if (action === "disable") {
        message = "Opted out " + (body.id || "item") + ".";
      } else if (action === "stop") {
        message = "Stop requested for " + fmtNum(data.stopped || 0) + " session(s).";
      } else if (action === "pause") {
        message = "Pause requested for " + fmtNum(data.paused || 0) + " session(s).";
      } else if (action === "cancel") {
        message = "Cancel requested for " + fmtNum(data.cancelled || 0) + " session(s).";
      } else if (action === "backfill") {
        const summary = data.backfill || {};
        message = "Backfill: " + fmtNum(summary.processed || 0) + " processed · " +
          fmtNum(summary.derived || 0) + " derived · " + fmtNum(summary.reused || 0) + " reused · " +
          fmtNum(summary.errors || 0) + " errors.";
      } else if (action === "reprobe") {
        message = "Reachability reprobe queued for " + fmtNum(data.reprobed || 0) + " session(s).";
      } else if (action === "cleanup") {
        message = "Reachability cleanup queued for " + fmtNum(data.cleaned || 0) + " session(s).";
      }
      if (data.sharing) applySharingStatus(data.sharing);
      if (message) admin.sharingNotice = message;
      await refreshAdminData(true);
    } catch (err) {
      admin.sharingError = (err && err.message) || "Sharing action failed";
    } finally {
      admin.sharingBusy = "";
      renderAdmin();
    }
  }

  function trustNoticeHTML() {
    if (admin.trustError) {
      return '<div class="callout admin-notice"><strong>' + esc(t("Trust")) + '</strong><p data-no-i18n>' +
        esc(admin.trustError) + "</p></div>";
    }
    if (admin.trustNotice) {
      return '<div class="callout admin-notice"><strong>' + esc(t("Trust")) + '</strong><p data-no-i18n>' +
        esc(admin.trustNotice) + "</p></div>";
    }
    return "";
  }

  function trustActionButton(action, id, label, tone, disabled, restore) {
    const off = !!admin.trustBusy || !!disabled;
    return '<button class="btn btn-ghost btn-sm' + (tone ? " " + tone : "") +
      '" type="button" data-trust-action="' + esc(action) + '" data-trust-id="' + esc(id) + '"' +
      (restore ? ' data-trust-restore="true"' : "") + (off ? " disabled" : "") + ">" +
      esc(t(label)) + "</button>";
  }

  function trustKeyActionButton(action, keyId, label, danger) {
    return '<button class="link-btn' + (danger ? " danger" : "") + '" type="button" data-trust-key-action="' +
      esc(action) + '" data-trust-key-id="' + esc(keyId) + '"' +
      (admin.trustBusy ? " disabled" : "") + ">" + esc(t(label)) + "</button>";
  }

  function adminTrustSummaryHTML() {
    const trust = admin.trust;
    if (!trust) {
      if (admin.trustError) {
        return '<section class="panel"><div class="panel-head"><h2>' + esc(t("Trust")) + "</h2></div>" +
          '<div class="empty-files"><strong>' + esc(t("Trust status unavailable")) + "</strong><p>" +
          esc(admin.trustError) + "</p></div></section>";
      }
      return '<section class="panel"><div class="panel-head"><h2>' + esc(t("Trust")) + "</h2></div>" +
        '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div></div></section>';
    }
    const counts = trust.counts || {};
    const mode = String(trust.mode || "local_only");
    return '<section class="panel"><div class="panel-head"><h2>' + esc(t("Trust")) +
      '</h2><span class="panel-note" data-no-i18n>' + esc(mode) + "</span></div>" +
      '<dl class="meta-list">' +
      '<div><dt>' + esc(t("Keys")) + "</dt><dd>" + fmtNum(trust.keys) + " · " +
      esc(t("Active keys")) + " " + fmtNum(trust.active_keys) + " · " +
      esc(t("retired")) + " " + fmtNum(trust.retired_keys) + " · " +
      esc(t("revoked")) + " " + fmtNum(trust.revoked_keys) + "</dd></div>" +
      '<div><dt>' + esc(t("Verified")) + "</dt><dd>" + fmtNum(counts.verified) + "</dd></div>" +
      '<div><dt>' + esc(t("Unsigned")) + "</dt><dd>" + fmtNum(counts.unsigned) + "</dd></div>" +
      '<div><dt>' + esc(t("Unverified")) + "</dt><dd>" + fmtNum(counts.unverified) + "</dd></div>" +
      '<div><dt>' + esc(t("Blocked")) + "</dt><dd>" + fmtNum(counts.revoked) + " " + esc(t("revoked")) +
      " · " + fmtNum(counts.retired) + " " + esc(t("retired")) +
      " · " + fmtNum(counts.tampered) + " " + esc(t("tampered")) +
      " · " + fmtNum(counts.quarantined) + " " + esc(t("quarantined")) + "</dd></div>" +
      '<div><dt>' + esc(t("Checked at")) + "</dt><dd>" + esc(trust.checked_at ? fmtDate(trust.checked_at) : "—") +
      ' <span class="admin-muted" data-no-i18n>' + esc(t("checked live, not persisted")) + "</span></dd></div>" +
      "</dl>" +
      '<p class="warning">' + esc(mode === "local_only"
        ? t("Trust mode local_only keeps unsigned items readable locally; wide and untrusted sharing stay gated.")
        : t("Strict trust modes require a trusted publisher signature; unsigned or untrusted items are hidden from public routes.")) +
      "</p></section>";
  }

  function adminTrustDetailHTML() {
    const trust = admin.trust;
    const notice = trustNoticeHTML();
    if (!trust) {
      return notice + adminTrustSummaryHTML();
    }
    const counts = trust.counts || {};
    const lifecycle = Array.isArray(trust.key_lifecycle) ? trust.key_lifecycle : [];
    const items = Array.isArray(trust.items) ? trust.items : [];
    const keyRows = lifecycle.map(function (entry) {
      const keyId = String(entry.key_id || "");
      const state = String(entry.state || "unknown");
      const scopes = Array.isArray(entry.scopes) && entry.scopes.length
        ? entry.scopes.join(", ")
        : "—";
      const expiry = entry.not_after || entry.revocation_effective || "—";
      const actions = [];
      if (entry.active) {
        actions.push(trustKeyActionButton("retire", keyId, "Retire", false));
        actions.push(trustKeyActionButton("revoke", keyId, "Revoke", true));
      }
      return "<tr>" +
        '<td><code data-no-i18n>' + esc(keyId) + "</code>" +
        (entry.name ? '<div class="admin-muted" data-no-i18n>' + esc(entry.name) + "</div>" : "") + "</td>" +
        '<td><span class="admin-badge ' + (entry.active ? "ok" : state === "revoked" || state === "retired" ? "error" : "warn") +
        '" data-no-i18n>' + esc(keyStateLabel(state)) + "</span>" +
        (entry.overlap ? ' <span class="admin-badge warn" data-no-i18n>' + esc(t("overlap")) + "</span>" : "") + "</td>" +
        '<td data-no-i18n>' + esc(scopes) + "</td>" +
        '<td>' + esc(expiry === "—" ? "—" : fmtDate(expiry)) + "</td>" +
        '<td>' + actions.join(" ") + "</td>" +
        "</tr>";
    }).join("");
    const itemRows = items.map(function (item) {
      const id = String(item.item_id || "");
      const state = String(item.state || "unknown");
      const actions = [
        trustActionButton("verify", id, "Re-verify", "", admin.trustBusy, false),
      ];
      if (item.blocked_at || state === "quarantined") {
        actions.push(trustActionButton("recover", id, "Recover", "", admin.trustBusy, false));
        actions.push(trustActionButton("recover", id, "Recover and restore", "danger", admin.trustBusy, true));
      }
      return "<tr>" +
        "<td><strong data-no-i18n>" + esc(id) + "</strong>" +
        (item.blocked_at ? '<div class="admin-muted">' + esc(t("blocked")) + " " + esc(fmtDate(item.blocked_at)) + "</div>" : "") +
        "</td>" +
        '<td><span class="admin-badge ' + trustStateClass(state) + '" data-no-i18n>' + esc(trustStateLabel(state)) + "</span></td>" +
        '<td data-no-i18n><code>' + esc(String(item.reason || "—")) + "</code></td>" +
        '<td data-no-i18n>' + esc(item.key_id ? String(item.key_id) : "—") + "</td>" +
        '<td>' + esc(item.checked_at ? fmtDate(item.checked_at) : "—") + "</td>" +
        '<td>' + actions.join(" ") + "</td>" +
        "</tr>";
    }).join("");
    const countsLine =
      '<div class="admin-grid">' +
      adminTrustSummaryHTML() +
      '<section class="panel"><div class="panel-head"><h2>' + esc(t("Item counts")) + "</h2></div>" +
      '<dl class="meta-list">' +
      '<div><dt>' + esc(t("Verified")) + "</dt><dd>" + fmtNum(counts.verified) + "</dd></div>" +
      '<div><dt>' + esc(t("Unsigned")) + "</dt><dd>" + fmtNum(counts.unsigned) + "</dd></div>" +
      '<div><dt>' + esc(t("Unverified")) + "</dt><dd>" + fmtNum(counts.unverified) + "</dd></div>" +
      '<div><dt>' + esc(t("Revoked")) + "</dt><dd>" + fmtNum(counts.revoked) + "</dd></div>" +
      '<div><dt>' + esc(t("Retired")) + "</dt><dd>" + fmtNum(counts.retired) + "</dd></div>" +
      '<div><dt>' + esc(t("Tampered")) + "</dt><dd>" + fmtNum(counts.tampered) + "</dd></div>" +
      '<div><dt>' + esc(t("Quarantined")) + "</dt><dd>" + fmtNum(counts.quarantined) + "</dd></div>" +
      "</dl></section></div>";
    const keysPanel = '<section class="panel"><div class="panel-head"><h2>' + esc(t("Publisher keys")) +
      '</h2><span class="panel-note">' + esc(t("public keys only")) + "</span></div>" +
      (lifecycle.length
        ? '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>' + esc(t("Key")) +
          "</th><th>" + esc(t("State")) + "</th><th>" + esc(t("Scopes")) + "</th><th>" + esc(t("Retirement or revocation")) +
          "</th><th></th></tr></thead><tbody>" + keyRows + "</tbody></table></div>"
        : '<div class="empty-files"><strong>' + esc(t("No trusted keys")) + "</strong><p>" +
          esc(t("Add a publisher public key with the CLI or the admin API.")) + "</p></div>") +
      '<p class="panel-caption">' + esc(t("Private keys are never stored in the archive or returned by the admin API.")) + "</p></section>";
    const itemsPanel = '<section class="panel"><div class="panel-head"><h2>' + esc(t("Item trust status")) +
      '</h2><span class="panel-note">' + fmtNum(items.length) + " " + esc(t("items")) + "</span></div>" +
      (items.length
        ? '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>' + esc(t("Item")) +
          "</th><th>" + esc(t("Trust state")) + "</th><th>" + esc(t("Reason")) + "</th><th>" +
          esc(t("Publisher key id")) + "</th><th>" + esc(t("Checked at")) + "</th><th></th></tr></thead><tbody>" +
          itemRows + "</tbody></table></div>"
        : '<div class="empty-files"><strong>' + esc(t("No items")) + "</strong></div>") +
      '<p class="panel-caption">' + esc(t("Checked at is computed live for this response and is not persisted. Signed at and blocked at are persisted timestamps.")) +
      "</p></section>";
    const signPanel = '<section class="panel"><div class="panel-head"><h2>' + esc(t("Sign a verified item")) +
      '</h2><span class="panel-note">' + esc(t("sidecar only")) + "</span></div>" +
      '<form id="trustSignForm" class="admin-form-grid" autocomplete="off">' +
      '<label class="field"><span>' + esc(t("Item id")) + '</span><input class="form-input" id="trustSignId" value="' +
      esc(admin.trustSignId) + '" spellcheck="false"></label>' +
      '<label class="field"><span>' + esc(t("Private key path (server local)")) + '</span><input class="form-input" id="trustSignKey" value="' +
      esc(admin.trustSignKey) + '" spellcheck="false"></label>' +
      '<label class="field"><span>' + esc(t("Publisher label (optional)")) + '</span><input class="form-input" id="trustSignName" value="' +
      esc(admin.trustSignName) + '" spellcheck="false"></label>' +
      '<div class="admin-actions"><button class="btn btn-primary btn-sm" type="submit"' +
      (admin.trustBusy ? " disabled" : "") + ">" + esc(t("Sign item")) + "</button></div>" +
      "</form>" +
      '<p class="panel-caption">' + esc(t("Signing verifies every file and the content root, writes only the signed sidecar, and never rewrites the lock or manifest. The private key is read from the server-local path and never returned.")) +
      "</p></section>";
    return notice + countsLine + keysPanel + itemsPanel + signPanel;
  }

  async function trustAction(action, id, restore) {
    if (admin.trustBusy) return;
    const targetId = String(id || "").trim();
    if (!targetId) return;
    let path = "";
    const body = {};
    if (action === "verify") {
      path = "/api/admin/trust/verify";
      body.id = targetId;
      body.verify_disk = true;
    } else if (action === "recover") {
      const confirmed = await askConfirm({
        title: t("Recover quarantined item?"),
        message: (restore
          ? t("Clear the trust block for") + " " + targetId + " " + t("and restore the quarantined directory?")
          : t("Clear the trust block for") + " " + targetId + "?") +
          "\n\n" + t("Recovery is explicit and audited. Files are not re-signed or re-baselined."),
        confirmLabel: restore ? t("Recover and restore") : t("Recover"),
        danger: true,
      });
      if (!confirmed) return;
      path = "/api/admin/trust/recover";
      body.id = targetId;
      body.restore = !!restore;
    } else if (action === "revoke") {
      const confirmed = await askConfirm({
        title: t("Revoke publisher key?"),
        message: t("Revoke") + " " + targetId + "? " +
          t("New verification of signatures by this key will fail closed. Re-sign items with a replacement key."),
        confirmLabel: t("Revoke key"),
        danger: true,
      });
      if (!confirmed) return;
      path = "/api/admin/trust/keys/revoke";
      body.key_id = targetId;
      body.reason = "revoked via admin console";
    } else if (action === "retire") {
      const confirmed = await askConfirm({
        title: t("Retire publisher key?"),
        message: t("Retire") + " " + targetId + "? " +
          t("Signatures will fail verification once retirement is effective."),
        confirmLabel: t("Retire key"),
        danger: true,
      });
      if (!confirmed) return;
      path = "/api/admin/trust/keys/retire";
      body.key_id = targetId;
    } else {
      return;
    }
    admin.trustBusy = action;
    admin.trustError = "";
    admin.trustNotice = "";
    renderAdmin();
    try {
      const data = await adminApi(path, { method: "POST", body: body });
      if (action === "verify") {
        admin.trustNotice = t("Re-verify completed.") + " " + targetId + ": " +
          trustStateLabel(data.item && data.item.state);
      } else if (action === "recover") {
        admin.trustNotice = data && data.ok
          ? t("Recovery completed.") + " " + targetId
          : t("Recovery skipped.") + " " + targetId;
      } else if (action === "revoke") {
        admin.trustNotice = t("Key revoked.") + " " + targetId;
      } else if (action === "retire") {
        admin.trustNotice = t("Key retired.") + " " + targetId;
      }
      await refreshAdminData(true);
    } catch (err) {
      admin.trustError = (err && err.message) || t("Trust action failed");
    } finally {
      admin.trustBusy = "";
      renderAdmin();
    }
  }

  async function submitTrustSign(event) {
    event.preventDefault();
    if (admin.trustBusy) return;
    const id = String(admin.trustSignId || "").trim();
    const keyPath = String(admin.trustSignKey || "").trim();
    const name = String(admin.trustSignName || "").trim();
    if (!id) {
      admin.trustError = t("Enter an item id to sign.");
      renderAdmin();
      return;
    }
    if (!keyPath) {
      admin.trustError = t("Enter the server-local private key path.");
      renderAdmin();
      return;
    }
    const confirmed = await askConfirm({
      title: t("Sign this item?"),
      message: t("Sign item") + " " + id + "? " +
        t("Arca verifies files and content root, writes only the signed sidecar, and never rewrites the lock or manifest."),
      confirmLabel: t("Sign item"),
      danger: true,
    });
    if (!confirmed) return;
    admin.trustBusy = "sign";
    admin.trustError = "";
    admin.trustNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/trust/sign", {
        method: "POST",
        body: { id: id, key_path: keyPath, name: name || undefined },
      });
      admin.trustNotice = t("Item signed.") + " " + id + ": " +
        trustStateLabel(data.item && data.item.state);
      admin.trustSignKey = "";
      await refreshAdminData(true);
    } catch (err) {
      admin.trustError = (err && err.message) || t("Signing failed");
    } finally {
      admin.trustBusy = "";
      renderAdmin();
    }
  }

  function adminSharingHTML() {
    const s = admin.sharing;
    const notice = admin.sharingError
      ? '<div class="callout admin-notice"><strong>Sharing</strong><p>' + esc(admin.sharingError) + "</p></div>"
      : admin.sharingNotice
        ? '<div class="callout admin-notice"><strong>Sharing</strong><p>' + esc(admin.sharingNotice) + "</p></div>"
        : "";
    if (!s) {
      if (admin.sharingError) {
        return notice +
          '<div class="empty-files"><strong>Sharing status unavailable</strong><p>Use Refresh to retry, or check that admin access is enabled.</p></div>';
      }
      return notice +
        '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    }

    const items = Array.isArray(s.items) ? s.items : [];
    const sessions = Array.isArray(s.sessions) ? s.sessions : [];
    const enabledItems = items.filter(function (item) { return !!item.enabled; });
    const activeSessions = sessions.filter(function (session) { return !session.finished; });
    const sessionById = Object.create(null);
    sessions.forEach(function (session) { sessionById[session.id] = session; });
    const reach = s.reachability || {};
    const reachStats = reach.stats || {};
    const mapping = reach.mapping || {};
    const runtime = s.stats || {};
    const metadata = s.metadata || {};
    const reachSessions = Array.isArray(reach.sessions) ? reach.sessions : [];
    const masterOn = !!(s.master_enabled || s.enabled);
    const canStart = masterOn && enabledItems.some(function (item) {
      return !item.active || !!item.paused;
    });
    const canControl = activeSessions.length > 0;
    const canMap = !!reach.enabled;

    const itemRows = items.map(function (item) {
      const session = sessionById[item.id];
      const progress = (session && session.progress) || {};
      const paused = !!item.paused || !!admin.sharingPaused[item.id];
      const live = !!item.active || !!session;
      const active = live && !paused;
      const present = Number(progress.pieces_present) || 0;
      const missing = Number(progress.pieces_missing) || 0;
      const total = present + missing;
      const pct = total > 0 ? Math.min(100, Math.round((present / total) * 100)) : 0;
      const warnings = Array.isArray(item.warnings) ? item.warnings : [];
      const policyBadge = warnings.length
        ? ' <span class="admin-badge warn" title="' + esc(warnings.join(" ")) + '">' +
          warnings.length + " policy warning" + (warnings.length === 1 ? "" : "s") + "</span>"
        : "";
      const licenseFiles = Array.isArray(item.license_files) ? item.license_files : [];
      const licenseCell = "<div data-no-i18n>" + esc(item.license || "license n/a") + "</div>" +
        '<div class="admin-muted">' +
        (item.license_source === "repository" ? "source metadata" : item.license_source === "manifest" ? "manifest" : "no source") +
        "</div>" +
        (licenseFiles.length
          ? '<div class="admin-muted" data-no-i18n>' + esc(licenseFiles.slice(0, 2).join(", ")) +
            (licenseFiles.length > 2 ? " +" + (licenseFiles.length - 2) : "") + "</div>"
          : '<span class="admin-badge warn">no licence file</span>');
      const status = !item.enabled
        ? '<span class="admin-badge off">off</span>'
        : paused
          ? '<span class="admin-badge paused">paused</span>'
          : active
            ? '<span class="admin-badge running">' + esc(progress.state || "active") + "</span>"
            : '<span class="admin-badge ok">opted in</span>';
      const progressCell = live
        ? "<div>" + fmtNum(present) + " / " + fmtNum(total) + " pieces</div>" +
          '<div class="progress" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="' + pct +
          '"><span data-progress="' + pct + '"></span></div>'
        : '<span class="admin-muted">—</span>';
      const peers = live
        ? fmtNum(progress.peers_connected) + " connected · " + fmtNum(progress.peers_connecting) + " connecting"
        : "—";
      const actions = [];
      if (item.enabled && paused) {
        actions.push(sharingLink("resume", item.id, "Resume", false, "", !masterOn));
        actions.push(sharingLink("stop", item.id, "Stop"));
      } else if (item.enabled && !active) {
        actions.push(sharingLink("start", item.id, "Start", false, "", !masterOn));
      }
      if (item.enabled && active) {
        actions.push(sharingLink("pause", item.id, "Pause"));
        actions.push(sharingLink("stop", item.id, "Stop"));
        actions.push(sharingLink("cancel", item.id, "Cancel", true));
      }
      if (item.enabled) {
        actions.push(sharingLink("backfill", item.id, "Backfill"));
        actions.push(sharingLink("disable", item.id, "Disable", true));
      } else {
        actions.push(sharingLink("enable", item.id, "Enable", false, item.mode));
      }
      return "<tr>" +
        "<td><strong data-no-i18n>" + esc(item.id) + "</strong>" +
        '<div class="admin-muted">' + esc(sharingModeLabel(item.mode)) + policyBadge + "</div></td>" +
        "<td>" + licenseCell + "</td>" +
        "<td>" + status + "</td>" +
        "<td>" + progressCell + "</td>" +
        "<td>" + esc(peers) + "</td>" +
        "<td>" + actions.join("") + "</td>" +
        "</tr>";
    }).join("");

    const sessionRows = activeSessions.map(function (session) {
      const progress = session.progress || {};
      const present = Number(progress.pieces_present) || 0;
      const missing = Number(progress.pieces_missing) || 0;
      const failed = Number(progress.pieces_failed) || 0;
      const total = present + missing;
      const pct = total > 0 ? Math.min(100, Math.round((present / total) * 100)) : 0;
      return "<tr>" +
        "<td><strong>" + esc(session.id) + "</strong></td>" +
        "<td>" + esc(sharingModeLabel(session.mode)) + "</td>" +
        '<td><span class="admin-badge running">' + esc(progress.state || "active") + "</span></td>" +
        "<td>" + fmtNum(present) + " / " + fmtNum(total) + " pieces" +
        (failed ? ' · <span class="admin-badge error">' + fmtNum(failed) + " failed</span>" : "") +
        '<div class="progress"><span data-progress="' + pct + '"></span></div></td>' +
        "<td>" + fmtNum(progress.peers_connected) + " connected · " + fmtNum(progress.peers_connecting) + " connecting</td>" +
        "<td>" + fmtNum(progress.endpoints) + "</td>" +
        "<td>" + sessionDetailHTML(progress) + "</td>" +
        "</tr>";
    }).join("");

    const reachRows = reachSessions.map(function (view) {
      const v4 = view.ipv4 || {};
      const v6 = view.ipv6_state || {};
      const family = function (familyView) {
        const endpoint = familyView.endpoint
          ? '<div class="admin-muted"><code>' + esc(familyView.endpoint) + "</code></div>"
          : "";
        return '<span class="admin-badge ' + (familyView.has_mapping ? "ok" : "off") + '">' +
          esc(familyView.state || "—") + "</span>" + endpoint;
      };
      return "<tr>" +
        "<td><strong>" + esc(view.id) + "</strong></td>" +
        "<td>" + (view.enabled ? "on" : "off") + " · " + (view.wide ? "wide" : "lan") + "</td>" +
        "<td>" + family(v4) + "</td>" +
        "<td>" + family(v6) + "</td>" +
        "<td>" + esc(view.reason || "—") + "</td>" +
        "</tr>";
    }).join("");

    const itemOptions = state.items.map(function (item) {
      return '<option value="' + esc(item.id) + '"></option>';
    }).join("");
    const modeOptions = ["auto", "seed", "download"].map(function (mode) {
      return '<option value="' + mode + '"' + (admin.sharingMode === mode ? " selected" : "") + ">" +
        esc(sharingModeLabel(mode)) + "</option>";
    }).join("");

    const masterPanel = '<section class="panel master-panel"><div class="master-row">' +
      '<div class="master-copy"><h2>Peer-to-peer sharing</h2>' +
      '<p class="panel-caption">' +
      (masterOn
        ? "Sharing is on. Opted-in items can start or resume sessions; nothing starts by itself."
        : "Sharing is off. Discovery, metadata fetches and sessions are blocked until you turn it on.") +
      "</p></div>" +
      '<label class="switch"><input type="checkbox" id="sharingMaster" role="switch"' + (masterOn ? " checked" : "") +
      (admin.sharingBusy ? " disabled" : "") + '><span class="switch-track" aria-hidden="true"></span>' +
      '<span class="switch-label">' + (masterOn ? "On" : "Off") + "</span></label>" +
      "</div>" +
      (masterOn ? "" : '<p class="panel-caption master-note">Item opt-ins are preserved while sharing is off. Turning it off stops active sessions with a bounded wait.</p>') +
      "</section>";

    const summaryPanel = '<section class="panel"><div class="panel-head"><h2>Sharing</h2><span class="panel-note">' +
      (masterOn ? "enabled" : "disabled") + "</span></div>" +
      '<dl class="meta-list">' +
      "<div><dt>Opted in</dt><dd>" + fmtNum(enabledItems.length) + "</dd></div>" +
      "<div><dt>Active</dt><dd>" + fmtNum(activeSessions.length) + "</dd></div>" +
      "<div><dt>State</dt><dd><code>" + esc(s.state_path || "—") + "</code></dd></div>" +
      "<div><dt>Uptime</dt><dd>" + fmtNum(runtime.uptime_secs) + " s</dd></div>" +
      "</dl>" +
      '<div class="admin-actions">' +
      sharingButton("start", "", "Start all", "", !canStart) +
      sharingButton("pause", "", "Pause all", "", !canControl) +
      sharingButton("stop", "", "Stop all", "", !canControl) +
      sharingButton("cancel", "", "Cancel all", "", !canControl) +
      sharingButton("backfill", "", "Backfill", "") +
      sharingButton("metrics", "", "Metrics", "") +
      "</div>" +
      '<p class="panel-caption">Sharing is opt-in and inert at startup. Stop and cancel keep resumable pieces; cancel abandons the current download.</p></section>';

    const countersPanel = '<section class="panel"><div class="panel-head"><h2>Runtime</h2><span class="panel-note">live counters</span></div>' +
      '<dl class="meta-list">' +
      "<div><dt>Sessions</dt><dd>" + fmtNum(runtime.sessions_started) + " started · " + fmtNum(runtime.sessions_stopped) + " stopped</dd></div>" +
      "<div><dt>Peers</dt><dd>" + fmtNum(runtime.peers_connected) + " connected · " + fmtNum(runtime.peers_disconnected) + " left</dd></div>" +
      "<div><dt>Pieces</dt><dd>" + fmtNum(runtime.pieces_verified) + " verified · " + fmtNum(runtime.pieces_failed) + " failed</dd></div>" +
      "<div><dt>Traffic</dt><dd>" + fmtBytes(runtime.bytes_downloaded) + " down · " + fmtBytes(runtime.bytes_uploaded) + " up</dd></div>" +
      "<div><dt>Rate</dt><dd>" + fmtBytes(runtime.download_rate_bytes) + "/s down · " + fmtBytes(runtime.upload_rate_bytes) + "/s up</dd></div>" +
      "<div><dt>Errors</dt><dd>" + fmtNum(runtime.receive_errors) + " receive · " + fmtNum(runtime.malformed_messages) + " malformed · " + fmtNum(runtime.disk_errors) + " disk</dd></div>" +
      "</dl></section>";

    const reachPanel = '<section class="panel"><div class="panel-head"><h2>Reachability</h2><span class="panel-note">' +
      (reach.enabled ? (reach.wide ? "wide" : "lan") : "disabled") + "</span></div>" +
      '<dl class="meta-list">' +
      "<div><dt>IPv6</dt><dd>" + esc(reach.ipv6 || "—") + "</dd></div>" +
      "<div><dt>External</dt><dd>" + (reachSessions.some(function (view) { return !!view.external_present; }) ? "present" : "none") + "</dd></div>" +
      "<div><dt>Reason</dt><dd>" + esc(reach.reason || "—") + "</dd></div>" +
      "<div><dt>Probes</dt><dd>" + fmtNum(reachStats.probes) + " · " + fmtNum(reachStats.mapped) + " mapped · " + fmtNum(reachStats.direct) + " direct</dd></div>" +
      "<div><dt>Failures</dt><dd>" + fmtNum(reachStats.unreachable) + " unreachable · " + fmtNum(reachStats.gateway_missing) + " gateway missing</dd></div>" +
      "</dl>" +
      '<div class="admin-actions">' +
      sharingButton("reprobe", "", "Reprobe", "", !canMap) +
      sharingButton("cleanup", "", "Cleanup mappings", "", !canMap) +
      "</div>" +
      '<p class="panel-caption">Mapping is opt-in under <code>[sharing.reachability]</code>. Probes are bounded and never announce a lookup.</p></section>';

    const enablePanel = '<section class="panel"><div class="panel-head"><h2>Opt in an item</h2><span class="panel-note">state/sharing.json</span></div>' +
      '<form id="sharingEnableForm" class="admin-inline" autocomplete="off">' +
      '<input class="form-input" id="sharingItemId" list="sharingItemOptions" placeholder="item id" spellcheck="false" value="' + esc(admin.sharingId) + '">' +
      '<datalist id="sharingItemOptions">' + itemOptions + "</datalist>" +
      '<select class="form-input" id="sharingMode" aria-label="Sharing mode">' + modeOptions + "</select>" +
      '<button class="btn btn-primary btn-sm" type="submit"' + (admin.sharingBusy ? " disabled" : "") + ">Enable</button>" +
      "</form>" +
      '<p class="panel-caption">Auto seeds complete items and downloads incomplete ones; download needs existing lock metainfo. Sharing never starts by itself.</p></section>';

    const experimentalNotice = '<div class="callout admin-notice"><strong>Experimental · do not use yet</strong>' +
      "<p>Peer-to-peer sharing is still in testing. Keep it off until further notice: local catalog and file serving do not need it.</p></div>";
    const magnetNotice = admin.sharingDownloadError
      ? '<div class="callout admin-notice"><strong>Magnet download</strong><p>' + esc(admin.sharingDownloadError) + "</p></div>"
      : admin.sharingDownloadNotice
        ? '<div class="callout admin-notice"><strong>Magnet download</strong><p>' + esc(admin.sharingDownloadNotice) + "</p></div>"
        : "";
    const magnetPanel = '<section class="panel"><div class="panel-head"><h2>Download from a magnet</h2><span class="panel-note">ut_metadata</span></div>' +
      magnetNotice +
      '<form id="sharingDownloadForm" class="admin-form-grid" autocomplete="off">' +
      '<label class="field wide"><span>Magnet link or info hash</span>' +
      '<input class="form-input" id="sharingMagnet" value="' + esc(admin.sharingDownloadMagnet) +
      '" spellcheck="false" placeholder="magnet:?xt=urn:btih:… or a 40-character SHA-1"></label>' +
      '<label class="field"><span>Item id</span><input class="form-input" id="sharingDownloadId" value="' +
      esc(admin.sharingDownloadId) + '" spellcheck="false" placeholder="new-item"></label>' +
      '<label class="field"><span>Target folder</span><input class="form-input" id="sharingDownloadTarget" value="' +
      esc(admin.sharingDownloadTarget) + '" spellcheck="false" placeholder="01_modelli/new-item"></label>' +
      '<div class="admin-actions"><button class="btn btn-primary btn-sm" type="submit"' +
      (admin.sharingDownloadBusy ? " disabled" : "") + ">" +
      (admin.sharingDownloadBusy ? "Fetching metadata…" : "Fetch metadata and start") + "</button></div>" +
      "</form>" +
      '<p class="panel-caption">Arca fetches the torrent metadata, writes the lock, then starts a sharing session on the first writable volume. The metadata fetch can take up to 75 seconds. This is the same opt-in, hash and licence path used by the CLI.</p></section>';

    const metadataPanel = '<section class="panel"><div class="panel-head"><h2>Metadata</h2><span class="panel-note">ut_metadata</span></div>' +
      '<dl class="meta-list">' +
      "<div><dt>Fetches</dt><dd>" + fmtNum(metadata.fetches_started) + " started</dd></div>" +
      "<div><dt>Success</dt><dd>" + fmtNum(metadata.fetches_succeeded) + " ok · " + fmtNum(metadata.fetches_failed) + " failed</dd></div>" +
      "<div><dt>Bytes</dt><dd>" + fmtBytes(metadata.metadata_bytes) + "</dd></div>" +
      "<div><dt>Pieces</dt><dd>" + fmtNum(metadata.parsed_pieces) + " parsed · " + fmtNum(metadata.parse_rejections) + " rejected</dd></div>" +
      "</dl></section>";

    const mappingPanel = '<section class="panel"><div class="panel-head"><h2>Mapping</h2><span class="panel-note">UPnP · NAT-PMP · PCP</span></div>' +
      '<dl class="meta-list">' +
      "<div><dt>UPnP</dt><dd>" + fmtNum(mapping.upnp_attempted) + " tried · " + fmtNum(mapping.upnp_succeeded) + " ok · " + fmtNum(mapping.upnp_failed) + " failed</dd></div>" +
      "<div><dt>NAT-PMP</dt><dd>" + fmtNum(mapping.natpmp_attempted) + " tried · " + fmtNum(mapping.natpmp_succeeded) + " ok · " + fmtNum(mapping.natpmp_failed) + " failed</dd></div>" +
      "<div><dt>PCP</dt><dd>" + fmtNum(mapping.pcp_attempted) + " tried · " + fmtNum(mapping.pcp_succeeded) + " ok · " + fmtNum(mapping.pcp_failed) + " failed</dd></div>" +
      "<div><dt>Leases</dt><dd>" + fmtNum(mapping.add_succeeded) + " added · " + fmtNum(mapping.renew_succeeded) + " renewed · " + fmtNum(mapping.delete_succeeded) + " removed</dd></div>" +
      "<div><dt>Conflicts</dt><dd>" + fmtNum(mapping.conflicts) + "</dd></div>" +
      "</dl></section>";

    const sessionReachPanel = reachSessions.length
      ? '<section class="panel"><div class="panel-head"><h2>Session reachability</h2><span class="panel-note">' +
        fmtNum(reachSessions.length) + " tracked</span></div>" +
        '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Session</th><th>Policy</th><th>IPv4</th><th>IPv6</th><th>Reason</th></tr></thead><tbody>' +
        reachRows + "</tbody></table></div></section>"
      : "";

    const metricsPanel = admin.sharingMetrics
      ? '<section class="panel"><div class="panel-head"><h2>OpenMetrics</h2>' +
        '<button class="btn btn-ghost btn-sm" type="button" data-sharing-action="metrics"' +
        (admin.sharingBusy ? " disabled" : "") + ">Refresh</button></div>" +
        '<details class="doc-details"><summary>Latest snapshot</summary><pre class="markdown-view">' +
        esc(admin.sharingMetrics) + "</pre></details></section>"
      : "";

    return notice +
      experimentalNotice +
      masterPanel +
      adminTrustDetailHTML() +
      '<div class="admin-grid">' + summaryPanel + countersPanel + reachPanel + "</div>" +
      '<section class="panel"><div class="panel-head"><h2>Sharing configuration</h2>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-settings-share-link>Open settings</button></div>' +
      '<p class="panel-caption">Enable sharing, mode, transport, encryption, listen address, limits and known peers live under <strong>Settings &gt; Sharing</strong>. Discovery and reachability live under <strong>Advanced</strong>.</p></section>' +
      '<section class="panel"><div class="panel-head"><h2>Items</h2><span class="panel-note">' +
      fmtNum(items.length) + " total</span></div>" +
      (items.length
        ? '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Item</th><th>License</th><th>Status</th><th>Progress</th><th>Peers</th><th>Actions</th></tr></thead><tbody>' +
          itemRows + "</tbody></table></div>"
        : '<div class="empty-files"><strong>No opted-in items</strong><p>Opt in a catalog item above or with <code>arcad share enable</code>.</p></div>') +
      "</section>" +
      '<section class="panel"><div class="panel-head"><h2>Active sessions</h2><span class="panel-note">' +
      fmtNum(activeSessions.length) + " live</span></div>" +
      (activeSessions.length
        ? '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Session</th><th>Mode</th><th>State</th><th>Progress</th><th>Peers</th><th>Endpoints</th><th>Detail</th></tr></thead><tbody>' +
          sessionRows + "</tbody></table></div>"
        : '<div class="empty-files"><strong>No active sessions</strong><p>Start an opted-in item to seed or download.</p></div>') +
      "</section>" +
      '<div class="admin-grid">' + enablePanel + magnetPanel + metadataPanel + mappingPanel + "</div>" +
      sessionReachPanel +
      metricsPanel;
  }

  function adminPlanHTML() {
    const plan = admin.plan;
    if (!plan) {
      return '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    }
    const manifest = plan.manifest || {};
    const items = Array.isArray(manifest.items) ? manifest.items : [];
    const annotations = plan.annotations || {};
    const summary = plan.summary || {};
    const rows = items.map(function (item) {
      const note = annotations[item.id] || {};
      const complete = !!note.complete;
      return "<tr>" +
        "<td><strong data-no-i18n>" + esc(item.id) + '</strong><div class="admin-muted">' + esc(item.repo || "—") + "</div></td>" +
        "<td>" + esc(item.kind || "model") + " · " + esc(item.tier || "core") + "</td>" +
        "<td><code>" + esc(item.target || "—") + "</code></td>" +
        "<td>" + esc(Number(item.size_gb || 0).toLocaleString(uiLocale(), { maximumFractionDigits: 3 })) + " GB</td>" +
        "<td>" + (complete ? '<span class="admin-badge ok">complete</span>' : '<span class="admin-badge warn">planned</span>') + "</td>" +
        '<td><button class="link-btn" type="button" data-manifest-edit="' + esc(item.id) + '">Edit</button>' +
        '<button class="link-btn" type="button" data-manifest-remove="' + esc(item.id) + '">Remove</button></td>' +
        "</tr>";
    }).join("");
    return '<div class="admin-grid admin-split-grid">' +
      '<section class="panel"><div class="panel-head"><h2>Budget and space</h2><span class="panel-note">' + esc(plan.volume ? plan.volume.id : "") + (plan.volume && plan.volume.read_only ? " · read-only" : "") + "</span></div>" +
      '<dl class="meta-list">' +
      "<div><dt>Items</dt><dd>" + fmtNum(summary.items) + "</dd></div>" +
      "<div><dt>Core</dt><dd>" + esc(summary.core_gb == null ? "—" : summary.core_gb + " GB") + "</dd></div>" +
      "<div><dt>Extended</dt><dd>" + esc(summary.extended_gb == null ? "—" : summary.extended_gb + " GB") + "</dd></div>" +
      "<div><dt>Optional</dt><dd>" + esc(summary.optional_gb == null ? "—" : summary.optional_gb + " GB") + "</dd></div>" +
      "<div><dt>Plan total</dt><dd>" + esc(summary.declared_gb == null ? "—" : summary.declared_gb + " GB") + "</dd></div>" +
      "<div><dt>Budget " + esc(summary.budget_tier || "core") + "</dt><dd>" + esc(summary.budget_gb == null ? "—" : summary.budget_gb + " GB") + "</dd></div>" +
      "<div><dt>Margin</dt><dd>" + esc(summary.budget_left_gb == null ? "—" : summary.budget_left_gb + " GB") + "</dd></div>" +
      "<div><dt>Free</dt><dd>" + esc(summary.free_human || "—") + "</dd></div>" +
      "<div><dt>Reserve</dt><dd>" + esc(summary.reserve_gb == null ? "—" : summary.reserve_gb + " GB") + "</dd></div>" +
      "</dl>" +
      '<p class="panel-caption">The budget applies to the manifest\'s default tier; extended and optional do not consume it until you select them. Every save creates a backup in <code>00_meta/backups</code> and a line in <code>00_meta/audit.jsonl</code>.</p></section>' +
      '<section class="panel"><div class="panel-head"><h2>Manifest entries</h2><span class="panel-note">' + fmtNum(items.length) + " total</span></div>" +
      '<p class="panel-caption">Each row is a manifest entry. <strong>Complete</strong> means a verified lock exists; <strong>planned</strong> means Arca knows the item but no lock is on disk yet. Download jobs start from <strong>Downloads</strong>.</p>' +
      (items.length
        ? '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Item</th><th>Type</th><th>Target</th><th>Size</th><th>Status</th><th></th></tr></thead><tbody>' + rows + "</tbody></table></div>"
        : '<div class="empty-files"><strong>Empty manifest</strong><p>Add a model, a dataset or a git repository.</p></div>') +
      "</section></div>" +
      '<div class="admin-grid two">' +
      manifestFormHTML() +
      '<section class="panel"><div class="panel-head"><h2>Import list</h2><span class="panel-note">JSON</span></div>' +
      '<form id="manifestImportForm" autocomplete="off">' +
      '<label class="field wide"><span>Array of items or <code>{"items":[...]}</code></span>' +
      '<textarea class="form-input" id="manifestImportText" rows="9" spellcheck="false">' + esc(admin.planImportText) + "</textarea></label>" +
      '<label class="checkline"><input type="checkbox" id="manifestImportReplace"' + (admin.planImportReplace ? " checked" : "") + "> Replace the entire manifest (always with preview)</label>" +
      '<div class="admin-actions"><button class="btn btn-ghost btn-sm" type="submit">Preview import</button></div>' +
      "</form></section></div>" +
      manifestPreviewHTML();
  }

  function manifestDraftSource() {
    if (admin.planDraft) return admin.planDraft;
    const plan = admin.plan || {};
    const items = (plan.manifest && plan.manifest.items) || [];
    if (admin.planEditing) {
      const found = items.find(function (item) { return item.id === admin.planEditing; });
      if (found) return found;
    }
    return {
      kind: "model",
      tier: "core",
      revision: "main",
      category: "01_llm",
      size_gb: 0,
      gated: false,
      redistributable: true,
    };
  }

  function manifestFormHTML() {
    const plan = admin.plan || {};
    const source = manifestDraftSource();
    const editing = !!admin.planEditing;
    const select = source.select || {};
    const volumeId = plan.volume ? plan.volume.id : "";
    const volumes = (plan.volumes || []).map(function (volume) {
      return '<option value="' + esc(volume.id) + '"' + (volume.id === volumeId ? " selected" : "") + ">" + esc(volume.id) + "</option>";
    }).join("");
    const kindOption = function (value, label) {
      return '<option value="' + value + '"' + (String(source.kind || "model") === value ? " selected" : "") + ">" + label + "</option>";
    };
    const tierOption = function (value, label) {
      return '<option value="' + value + '"' + (String(source.tier || "core") === value ? " selected" : "") + ">" + label + "</option>";
    };
    const allow = Array.isArray(source.allow) ? source.allow.join("\n") : "";
    const ignore = Array.isArray(source.ignore) ? source.ignore.join("\n") : "";
    const extra = Array.isArray(select.extra) ? select.extra.join("\n") : "";
    const size = source.size_gb == null ? "" : source.size_gb;
    return '<section class="panel"><div class="panel-head"><h2>' + (editing ? "Edit item" : "New item") + "</h2>" +
      '<button class="link-btn" type="button" data-manifest-new>New</button></div>' +
      '<form id="manifestForm" autocomplete="off">' +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>Volume</span><select class="form-input" id="manifestVolume">' + volumes + "</select></label>" +
      '<label class="field"><span>Type</span><select class="form-input" id="manifestKind">' +
      kindOption("model", "model") + kindOption("dataset", "dataset") + kindOption("git", "git repository") + kindOption("manual", "manual") +
      "</select></label>" +
      '<label class="field"><span>ID</span><input class="form-input" id="manifestId" value="' + esc(source.id || "") + '"' + (editing ? " readonly" : "") + ' placeholder="e.g. qwen3.8-27b-bf16"></label>' +
      '<label class="field"><span>Revision</span><input class="form-input" id="manifestRevision" value="' + esc(source.revision || "main") + '" placeholder="main"></label>' +
      '<label class="field"><span>Ollama platform</span><input class="form-input" id="manifestVariant" value="' + esc(source.variant || "") + '" spellcheck="false" placeholder="automatic or linux/arm64"></label>' +
      '<label class="field wide"><span>Repository</span><input class="form-input" id="manifestRepo" value="' + esc(source.repo || "") + '" placeholder="Qwen/Qwen3.8-27B · ollama://library/qwen3"></label>' +
      '<label class="field wide"><span>Target</span><input class="form-input" id="manifestTarget" value="' + esc(source.target || "") + '" placeholder="01_modelli/01_llm/qwen3.8-27b/bf16"></label>' +
      '<label class="field"><span>Family</span><input class="form-input" id="manifestFamily" value="' + esc(source.family || "") + '"></label>' +
      '<label class="field"><span>Category</span><input class="form-input" id="manifestCategory" value="' + esc(source.category || "") + '" placeholder="01_llm"></label>' +
      '<label class="field"><span>Tier</span><select class="form-input" id="manifestTier">' +
      tierOption("core", "core") + tierOption("extended", "extended") + tierOption("optional", "optional") +
      "</select></label>" +
      '<label class="field"><span>Role</span><input class="form-input" id="manifestRole" value="' + esc(source.role || "") + '"></label>' +
      '<label class="field"><span>Format</span><input class="form-input" id="manifestFormat" value="' + esc(source.format || "") + '" placeholder="safetensors"></label>' +
      '<label class="field"><span>Size (GB)</span><input class="form-input" type="number" min="0" step="0.000001" id="manifestSize" value="' + esc(size) + '"></label>' +
      '<label class="field"><span>License</span><input class="form-input" id="manifestLicense" value="' + esc(source.license || "") + '"></label>' +
      '<div class="field"><span>Flags</span>' +
      '<label class="checkline"><input type="checkbox" id="manifestGated"' + (source.gated ? " checked" : "") + "> Gated</label>" +
      '<label class="checkline"><input type="checkbox" id="manifestRedistributable"' + (source.redistributable === false ? "" : " checked") + "> Redistributable</label></div>" +
      '<label class="field wide"><span>Allow (one per line or comma-separated; empty = manifest default)</span>' +
      '<textarea class="form-input" id="manifestAllow" rows="3" spellcheck="false">' + esc(allow) + "</textarea></label>" +
      '<label class="field wide"><span>Ignore (one per line or comma-separated)</span>' +
      '<textarea class="form-input" id="manifestIgnore" rows="2" spellcheck="false">' + esc(ignore) + "</textarea></label>" +
      '<label class="field wide"><span>Selection pattern (optional, for sharded datasets)</span>' +
      '<input class="form-input" id="manifestSelectPattern" value="' + esc(select.pattern || "") + '" placeholder="train-*.parquet"></label>' +
      '<label class="field"><span>Selection count (0 = all)</span>' +
      '<input class="form-input" type="number" min="0" step="1" id="manifestSelectCount" value="' + esc(select.count == null ? 0 : select.count) + '"></label>' +
      '<label class="field"><span>Extra selection patterns</span>' +
      '<input class="form-input" id="manifestSelectExtra" value="' + esc(extra.split("\n").join(", ")) + '" placeholder="*.json, tokenizer*"></label>' +
      '<label class="checkline"><input type="checkbox" id="manifestSelectSpread"' + (select.spread === false ? "" : " checked") + "> Spread the matches</label>" +
      '<label class="field wide"><span>Tags (comma-separated)</span>' +
      '<input class="form-input" id="manifestTags" value="' + esc((source.tags || []).join(", ")) + '"></label>' +
      '<label class="field wide"><span>Notes</span>' +
      '<textarea class="form-input" id="manifestNotes" rows="2">' + esc(source.notes || "") + "</textarea></label>" +
      "</div>" +
      '<div class="admin-actions">' +
      '<button class="btn btn-primary" type="submit">Preview changes</button>' +
      '<button class="btn btn-ghost" type="button" data-manifest-inspect>Inspect repo</button>' +
      '<button class="btn btn-ghost" type="button" data-manifest-cancel>Cancel</button>' +
      "</div>" +
      '<p class="form-note">Diff first, then apply. The declared size is an estimate: the lock will use the actual bytes.</p>' +
      "</form>" +
      '<div id="manifestInspect">' + (admin.planInspect ? manifestInspectHTML(admin.planInspect) : "") + "</div>" +
      "</section>";
  }

  function manifestPreviewHTML() {
    const preview = admin.planPreview;
    if (!preview) return "";
    const readOnly = !!(admin.plan && admin.plan.volume && admin.plan.volume.read_only);
    const diff = preview.diff || {};
    const added = diff.added || [];
    const removed = diff.removed || [];
    const changed = diff.changed || [];
    const errors = preview.errors || [];
    const warnings = preview.warnings || [];
    const selections = preview.selections || [];
    const changes = changed.map(function (entry) {
      const fields = (entry.fields || []).map(function (field) {
        return field.field + ": " + manifestValue(field.from) + " → " + manifestValue(field.to);
      }).join(" · ");
      return '<div class="admin-line"><strong>' + esc(entry.id) + "</strong><span>" + esc(fields || "changed fields") + "</span></div>";
    }).join("");
    const selected = selections.map(function (info) {
      if (!info.network) {
        return '<div class="admin-line"><strong>' + esc(info.id) + '</strong><span>' + esc(info.message || "no file preview") + "</span></div>";
      }
      const sample = (info.sample || []).map(function (file) { return file.path; }).join(" · ");
      return '<div class="admin-line"><strong>' + esc(info.id) + "</strong><span>" +
        esc(info.commit ? info.commit.slice(0, 12) : "") + " · " +
        fmtNum(info.selected_files) + " files · " + esc(info.selected_human || "0 B") +
        (info.license ? " · " + esc(info.license) : "") + "</span></div>" +
        (sample ? '<p class="panel-caption">' + esc(sample) + (info.truncated ? " …" : "") + "</p>" : "");
    }).join("");
    return '<section class="panel" id="manifestPreviewPanel"><div class="panel-head"><h2>Preview changes</h2><span class="panel-note">' +
      (preview.ok ? "ready" : "needs fixes") + "</span></div>" +
      '<dl class="meta-list">' +
      "<div><dt>Added</dt><dd>" + fmtNum(added.length) + "</dd></div>" +
      "<div><dt>Removed</dt><dd>" + fmtNum(removed.length) + "</dd></div>" +
      "<div><dt>Changed</dt><dd>" + fmtNum(changed.length) + "</dd></div>" +
      "<div><dt>After saving</dt><dd>" + esc(preview.summary && preview.summary.declared_gb != null ? (preview.summary.core_gb == null ? "—" : preview.summary.core_gb + " GB core · ") + preview.summary.declared_gb + " GB total" : "—") + "</dd></div>" +
      "</dl>" +
      (added.length ? '<p class="panel-caption"><strong>Added:</strong> ' + esc(added.join(", ")) + "</p>" : "") +
      (removed.length ? '<p class="panel-caption"><strong>Removed:</strong> ' + esc(removed.join(", ")) + "</p>" : "") +
      changes + selected +
      (errors.length ? '<div class="callout admin-notice"><strong>Errors</strong><p>' + esc(errors.join(" · ")) + "</p></div>" : "") +
      (warnings.length ? '<div class="callout admin-notice"><strong>Warnings</strong><p>' + esc(warnings.join(" · ")) + "</p></div>" : "") +
      '<div class="admin-actions">' +
      (preview.ok && !readOnly ? '<button class="btn btn-primary" type="button" data-manifest-apply' + (admin.planDirty ? " disabled" : "") + ">Apply to manifest</button>" : "") +
      '<button class="btn btn-ghost" type="button" data-manifest-cancel>Cancel</button>' +
      "</div>" +
      (readOnly ? '<p class="panel-caption">Read-only volume: preview is available, applying is disabled.</p>' : "") +
      '<p class="panel-caption" id="manifestPreviewState">' +
      (admin.planDirty ? "The form changed after the preview: recompute it before applying." : "Base: " + esc((preview.base_sha256 || "").slice(0, 12))) +
      "</p></section>";
  }

  function manifestInspectHTML(info) {
    if (!info) return "";
    if (!info.network) {
      return '<div class="admin-line"><strong>Preview</strong><span>' + esc(info.message || "source without Hugging Face files") + "</span></div>";
    }
    const variants = Array.isArray(info.variants) ? info.variants : [];
    if (info.source === "ollama" || /^ollama:\/\//i.test(String(info.repo || ""))) {
      const facts = [
        info.format ? "format " + info.format : "",
        info.family ? "family " + info.family : "",
        info.parameters ? "parameters " + info.parameters : "",
        info.quantization ? "quantization " + info.quantization : "",
        info.context_length ? "context " + fmtNum(info.context_length) : "",
      ].filter(Boolean).join(" · ");
      const list = variants.map(function (entry) {
        const platform = [entry.os, entry.architecture, entry.variant].filter(Boolean).join("/") || "manifest";
        return '<div class="admin-line"><strong>' + esc(platform) + "</strong><span>" +
          fmtBytes(entry.total_bytes) + " · " + esc(String(entry.digest || "").slice(0, 19)) +
          (entry.selected ? " · selected" : "") + "</span></div>";
      }).join("");
      const layers = (info.sample || []).map(function (layer) {
        return layer.role ? layer.role + ": " + layer.path : layer.path;
      }).join(" · ");
      return '<div class="admin-line"><strong>Manifest</strong><span><code>' + esc(String(info.commit || "").slice(0, 19)) + "</code></span></div>" +
        '<div class="admin-line"><strong>License</strong><span>' + esc(info.license || "not declared") + "</span></div>" +
        '<div class="admin-line"><strong>Platform</strong><span>' + esc(info.platform || "automatic") + "</span></div>" +
        (facts ? '<div class="admin-line"><strong>Facts</strong><span>' + esc(facts) + "</span></div>" : "") +
        '<div class="admin-line"><strong>Bundle</strong><span>' + fmtNum(info.selected_files) + " files · " + esc(info.selected_human || "0 B") + "</span></div>" +
        (layers ? '<p class="panel-caption">' + esc(layers) + (info.truncated ? " …" : "") + "</p>" : "") +
        (list ? '<p class="panel-caption"><strong>Platform variants</strong></p>' + list : "");
    }
    const sample = (info.sample || []).map(function (file) { return file.path; }).join(" · ");
    return '<div class="admin-line"><strong>Commit</strong><span><code>' + esc(info.commit || "—") + "</code></span></div>" +
      '<div class="admin-line"><strong>License</strong><span>' + esc(info.license || "not declared") + "</span></div>" +
      '<div class="admin-line"><strong>Gated</strong><span>' + (info.gated ? esc(info.gated) : "no") + "</span></div>" +
      '<div class="admin-line"><strong>Files</strong><span>' + fmtNum(info.selected_files) + " selected of " + fmtNum(info.total_files) + " · " + esc(info.selected_human || "0 B") + "</span></div>" +
      '<div class="admin-line"><strong>Suggested size</strong><span>' + esc(info.suggested_size_gb == null ? "—" : info.suggested_size_gb + " GB") + "</span></div>" +
      (sample ? '<p class="panel-caption">' + esc(sample) + (info.truncated ? " …" : "") + "</p>" : "");
  }

  function manifestValue(value) {
    if (value === null || value === undefined) return "—";
    const text = typeof value === "string" ? value : JSON.stringify(value);
    if (!text) return "—";
    return text.length > 80 ? text.slice(0, 77) + "…" : text;
  }

  function splitManifestList(value) {
    return String(value || "").split(/[\n,]/).map(function (entry) { return entry.trim(); }).filter(Boolean);
  }

  function manifestItemFromForm() {
    const plan = admin.plan || {};
    const items = (plan.manifest && plan.manifest.items) || [];
    let item = {};
    if (admin.planEditing) {
      const found = items.find(function (entry) { return entry.id === admin.planEditing; });
      if (found) item = JSON.parse(JSON.stringify(found));
    }
    const value = function (id) {
      const field = $("#" + id);
      return field ? field.value : "";
    };
    item.id = value("manifestId").trim();
    item.kind = value("manifestKind") || "model";
    item.repo = value("manifestRepo").trim();
    const parsedRepo = downloadSourceParts(item.repo, item.kind);
    if (!parsedRepo.error && parsedRepo.repo) {
      item.repo = parsedRepo.repo;
      if (parsedRepo.git) item.kind = "git";
      else if (parsedRepo.kind === "dataset" && item.kind === "model") item.kind = "dataset";
    }
    item.revision = value("manifestRevision").trim();
    if (!item.revision || (item.revision === "main" && parsedRepo.revision)) {
      item.revision = parsedRepo.revision || item.revision || "main";
    }
    item.variant = value("manifestVariant").trim();
    if (!item.variant) delete item.variant;
    item.target = value("manifestTarget").trim();
    item.family = value("manifestFamily").trim();
    item.category = value("manifestCategory").trim();
    item.tier = value("manifestTier") || "core";
    item.format = value("manifestFormat").trim();
    item.size_gb = Math.max(0, Number(value("manifestSize")) || 0);
    item.license = value("manifestLicense").trim();
    item.role = value("manifestRole").trim();
    item.notes = value("manifestNotes").trim();
    item.gated = !!$("#manifestGated").checked;
    item.redistributable = !!$("#manifestRedistributable").checked;
    item.tags = splitManifestList(value("manifestTags"));
    const allow = splitManifestList(value("manifestAllow"));
    if (allow.length) item.allow = allow;
    else delete item.allow;
    const ignore = splitManifestList(value("manifestIgnore"));
    if (ignore.length) item.ignore = ignore;
    else delete item.ignore;
    const pattern = value("manifestSelectPattern").trim();
    if (pattern) {
      item.select = {
        pattern: pattern,
        count: Math.max(0, Math.round(Number(value("manifestSelectCount")) || 0)),
        spread: !!$("#manifestSelectSpread").checked,
        extra: splitManifestList(value("manifestSelectExtra")),
      };
    } else {
      delete item.select;
    }
    return item;
  }

  async function reloadPlan(volume) {
    const selected = volume != null ? volume : (admin.planVolume || "");
    const suffix = selected ? "?volume=" + encodeURIComponent(selected) : "";
    const data = await adminApi("/api/admin/manifest" + suffix);
    admin.plan = data;
    admin.planVolume = data.volume ? data.volume.id : selected;
    admin.planPreview = null;
    admin.planPending = null;
    admin.planDraft = null;
    admin.planEditing = "";
    admin.planInspect = null;
    admin.planDirty = false;
    return data;
  }

  async function loadManifestVolume(volume) {
    admin.planVolume = volume;
    try {
      await reloadPlan(volume);
      renderAdmin();
    } catch (err) {
      showToast((err && err.message) || "Volume change failed");
    }
  }

  function editManifestItem(id) {
    admin.planEditing = id;
    admin.planDraft = null;
    admin.planPreview = null;
    admin.planPending = null;
    admin.planInspect = null;
    admin.planDirty = false;
    renderAdmin();
    window.setTimeout(function () {
      const field = $("#manifestRepo");
      if (field) field.focus();
    }, 30);
  }

  function startNewManifestItem() {
    admin.planEditing = "";
    admin.planDraft = null;
    admin.planPreview = null;
    admin.planPending = null;
    admin.planInspect = null;
    admin.planDirty = false;
    renderAdmin();
    window.setTimeout(function () {
      const field = $("#manifestId");
      if (field) field.focus();
    }, 30);
  }

  function cancelManifest() {
    admin.planEditing = "";
    admin.planDraft = null;
    admin.planPreview = null;
    admin.planPending = null;
    admin.planInspect = null;
    admin.planDirty = false;
    renderAdmin();
  }

  function markManifestDirty() {
    admin.planDirty = true;
    const button = document.querySelector("[data-manifest-apply]");
    if (button) button.disabled = true;
    const note = $("#manifestPreviewState");
    if (note) note.textContent = "The form changed after the preview: recompute it before applying.";
  }

  async function inspectManifest() {
    const item = manifestItemFromForm();
    if (!item.repo) {
      showToast("Enter the repository to inspect");
      return;
    }
    const box = $("#manifestInspect");
    if (box) box.innerHTML = '<p class="panel-caption">Inspecting the repository…</p>';
    try {
      const info = await adminApi("/api/admin/manifest/inspect", {
        method: "POST",
        body: { volume: admin.planVolume, item: item },
      });
      admin.planInspect = info;
      if (box) box.innerHTML = manifestInspectHTML(info);
      const size = $("#manifestSize");
      if (size && !Number(size.value) && info.suggested_size_gb) size.value = info.suggested_size_gb;
      const license = $("#manifestLicense");
      if (license && !license.value && info.license) license.value = info.license;
      markManifestDirty();
    } catch (err) {
      if (box) box.innerHTML = '<p class="panel-caption">' + esc((err && err.message) || "Inspection failed") + "</p>";
      showToast((err && err.message) || "Inspection failed");
    }
  }

  async function requestManifestPreview(body, draft) {
    if (admin.planBusy) return;
    admin.planBusy = true;
    try {
      const preview = await adminApi("/api/admin/manifest/preview", { method: "POST", body: body });
      admin.planPreview = preview;
      admin.planPending = body;
      admin.planDraft = draft || null;
      admin.planDirty = false;
      renderAdmin();
      const panel = $("#manifestPreviewPanel");
      if (panel) panel.scrollIntoView({ behavior: "smooth", block: "start" });
      if (!preview.ok) showToast("Preview has errors: fix them and try again");
    } catch (err) {
      showToast((err && err.message) || "Preview failed");
    } finally {
      admin.planBusy = false;
    }
  }

  function previewManifestItem(event) {
    event.preventDefault();
    const item = manifestItemFromForm();
    if (!item.id) {
      showToast("ID is required");
      return;
    }
    if (!item.target) {
      showToast("Target is required");
      return;
    }
    const body = { volume: admin.planVolume, action: "upsert", item: item };
    requestManifestPreview(body, item);
  }

  function previewManifestImport(event) {
    event.preventDefault();
    const field = $("#manifestImportText");
    const text = field ? field.value : "";
    admin.planImportText = text;
    const replace = $("#manifestImportReplace");
    admin.planImportReplace = !!(replace && replace.checked);
    let parsed;
    try {
      parsed = JSON.parse(text);
    } catch (err) {
      showToast("Invalid JSON: " + err.message);
      return;
    }
    const items = Array.isArray(parsed) ? parsed : (parsed && Array.isArray(parsed.items) ? parsed.items : null);
    if (!items) {
      showToast("Expected an array of items or an object with items");
      return;
    }
    requestManifestPreview({
      volume: admin.planVolume,
      action: "import",
      items: items,
      replace: admin.planImportReplace,
    }, null);
  }

  async function removeManifestItem(id) {
    const confirmed = await askConfirm({
      title: "Remove from the manifest?",
      message: "Remove " + id + " from the manifest? The files stay on disk and the lock may still show them.",
      confirmLabel: "Remove from manifest",
      danger: true,
    });
    if (!confirmed) return;
    admin.planEditing = "";
    admin.planDraft = null;
    admin.planInspect = null;
    requestManifestPreview({ volume: admin.planVolume, action: "remove", id: id }, null);
  }

  async function applyManifest() {
    if (!admin.planPending || !admin.planPreview || !admin.planPreview.ok) return;
    if (admin.plan && admin.plan.volume && admin.plan.volume.read_only) {
      showToast("The volume is read-only");
      return;
    }
    if (admin.planDirty) {
      showToast("Recompute the preview before applying");
      return;
    }
    if (admin.planBusy) return;
    admin.planBusy = true;
    try {
      const body = Object.assign({}, admin.planPending, { base_sha256: admin.planPreview.base_sha256 });
      const result = await adminApi("/api/admin/manifest/apply", { method: "POST", body: body });
      showToast("Manifest updated" + (result.backup ? " · backup saved" : ""));
      admin.planPreview = null;
      admin.planPending = null;
      admin.planDraft = null;
      admin.planEditing = "";
      admin.planInspect = null;
      admin.planDirty = false;
      await reloadPlan(admin.planVolume);
      try {
        await loadCatalog();
      } catch (err) {
        /* the catalog also refreshes with the server refresh */
      }
      renderAdmin();
    } catch (err) {
      const details = err && err.data && Array.isArray(err.data.details) ? err.data.details : [];
      showToast(details.length ? details[0] : ((err && err.message) || "Apply failed"));
    } finally {
      admin.planBusy = false;
    }
  }

  const SETTINGS_PAGES = [
    { id: "access", label: "Access & security" },
    { id: "hf", label: "Hugging Face" },
    { id: "engine", label: "Download engine" },
    { id: "providers", label: "AI providers" },
    { id: "sharing", label: "Sharing" },
    { id: "docs", label: "Documentation" },
    { id: "advanced", label: "Advanced" },
  ];

  function settingsSourceLabel(source) {
    const labels = {
      console: "Settings",
      configuration: "arca.toml",
      environment: "Environment",
      loopback: "Localhost (no token)",
      default: "Default",
      none: "Not set",
    };
    return labels[source] || source || "Unknown";
  }

  function settingsStateBadge(set, source) {
    if (!set && source === "loopback") return '<span class="admin-badge">local only</span>';
    return set
      ? '<span class="admin-badge ok">saved</span><span class="admin-muted">' + esc(settingsSourceLabel(source)) + "</span>"
      : '<span class="admin-badge off">not set</span>';
  }

  function settingsNoticeHTML(extra) {
    const message = admin.settingsError || admin.settingsNotice || extra || "";
    if (!message) return "";
    return '<div class="callout admin-notice"><strong>Settings</strong><p>' + esc(message) + "</p></div>";
  }

  function settingsSubnavHTML() {
    return '<nav class="settings-nav" aria-label="Settings sections">' +
      SETTINGS_PAGES.map(function (page) {
        const active = page.id === admin.settingsPage;
        return '<button class="settings-nav-btn' + (active ? " is-active" : "") + '" type="button" data-settings-page="' +
          page.id + '"' + (active ? ' aria-current="page"' : "") + ">" + esc(page.label) + "</button>";
      }).join("") +
      "</nav>";
  }

  function adminSettingsHTML() {
    const page = admin.settingsPage || "access";
    const settings = admin.settings;
    let body = "";
    if (!settings && admin.settingsError) {
      body = '<section class="panel"><div class="panel-head"><h2>Settings unavailable</h2></div>' +
        '<p class="panel-caption">' + esc(admin.settingsError) + "</p>" +
        '<button class="btn btn-ghost btn-sm" type="button" data-admin-refresh-settings>Retry</button></section>';
    } else if (!settings) {
      body = '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    } else if (page === "hf") {
      body = settingsHfHTML(settings);
    } else if (page === "engine") {
      body = settingsEngineHTML(settings);
    } else if (page === "providers") {
      body = adminEnginesHTML();
    } else if (page === "sharing") {
      body = settingsSharingHTML(settings);
    } else if (page === "docs") {
      body = settingsDocsHTML(settings);
    } else if (page === "advanced") {
      body = settingsAdvancedHTML(settings);
    } else {
      body = settingsAccessHTML(settings);
    }
    return '<div class="panel-head settings-head"><div><h2>Settings</h2>' +
      '<p class="panel-caption">Every operational setting lives here. Tokens are write-only: Arca shows whether they are set and where they come from, never the value.</p></div>' +
      '<span class="panel-note">arcad ' + esc(settings ? settings.version || "" : "") + "</span></div>" +
      settingsSubnavHTML() +
      (settings ? settingsNoticeHTML() : "") +
      body;
  }

  function settingsAccessHTML(settings) {
    const access = settings.access || {};
    const busy = admin.settingsBusy === "access";
    const runnerInFile = access.runner_token_source === "configuration";
    const adminInFile = access.admin_token_source === "configuration";
    return '<form id="settingsAccessForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Listener</h2><span class="panel-note">' +
      esc(access.config_path || "") + "</span></div>" +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>Bind address</span><input class="form-input" id="settingsBind" value="' + esc(access.bind || "127.0.0.1:8080") + '" spellcheck="false" placeholder="127.0.0.1:8080"></label>' +
      '<div class="field"><span>Source</span><p class="panel-caption">' + esc(settingsSourceLabel(access.bind_source)) + "</p></div>" +
      "</div>" +
      '<p class="panel-caption">Use <code>127.0.0.1:8080</code> for this machine only. A non-loopback bind exposes the console on the network and requires an admin token.</p></section>' +
      '<section class="panel"><div class="panel-head"><h2>Access tokens</h2><span class="panel-note">write-only</span></div>' +
      '<div class="admin-form-grid">' +
      '<label class="field wide"><span>Runner token</span>' +
      '<input class="form-input" type="password" id="settingsRunnerToken" value="" autocomplete="new-password" placeholder="' +
      (access.runner_token_set ? "saved - leave blank to keep" : "optional") + '"></label>' +
      '<div class="field wide"><span>Status</span><p class="panel-caption">' + settingsStateBadge(access.runner_token_set, access.runner_token_source) + "</p></div>" +
      (runnerInFile ? '<label class="checkline"><input type="checkbox" id="settingsClearRunnerToken"> Remove the saved runner token</label>' : "") +
      (access.runner_token_source === "environment" ? '<p class="panel-caption wide">The current token comes from <code>ARCA_TOKEN</code>. A token saved here overrides it after a restart.</p>' : "") +
      '<label class="field wide"><span>Admin token</span>' +
      '<input class="form-input" type="password" id="settingsAdminToken" value="" autocomplete="new-password" placeholder="' +
      (access.admin_token_set ? "saved - leave blank to keep" : "optional on localhost") + '"></label>' +
      '<div class="field wide"><span>Status</span><p class="panel-caption">' + settingsStateBadge(access.admin_token_set, access.admin_token_source) + "</p></div>" +
      (adminInFile ? '<label class="checkline"><input type="checkbox" id="settingsClearAdminToken"> Remove the saved admin token</label>' : "") +
      (access.admin_token_source === "environment" ? '<p class="panel-caption wide">The current token comes from <code>ARCA_ADMIN_TOKEN</code>. A token saved here overrides it after a restart.</p>' : "") +
      "</div>" +
      '<p class="panel-caption">The runner token protects API routes, including downloads; the admin token protects configuration, jobs and plan approvals. When both are set, admin requests must carry both. The environment variables <code>ARCA_TOKEN</code> and <code>ARCA_ADMIN_TOKEN</code> apply when the file is empty. Restart arcad to apply changes.</p></section>' +
      '<section class="panel"><div class="panel-head"><h2>Recovery</h2><span class="panel-note">bootstrap stays offline</span></div>' +
      '<p class="panel-caption">A wrong bind or token can lock you out of the console. Keep shell access to the machine: edit <code>arca.toml</code> and restart arcad, or run <code>arcad init</code> to regenerate a configuration. A backup of the previous file is written next to it before every save.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy ? " disabled" : "") + ">Save access settings</button>" +
      '<span class="form-note">Restart required after saving.</span></div>' +
      "</form>";
  }

  function settingsHfTestHTML(test, fallbackEndpoint) {
    if (!test) return "";
    if (test.error) {
      return '<div class="callout admin-notice"><strong>Test failed</strong><p>' + esc(test.error) + "</p></div>";
    }
    const tokenLine = test.account
      ? " - account <strong>" + esc(test.account) + "</strong>"
      : test.token_verified
        ? " - token accepted"
        : test.authenticated
          ? " - token not verified (whoami not available)"
          : " - no token";
    return '<div class="callout admin-notice"><strong>Connection ok</strong><p>Endpoint: <code>' +
      esc(test.endpoint || fallbackEndpoint || "") + "</code> - sample repo revision <code>" +
      esc(String(test.sample_revision || "").slice(0, 12)) + "</code>" + tokenLine + "</p></div>";
  }

  function settingsHfHTML(settings) {
    const hf = settings.hf || {};
    const busy = admin.settingsBusy === "hf";
    const inConsole = hf.token_source === "console";
    const test = admin.settingsHfTest;
    const testHTML = settingsHfTestHTML(test, hf.endpoint);
    const sourceNote = hf.token_source === "configuration"
      ? "The current token comes from <code>[engine] hf_token</code> in arca.toml. A token saved here overrides it without editing the file."
      : hf.token_source === "environment"
        ? "The current token comes from the environment. A token saved here overrides it; the environment stays unchanged."
        : "";
    return '<form id="settingsHfForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Hugging Face access</h2><span class="panel-note">private and gated repositories</span></div>' +
      '<div class="admin-form-grid">' +
      '<label class="field wide"><span>Endpoint</span><input class="form-input" id="settingsHfEndpoint" value="' + esc(hf.endpoint || "https://huggingface.co") + '" spellcheck="false" placeholder="https://huggingface.co"></label>' +
      '<label class="field wide"><span>Token variable</span><input class="form-input" id="settingsHfTokenEnv" value="' + esc(hf.token_env || "") + '" spellcheck="false" placeholder="HF_TOKEN"></label>' +
      '<label class="field wide"><span>Token</span><input class="form-input" type="password" id="settingsHfToken" value="" autocomplete="new-password" placeholder="' +
      (hf.token_set ? "saved - leave blank to keep" : "optional for public repositories") + '"></label>' +
      '<div class="field wide"><span>Status</span><p class="panel-caption">' + settingsStateBadge(hf.token_set, hf.token_source) + "</p></div>" +
      (inConsole ? '<label class="checkline"><input type="checkbox" id="settingsHfClear"> Remove the token saved here</label>' : "") +
      (sourceNote ? '<p class="panel-caption wide">' + sourceNote + "</p>" : "") +
      "</div>" +
      '<div class="admin-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-settings-hf-test' + (busy ? " disabled" : "") + ">Test connection</button>" +
      (inConsole ? '<button class="link-btn danger" type="button" data-settings-hf-clear>Clear token field</button>' : "") +
      "</div>" +
      '<div id="settingsHfTest">' + testHTML + "</div>" +
      '<p class="panel-caption">A token saved here is stored in <code>state/control.json</code> and applies to new download and verification jobs immediately. Precedence: this token, then <code>[engine] hf_token</code>, then the token variable or <code>HUGGING_FACE_HUB_TOKEN</code>. The CLI reads the same settings, so <code>arcad download</code> and the console share one configuration.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy ? " disabled" : "") + ">Save Hugging Face settings</button>" +
      '<span class="form-note">Applies without restart.</span></div>' +
      "</form>";
  }

  function settingsEngineHTML(settings) {
    const engine = (admin.control && admin.control.engine) || settings.engine || {};
    const busy = admin.settingsBusy === "engine";
    return '<form id="settingsEngineForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Download engine</h2><span class="panel-note">built-in Rust</span></div>' +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>Reserved space (GB)</span><input class="form-input" type="number" min="0" step="1" id="engineReserve" value="' + esc(engine.reserve_gb == null ? 50 : engine.reserve_gb) + '"></label>' +
      '<label class="field"><span>Parallel downloads</span><input class="form-input" type="number" min="1" max="32" id="engineJobs" value="' + esc(engine.download_jobs || 8) + '"></label>' +
      "</div>" +
      '<p class="panel-caption">The engine downloads, resumes, verifies and imports without other runtimes. Admin jobs apply these values immediately; <code>arcad download</code> reads them at startup unless <code>--jobs</code> or <code>--reserve-gb</code> is given. Reserved space stays free: a download fails when its size plus the reserve exceeds the volume free space.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy ? " disabled" : "") + ">Save engine settings</button>" +
      '<span class="form-note">Applies to new jobs.</span></div>' +
      "</form>";
  }

  function settingsDocsHTML(settings) {
    const control = admin.control || {};
    const docs = control.docs || {};
    const busy = admin.settingsBusy === "docs";
    return '<form id="settingsDocsForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Automatic documentation</h2><span class="panel-note">after each download</span></div>' +
      '<div class="admin-form-grid">' +
      '<label class="checkline"><input type="checkbox" id="docsAutoGenerate"' + (docs.auto_generate ? " checked" : "") + "> Generate a proposal after the download</label>" +
      '<label class="checkline"><input type="checkbox" id="docsAutoPublish"' + (docs.auto_publish ? " checked" : "") + "> Publish without review (not recommended)</label>" +
      '<label class="checkline"><input type="checkbox" id="docsIncludeReadme"' + (docs.include_readme !== false ? " checked" : "") + "> Include README and model card in the fact pack</label>" +
      '<div class="field wide"><span>Documentation languages</span><div class="docs-langs">' +
      '<label class="checkline"><input type="checkbox" data-auto-doc-lang="en"' + ((docs.languages || ["en", "it"]).indexOf("en") >= 0 ? " checked" : "") + "> English</label>" +
      '<label class="checkline"><input type="checkbox" data-auto-doc-lang="it"' + ((docs.languages || ["en", "it"]).indexOf("it") >= 0 ? " checked" : "") + "> Italian</label>" +
      "</div></div>" +
      '<label class="field"><span>README limit (bytes)</span><input class="form-input" type="number" min="2000" max="200000" id="docsMaxReadme" value="' + esc(docs.max_readme_bytes || 24000) + '"></label>' +
      "</div>" +
      '<p class="panel-caption">The fact pack is deterministic. The LLM writes only the narrative; numbers, license, revision and SHA256 come from the lock. Approved curation goes to <code>state/curation.json</code>, not the manifest.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy ? " disabled" : "") + ">Save documentation settings</button>" +
      '<span class="form-note">Applies to new documentation jobs.</span></div>' +
      "</form>";
  }

  function settingsSharingHTML(settings) {
    const sharing = settings.sharing || {};
    const busy = admin.settingsBusy === "sharing";
    const option = function (value, label, current) {
      return '<option value="' + value + '"' + (value === current ? " selected" : "") + ">" + label + "</option>";
    };
    return '<form id="settingsSharingForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Sharing configuration</h2>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="sharing">Live sessions</button></div>' +
      '<div class="callout"><strong>Experimental · do not use yet</strong>' +
      "<p>Peer-to-peer sharing is in testing. Leave it disabled until further notice.</p></div>" +
      '<div class="admin-form-grid">' +
      '<label class="checkline wide"><input type="checkbox" id="settingsSharingEnabled"' + (sharing.enabled ? " checked" : "") + "> Allow live discovery (DNS seed, DHT, PEX)</label>" +
      '<label class="field"><span>Mode</span><select class="form-input" id="settingsSharingMode">' +
      option("lan", "LAN only", sharing.mode) + option("wide", "Wide area", sharing.mode) + "</select></label>" +
      '<label class="field"><span>Transport</span><select class="form-input" id="settingsSharingProtocol">' +
      option("tcp+utp", "TCP + uTP", sharing.protocol) + option("tcp", "TCP only", sharing.protocol) + option("utp", "uTP only", sharing.protocol) + "</select></label>" +
      '<label class="field"><span>Encryption</span><select class="form-input" id="settingsSharingEncryption">' +
      option("prefer", "Prefer", sharing.encryption) + option("require", "Require", sharing.encryption) + option("disable", "Disable", sharing.encryption) + "</select></label>" +
      '<label class="field"><span>Listen address</span><input class="form-input" id="settingsSharingListen" value="' + esc(sharing.listen || "") + '" spellcheck="false" placeholder="0.0.0.0:6881"></label>' +
      '<label class="field"><span>Max sessions</span><input class="form-input" type="number" min="1" max="64" id="settingsSharingMaxSessions" value="' + esc(sharing.max_sessions || 4) + '"></label>' +
      '<label class="field"><span>Max connections</span><input class="form-input" type="number" min="1" max="1024" id="settingsSharingMaxConnections" value="' + esc(sharing.max_connections || 64) + '"></label>' +
      '<label class="field"><span>Upload slots</span><input class="form-input" type="number" min="1" max="64" id="settingsSharingUploadSlots" value="' + esc(sharing.upload_slots || 8) + '"></label>' +
      '<label class="field"><span>Download limit (bytes/s)</span><input class="form-input" type="number" min="0" id="settingsSharingDownloadRate" value="' + esc(sharing.download_rate_bytes == null ? "" : sharing.download_rate_bytes) + '" placeholder="unlimited"></label>' +
      '<label class="field"><span>Upload limit (bytes/s)</span><input class="form-input" type="number" min="0" id="settingsSharingUploadRate" value="' + esc(sharing.upload_rate_bytes == null ? "" : sharing.upload_rate_bytes) + '" placeholder="unlimited"></label>' +
      '<label class="field wide"><span>Known peers</span><textarea class="form-input" id="settingsSharingPeers" rows="3" spellcheck="false" placeholder="192.0.2.10:6881">' +
      esc((sharing.peers || []).join("\n")) + "</textarea></label>" +
      "</div>" +
      '<p class="panel-caption">This edits the common <code>[sharing]</code> keys. <strong>Live discovery</strong> is separate from the master switch in the Sharing tab: sessions need the master switch and a per-item opt-in, and discovery additionally needs the seed host configured under <strong>Advanced</strong>. The runtime reads this file at startup: save, then restart arcad.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy || !sharing.sha256 ? " disabled" : "") + ">Save sharing settings</button>" +
      '<span class="form-note">Restart required after saving.</span></div>' +
      "</form>";
  }

  function settingsAdvancedHTML(settings) {
    const advanced = settings.advanced || {};
    const busy = admin.settingsBusy === "advanced";
    const backups = Array.isArray(advanced.backups) ? advanced.backups : [];
    const rawSharing = admin.sharingSettings;
    const rawSharingNotice = rawSharing ? (admin.sharingSettingsError || admin.sharingSettingsNotice) : "";
    const rawSharingHTML = rawSharing
      ? (rawSharingNotice
          ? '<div class="callout admin-notice"><strong>Sharing configuration</strong><p>' + esc(rawSharingNotice) + "</p></div>"
          : "") +
        '<div class="admin-line"><strong>Path</strong><code>' + esc(rawSharing.path || "") + "</code></div>" +
        '<div class="admin-line"><strong>Base hash</strong><code>' + esc(String(rawSharing.sha256 || "").slice(0, 16)) + "</code></div>" +
        '<textarea class="form-input sharing-config" id="sharingSettingsToml" rows="18" spellcheck="false">' + esc(admin.sharingSettingsDraft) + "</textarea>" +
        '<div class="admin-actions">' +
        '<button class="btn btn-primary btn-sm" type="button" data-sharing-settings-save' + (!admin.sharingSettingsDirty || admin.sharingSettingsBusy ? " disabled" : "") + ">Save raw [sharing] TOML</button>" +
        '<button class="btn btn-ghost btn-sm" type="button" data-sharing-settings-reload' + (admin.sharingSettingsBusy ? " disabled" : "") + ">Reload from disk</button>" +
        "</div>" +
        '<p class="panel-caption">Only the <code>[sharing]</code> table and its sub-tables are replaced: comments and every other section stay untouched. Arca validates the whole file, writes a timestamped backup and replaces the file atomically.</p>'
      : admin.sharingSettingsError
        ? '<p class="panel-caption">' + esc(admin.sharingSettingsError) + "</p>" +
          '<button class="btn btn-ghost btn-sm" type="button" data-sharing-settings-reload>Retry</button>'
        : '<div class="sk w60"></div><div class="sk w90"></div><div class="sk w70"></div>';
    return '<form id="settingsAdvancedForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>Runtime</h2><span class="panel-note">restart required</span></div>' +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>Index refresh (seconds)</span><input class="form-input" type="number" min="0" max="86400" id="settingsRefreshSecs" value="' + esc(advanced.refresh_secs == null ? 30 : advanced.refresh_secs) + '"></label>' +
      '<label class="field"><span>Index cache path</span><input class="form-input" id="settingsCache" value="' + esc(advanced.cache || "") + '" spellcheck="false"></label>' +
      '<div class="field"><span>State directory</span><p class="panel-caption"><code>' + esc(advanced.state_dir || "") + "</code></p></div>" +
      '<div class="field"><span>Sources</span><p class="panel-caption">refresh: ' + esc(settingsSourceLabel(advanced.refresh_source)) + " - cache: " + esc(settingsSourceLabel(advanced.cache_source)) + "</p></div>" +
      "</div>" +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit"' + (busy ? " disabled" : "") + ">Save advanced settings</button>" +
      '<span class="form-note">Restart required after saving.</span></div></section></form>' +
      updateCardHTML() +
      '<section class="panel"><div class="panel-head"><h2>Release backfill</h2><span class="panel-note">additive sidecars</span></div>' +
      '<p class="panel-caption">Derive an immutable release descriptor and aliases for every existing lock. The preview never writes. Apply writes only to writable volumes, marks old descriptors as metadata-only when a target was reused, and records an audit entry.</p>' +
      '<div class="admin-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-release-backfill="preview">Preview backfill</button>' +
      '<button class="btn btn-primary btn-sm" type="button" data-release-backfill="apply">Apply backfill</button>' +
      "</div><div id=\"releaseBackfillResult\" class=\"release-backfill-result\"></div></section>" +
      '<section class="panel"><div class="panel-head"><h2>Release retention</h2><span class="panel-note">preview before deleting</span></div>' +
      '<p class="panel-caption">Updates snapshot the previous target when <code>[registry] keep_releases</code> is greater than zero. Pruning keeps the current release plus the newest historical releases and turns older descriptors into metadata-only entries; pinned releases are never pruned. Apply refuses read-only volumes.</p>' +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>Artifact ID</span><input class="form-input" id="releasePruneArtifact" spellcheck="false" placeholder="org/model"></label>' +
      '<label class="field"><span>Keep historical releases</span><input class="form-input" type="number" min="0" id="releasePruneKeep" placeholder="config default"></label>' +
      "</div>" +
      '<div class="admin-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-release-prune="preview">Preview prune</button>' +
      '<button class="btn btn-primary btn-sm" type="button" data-release-prune="apply">Apply prune</button>' +
      "</div><div id=\"releasePruneResult\" class=\"release-backfill-result\"></div></section>" +
      '<section class="panel"><div class="panel-head"><h2>Blob store</h2><span class="panel-note">content-addressed objects</span></div>' +
      '<p class="panel-caption">Store each locked file once under <code>00_meta/objects/sha256</code>. Ingest also restores a target file from its object when the object is present. Garbage collection previews unreferenced objects; apply deletes them only on writable volumes, keeps every lock and available release, and skips objects younger than an hour.</p>' +
      '<div class="admin-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-objects-action="ingest">Store existing objects</button>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-objects-action="gc-preview">Preview GC</button>' +
      '<button class="btn btn-primary btn-sm" type="button" data-objects-action="gc-apply">Apply GC</button>' +
      "</div><div id=\"objectsResult\" class=\"release-backfill-result\"></div></section>" +
      '<section class="panel"><div class="panel-head"><h2>Sharing, discovery and reachability</h2><span class="panel-note">raw TOML - restart required</span></div>' +
      rawSharingHTML + "</section>" +
      '<section class="panel"><div class="panel-head"><h2>Read-only configuration</h2><span class="panel-note">secrets redacted</span></div>' +
      '<div class="admin-line"><strong>File</strong><code>' + esc(advanced.config_path || "") + "</code></div>" +
      '<div class="admin-line"><strong>SHA-256</strong><code>' + esc(advanced.config_sha256 || "") + "</code></div>" +
      '<details class="doc-details"><summary>Show redacted arca.toml</summary><pre class="markdown-view">' + esc(advanced.raw_toml || "") + "</pre></details></section>" +
      '<section class="panel"><div class="panel-head"><h2>Backups</h2><span class="panel-note">' + fmtNum(backups.length) + " recent</span></div>" +
      (backups.length
        ? '<ul class="settings-backups">' + backups.map(function (path) { return "<li><code>" + esc(path) + "</code></li>"; }).join("") + "</ul>"
        : '<p class="panel-caption">No configuration backups yet. Arca writes one before every save.</p>') +
      "</section>";
  }

  function adminEnginesHTML() {
    const control = admin.control || {};
    const providers = Array.isArray(control.providers) ? control.providers : [];
    const tasks = control.tasks || {};
    const cards = providers.map(providerCardHTML).join("");
    const taskRow = function (name, label, task, note) {
      task = task || {};
      const options = providers.map(function (p) {
        return '<option value="' + esc(p.id) + '"' + (p.id === task.provider ? " selected" : "") + ">" + esc(p.name || p.id) + "</option>";
      }).join("");
      return '<tr><td><label class="checkline"><input type="checkbox" data-task="' + name + '" data-task-field="enabled"' + (task.enabled ? " checked" : "") + "> <strong>" + esc(label) + "</strong></label>" +
        (note ? '<div class="admin-muted">' + esc(note) + "</div>" : "") + "</td>" +
        '<td><select class="form-input" data-task="' + name + '" data-task-field="provider">' +
        '<option value="">—</option>' + options + "</select></td>" +
        '<td><select class="form-input" data-task="' + name + '" data-task-field="model">' +
        taskModelOptionsHTML(task.provider, task.model) + "</select>" +
        '<div class="model-caps" data-task-caps="' + name + '">' + taskModelCapsHTML(task.provider, task.model) + "</div></td>" +
        '<td><input class="form-input" data-task="' + name + '" data-task-field="fallback" value="' + esc((task.fallback || []).join(", ")) + '" placeholder="fallback provider ids"></td>' +
        '<td><input class="form-input small" type="number" min="64" max="32000" data-task="' + name + '" data-task-field="max_tokens" value="' + esc(task.max_tokens || 1400) + '"></td>' +
        '<td><div class="task-test"><button class="btn btn-ghost btn-sm" type="button" data-task-test="' + name + '">Test</button><div class="admin-test-result" data-task-result="' + name + '"></div></div></td></tr>';
    };
    return '<form id="enginesForm" autocomplete="off">' +
      '<section class="panel"><div class="panel-head"><h2>OpenAI-compatible providers</h2><button class="btn btn-ghost btn-sm" type="button" data-provider-add>Add provider</button></div>' +
      '<p class="panel-caption">Ollama, Strata, vLLM, llama.cpp, LM Studio, OpenRouter and cloud. The key stays on the server: the browser only receives <code>***</code>. If you fill in <code>api_key_env</code>, Arca reads the key from the environment. Test runs a real completion with the model Arca uses for its tasks: a cold load can take minutes.</p>' +
      '<div id="providerList">' + cards + "</div></section>" +
      '<section class="panel"><div class="panel-head"><h2>Task → model</h2><span class="panel-note">editable map</span></div>' +
      '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Task</th><th>Provider</th><th>Model</th><th>Fallback</th><th>Max tokens</th><th></th></tr></thead><tbody>' +
      taskRow("docs", "docs", tasks.docs, "cards, summaries, tags") +
      taskRow("tags", "tags", tasks.tags, "fast classification") +
      taskRow("curator", "curator", tasks.curator, "plan proposals, coming soon") +
      "</tbody></table></div>" +
      '<p class="panel-caption">If the model is empty, Arca uses the first model saved in the provider. The fallback list is tried in order; when it is empty, every other enabled provider is tried as a last resort. The same model name is used on each provider. Test saves the task map, tries the providers in the same order and runs a real completion. The progress line shows the model and elapsed time; a cold load can take minutes and the test waits up to 15 minutes.</p></section>' +
      '<div class="admin-savebar"><button class="btn btn-primary" type="submit">Save AI providers</button><span id="enginesMessage" class="form-note"></span></div>' +
      "</form>";
  }

  function providerCardHTML(provider, index) {
    const p = provider || {};
    const isNew = !p.id;
    return '<div class="provider-card" data-provider-card>' +
      '<div class="provider-head"><div><strong>' + esc(p.name || p.id || "New provider") + '</strong><span class="admin-muted">' + esc(p.base_url || "base_url to configure") + "</span></div>" +
      '<div class="provider-actions"><button class="btn btn-ghost btn-sm" type="button" data-provider-connect>' + (Array.isArray(p.model_catalog) && p.model_catalog.length ? "Refresh models" : "Connect") + '</button><button class="btn btn-ghost btn-sm" type="button" data-provider-test>Test</button><button class="link-btn danger" type="button" data-provider-remove>Remove</button></div></div>' +
      '<div class="admin-form-grid">' +
      '<label class="field"><span>ID</span><input class="form-input" data-provider-field="id" value="' + esc(p.id || "") + '" ' + (isNew ? 'placeholder="e.g. ollama"' : "readonly") + "></label>" +
      '<label class="field"><span>Name</span><input class="form-input" data-provider-field="name" value="' + esc(p.name || "") + '" placeholder="Local Ollama"></label>' +
      '<label class="field wide"><span>Base URL</span><input class="form-input" data-provider-field="base_url" value="' + esc(p.base_url || "") + '" placeholder="http://127.0.0.1:11434/v1"></label>' +
      '<label class="field"><span>API key</span><input class="form-input" type="password" data-provider-field="api_key" value="" placeholder="' + (p.api_key_set ? "•••••• saved" : "optional") + '" autocomplete="new-password"></label>' +
      '<label class="field"><span>Key variable</span><input class="form-input" data-provider-field="api_key_env" value="' + esc(p.api_key_env || "") + '" placeholder="OPENROUTER_API_KEY"></label>' +
      "</div>" +
      '<div class="provider-models">' + providerModelsHTML(p) + "</div>" +
      '<div class="provider-foot">' +
      '<label class="checkline"><input type="checkbox" data-provider-field="enabled"' + (p.enabled !== false ? " checked" : "") + "> Enabled</label>" +
      '<label class="checkline"><input type="checkbox" data-provider-field="allow_private"' + (p.allow_private ? " checked" : "") + "> Allowed for gated/private items</label>" +
      (p.api_key_set ? '<label class="checkline"><input type="checkbox" data-provider-field="api_key_clear"> Remove saved key</label>' : "") +
      '<div class="admin-test-result" data-provider-result></div>' +
      "</div></div>";
  }

  function providerModelsHTML(provider) {
    const catalog = Array.isArray(provider.model_catalog) ? provider.model_catalog : [];
    const fallback = Array.isArray(provider.models)
      ? provider.models.map(function (id) { return { id: id }; })
      : [];
    const models = catalog.length ? catalog : fallback;
    const fetched = provider.models_fetched_at ? " · updated " + fmtDate(provider.models_fetched_at) : "";
    if (!models.length) {
      return '<div class="provider-models-head"><span>Models</span><span class="admin-muted">not connected</span></div>' +
        '<p class="panel-caption">Press <strong>Connect</strong> to save this provider and read its model list and capabilities.</p>';
    }
    const rows = models.map(function (model) {
      return '<div class="model-row"><div class="model-row-head"><strong>' + esc(model.name || model.id) + '</strong>' +
        (model.name && model.name !== model.id ? '<span class="admin-muted">' + esc(model.id) + "</span>" : "") +
        "</div>" + modelMetaHTML(model) + "</div>";
    }).join("");
    return '<div class="provider-models-head"><span>Models</span><span class="admin-muted">' +
      fmtNum(models.length) + fetched + "</span></div>" +
      '<div class="model-list">' + rows + "</div>";
  }

  function modelMetaHTML(model) {
    const parts = [];
    if (model.parameter_size) parts.push(esc(model.parameter_size));
    if (model.quantization) parts.push(esc(model.quantization));
    if (model.family) parts.push(esc(model.family));
    if (model.context_length) parts.push(fmtContext(model.context_length) + " ctx");
    if (model.size_bytes) parts.push(fmtBytes(model.size_bytes));
    const caps = modelCapBadgesHTML(model);
    return (parts.length ? '<div class="model-meta">' + parts.join(" · ") + "</div>" : "") +
      (caps ? '<div class="model-caps">' + caps + "</div>" : "");
  }

  function modelCapBadgesHTML(model) {
    const capabilities = Array.isArray(model.capabilities) ? model.capabilities : [];
    const labels = { text: "text", vision: "vision", audio: "audio", tools: "tools", reasoning: "reasoning", json: "JSON", embedding: "embedding" };
    return capabilities.map(function (capability) {
      return '<span class="model-badge ' + esc(capability) + '">' + esc(labels[capability] || capability) + "</span>";
    }).join("");
  }

  function fmtContext(tokens) {
    const value = Number(tokens) || 0;
    if (value >= 1024 * 1024) return Math.round(value / (1024 * 1024)) + "M";
    if (value >= 1024) return Math.round(value / 1024) + "k";
    return String(value);
  }

  function providerModels(providerId) {
    const providers = (admin.control && Array.isArray(admin.control.providers)) ? admin.control.providers : [];
    const provider = providers.find(function (candidate) { return candidate.id === providerId; });
    if (!provider) return [];
    if (Array.isArray(provider.model_catalog) && provider.model_catalog.length) return provider.model_catalog;
    return Array.isArray(provider.models) ? provider.models.map(function (id) { return { id: id }; }) : [];
  }

  function taskModelOptionsHTML(providerId, selected) {
    const models = providerModels(providerId);
    if (!models.length) {
      const placeholder = providerId ? "connect the provider first" : "select a provider first";
      if (selected) {
        return '<option value="">auto (first model)</option>' +
          '<option value="' + esc(selected) + '" selected>' + esc(selected) + " (not in current list)</option>";
      }
      return '<option value="">' + placeholder + "</option>";
    }
    let html = '<option value="">auto (first model)</option>';
    let found = false;
    models.forEach(function (model) {
      const isSelected = model.id === selected;
      if (isSelected) found = true;
      html += '<option value="' + esc(model.id) + '"' + (isSelected ? " selected" : "") + ">" + esc(model.id) + "</option>";
    });
    if (selected && !found) {
      html += '<option value="' + esc(selected) + '" selected>' + esc(selected) + " (not in current list)</option>";
    }
    return html;
  }

  function taskModelCapsHTML(providerId, modelId) {
    if (!modelId) return "";
    const model = providerModels(providerId).find(function (candidate) { return candidate.id === modelId; });
    if (!model) return "";
    const badges = modelCapBadgesHTML(model);
    const meta = [];
    if (model.parameter_size) meta.push(esc(model.parameter_size));
    if (model.quantization) meta.push(esc(model.quantization));
    if (model.context_length) meta.push(fmtContext(model.context_length) + " ctx");
    return (meta.length ? '<span class="model-meta">' + meta.join(" · ") + "</span>" : "") + badges;
  }

  function updateTaskModelRow(providerSelect) {
    const row = providerSelect.closest("tr");
    if (!row) return;
    const name = providerSelect.dataset.task;
    const modelSelect = row.querySelector('[data-task-field="model"]');
    if (!modelSelect) return;
    modelSelect.innerHTML = taskModelOptionsHTML(providerSelect.value, "");
    updateTaskModelCaps(name);
  }

  function updateTaskModelCaps(name) {
    const modelSelect = document.querySelector('[data-task="' + name + '"][data-task-field="model"]');
    const providerSelect = document.querySelector('[data-task="' + name + '"][data-task-field="provider"]');
    const caps = document.querySelector('[data-task-caps="' + name + '"]');
    if (!caps || !modelSelect || !providerSelect) return;
    caps.innerHTML = taskModelCapsHTML(providerSelect.value, modelSelect.value);
  }

  function collectControlFromForm() {
    const base = admin.control || {};
    const providers = $$("#providerList .provider-card").map(function (card) {
      const get = function (name) { return card.querySelector('[data-provider-field="' + name + '"]'); };
      const id = get("id") ? get("id").value.trim() : "";
      const original = (base.providers || []).find(function (p) { return p.id === id; }) || {};
      const keyInput = get("api_key");
      const clear = get("api_key_clear");
      let apiKey = "";
      if (clear && clear.checked) apiKey = "";
      else if (keyInput && keyInput.value.trim()) apiKey = keyInput.value.trim();
      else if (original.api_key === "***") apiKey = "***";
      const baseUrl = get("base_url") ? get("base_url").value.trim() : "";
      const sameBase = baseUrl.replace(/\/+$/, "") === String(original.base_url || "").replace(/\/+$/, "");
      return {
        id: id,
        name: get("name") ? get("name").value.trim() : "",
        kind: original.kind || "openai",
        base_url: baseUrl,
        api_key: apiKey,
        api_key_env: get("api_key_env") ? get("api_key_env").value.trim() : "",
        models: sameBase && Array.isArray(original.models) ? original.models : [],
        allow_private: !!(get("allow_private") && get("allow_private").checked),
        enabled: !!(get("enabled") && get("enabled").checked),
      };
    }).filter(function (p) { return p.id || p.base_url || p.name; });
    const tasks = {};
    ["docs", "tags", "curator"].forEach(function (name) {
      const get = function (field) {
        return document.querySelector('[data-task="' + name + '"][data-task-field="' + field + '"]');
      };
      const original = (base.tasks && base.tasks[name]) || {};
      tasks[name] = {
        enabled: !!(get("enabled") && get("enabled").checked),
        provider: get("provider") ? get("provider").value : "",
        model: get("model") ? get("model").value.trim() : "",
        fallback: get("fallback") ? get("fallback").value.split(",").map(function (v) { return v.trim(); }).filter(Boolean) : [],
        language: original.language || "en",
        max_tokens: get("max_tokens") ? Number(get("max_tokens").value) || 1400 : (original.max_tokens || 1400),
        temperature: original.temperature == null ? 0.25 : original.temperature,
      };
    });
    const baseEngine = base.engine || {};
    const reserveField = $("#engineReserve");
    const jobsField = $("#engineJobs");
    const docsForm = $("#docsAutoGenerate");
    const baseDocs = base.docs || {};
    return {
      schema: base.schema || 1,
      providers: providers,
      tasks: tasks,
      hf: base.hf || { endpoint: "", token: "", token_env: "" },
      engine: {
        reserve_gb: reserveField ? Number(reserveField.value) || 0 : Number(baseEngine.reserve_gb == null ? 50 : baseEngine.reserve_gb),
        download_jobs: jobsField ? Number(jobsField.value) || 8 : Number(baseEngine.download_jobs || 8),
      },
      docs: docsForm ? {
        auto_generate: !!($("#docsAutoGenerate") && $("#docsAutoGenerate").checked),
        auto_publish: !!($("#docsAutoPublish") && $("#docsAutoPublish").checked),
        include_readme: !!($("#docsIncludeReadme") && $("#docsIncludeReadme").checked),
        max_readme_bytes: Number(($("#docsMaxReadme") || {}).value) || 24000,
        languages: (function () {
          const checked = $$("[data-auto-doc-lang]").filter(function (el) { return el.checked; })
            .map(function (el) { return el.dataset.autoDocLang; });
          return checked.length ? checked : ["en"];
        })(),
      } : {
        auto_generate: !!baseDocs.auto_generate,
        auto_publish: !!baseDocs.auto_publish,
        include_readme: baseDocs.include_readme !== false,
        max_readme_bytes: Number(baseDocs.max_readme_bytes || 24000),
        languages: Array.isArray(baseDocs.languages) && baseDocs.languages.length ? baseDocs.languages : ["en", "it"],
      },
      sources: Array.isArray(base.sources) ? base.sources : [],
    };
  }

  async function saveEngines(event) {
    event.preventDefault();
    const message = $("#enginesMessage");
    if (!admin.control) {
      if (message) {
        message.className = "form-note error";
        message.textContent = "configuration is not loaded; reload the page";
      }
      showToast("Configuration not saved");
      return;
    }
    if (message) {
      message.className = "form-note";
      message.textContent = "saving…";
    }
    try {
      const control = collectControlFromForm();
      const result = await adminApi("/api/admin/control", { method: "PUT", body: control });
      admin.control = result.control;
      renderAdmin();
      const refreshed = $("#enginesMessage");
      if (refreshed) {
        refreshed.className = "form-note ok";
        refreshed.textContent = "configuration saved";
      }
      showToast("Configuration saved");
    } catch (err) {
      const details = err && err.data && Array.isArray(err.data.details) ? " · " + err.data.details.join(" · ") : "";
      if (message) {
        message.className = "form-note error";
        message.textContent = ((err && err.message) || "save failed") + details;
      }
      showToast("Configuration not saved");
    }
  }

  async function saveControlPatch(patch, busy, notice) {
    if (admin.settingsBusy) return;
    if (!admin.control) {
      admin.settingsError = "Configuration is not loaded; reload the settings before saving.";
      renderAdmin();
      return;
    }
    admin.settingsBusy = busy;
    admin.settingsError = "";
    admin.settingsNotice = "";
    try {
      const body = Object.assign({}, admin.control || {}, patch);
      if (!body.hf && admin.control && admin.control.hf) body.hf = admin.control.hf;
      const result = await adminApi("/api/admin/control", { method: "PUT", body: body });
      admin.control = result.control;
      admin.settingsNotice = notice;
      showToast("Settings saved");
    } catch (err) {
      const details = err && err.data && Array.isArray(err.data.details) ? " - " + err.data.details.join(" - ") : "";
      admin.settingsError = ((err && err.message) || "Save failed") + details;
    } finally {
      admin.settingsBusy = "";
      renderAdmin();
    }
  }

  async function saveAccessSettings(event) {
    event.preventDefault();
    if (admin.settingsBusy) return;
    const access = (admin.settings && admin.settings.access) || {};
    const bind = (($("#settingsBind") || {}).value || "").trim();
    if (!bind) {
      admin.settingsError = "Enter a bind address such as 127.0.0.1:8080.";
      renderAdmin();
      return;
    }
    const body = {
      base_sha256: access.sha256,
      bind: bind,
      clear_runner_token: !!($("#settingsClearRunnerToken") && $("#settingsClearRunnerToken").checked),
      clear_admin_token: !!($("#settingsClearAdminToken") && $("#settingsClearAdminToken").checked),
    };
    const runner = (($("#settingsRunnerToken") || {}).value || "").trim();
    const adminTok = (($("#settingsAdminToken") || {}).value || "").trim();
    if ((runner && body.clear_runner_token) || (adminTok && body.clear_admin_token)) {
      admin.settingsError = "Remove a saved token or enter a new one, not both.";
      renderAdmin();
      return;
    }
    if (runner) body.runner_token = runner;
    if (adminTok) body.admin_token = adminTok;
    admin.settingsBusy = "access";
    admin.settingsError = "";
    admin.settingsNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/settings/access", { method: "PUT", body: body });
      await loadSettings();
      admin.settingsNotice = "Access settings saved. Restart arcad to apply them." +
        (data.backup ? " Backup: " + data.backup : "");
      showToast("Access settings saved; restart arcad");
    } catch (err) {
      admin.settingsError = ((err && err.message) || "Cannot save access settings") +
        (err && err.status === 409 ? " Reload the page and reapply your changes." : "");
    } finally {
      admin.settingsBusy = "";
      renderAdmin();
    }
  }

  async function saveHfSettings(event) {
    event.preventDefault();
    if (admin.settingsBusy) return;
    const endpoint = (($("#settingsHfEndpoint") || {}).value || "").trim();
    const tokenEnv = (($("#settingsHfTokenEnv") || {}).value || "").trim();
    const token = (($("#settingsHfToken") || {}).value || "").trim();
    const clear = !!($("#settingsHfClear") && $("#settingsHfClear").checked);
    if (clear && token) {
      admin.settingsError = "Remove the saved token or enter a new one, not both.";
      renderAdmin();
      return;
    }
    const body = { endpoint: endpoint, token_env: tokenEnv };
    if (clear) body.token = "";
    else if (token) body.token = token;
    admin.settingsBusy = "hf";
    admin.settingsError = "";
    admin.settingsNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/settings/hf", { method: "PUT", body: body });
      if (admin.settings) admin.settings.hf = data.hf;
      if (admin.control) {
        admin.control.hf = {
          endpoint: data.hf.endpoint || "",
          token: data.hf.token_source === "console" ? "***" : "",
          token_env: data.hf.token_env || "",
        };
      }
      admin.settingsHfTest = null;
      admin.settingsNotice = "Hugging Face settings saved. New jobs use them immediately.";
      showToast("Hugging Face settings saved");
    } catch (err) {
      const details = err && err.data && Array.isArray(err.data.details) ? " - " + err.data.details.join(" - ") : "";
      admin.settingsError = ((err && err.message) || "Cannot save Hugging Face settings") + details;
    } finally {
      admin.settingsBusy = "";
      renderAdmin();
    }
  }

  async function testHfSettings() {
    const target = $("#settingsHfTest");
    const endpoint = (($("#settingsHfEndpoint") || {}).value || "").trim();
    const token = (($("#settingsHfToken") || {}).value || "").trim();
    if (target) target.innerHTML = '<p class="panel-caption">Testing the endpoint and token...</p>';
    try {
      const data = await adminApi("/api/admin/settings/hf/test", {
        method: "POST",
        body: { endpoint: endpoint, token: token === "***" ? "" : token },
      });
      admin.settingsHfTest = data;
      if (!target) return;
      target.innerHTML = settingsHfTestHTML(data, endpoint);
    } catch (err) {
      admin.settingsHfTest = { error: (err && err.message) || "The endpoint did not answer" };
      if (!target) return;
      target.innerHTML = settingsHfTestHTML(admin.settingsHfTest, endpoint);
    }
  }

  async function saveAdvancedSettings(event) {
    event.preventDefault();
    if (admin.settingsBusy) return;
    const advanced = (admin.settings && admin.settings.advanced) || {};
    const refresh = Number((($("#settingsRefreshSecs") || {}).value || ""));
    const cache = (($("#settingsCache") || {}).value || "").trim();
    if (!Number.isFinite(refresh) || refresh < 0 || refresh > 86400) {
      admin.settingsError = "Index refresh must be between 0 and 86400 seconds.";
      renderAdmin();
      return;
    }
    if (!cache) {
      admin.settingsError = "The index cache path must not be empty.";
      renderAdmin();
      return;
    }
    admin.settingsBusy = "advanced";
    admin.settingsError = "";
    admin.settingsNotice = "";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/settings/advanced", {
        method: "PUT",
        body: { base_sha256: advanced.config_sha256, refresh_secs: refresh, cache: cache },
      });
      await loadSettings();
      admin.settingsNotice = "Advanced settings saved. Restart arcad to apply them." +
        (data.backup ? " Backup: " + data.backup : "");
      showToast("Advanced settings saved; restart arcad");
    } catch (err) {
      admin.settingsError = ((err && err.message) || "Cannot save advanced settings") +
        (err && err.status === 409 ? " Reload the page and reapply your changes." : "");
    } finally {
      admin.settingsBusy = "";
      renderAdmin();
    }
  }

  async function runReleaseBackfill(apply) {
    const out = $("#releaseBackfillResult");
    if (!out) return;
    if (apply && !window.confirm("Write release descriptors and aliases on every writable volume?")) {
      return;
    }
    out.innerHTML = '<p class="panel-caption">' +
      (apply ? "Writing release descriptors…" : "Reading locks and existing descriptors…") + "</p>";
    try {
      const data = await adminApi("/api/admin/releases/backfill", {
        method: "POST",
        body: { apply: !!apply },
      });
      const totals = data.totals || {};
      const volumes = Array.isArray(data.volumes) ? data.volumes : [];
      const warnings = Array.isArray(data.warnings) ? data.warnings : [];
      const lines = volumes.map(function (report) {
        return "<li><strong>" + esc(report.volume || "volume") + "</strong> " +
          (report.read_only ? '<span class="badge">read-only</span> ' : "") +
          esc(String(report.eligible || 0)) + " locks · " +
          esc(String(report.written || 0)) + " to write · " +
          esc(String(report.existing || 0)) + " existing · " +
          esc(String(report.repaired || 0)) + " repair" +
          (report.skipped ? " · " + esc(String(report.skipped)) + " skipped" : "") +
          " · " + esc(fmtBytes(report.content_bytes || 0)) + "</li>";
      }).join("");
      out.innerHTML =
        '<div class="admin-line"><strong>Mode</strong><code>' + (data.apply ? "apply" : "preview") + "</code></div>" +
        '<div class="admin-line"><strong>Volumes</strong><code>' + esc(String(totals.volumes || 0)) + "</code></div>" +
        '<div class="admin-line"><strong>Locks</strong><code>' + esc(String(totals.eligible || 0)) + "</code></div>" +
        '<div class="admin-line"><strong>Descriptors</strong><code>' + esc(String(totals.written || 0)) +
          " to write · " + esc(String(totals.existing || 0)) + " existing · " +
          esc(String(totals.repaired || 0)) + " repair</code></div>" +
        (lines ? '<ul class="release-backfill-list">' + lines + "</ul>" : "") +
        (data.index ? '<p class="panel-caption">Index rebuilt: ' + esc(String(data.index.items || 0)) +
          " items, " + esc(String(data.index.complete || 0)) + " complete.</p>" : "") +
        (warnings.length
          ? '<p class="warning" data-no-i18n>' + esc(warnings.join(" ")) + "</p>"
          : '<p class="panel-caption">No warnings.</p>');
      showToast(data.apply ? "Release backfill applied" : "Release backfill preview ready");
      if (data.apply) await loadCatalog();
    } catch (err) {
      out.innerHTML = '<p class="warning" data-no-i18n>' +
        esc((err && err.message) || "Release backfill failed") + "</p>";
    }
  }

  async function toggleReleasePin(button) {
    const pinned = button.dataset.releasePin === "true";
    try {
      await adminApi("/api/admin/releases/pin", {
        method: "POST",
        body: {
          artifact: button.dataset.releaseArtifact,
          release: button.dataset.releaseId,
          volume: button.dataset.releaseVolume,
          pinned: pinned,
        },
      });
      showToast(pinned ? "Release pinned" : "Release unpinned");
      if (button.dataset.itemId) await openDetail(button.dataset.itemId);
    } catch (err) {
      showToast((err && err.message) || "Release pin failed");
    }
  }

  async function runReleasePrune(apply) {
    const out = $("#releasePruneResult");
    const artifact = ($("#releasePruneArtifact") && $("#releasePruneArtifact").value || "").trim();
    const keepRaw = ($("#releasePruneKeep") && $("#releasePruneKeep").value || "").trim();
    if (!artifact) {
      showToast("Artifact ID is required");
      return;
    }
    if (apply && !window.confirm("Turn releases beyond the retention window into metadata-only entries?")) {
      return;
    }
    const body = { apply: !!apply, artifact: artifact };
    if (keepRaw !== "") body.keep = Number(keepRaw);
    if (out) {
      out.innerHTML = '<p class="panel-caption">' +
        (apply ? "Pruning snapshot directories…" : "Counting available releases…") + "</p>";
    }
    try {
      const data = await adminApi("/api/admin/releases/prune", { method: "POST", body: body });
      const volumes = Array.isArray(data.volumes) ? data.volumes : [];
      const warnings = Array.isArray(data.warnings) ? data.warnings : [];
      const lines = volumes.map(function (report) {
        return "<li><strong>" + esc(report.volume || "volume") + "</strong> " +
          esc(String(report.kept || 0)) + " kept · " +
          esc(String(report.pinned || 0)) + " pinned · " +
          esc(String(report.candidates || 0)) + " beyond window · " +
          esc(String(report.removed || 0)) + " released · " +
          esc(String(report.snapshot_dirs_removed || 0)) + " snapshot dirs</li>";
      }).join("");
      if (out) {
        out.innerHTML =
          '<div class="admin-line"><strong>Mode</strong><code>' + (data.apply ? "apply" : "preview") + "</code></div>" +
          '<div class="admin-line"><strong>Window</strong><code>current + ' + esc(String(data.keep || 0)) + " historical</code></div>" +
          '<div class="admin-line"><strong>Result</strong><code>' + esc(String(data.removed || 0)) + " released · " +
            esc(String(data.candidates || 0)) + " beyond window · " +
            esc(String(data.pinned || 0)) + " pinned</code></div>" +
          (lines ? '<ul class="release-backfill-list">' + lines + "</ul>" : "") +
          (warnings.length
            ? '<p class="warning" data-no-i18n>' + esc(warnings.join(" ")) + "</p>"
            : '<p class="panel-caption">No warnings.</p>');
      }
      showToast(data.apply ? "Release retention applied" : "Release retention preview ready");
      if (data.apply) await loadCatalog();
    } catch (err) {
      if (out) {
        out.innerHTML = '<p class="warning" data-no-i18n>' +
          esc((err && err.message) || "Release retention failed") + "</p>";
      }
    }
  }

  async function runObjectsAction(action) {
    const out = $("#objectsResult");
    if (!out) return;
    const ingest = action === "ingest";
    const apply = action === "gc-apply";
    if (ingest && !window.confirm("Store every locked file under the blob store on writable volumes?")) {
      return;
    }
    if (apply && !window.confirm("Delete unreferenced objects older than one hour on every writable volume?")) {
      return;
    }
    out.innerHTML = '<p class="panel-caption">' + esc(
      ingest ? "Storing objects…" : apply ? "Collecting unreferenced objects…" : "Reading objects and locks…"
    ) + "</p>";
    try {
      const data = ingest
        ? await adminApi("/api/admin/objects/ingest", { method: "POST", body: {} })
        : await adminApi("/api/admin/objects/gc", { method: "POST", body: { apply: apply } });
      const warnings = Array.isArray(data.warnings) ? data.warnings : [];
      const volumes = Array.isArray(data.volumes) ? data.volumes : [];
      const lines = volumes.map(function (report) {
        if (ingest) {
          return "<li><strong>" + esc(report.volume || "volume") + "</strong> " +
            esc(String(report.locks || 0)) + " locks · " +
            esc(String(report.objects_added || 0)) + " objects added · " +
            esc(String(report.objects_reused || 0)) + " reused · " +
            esc(String(report.materialized || 0)) + " restored · " +
            esc(fmtBytes(report.bytes || 0)) + "</li>";
        }
        return "<li><strong>" + esc(report.volume || "volume") + "</strong> " +
          (report.read_only ? '<span class="badge">read-only</span> ' : "") +
          esc(String(report.objects || 0)) + " objects · " +
          esc(String(report.live || 0)) + " live · " +
          esc(String(report.pinned || 0)) + " pinned · " +
          esc(String(report.recent || 0)) + " recent · " +
          esc(String(report.unreferenced || 0)) + " unreferenced · " +
          esc(fmtBytes(report.reclaimable_bytes || 0)) + " reclaimable" +
          (report.deleted ? " · " + esc(String(report.deleted)) + " deleted" : "") + "</li>";
      }).join("");
      const totals = data.totals || {};
      const summary = ingest
        ? '<div class="admin-line"><strong>Objects</strong><code>' +
          esc(String((volumes.reduce(function (sum, report) { return sum + (report.objects_added || 0); }, 0)))) +
          " added · " +
          esc(String((volumes.reduce(function (sum, report) { return sum + (report.objects_reused || 0); }, 0)))) +
          " reused</code></div>"
        : '<div class="admin-line"><strong>Objects</strong><code>' +
          esc(String(totals.objects || 0)) + " · " +
          esc(String(totals.reclaimable_bytes ? fmtBytes(totals.reclaimable_bytes) : "0 B")) + " reclaimable · " +
          esc(String(totals.deleted || 0)) + " deleted</code></div>";
      out.innerHTML = summary +
        (lines ? '<ul class="release-backfill-list">' + lines + "</ul>" : "") +
        (warnings.length
          ? '<p class="warning" data-no-i18n>' + esc(warnings.join(" ")) + "</p>"
          : '<p class="panel-caption">No warnings.</p>');
      showToast(ingest ? "Blob store updated" : apply ? "Garbage collection applied" : "Garbage collection preview ready");
    } catch (err) {
      out.innerHTML = '<p class="warning" data-no-i18n>' +
        esc((err && err.message) || "Blob store action failed") + "</p>";
    }
  }

  async function saveSharingStructured(event) {
    event.preventDefault();
    if (admin.settingsBusy) return;
    const sharing = (admin.settings && admin.settings.sharing) || {};
    if (!sharing.sha256) {
      admin.settingsError = "Reload the settings before saving sharing configuration.";
      renderAdmin();
      return;
    }
    const rate = function (id) {
      const value = (($("#" + id) || {}).value || "").trim();
      if (value === "") return null;
      const parsed = Number(value);
      return Number.isFinite(parsed) && parsed >= 0 ? parsed : NaN;
    };
    const count = function (id, fallback) {
      const value = (($("#" + id) || {}).value || "").trim();
      if (value === "") return fallback;
      const parsed = Number(value);
      return Number.isInteger(parsed) && parsed > 0 ? parsed : NaN;
    };
    const downloadRate = rate("settingsSharingDownloadRate");
    const uploadRate = rate("settingsSharingUploadRate");
    const maxSessions = count("settingsSharingMaxSessions", 4);
    const maxConnections = count("settingsSharingMaxConnections", 64);
    const uploadSlots = count("settingsSharingUploadSlots", 8);
    if ([downloadRate, uploadRate, maxSessions, maxConnections, uploadSlots].some(function (value) {
      return Number.isNaN(value);
    }) || maxSessions > 64 || maxConnections > 1024 || uploadSlots > 64) {
      admin.settingsError = "Limits must be within the allowed range and rates must be byte counts or blank.";
      renderAdmin();
      return;
    }
    const peers = (($("#settingsSharingPeers") || {}).value || "")
      .split(/[\n,]+/).map(function (value) { return value.trim(); }).filter(Boolean);
    const patch = {
      enabled: !!($("#settingsSharingEnabled") && $("#settingsSharingEnabled").checked),
      mode: (($("#settingsSharingMode") || {}).value || "lan"),
      protocol: (($("#settingsSharingProtocol") || {}).value || "tcp+utp"),
      encryption: (($("#settingsSharingEncryption") || {}).value || "prefer"),
      listen: (($("#settingsSharingListen") || {}).value || "").trim(),
      max_sessions: maxSessions,
      max_connections: maxConnections,
      upload_slots: uploadSlots,
      download_rate_bytes: downloadRate,
      upload_rate_bytes: uploadRate,
      peers: peers,
    };
    admin.settingsBusy = "sharing";
    admin.settingsError = "";
    admin.settingsNotice = "";
    renderAdmin();
    try {
      await adminApi("/api/admin/settings/sharing", {
        method: "PUT",
        body: { base_sha256: sharing.sha256, settings: patch },
      });
      await loadSettings();
      await loadSharingSettings();
      admin.settingsNotice = "Sharing settings saved. Restart arcad to apply them.";
      showToast("Sharing settings saved; restart arcad");
    } catch (err) {
      admin.settingsError = ((err && err.message) || "Cannot save sharing settings") +
        (err && err.status === 409 ? " Reload the page and reapply your changes." : "");
    } finally {
      admin.settingsBusy = "";
      renderAdmin();
    }
  }

  async function saveDocsSettings(event) {
    event.preventDefault();
    const docs = {
      auto_generate: !!($("#docsAutoGenerate") && $("#docsAutoGenerate").checked),
      auto_publish: !!($("#docsAutoPublish") && $("#docsAutoPublish").checked),
      include_readme: !!($("#docsIncludeReadme") && $("#docsIncludeReadme").checked),
      max_readme_bytes: Number((($("#docsMaxReadme") || {}).value || 24000)) || 24000,
      languages: (function () {
        const checked = $$("[data-auto-doc-lang]").filter(function (el) { return el.checked; })
          .map(function (el) { return el.dataset.autoDocLang; });
        return checked.length ? checked : ["en"];
      })(),
    };
    await saveControlPatch({ docs: docs }, "docs", "Documentation settings saved.");
  }

  async function saveEngineSettings(event) {
    event.preventDefault();
    const engine = {
      reserve_gb: Number((($("#engineReserve") || {}).value || 0)) || 0,
      download_jobs: Number((($("#engineJobs") || {}).value || 8)) || 8,
    };
    await saveControlPatch({ engine: engine }, "engine", "Download engine settings saved.");
  }

  function opsVolumeOptions() {
    const volumes = state.volumes || [];
    if (!volumes.length) return '<option value="">no volumes</option>';
    const current = admin.ops.volume || volumes[0].id;
    return volumes.map(function (volume) {
      return '<option value="' + esc(volume.id) + '"' + (volume.id === current ? " selected" : "") + ">" +
        esc(volume.id) + (volume.read_only ? " (read-only)" : "") + "</option>";
    }).join("");
  }

  function readOpsForm() {
    const fields = {
      opsVolume: "volume",
      opsTier: "tier",
      opsKind: "kind",
      opsCategory: "category",
      opsOnly: "only",
    };
    Object.keys(fields).forEach(function (id) {
      const el = document.getElementById(id);
      if (el) admin.ops[fields[id]] = el.value || "";
    });
    const include = document.getElementById("opsIncludeOptional");
    if (include) admin.ops.includeOptional = !!include.checked;
    const force = document.getElementById("opsForce");
    if (force) admin.ops.force = !!force.checked;
    const update = document.getElementById("opsUpdate");
    if (update) admin.ops.update = !!update.checked;
    const hash = document.getElementById("opsHash");
    if (hash) admin.ops.hash = !!hash.checked;
    return admin.ops;
  }

  function rememberOpsField(target) {
    readOpsForm();
    const selectionFields = ["opsVolume", "opsTier", "opsKind", "opsCategory", "opsOnly", "opsIncludeOptional"];
    const changedSelection = selectionFields.indexOf(String((target && target.id) || "")) !== -1;
    if (admin.ops.plan && changedSelection) {
      admin.ops.stale = true;
      syncOpsStaleUI();
    }
    return changedSelection;
  }

  function syncOpsStaleUI() {
    const stale = !!(admin.ops.plan && admin.ops.stale);
    const flag = document.getElementById("opsStaleFlag");
    if (flag) flag.hidden = !stale;
    if (!stale) return;
    ["[data-ops-download]", "[data-ops-verify]"].forEach(function (selector) {
      const button = document.querySelector(selector);
      if (button) button.disabled = true;
    });
  }

  function isOpsField(target) {
    return !!target && (!!target.closest("#opsForm") || !!target.closest("[data-ops-option]"));
  }

  async function previewOpsPlan(silent) {
    if (admin.ops.busy) return;
    readOpsForm();
    if (!admin.ops.volume) {
      const first = (state.volumes || [])[0];
      if (first) admin.ops.volume = first.id;
    }
    if (!admin.ops.volume) {
      admin.ops.error = "No volume configured";
      renderAdmin();
      return;
    }
    admin.ops.busy = true;
    admin.ops.error = "";
    admin.ops.notice = "";
    if (!silent) renderAdmin();
    const only = String(admin.ops.only || "")
      .split(",")
      .map(function (entry) { return entry.trim(); })
      .filter(function (entry) { return !!entry; });
    const payload = {
      volume: admin.ops.volume,
      tier: admin.ops.tier || "core",
      kind: admin.ops.kind || "",
      category: admin.ops.category || "",
      only: only,
      include_optional: !!admin.ops.includeOptional,
    };
    try {
      admin.ops.plan = await adminApi("/api/admin/plan", {
        method: "POST",
        body: payload,
      });
      readOpsForm();
      const currentOnly = String(admin.ops.only || "")
        .split(",")
        .map(function (entry) { return entry.trim(); })
        .filter(function (entry) { return !!entry; });
      admin.ops.stale = !(
        admin.ops.volume === payload.volume &&
        (admin.ops.tier || "core") === payload.tier &&
        (admin.ops.kind || "") === payload.kind &&
        (admin.ops.category || "") === payload.category &&
        currentOnly.join(",") === payload.only.join(",") &&
        !!admin.ops.includeOptional === payload.include_optional
      );
    } catch (err) {
      admin.ops.plan = null;
      admin.ops.error = (err && err.message) || "Plan preview failed";
    } finally {
      admin.ops.busy = false;
      if (admin.tab === "plan" && admin.planPage !== "manifest") renderAdmin();
    }
  }

  async function queueOpsJob(kind) {
    const plan = admin.ops.plan;
    if (!plan || admin.ops.busy) return;
    if (admin.ops.stale) {
      showToast("Selection changed: preview the plan again");
      return;
    }
    const rows = Array.isArray(plan.rows) ? plan.rows : [];
    const params = { volume: (plan.volume && plan.volume.id) || admin.ops.volume };
    let ids = [];
    if (kind === "download") {
      ids = rows.filter(function (row) {
        return row.status === "planned" || (admin.ops.force && row.status === "complete");
      }).map(function (row) { return row.id; });
      params.force = !!admin.ops.force;
      params.update = !!admin.ops.update;
    } else {
      ids = rows.filter(function (row) { return row.status === "complete"; }).map(function (row) { return row.id; });
      params.hash = !!admin.ops.hash;
    }
    if (!ids.length) {
      showToast(kind === "download" ? "No planned items in this selection" : "No complete items in this selection");
      return;
    }
    const summary = plan.summary || {};
    const warnings = [];
    if (summary.over_budget) warnings.push("the selection exceeds the volume budget");
    if (summary.insufficient_space) warnings.push("free space is below the missing bytes plus the reserve");
    const label = kind === "download" ? "Download" : "Verify";
    const noun = ids.length === 1 ? "item" : "items";
    const question = label + " " + fmtNum(ids.length) + " " + noun + " on volume " + params.volume +
      (warnings.length ? "?\n\nWarning: " + warnings.join("; ") : "") + "\n\nContinue?";
    const confirmed = await askConfirm({
      title: label + " " + fmtNum(ids.length) + " " + noun,
      message: question,
      confirmLabel: label,
    });
    if (!confirmed) return;
    admin.ops.busy = true;
    admin.ops.error = "";
    admin.ops.notice = "";
    renderAdmin();
    try {
      await adminApi("/api/admin/jobs", {
        method: "POST",
        body: { kind: kind, item_ids: ids, params: params },
      });
      admin.ops.notice = label + " queued: " + ids.length + " items on volume " + params.volume + ".";
      showToast(label + " queued");
    } catch (err) {
      admin.ops.error = (err && err.message) || "Queueing failed";
    } finally {
      admin.ops.busy = false;
      renderAdmin();
    }
  }

  function adminOperationsHTML() {
    const ops = admin.ops;
    const volumes = state.volumes || [];
    const plan = ops.plan;
    const stale = !!ops.stale;
    const tierOptions = ["core", "extended", "optional", "all"].map(function (value) {
      return '<option value="' + value + '"' + ((ops.tier || "core") === value ? " selected" : "") + ">" + value + "</option>";
    }).join("");
    const selectedVolume = volumes.find(function (volume) { return volume.id === (ops.volume || (volumes[0] && volumes[0].id)); });
    const readOnly = !!(selectedVolume && selectedVolume.read_only);
    let bodyHTML = '<div class="admin-loading"><div class="sk w40"></div><div class="sk w80"></div><div class="sk w60"></div></div>';
    if (plan) {
      const rows = Array.isArray(plan.rows) ? plan.rows : [];
      const summary = plan.summary || {};
      const counts = plan.counts || {};
      const statusLabel = { complete: "ok", planned: "warn", unsupported: "error" };
      const rowHTML = rows.length
        ? rows.map(function (row) {
            return "<tr><td><strong>" + esc(row.id) + "</strong></td>" +
              "<td>" + esc(row.kind || "") + " / " + esc(row.tier || "") + "</td>" +
              "<td><code>" + esc(row.target || "") + "</code></td>" +
              "<td>" + fmtBytes(row.expected_bytes) + "</td>" +
              '<td><span class="admin-badge ' + (statusLabel[row.status] || "") + '">' + esc(row.status) + "</span></td>" +
              '<td class="admin-muted">' + esc(row.detail || "") + "</td></tr>";
          }).join("")
        : '<tr><td colspan="6"><div class="empty-files"><strong>No items</strong><p>The selection is empty. Change tier, kind, category or only IDs.</p></div></td></tr>';
      const plannedCount = Number(counts.planned) || 0;
      const completeCount = Number(counts.complete) || 0;
      const unsupportedCount = Number(counts.unsupported) || 0;
      const downloadCount = plannedCount + (ops.force ? completeCount : 0);
      const canDownload = rows.some(function (row) {
        return row.status === "planned" || (ops.force && row.status === "complete");
      });
      const canVerify = rows.some(function (row) { return row.status === "complete"; });
      const flags = [];
      if (summary.over_budget) flags.push('<span class="admin-badge error">over budget</span>');
      if (summary.insufficient_space) flags.push('<span class="admin-badge warn">free space below required</span>');
      if (!summary.over_budget && !summary.insufficient_space) flags.push('<span class="admin-badge ok">fits</span>');
      bodyHTML =
        '<div class="admin-grid">' +
        '<section class="panel"><div class="panel-head"><h2>Selection result</h2><span class="panel-note">' + fmtNum(counts.selected) + " of " + fmtNum(counts.manifest) + " items</span></div>" +
        '<dl class="meta-list">' +
        "<div><dt>Complete</dt><dd>" + fmtNum(completeCount) + "</dd></div>" +
        "<div><dt>Planned</dt><dd>" + fmtNum(plannedCount) + "</dd></div>" +
        "<div><dt>Unsupported</dt><dd>" + fmtNum(unsupportedCount) + "</dd></div>" +
        "<div><dt>Selected size</dt><dd>" + fmtBytes(summary.selected_bytes) + "</dd></div>" +
        "<div><dt>Already complete</dt><dd>" + fmtBytes(summary.complete_bytes) + "</dd></div>" +
        "<div><dt>Missing</dt><dd>" + fmtBytes(summary.missing_bytes) + "</dd></div>" +
        "</dl></section>" +
        '<section class="panel"><div class="panel-head"><h2>Space</h2><span class="panel-note">' + esc((plan.volume && plan.volume.id) || "") + "</span></div>" +
        '<dl class="meta-list">' +
        "<div><dt>Free disk</dt><dd>" + fmtBytes(summary.free_bytes) + "</dd></div>" +
        "<div><dt>Reserve</dt><dd>" + fmtBytes(summary.reserve_bytes) + "</dd></div>" +
        "<div><dt>Required</dt><dd>" + fmtBytes(summary.required_bytes) + "</dd></div>" +
        "<div><dt>Budget</dt><dd>" + fmtBytes(summary.budget_bytes) + "</dd></div>" +
        "<div><dt>Budget left</dt><dd>" + fmtBytes(summary.budget_left_bytes) + "</dd></div>" +
        "</dl><p class=\"panel-caption\">" + flags.join(" ") + "</p></section>" +
        '<section class="panel"><div class="panel-head"><h2>Queue operations</h2><span class="panel-note">same engine as CLI</span></div>' +
        '<p class="panel-caption" id="opsStaleFlag"' + (stale ? "" : " hidden") + '><span class="admin-badge warn">selection changed: preview again</span></p>' +
        '<p class="panel-caption">Download queues the planned items of this plan. Verify checks file size for complete items, or SHA256 when requested. Each job stays on this volume.</p>' +
        '<label class="checkline"><input type="checkbox" id="opsForce" data-ops-option' + (ops.force ? " checked" : "") + "> Force re-download of complete items</label>" +
        '<label class="checkline"><input type="checkbox" id="opsUpdate" data-ops-option' + (ops.update ? " checked" : "") + "> Update existing git checkouts</label>" +
        '<label class="checkline"><input type="checkbox" id="opsHash" data-ops-option' + (ops.hash ? " checked" : "") + "> Verify SHA256, not only size</label>" +
        (readOnly ? '<p class="panel-caption"><span class="admin-badge error">read-only</span> downloads are disabled on this volume.</p>' : "") +
        '<div class="admin-actions">' +
        '<button class="btn btn-primary btn-sm" type="button" data-ops-download' + ((canDownload && !ops.busy && !stale && !readOnly) ? "" : " disabled") + ">Queue download (" + fmtNum(downloadCount) + ")</button>" +
        '<button class="btn btn-ghost btn-sm" type="button" data-ops-verify' + ((canVerify && !ops.busy && !stale) ? "" : " disabled") + ">Verify complete (" + fmtNum(completeCount) + ")</button>" +
        "</div></section>" +
        "</div>" +
        '<section class="panel"><div class="panel-head"><h2>Plan rows</h2><span class="panel-note">' + fmtNum(rows.length) + " rows</span></div>" +
        '<div class="table-scroll ops-plan-scroll"><table class="api-table admin-table"><thead><tr><th>ID</th><th>Kind / tier</th><th>Target</th><th>Size</th><th>Status</th><th>Detail</th></tr></thead><tbody>' + rowHTML + "</tbody></table></div></section>";
    } else if (ops.error) {
      bodyHTML = '<div class="empty-files"><strong>Plan unavailable</strong><p>' + esc(ops.error) + "</p></div>";
    }
    const notices =
      (ops.error && plan ? '<p class="form-note error">' + esc(ops.error) + "</p>" : "") +
      (ops.notice ? '<p class="form-note ok">' + esc(ops.notice) + ' <button class="link-btn" type="button" data-admin-goto="jobs">Open jobs &amp; queue</button></p>' : "");
    return '<div class="admin-grid two">' +
      '<section class="panel admin-ops-form-panel"><div class="panel-head"><h2>Plan preview</h2><span class="panel-note">read-only</span></div>' +
      '<p class="panel-caption">Same selection rules as <code>arcad plan</code>: cumulative tier, optional kind and category filters, or an explicit ID list. The preview reads manifests and locks; it writes nothing.</p>' +
      '<form id="opsForm" class="admin-form-grid" autocomplete="off">' +
      '<label class="field"><span>Volume</span><select class="form-input" id="opsVolume">' + opsVolumeOptions() + "</select></label>" +
      '<label class="field"><span>Tier</span><select class="form-input" id="opsTier">' + tierOptions + "</select></label>" +
      '<label class="field"><span>Kind</span><input class="form-input" id="opsKind" value="' + esc(ops.kind || "") + '" placeholder="model, dataset, git"></label>' +
      '<label class="field"><span>Category</span><input class="form-input" id="opsCategory" value="' + esc(ops.category || "") + '" placeholder="llm, vision, audio"></label>' +
      '<label class="field wide"><span>Only IDs</span><input class="form-input" id="opsOnly" value="' + esc(ops.only || "") + '" placeholder="qwen3-27b, llama-4-scout (comma separated, overrides tier)"></label>' +
      '<label class="field inline"><span>Include optional</span><input type="checkbox" id="opsIncludeOptional"' + (ops.includeOptional ? " checked" : "") + "></label>" +
      "</form>" +
      '<div class="admin-actions"><button class="btn btn-primary btn-sm" type="button" data-ops-preview' + (ops.busy ? " disabled" : "") + ">" + (ops.busy ? "Computing..." : "Preview plan") + "</button></div>" +
      (readOnly ? '<p class="panel-caption"><span class="admin-badge warn">read-only volume</span> the plan is still available; downloads are not.</p>' : "") +
      "</section>" +
      '<section class="panel admin-ops-notes-panel"><div class="panel-head"><h2>What this covers</h2></div>' +
      '<p class="panel-caption">This panel replaces the repetitive CLI loop: preview a tier, inspect budget and free space, then queue download or verification for exactly those items. The other Plan sub-page edits the manifest; local import lives in <strong>Downloads &gt; Import from disk</strong>.</p>' +
      '<p class="panel-caption">A <strong>planned</strong> row is a manifest entry, not downloaded content. A row becomes <strong>complete</strong> only when a lock exists after verification. Bootstrap and configuration remain CLI operations: <code>init</code>, <code>serve</code>, editing volumes and adopting a whole archive. Every queued job can be paused, resumed, cancelled and inspected in <strong>Downloads &gt; Jobs &amp; queue</strong>.</p>' +
      "</section></div>" + notices + bodyHTML;
  }

  function adminJobsHTML() {
    const jobs = admin.jobs || [];
    const filter = admin.jobFilter || "all";
    const filteredJobs = filter === "all"
      ? jobs
      : jobs.filter(function (job) { return job.status === filter; });
    const active = jobs.filter(isJobActive);
    const running = active.filter(function (job) { return job.status === "running"; });
    const queued = active.filter(function (job) { return job.status === "queued"; });
    const paused = active.filter(function (job) { return job.status === "paused"; });
    const activeRows = active.length
      ? active.map(activeJobHTML).join("")
      : '<div class="empty-files"><strong>Queue empty</strong><p>Downloads, imports, verifications and documentation appear here while they run.</p></div>';
    const planned = (state.items || []).filter(function (item) { return !item.complete; });
    const selected = admin.selectedDownloads || new Set();
    const rows = filteredJobs.length
      ? filteredJobs.map(function (job) {
          return '<tr><td><span class="admin-badge ' + jobStatusClass(job.status) + '">' + esc(jobStatusLabel(job.status)) + "</span></td>" +
            "<td><strong>" + esc(jobDisplayTitle(job)) + "</strong><div class=\"admin-muted\">" + esc(job.kind) + " · " + esc(fmtDate(job.created_at)) + "</div></td>" +
            "<td>" + jobProgressHTML(job) + "</td>" +
            "<td>" + jobActionsHTML(job) + "</td></tr>";
        }).join("")
      : '<tr><td colspan="4"><div class="empty-files"><strong>' +
        (jobs.length ? "No jobs match this status" : "No jobs") + "</strong><p>" +
        (jobs.length ? "Choose another status or queue new work." : "Queue a download, an import or a scan.") +
        "</p></div></td></tr>";
    const downloadRows = planned.length
      ? planned.map(function (item) {
          const checked = selected.has(item.id) ? " checked" : "";
          return '<label class="download-row" data-download-row data-search="' + esc((item.id + " " + item.repo + " " + (item.tags || []).join(" ")).toLowerCase()) + '">' +
            '<input type="checkbox" data-download-id="' + esc(item.id) + '"' + checked + ">" +
            '<span class="download-name"><strong>' + esc(item.id) + "</strong><small>" + esc(item.repo) + "</small></span>" +
            '<span class="download-meta">' + fmtBytes(item.size_bytes) + " · " + esc(item.volume) + " · " + esc(item.tier || "—") + "</span></label>";
        }).join("")
      : '<div class="empty-files"><strong>No manifest entries waiting</strong><p>Every manifest entry has a lock.</p></div>';
    return '<section class="panel admin-queue-panel"><div class="panel-head"><h2>Live queue</h2><span class="panel-note">' +
      fmtNum(running.length) + " running · " + fmtNum(queued.length) + " queued" + (paused.length ? " · " + fmtNum(paused.length) + " paused" : "") + "</span></div>" +
      '<div class="queue-list">' + activeRows + "</div>" +
      '<p class="panel-caption">Progress is refreshed every 1.5 seconds while this workspace is open. Jobs run one at a time; queued work starts when the current job finishes.</p></section>' +
      '<div class="admin-grid admin-split-grid">' +
      '<section class="panel"><div class="panel-head"><h2>Manifest entries not downloaded</h2><span class="panel-note">' + fmtNum(planned.length) + " waiting</span></div>" +
      '<p class="panel-caption">These entries exist in the manifest but have no lock yet: nothing is on disk. Select entries from the same volume to queue the download. A lock appears only after every file is verified. Do not queue downloads if another downloader is already running outside Arca: the UI cannot detect it.</p>' +
      '<div class="admin-inline"><input class="form-input" id="adminDownloadFilter" value="' + esc(admin.downloadFilter || "") + '" placeholder="Filter by id, repo, tag">' +
      '<button class="btn btn-primary btn-sm" type="button" data-job-start="download">Download selected</button></div>' +
      '<div class="download-list">' + downloadRows + "</div>" +
      '<div class="admin-inline spread"><span class="panel-caption" id="downloadSelected">0 selected</span>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-job-verify-all>Verify all complete</button></div></section>' +
      '<section class="panel admin-jobs-panel"><div class="panel-head"><h2>All jobs</h2><span class="panel-note">' +
      (filter === "all" ? jobCountText(jobs.length) : fmtNum(filteredJobs.length) + " of " + jobCountText(jobs.length)) +
      "</span></div>" +
      jobFilterHTML(jobs) +
      '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Status</th><th>Job</th><th>Progress</th><th>Actions</th></tr></thead><tbody>' + rows + "</tbody></table></div></section>" +
      "</div>";
  }

  function jobCountText(count) {
    return fmtNum(count) + (count === 1 ? " job" : " jobs");
  }

  function jobFilterHTML(jobs) {
    const labels = {
      all: "All",
      running: "Running",
      queued: "Queued",
      paused: "Paused",
      done: "Done",
      failed: "Failed",
      cancelled: "Cancelled",
    };
    const statuses = ["all", "running", "queued", "paused", "done", "failed", "cancelled"];
    const filter = admin.jobFilter || "all";
    return '<div class="admin-job-filters" role="group" aria-label="Filter jobs by status">' +
      statuses.map(function (status) {
        const count = status === "all"
          ? jobs.length
          : jobs.filter(function (job) { return job.status === status; }).length;
        return '<button class="admin-job-filter' + (filter === status ? " is-active" : "") +
          '" type="button" data-job-filter="' + status + '" aria-pressed="' + (filter === status ? "true" : "false") + '">' +
          esc(t(labels[status])) + ' <span class="chip-count">' + fmtNum(count) + "</span></button>";
      }).join("") + "</div>";
  }

  function isJobActive(job) {
    return job && (job.status === "running" || job.status === "queued" || job.status === "paused");
  }

  function activeJobHTML(job) {
    return '<div class="queue-item">' +
      '<div class="admin-line"><span class="admin-badge ' + jobStatusClass(job.status) + '">' + esc(jobStatusLabel(job.status)) + "</span>" +
      "<strong>" + esc(jobDisplayTitle(job)) + '</strong><span class="admin-muted">' + esc(job.kind) + " · " + esc(fmtDate(job.created_at)) + "</span></div>" +
      jobProgressHTML(job) +
      jobActionsHTML(job) +
      "</div>";
  }

  function jobStatusLabel(status) {
    return ({ queued: "queued", running: "running", paused: "paused", done: "done", failed: "failed", cancelled: "cancelled" })[status] || status;
  }

  function jobStatusClass(status) {
    return ({ queued: "warn", running: "running", paused: "warn", done: "ok", failed: "error", cancelled: "off" })[status] || "";
  }

  function jobProgressHTML(job) {
    const measured = jobProgressMeasured(job);
    const indeterminate = job.status === "running" && !measured;
    const detail = jobProgressDetail(job);
    const line = [job.stage || "", detail].filter(function (part) { return !!part; }).join(" · ");
    return '<div class="job-progress">' + jobProgressBarHTML(job, indeterminate) +
      '<div class="admin-muted">' + esc(line) + "</div>" +
      (job.message ? '<div class="job-message">' + esc(job.message) + "</div>" : "") + "</div>";
  }

  function jobProgressBarHTML(job, indeterminate) {
    const pct = jobProgressPct(job);
    return '<div class="progress' + (indeterminate ? " indeterminate" : "") + '"><span data-progress="' + pct + '"></span></div>';
  }

  function jobProgressMeasured(job) {
    const progress = job.progress || {};
    return (Number(progress.bytes_total) || 0) > 0 || (Number(progress.total) || 0) > 0;
  }

  function jobProgressPct(job) {
    const progress = job.progress || {};
    const bytesTotal = Number(progress.bytes_total) || 0;
    const bytesDone = Number(progress.bytes_done) || 0;
    if (bytesTotal > 0) {
      return Math.max(0, Math.min(100, Math.round(bytesDone / bytesTotal * 100)));
    }
    const total = Number(progress.total) || 0;
    const done = Number(progress.done) || 0;
    if (total > 0) {
      return Math.max(0, Math.min(100, Math.round(done / total * 100)));
    }
    return job.status === "done" ? 100 : 0;
  }

  function progressUnit(unit, total) {
    if (total === 1) {
      if (unit === "items") return "item";
      if (unit === "files") return "file";
      return unit;
    }
    if (unit === "item") return "items";
    if (unit === "file") return "files";
    return unit;
  }

  function jobProgressDetail(job) {
    const progress = job.progress || {};
    const parts = [];
    const bytesTotal = Number(progress.bytes_total) || 0;
    if (bytesTotal > 0) {
      parts.push(fmtBytes(Number(progress.bytes_done) || 0) + " / " + fmtBytes(bytesTotal));
    }
    const total = Number(progress.total) || 0;
    if (total > 0) {
      const unit = progress.unit || "items";
      parts.push(fmtNum(Number(progress.done) || 0) + " / " + fmtNum(total) + " " + progressUnit(unit, total));
    }
    if (!parts.length && job.status === "queued") parts.push("waiting for a free slot");
    return parts.join(" · ");
  }

  function jobActionsHTML(job) {
    const buttons = [];
    if (job.status === "running" || job.status === "queued") {
      if (job.kind === "download" || job.kind === "verify") {
        buttons.push('<button class="link-btn" type="button" data-job-action="pause" data-job-id="' + esc(job.id) + '">Pause</button>');
      }
      buttons.push('<button class="link-btn danger" type="button" data-job-action="cancel" data-job-id="' + esc(job.id) + '">Cancel</button>');
    } else if (job.status === "paused") {
      buttons.push('<button class="link-btn" type="button" data-job-action="resume" data-job-id="' + esc(job.id) + '">Resume</button>');
      buttons.push('<button class="link-btn danger" type="button" data-job-action="cancel" data-job-id="' + esc(job.id) + '">Cancel</button>');
    } else {
      buttons.push('<button class="link-btn" type="button" data-job-action="retry" data-job-id="' + esc(job.id) + '">Retry</button>');
    }
    buttons.push('<button class="link-btn" type="button" data-job-log="' + esc(job.id) + '">Log</button>');
    return '<div class="job-actions">' + buttons.join("") + "</div>";
  }

  function updateDownloadSelection() {
    const selected = admin.selectedDownloads || new Set();
    const items = (state.items || []).filter(function (item) { return selected.has(item.id); });
    const bytes = items.reduce(function (sum, item) { return sum + (Number(item.size_bytes) || 0); }, 0);
    const label = $("#downloadSelected");
    if (label) label.textContent = items.length + " selected · " + fmtBytes(bytes);
  }

  async function startDownloadJob() {
    const selected = admin.selectedDownloads || new Set();
    const items = (state.items || []).filter(function (item) { return selected.has(item.id) && !item.complete; });
    if (!items.length) {
      showToast("Select at least one planned item");
      return;
    }
    const volumes = {};
    items.forEach(function (item) { volumes[item.volume] = true; });
    if (Object.keys(volumes).length > 1) {
      showToast("Select items from a single volume");
      return;
    }
    try {
      await adminApi("/api/admin/jobs", {
        method: "POST",
        body: { kind: "download", item_ids: items.map(function (item) { return item.id; }), params: { volume: items[0].volume } },
      });
      admin.selectedDownloads = new Set();
      showToast("Download queued");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Queueing failed");
    }
  }

  async function verifyAllComplete() {
    const items = (state.items || []).filter(function (item) { return item.complete; });
    if (!items.length) {
      showToast("No complete items");
      return;
    }
    const volumes = {};
    items.forEach(function (item) { volumes[item.volume] = true; });
    if (Object.keys(volumes).length > 1) {
      showToast("Items on multiple volumes: verify them individually");
      return;
    }
    try {
      await adminApi("/api/admin/jobs", {
        method: "POST",
        body: { kind: "verify", item_ids: items.map(function (item) { return item.id; }), params: { volume: items[0].volume, hash: false } },
      });
      showToast("Verification queued");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Queueing failed");
    }
  }

  async function jobAction(id, action) {
    try {
      await adminApi("/api/admin/jobs/" + encodeURIComponent(id) + "/" + action, { method: "POST", body: {} });
      showToast("Action completed");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Action failed");
    }
  }

  async function openJobLog(id) {
    try {
      const data = await adminApi("/api/admin/jobs/" + encodeURIComponent(id) + "/log?tail=600");
      currentDetailId = null;
      detailBody.innerHTML = '<div class="detail-top"><div class="detail-badges"><span class="admin-badge ' + jobStatusClass(data.status) + '">' + esc(jobStatusLabel(data.status)) + "</span></div><h2 id=\"detailTitle\">Job log</h2><div class=\"detail-sub\"><span>" + esc(id) + "</span></div></div>" +
        '<section class="panel detail-panel"><pre class="log-view">' + esc(data.log || "(empty log)") + "</pre></section>";
      if (!dialog.open) dialog.showModal();
      detailBody.scrollTop = detailBody.scrollHeight;
    } catch (err) {
      showToast((err && err.message) || "Log unavailable");
    }
  }

  function adminProposalsHTML() {
    const proposals = admin.proposals || [];
    const pending = proposals.filter(function (p) { return p.status === "pending"; }).length;
    const rows = proposals.length
      ? proposals.map(function (p) {
          return '<tr><td><span class="admin-badge ' + proposalStatusClass(p.status) + '">' + esc(p.status) + "</span> " +
            '<span class="admin-badge">' + esc(String(p.lang || "en").toUpperCase()) + "</span></td>" +
            "<td><strong data-no-i18n>" + esc(p.item_id) + "</strong><div class=\"admin-muted\">" + esc(p.provider + " / " + p.model) + "</div></td>" +
            "<td>" + esc(p.summary || "") + (p.stale ? ' <span class="admin-badge warn">stale</span>' : "") + "</td>" +
            "<td>" + esc(fmtDate(p.created_at)) + "</td>" +
            '<td><button class="link-btn" type="button" data-proposal-open="' + esc(p.id) + '">Open</button></td></tr>';
        }).join("")
      : '<tr><td colspan="5"><div class="empty-files"><strong>No proposals</strong><p>Generate a card from the Documentation section.</p></div></td></tr>';
    return '<section class="panel"><div class="panel-head"><h2>Documentation proposals</h2><span class="panel-note">' + fmtNum(pending) + " pending</span></div>" +
      '<p class="panel-caption">The LLM proposes narrative and tags; the code has already verified facts, license, revision and checksum. On approval you can apply the tags to the curation without touching the manifest.</p>' +
      '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Status</th><th>Item</th><th>Summary</th><th>Created</th><th></th></tr></thead><tbody>' + rows + "</tbody></table></div></section>";
  }

  function proposalStatusClass(status) {
    return ({ pending: "warn", approved: "ok", rejected: "off" })[status] || "";
  }

  async function openProposal(id) {
    try {
      const data = await adminApi("/api/admin/proposals/" + encodeURIComponent(id));
      const proposal = data.proposal || {};
      admin.currentProposal = proposal;
      const warnings = proposal.validation && Array.isArray(proposal.validation.warnings) ? proposal.validation.warnings : [];
      const facts = proposal.facts || {};
      const tags = proposal.doc && Array.isArray(proposal.doc.tags) ? proposal.doc.tags : [];
      currentDetailId = null;
      const isEnglish = (proposal.lang || "en") === "en";
      detailBody.innerHTML = '<div class="detail-top"><div class="detail-badges"><span class="admin-badge ' + proposalStatusClass(proposal.status) + '">' + esc(proposal.status) + "</span>" +
        '<span class="admin-badge">' + esc(String(proposal.lang || "en").toUpperCase()) + "</span>" +
        (proposal.stale ? '<span class="admin-badge warn">stale</span>' : "") + "</div>" +
        '<h2 id="detailTitle" data-no-i18n>' + esc(proposal.item_id) + "</h2>" +
        '<div class="detail-sub"><span>' + esc(proposal.provider + " / " + proposal.model) + "</span><span class=\"dot\">·</span><span>" + esc(fmtDate(proposal.created_at)) + "</span></div></div>" +
        '<div class="detail-grid"><div class="detail-main">' +
        '<section class="panel detail-panel"><div class="panel-head"><h3>Markdown preview</h3></div><pre class="markdown-view">' + esc(proposal.markdown || "") + "</pre></section>" +
        '<section class="panel detail-panel"><div class="panel-head"><h3>Verified facts</h3></div><dl class="meta-list">' +
        '<div><dt>Repository</dt><dd><code>' + esc(facts.repo || "—") + "</code></dd></div>" +
        '<div><dt>Revision</dt><dd><code>' + esc(facts.revision || "—") + "</code></dd></div>" +
        '<div><dt>License</dt><dd>' + esc(facts.license || "—") + "</dd></div>" +
        '<div><dt>Size</dt><dd>' + esc(facts.size_human || "—") + "</dd></div>" +
        '<div><dt>Files</dt><dd>' + fmtNum(facts.file_count) + "</dd></div>" +
        '<div><dt>Status</dt><dd>' + (facts.complete ? "complete" : "planned") + "</dd></div>" +
        "</dl></section>" +
        '<section class="panel detail-panel"><div class="panel-head"><h3>Proposed curation</h3><span class="panel-note">only if you approve</span></div>' +
        '<dl class="meta-list">' +
        '<div><dt>Category</dt><dd>' + esc(proposal.doc.category || "—") + ' <span class="admin-muted">now: ' + esc(facts.category || "—") + "</span></dd></div>" +
        '<div><dt>Role</dt><dd>' + esc(proposal.doc.role || "—") + ' <span class="admin-muted">now: ' + esc(facts.role || "—") + "</span></dd></div>" +
        '<div><dt>Family</dt><dd>' + esc(proposal.doc.family || "—") + ' <span class="admin-muted">now: ' + esc(facts.family || "—") + "</span></dd></div>" +
        '<div><dt>Current tags</dt><dd>' + esc((facts.existing_tags || []).join(", ") || "—") + "</dd></div>" +
        "</dl></section></div>" +
        '<aside class="detail-side"><section class="panel detail-panel"><h3>Proposed tags</h3><div class="tag-cloud">' +
        (tags.length ? tags.map(function (tag) { return "<span class=\"tag\">" + esc(tag) + "</span>"; }).join("") : '<span class="admin-muted">no tags</span>') +
        "</div>" +
        (warnings.length ? '<h3 class="mt16">Warnings</h3><ul class="check-list">' + warnings.map(function (w) { return "<li data-no-i18n>" + esc(w) + "</li>"; }).join("") + "</ul>" : "") +
        "</section>" +
        '<section class="panel detail-panel"><h3>Decision</h3>' +
        (proposal.status === "pending" && !isEnglish
          ? '<span class="admin-muted">Curation is applied only when approving the English variant.</span>'
          : '<label class="checkline"><input type="checkbox" id="proposalApplyTags"' + (proposal.status === "pending" ? " checked" : " disabled") + "> Apply tags, category, role, family and note to the curation</label>") +
        (proposal.stale ? '<label class="checkline"><input type="checkbox" id="proposalForce"> Force approval (stale proposal)</label>' : "") +
        '<div class="admin-actions">' +
        (proposal.status === "pending"
          ? '<button class="btn btn-primary btn-sm" type="button" data-proposal-approve="' + esc(proposal.id) + '">Approve</button>' +
            '<button class="btn btn-ghost btn-sm" type="button" data-proposal-reject="' + esc(proposal.id) + '">Reject</button>'
          : '<span class="admin-muted">Proposal already ' + esc(proposal.status) + "</span>") +
        "</div></section></aside></div>";
      if (!dialog.open) dialog.showModal();
      detailBody.scrollTop = 0;
    } catch (err) {
      showToast((err && err.message) || "Proposal unavailable");
    }
  }

  async function approveProposal(id) {
    const applyTags = !!($("#proposalApplyTags") && $("#proposalApplyTags").checked);
    const force = !!($("#proposalForce") && $("#proposalForce").checked);
    try {
      const result = await adminApi("/api/admin/proposals/" + encodeURIComponent(id) + "/approve", {
        method: "POST",
        body: { apply_tags: applyTags, force: force },
      });
      dialog.close();
      showToast(result.warning || "Proposal approved");
      await refreshAdminData(true);
      if (catalogLoaded) {
        loadCatalog({ silent: true }).catch(function () {
          /* the catalog poll will retry */
        });
      }
    } catch (err) {
      showToast((err && err.message) || "Approval failed");
    }
  }

  async function rejectProposal(id) {
    const confirmed = await askConfirm({
      title: "Reject this proposal?",
      message: "The proposal is marked as rejected and stays in the log. Nothing on disk is deleted.",
      confirmLabel: "Reject",
      danger: true,
    });
    if (!confirmed) return;
    try {
      await adminApi("/api/admin/proposals/" + encodeURIComponent(id) + "/reject", {
        method: "POST",
        body: { reason: "rejected by the user" },
      });
      dialog.close();
      showToast("Proposal rejected");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Operation failed");
    }
  }

  function adminDocsHTML() {
    const docs = admin.docs || [];
    const control = admin.control || {};
    const configured = (control.docs && Array.isArray(control.docs.languages) && control.docs.languages.length)
      ? control.docs.languages
      : ["en"];
    if (!Array.isArray(admin.docsLangs)) admin.docsLangs = configured.slice();
    const selected = admin.docsLangs;
    const enabled = admin.status && admin.status.tasks_enabled && admin.status.tasks_enabled.docs;
    const statusClass = { published: "ok", pending: "warn", stale: "warn", missing: "off" };
    let publishedVariants = 0;
    let pendingVariants = 0;
    let staleVariants = 0;
    let missingVariants = 0;
    const rows = docs.length
      ? docs.map(function (doc) {
          const langs = doc.langs || {};
          const published = Array.isArray(doc.published_langs) ? doc.published_langs : [];
          publishedVariants += published.length;
          pendingVariants += Array.isArray(doc.pending_langs) ? doc.pending_langs.length : 0;
          staleVariants += Array.isArray(doc.stale_langs) ? doc.stale_langs.length : 0;
          missingVariants += Array.isArray(doc.missing_langs) ? doc.missing_langs.length : 0;
          const badges = DOC_UI_LANGS.map(function (code) {
            const entry = langs[code] || { status: "missing" };
            const status = entry.status || "missing";
            return '<span class="admin-badge ' + (statusClass[status] || "off") + '">' +
              '<strong>' + code.toUpperCase() + "</strong> <span>" + esc(status) + "</span></span>";
          }).join(" ");
          const actions = [];
          DOC_UI_LANGS.forEach(function (code) {
            const entry = langs[code] || {};
            const pending = entry.proposal_id && (entry.status === "pending" || entry.status === "stale");
            // A newer proposal may sit on top of an already published card.
            // Keep both actions: the published variant opens, the draft is
            // still reviewable.
            if (published.indexOf(code) >= 0) {
              actions.push('<button class="link-btn" type="button" data-doc-open="' + esc(doc.id) +
                '" data-doc-lang="' + esc(code) + '">Open ' + esc(code.toUpperCase()) + "</button>");
            }
            if (pending) {
              actions.push('<button class="link-btn" type="button" data-proposal-open="' + esc(entry.proposal_id) +
                '" title="Review the pending proposal">Review ' + esc(code.toUpperCase()) + "</button>");
            }
          });
          return "<tr><td><strong data-no-i18n>" + esc(doc.id) + '</strong><div class="admin-muted">' + esc(doc.repo) + "</div></td>" +
            "<td>" + fmtBytes(doc.size_bytes) + "</td>" +
            "<td><div class=\"doc-lang-badges\">" + badges + "</div></td>" +
            "<td>" + actions.join(" ") +
            '<button class="link-btn" type="button" data-doc-generate="' + esc(doc.id) + '">' + (doc.has_docs ? "Regenerate" : "Generate") + "</button></td></tr>";
        }).join("")
      : '<tr><td colspan="4"><div class="empty-files"><strong>No complete items</strong><p>Documentation is generated for items with a lock.</p></div></td></tr>';
    const totalVariants = docs.length * DOC_UI_LANGS.length;
    const langBoxes = DOC_UI_LANGS.map(function (code) {
      return '<label class="checkline"><input type="checkbox" data-doc-lang="' + code + '"' +
        (selected.indexOf(code) >= 0 ? " checked" : "") + "> " +
        (code === "en" ? "English" : "Italian") + "</label>";
    }).join("");
    const job = admin.docsJob;
    const jobNotice = job
      ? '<div class="callout admin-notice"><strong>Latest documentation job: ' + esc(jobStatusLabel(job.status)) + "</strong>" +
        "<p>" + esc(jobDisplayTitle(job)) + " · " + esc(fmtDate(job.created_at)) + " · <code>" + esc(job.id || "") + "</code></p>" +
        (job.status === "failed"
          ? '<p class="job-message">' + esc(job.message || "unknown error").replace(/\n/g, "<br>") + "</p>"
          : jobProgressHTML(job)) +
        '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="jobs">Open jobs</button></div>'
      : "";
    const jobErrors = job && job.result && Array.isArray(job.result.errors) ? job.result.errors : [];
    const errorNotice = jobErrors.length
      ? '<div class="callout admin-notice"><strong>Documentation errors</strong><p class="job-message">' +
        esc(jobErrors.join("\n")).replace(/\n/g, "<br>") + "</p></div>"
      : "";
    return '<section class="panel"><div class="panel-head"><h2>Documentation</h2><span class="panel-note">' +
      fmtNum(publishedVariants) + " / " + fmtNum(totalVariants) + " variants</span></div>" +
      (enabled ? "" : '<div class="callout"><strong>Docs task disabled.</strong><p>Configure provider and model in <a class="link-inline" href="#admin" data-admin-goto="settings" data-settings-page="providers">Settings &gt; AI providers</a> to generate the cards.</p></div>') +
      jobNotice +
      errorNotice +
      '<div class="admin-inline spread"><p class="panel-caption">Each language is generated from the same verified facts and approved separately. Readers fall back to the other published language when a variant is missing.</p>' +
      '<div class="docs-langs">' + langBoxes + "</div></div>" +
      '<div class="admin-inline spread"><p class="panel-caption">Generation produces a proposal; publishing happens only after approval, unless auto-publish is enabled.</p>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-doc-generate-all' + (selected.length ? "" : " disabled") + ">Generate for all complete items</button></div>" +
      '<p class="admin-muted">' + fmtNum(pendingVariants) + " <span>pending</span> · " +
      fmtNum(staleVariants) + " <span>stale</span> · " + fmtNum(missingVariants) + " <span>missing</span></p>" +
      '<p class="panel-caption">Pending means a proposal is ready to review; missing means no proposal exists for that language yet.</p>' +
      '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>Item</th><th>Size</th><th>Languages</th><th>Actions</th></tr></thead><tbody>' + rows + "</tbody></table></div></section>" +
      adminProposalsHTML();
  }

  async function generateDoc(id) {
    const langs = Array.isArray(admin.docsLangs) ? admin.docsLangs.slice() : [];
    if (!langs.length) {
      showToast("Select at least one language");
      return;
    }
    try {
      const body = id ? { id: id, langs: langs } : { all: true, langs: langs };
      const data = await adminApi("/api/admin/docs/generate", { method: "POST", body: body });
      admin.docsJob = data.job || admin.docsJob;
      admin.docsJobId = data.job ? data.job.id : "";
      admin.docsJobNotified = "";
      showToast("Generation queued");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Generation not queued");
    }
  }

  async function openDoc(id, lang) {
    try {
      const suffix = lang ? "?lang=" + encodeURIComponent(lang) : "";
      const doc = await api("/api/docs/" + encodeURIComponent(id) + suffix);
      const shown = String(doc.lang || lang || "en").toUpperCase();
      const fallback = doc.lang_fallback ? ' <span class="admin-badge warn">fallback</span>' : "";
      currentDetailId = null;
      detailBody.innerHTML = '<div class="detail-top"><div class="detail-badges"><span class="admin-badge ok">approved</span>' +
        '<span class="admin-badge">' + esc(shown) + "</span>" + fallback + '</div><h2 id="detailTitle" data-no-i18n>' + esc(id) + "</h2>" +
        '<div class="detail-sub"><span>' + esc(doc.provider + " / " + doc.model) + "</span><span class=\"dot\">·</span><span>" + esc(fmtDate(doc.approved_at)) + "</span></div></div>" +
        '<section class="panel detail-panel"><pre class="markdown-view">' + esc(doc.markdown || "") + "</pre></section>";
      if (!dialog.open) dialog.showModal();
      detailBody.scrollTop = 0;
    } catch (err) {
      showToast((err && err.message) || "Documentation unavailable");
    }
  }

  async function loadImportSourceUsage(path, force) {
    const target = String(path || "").trim();
    if (!target) {
      admin.importSourceUsage = null;
      admin.importSourceUsageLoading = false;
      admin.importSourceUsageError = "";
      renderImportSourceUsage();
      return;
    }
    if (!force && admin.importSourceUsage && admin.importSourceUsage.path === target) return;
    admin.importSourceUsageLoading = true;
    admin.importSourceUsage = null;
    admin.importSourceUsageError = "";
    renderImportSourceUsage();
    try {
      const data = await adminApi("/api/admin/fs/usage", {
        method: "POST",
        body: { path: target },
      });
      if (String((admin.importForm || {}).source || "").trim() !== target) return;
      admin.importSourceUsage = data;
    } catch (err) {
      if (String((admin.importForm || {}).source || "").trim() !== target) return;
      admin.importSourceUsageError = (err && err.message) || "folder size unavailable";
    } finally {
      if (String((admin.importForm || {}).source || "").trim() === target) {
        admin.importSourceUsageLoading = false;
        renderImportSourceUsage();
      }
    }
  }

  function renderImportSourceUsage() {
    const slot = $("#importSourceUsage");
    if (!slot) return;
    slot.innerHTML = importSourceUsageHTML();
  }

  function importSourceUsageHTML() {
    const source = String((admin.importForm || {}).source || "").trim();
    if (!source) return "";
    if (admin.importSourceUsageLoading) {
      return '<p class="form-note">Calculating folder size from metadata...</p>';
    }
    if (admin.importSourceUsageError) {
      return '<p class="form-note error">' + esc(admin.importSourceUsageError) +
        ' <button class="link-btn" type="button" data-import-size>Retry</button></p>';
    }
    const usage = admin.importSourceUsage;
    if (!usage) return "";
    const empty = !usage.truncated && Number(usage.files) === 0 && Number(usage.dirs) === 0;
    if (empty) {
      return '<p class="form-note error">Empty folder: no files to import. ' +
        '<button class="link-btn" type="button" data-import-size>Recalculate</button></p>';
    }
    return '<p class="form-note ok">Total: ' + esc(usageSummary(usage)) +
      ' <button class="link-btn" type="button" data-import-size>Recalculate</button></p>';
  }

  function adminImportHTML() {
    const volumes = state.volumes || [];
    const form = admin.importForm || {};
    const mode = form.mode || "copy";
    const volumeId = form.volume || (volumes[0] ? volumes[0].id : "");
    const selectedVolume = volumes.find(function (volume) { return volume.id === volumeId; });
    const readOnly = selectedVolume && selectedVolume.read_only;
    const modeLabels = {
      copy: "Copy (leave the source)",
      move: "Move (frees space, removes the source)",
      adopt: "Adopt (files already inside the volume)",
      hardlink: "Hardlink (same disk, zero copies)",
    };
    const modeOptions = Object.keys(modeLabels).map(function (value) {
      return '<option value="' + value + '"' + (value === mode ? " selected" : "") + ">" + esc(modeLabels[value]) + "</option>";
    }).join("");
    const volumeOptions = volumes.length
      ? volumes.map(function (volume) {
          return '<option value="' + esc(volume.id) + '"' + (volume.id === volumeId ? " selected" : "") + ">" + esc(volume.id) + (volume.read_only ? " · read-only" : "") + "</option>";
        }).join("")
      : '<option value="">no volumes</option>';
    const kindOptions = ["manual", "model", "dataset", "git"].map(function (value) {
      return '<option value="' + value + '"' + ((form.kind || "manual") === value ? " selected" : "") + ">" + value + "</option>";
    }).join("");
    const tierOptions = ["core", "extended", "optional"].map(function (value) {
      return '<option value="' + value + '"' + ((form.tier || "core") === value ? " selected" : "") + ">" + value + "</option>";
    }).join("");
    const job = admin.importJob;
    const result = admin.importResult || {};
    const plan = result.plan || null;
    const applied = result.result || null;
    const busy = job && (job.status === "queued" || job.status === "running");
    const statusHTML = job
      ? '<div class="admin-line"><span class="admin-badge ' + (job.status === "done" ? "ok" : job.status === "failed" ? "error" : "running") + '">' + esc(job.status) + "</span><strong>" + esc(jobDisplayTitle(job)) + "</strong>" +
        '<span class="admin-muted">' + esc(job.kind || "import") + " · " + esc(fmtDate(job.created_at)) + "</span></div>" +
        ((busy || job.status === "failed") ? jobProgressHTML(job) : "")
      : "";
    let resultHTML = '<p class="panel-caption">No import in this session. The preview computes SHA256 and writes nothing.</p>';
    if (plan) {
      const duplicate = plan.duplicate_of
        ? '<p class="panel-caption"><span class="admin-badge warn">duplicate</span> content identical to lock <code>' + esc(plan.duplicate_of) + "</code>: without the force checkbox the import is skipped.</p>"
        : "";
      const sourceArchive = plan.source_archive
        ? '<p class="panel-caption"><span class="admin-badge warn">warning</span> the source is inside the archive <code>' + esc(plan.source_archive) + "</code>: with <strong>move</strong> its locks would be left orphaned.</p>"
        : "";
      const appliedHTML = applied
        ? '<dl class="meta-list">' +
          "<div><dt>Files copied</dt><dd>" + fmtNum(applied.copied) + "</dd></div>" +
          "<div><dt>Files moved</dt><dd>" + fmtNum(applied.moved) + "</dd></div>" +
          "<div><dt>Already present</dt><dd>" + fmtNum(applied.reused) + "</dd></div>" +
          "<div><dt>Lock</dt><dd><code>" + esc(applied.lock_path || "—") + "</code></dd></div>" +
          "<div><dt>Manifest</dt><dd>" + (applied.manifest_changed ? "updated" + (applied.backup ? " · backup " + esc(applied.backup) : "") : "unchanged") + "</dd></div>" +
          "</dl>" +
          (applied.skipped_duplicate ? '<p class="panel-caption">Import skipped: content already present in lock <code>' + esc(applied.skipped_duplicate) + "</code>.</p>" : "") +
          (applied.quarantined && applied.quarantined.length
            ? '<p class="panel-caption">In quarantine: ' + applied.quarantined.map(function (path) { return "<code>" + esc(path) + "</code>"; }).join(", ") + "</p>"
            : "")
        : '<p class="panel-caption"><span class="admin-badge ok">preview</span> no files written. Check the destination, then press <strong>Import now</strong>.</p>';
      resultHTML = statusHTML +
        '<div class="admin-line"><strong>' + esc(plan.id) + "</strong><span>" + esc(plan.mode) + "</span>" +
        '<span class="admin-muted">' + fmtNum(plan.files) + " files · " + fmtBytes(plan.bytes) + "</span></div>" +
        '<p class="panel-caption"><code>' + esc(plan.source) + "</code> → <code>" + esc(plan.target) + "</code> · volume " + esc(plan.volume) + " · " + esc(plan.kind) + " / " + esc(plan.tier) + "</p>" +
        ((plan.repo || plan.commit) ? '<p class="panel-caption">Repo <code>' + esc(plan.repo || "—") + "</code> · revision <code>" + esc(plan.revision || "main") + "</code>" + (plan.commit ? " · commit <code>" + esc(plan.commit) + "</code>" : "") + "</p>" : "") +
        duplicate + sourceArchive + appliedHTML;
    } else if (job && job.status === "failed") {
      resultHTML = statusHTML + '<p class="panel-caption">The import was not run. Check the message and try again.</p>';
    } else if (job) {
      resultHTML = statusHTML + '<p class="panel-caption">' +
        (job.status === "queued" ? "Waiting in the queue." : "Import in progress; the bar advances while hashing and copying.") +
        " You can also follow it in <strong>Jobs &amp; queue</strong>.</p>";
    }
    return '<div class="admin-grid two">' +
      '<section class="panel"><div class="panel-head"><h2>Import from local archives</h2><span class="panel-note">no download</span></div>' +
      '<p class="panel-caption">Bring into Arca a folder already downloaded from another archive or an external disk. <strong>Copy</strong> leaves the source, <strong>move</strong> removes it after SHA256 verification, <strong>adopt</strong> registers files already inside the volume. With <strong>Browse…</strong> you navigate disks and folders; files stay visible so you can recognize the model, but the folder containing them is what gets imported.</p>' +
      '<form id="importForm" class="admin-form-grid" autocomplete="off">' +
      '<div class="field wide"><span>Source folder</span><div class="field-with-btn">' +
      '<input class="form-input" id="importSource" value="' + esc(form.source || "") + '" placeholder="D:\\archives\\01_modelli\\01_llm\\qwen3.8-27b\\bf16" required>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-import-browse>Browse…</button>' +
      "</div><div id=\"importSourceUsage\">" + importSourceUsageHTML() + "</div></div>" +
      '<label class="field"><span>ID</span><input class="form-input" id="importId" value="' + esc(form.id || "") + '" placeholder="qwen3.8-27b-bf16" required></label>' +
      '<label class="field"><span>Mode</span><select class="form-input" id="importMode">' + modeOptions + "</select></label>" +
      '<label class="field"><span>Volume</span><select class="form-input" id="importVolume">' + volumeOptions + "</select></label>" +
      '<label class="field wide"><span>Destination in the volume</span><input class="form-input" id="importTarget" value="' + esc(form.target || "") + '" placeholder="01_modelli/01_llm/qwen3.8-27b/bf16" ' + (mode === "adopt" ? "" : "required") + "></label>" +
      '<label class="field"><span>Type</span><select class="form-input" id="importKind">' + kindOptions + "</select></label>" +
      '<label class="field"><span>Tier</span><select class="form-input" id="importTier">' + tierOptions + "</select></label>" +
      '<label class="field wide"><span>Repo (optional, for model/dataset/git)</span><input class="form-input" id="importRepo" value="' + esc(form.repo || "") + '" placeholder="Qwen/Qwen3.8-27B"></label>' +
      '<label class="field inline"><span>Force</span><input type="checkbox" id="importForce"' + (form.force ? " checked" : "") + "></label>" +
      "</form>" +
      (mode === "move" ? '<p class="panel-caption"><span class="admin-badge warn">move</span> files are renamed into the destination and the source is removed only after the size and date check. On another disk Arca copies, verifies SHA256 and then deletes the original.</p>' : "") +
      (readOnly ? '<p class="panel-caption"><span class="admin-badge error">read-only</span> the selected volume does not accept writes: choose another volume or enable writing in the configuration.</p>' : "") +
      '<div class="admin-actions"><button class="btn btn-ghost btn-sm" type="button" data-import-preview' + (busy ? " disabled" : "") + '>Preview</button>' +
      '<button class="btn btn-primary btn-sm" type="button" data-import-apply' + (busy ? " disabled" : "") + '>Import now</button>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-scan-focus>Scan a folder</button></div>' +
      '<p class="panel-caption">The lock is written last, only after verification. Duplicates are skipped; <strong>force</strong> quarantines mismatched files as <code>.bad-*</code>.</p></section>' +
      '<section class="panel"><div class="panel-head"><h2>Result</h2><button class="link-btn" type="button" data-import-refresh>Refresh</button></div>' + resultHTML + "</section>" +
      "</div>" + sourcesAndScanHTML();
  }

  function rememberImportField(element) {
    if (!element || !element.id) return;
    const map = {
      importSource: "source",
      importId: "id",
      importMode: "mode",
      importVolume: "volume",
      importTarget: "target",
      importKind: "kind",
      importTier: "tier",
      importRepo: "repo",
      importForce: "force",
    };
    const key = map[element.id];
    if (!key) return;
    if (!admin.importForm) admin.importForm = {};
    admin.importForm[key] = element.type === "checkbox" ? !!element.checked : element.value;
    if (element.id === "importSource") {
      const source = String(element.value || "").trim();
      if (!admin.importSourceUsage || String(admin.importSourceUsage.path || "") !== source) {
        admin.importSourceUsage = null;
        admin.importSourceUsageError = "";
        admin.importSourceUsageLoading = false;
      }
    }
  }

  function importPayload() {
    const form = admin.importForm || {};
    return {
      source: String(form.source || "").trim(),
      id: String(form.id || "").trim(),
      target: String(form.target || "").trim(),
      mode: form.mode || "copy",
      volume: form.volume || "",
      kind: form.kind || "manual",
      tier: form.tier || "core",
      repo: String(form.repo || "").trim(),
      force: !!form.force,
    };
  }

  function importFromScan(index) {
    const candidates = (admin.scanResult && admin.scanResult.candidates) || [];
    const candidate = candidates[index];
    if (!candidate) return;
    const proposal = candidate.proposal || {};
    admin.importForm = {
      source: candidate.path || "",
      id: proposal.id || "",
      target: proposal.target || "",
      mode: "copy",
      volume: (admin.importForm && admin.importForm.volume) || "",
      kind: proposal.kind || "manual",
      tier: proposal.tier || "optional",
      repo: proposal.repo || "",
      force: false,
    };
    admin.importJob = null;
    admin.importResult = null;
    admin.importJobId = null;
    if (state.view === "downloads" && admin.downloadsMode === "disk") renderDownloads();
    else openDownloads("disk");
  }

  async function startImport(dryRun) {
    suggestImportTarget();
    const payload = importPayload();
    if (!payload.source) {
      showToast("Choose the source folder");
      return;
    }
    if (!payload.id) {
      showToast("Enter an ID for the item");
      return;
    }
    if (payload.mode !== "adopt" && !payload.target) {
      showToast("Enter the destination in the volume");
      return;
    }
    if (!dryRun) {
      const question = payload.mode === "move"
        ? "Move the files to " + payload.target + "?\nThe source is emptied only after verification."
        : "Import " + payload.source + " into " + payload.target + "?";
      const confirmed = await askConfirm({
        title: payload.mode === "move" ? "Move and import?" : "Import this item?",
        message: question,
        confirmLabel: payload.mode === "move" ? "Move and import" : "Import",
        danger: payload.mode === "move",
      });
      if (!confirmed) return;
    }
    try {
      const result = await adminApi(dryRun ? "/api/admin/import/preview" : "/api/admin/import/apply", {
        method: "POST",
        body: Object.assign({}, payload, { confirm: !dryRun }),
      });
      admin.importJobId = result.job && result.job.id;
      admin.importJob = result.job || null;
      admin.importResult = null;
      showToast(dryRun ? "Preview queued" : "Import queued");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Import not queued");
    }
  }

  function openBrowseDialog(purpose) {
    if (!admin.browse) admin.browse = { purpose: "", path: "", parent: "", roots: [], entries: [], loading: false, error: "", usage: null, usageLoading: false, usageError: "" };
    admin.browse.purpose = purpose === "scan" || purpose === "source-path" || purpose === "volume" ? purpose : "source";
    admin.browse.error = "";
    admin.browse.usage = null;
    admin.browse.usageError = "";
    admin.browse.usageLoading = false;
    const browseTitle = $("#browseTitle");
    if (browseTitle) {
      browseTitle.textContent = admin.browse.purpose === "volume"
        ? "Choose the volume folder"
        : "Browse the disk";
    }
    const browseSub = $(".browse-sub");
    if (browseSub) {
      browseSub.textContent = admin.browse.purpose === "volume"
        ? "Pick an empty folder for a new volume, or an existing Arca archive to adopt."
        : "Choose the folder that contains the model, dataset or repository you already downloaded.";
    }
    if (!browseDialog.open) browseDialog.showModal();
    const initial = admin.browse.purpose === "scan"
      ? String((($("#scanPath") || {}).value || admin.scanPath || "")).trim()
      : admin.browse.purpose === "source-path"
        ? String((($("#sourcePath") || {}).value || "")).trim()
        : admin.browse.purpose === "volume"
          ? String((($("#volumeRoot") || {}).value || admin.volumeForm.root || "")).trim()
          : String(((admin.importForm || {}).source) || "").trim();
    loadBrowsePath(initial);
  }

  async function loadBrowsePath(path) {
    if (!admin.browse) admin.browse = {};
    admin.browse.loading = true;
    admin.browse.error = "";
    admin.browse.usage = null;
    admin.browse.usageLoading = false;
    admin.browse.usageError = "";
    renderBrowse();
    try {
      const data = await adminApi("/api/admin/fs/list", {
        method: "POST",
        body: { path: path || "" },
      });
      admin.browse.path = data.path || "";
      admin.browse.parent = data.parent || "";
      admin.browse.roots = Array.isArray(data.roots) ? data.roots : [];
      admin.browse.entries = Array.isArray(data.entries) ? data.entries : [];
      admin.browse.truncated = !!data.truncated;
    } catch (err) {
      admin.browse.path = path || "";
      admin.browse.parent = "";
      admin.browse.entries = [];
      admin.browse.error = (err && err.message) || "Folder not accessible";
    } finally {
      admin.browse.loading = false;
      renderBrowse();
    }
    if (admin.browse.path && !admin.browse.error) {
      loadBrowseUsage(admin.browse.path);
    }
  }

  async function loadBrowseUsage(path) {
    if (!admin.browse) return;
    const target = String(path || "").trim();
    if (!target) {
      admin.browse.usage = null;
      admin.browse.usageLoading = false;
      admin.browse.usageError = "";
      renderBrowse();
      return;
    }
    if (admin.browse.usage && admin.browse.usage.path === target) return;
    admin.browse.usageLoading = true;
    admin.browse.usageError = "";
    admin.browse.usage = null;
    renderBrowse();
    try {
      const data = await adminApi("/api/admin/fs/usage", {
        method: "POST",
        body: { path: target },
      });
      if (String(admin.browse.path || "") !== target) return;
      admin.browse.usage = data;
    } catch (err) {
      if (String(admin.browse.path || "") !== target) return;
      admin.browse.usageError = (err && err.message) || "size unavailable";
    } finally {
      if (String(admin.browse.path || "") === target) {
        admin.browse.usageLoading = false;
        renderBrowse();
      }
    }
  }

  function usageSummary(usage) {
    const files = Number(usage.files) || 0;
    const dirs = Number(usage.dirs) || 0;
    const bytes = Number(usage.bytes) || 0;
    if (!usage.truncated && files === 0 && dirs === 0) return "empty folder";
    let text = fmtNum(files) + (files === 1 ? " file, " : " files, ") + fmtBytes(bytes);
    if (dirs > 0) text += " in " + fmtNum(dirs) + (dirs === 1 ? " folder" : " folders");
    if (usage.truncated) text += " (partial scan)";
    if (usage.skipped) text += " · " + fmtNum(usage.skipped) + " links skipped";
    if (usage.errors) text += " · " + fmtNum(usage.errors) + " unreadable";
    return text;
  }

  function renderBrowse() {
    if (!browseDialog || !browseDialog.open) return;
    const browse = admin.browse || {};
    if (document.activeElement !== browsePath) browsePath.value = browse.path || "";
    const roots = Array.isArray(browse.roots) ? browse.roots : [];
    const current = String(browse.path || "").toLowerCase();
    browseRoot.innerHTML = '<option value="">Drive</option>' + roots.map(function (root) {
      const value = String(root.path || "");
      const selected = current !== "" && (current === value.toLowerCase() || current.indexOf(value.toLowerCase()) === 0);
      return '<option value="' + esc(value) + '"' + (selected ? " selected" : "") + ">" + esc(root.name || value) + "</option>";
    }).join("");
    browseNote.hidden = !browse.error;
    browseNote.textContent = browse.error || "";
    browseNote.classList.toggle("is-error", !!browse.error);
    const rows = [];
    if (browse.loading) {
      rows.push('<p class="browse-hint">Reading the folder…</p>');
    } else if (!browse.path) {
      rows.push('<p class="browse-hint">Choose a drive or type a path to start.</p>');
      roots.forEach(function (root) {
        rows.push(browseRowHTML(root.name || root.path, root.path, true, 0, false));
      });
    } else {
      if (browse.parent) rows.push(browseRowHTML("Parent folder", browse.parent, true, 0, true));
      (browse.entries || []).forEach(function (entry) {
        rows.push(browseRowHTML(entry.name, entry.path, !!entry.dir, entry.size, false));
      });
      if (!browse.entries || !browse.entries.length) {
        rows.push('<p class="browse-hint">No visible folders or files.</p>');
      }
    }
    browseList.innerHTML = rows.join("");
    const entries = browse.entries || [];
    const dirs = entries.filter(function (entry) { return entry.dir; }).length;
    const files = entries.length - dirs;
    let meta = browse.loading
      ? ""
      : browse.path
        ? fmtNum(dirs) + " folders · " + fmtNum(files) + " files in this level" + (browse.truncated ? " · truncated list" : "")
        : "";
    if (browse.path && !browse.loading) {
      if (browse.usageLoading) meta += " - calculating total size...";
      else if (browse.usage) meta += " - total: " + usageSummary(browse.usage);
      else if (browse.usageError) meta += " - size unavailable: " + browse.usageError;
    }
    browseMeta.textContent = meta;
    const pick = $("#browsePick");
    if (pick) pick.disabled = browse.loading || !browse.path || !!browse.error;
  }

  function browseRowHTML(name, path, isDir, size, isUp) {
    const icon = isDir
      ? '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M3.5 7.5h6l2 2h9v9a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/></svg>'
      : '<svg viewBox="0 0 24 24" aria-hidden="true"><path d="M6 3.5h7l5 5v12H6z" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"/><path d="M13 3.5v5h5" fill="none" stroke="currentColor" stroke-width="1.6"/></svg>';
    const tag = isDir ? "button" : "div";
    const attrs = isDir
      ? ' type="button" data-browse-path="' + esc(path) + '" data-browse-dir="1"' + (isUp ? ' data-browse-up="1"' : "")
      : "";
    return "<" + tag + ' class="browse-row' + (isDir ? "" : " is-file") + (isUp ? " is-up" : "") + '"' + attrs + ">" +
      icon + '<span class="browse-name">' + esc(name) + "</span>" +
      (isDir ? "" : '<span class="browse-size">' + fmtBytes(size || 0) + "</span>") +
      "</" + tag + ">";
  }

  const IMPORT_FORMAT_RE = /^(bf16|fp16|fp32|fp8|fp4|int8|int4|int2|gguf|onnx|awq|gptq|exl2|mlx|safetensors|diffusers|checkpoints?)$/i;
  const IMPORT_GENERIC_RE = /^(model|models|dataset|datasets|snapshot|snapshots|files|blobs)$/i;
  const IMPORT_CATEGORY_RE = /^(01_modelli|02_dataset|03_software|04_documentazione|05_web)$/i;
  const IMPORT_IGNORED_RE = /^(users|home|desktop|documents|downloads?|models?|datasets?|snapshots?|files|blobs|temp|tmp|hf|huggingface|storage|data)$/i;

  function pathParts(path) {
    return String(path || "")
      .split(/[\\/]+/)
      .filter(Boolean)
      .filter(function (part) { return !/^[a-zA-Z]:$/.test(part); });
  }

  function cleanTargetSegment(segment) {
    return String(segment || "")
      .replace(/[<>:"|?*\u0000-\u001f]/g, "-")
      .replace(/[. ]+$/g, "")
      .trim();
  }

  function guessTargetFromPath(path, kind) {
    const parts = pathParts(path);
    if (!parts.length) return "";
    const categoryAt = parts.findIndex(function (part) { return IMPORT_CATEGORY_RE.test(part); });
    if (categoryAt >= 0) {
      return parts.slice(categoryAt).map(cleanTargetSegment).filter(Boolean).join("/");
    }
    const meaningful = parts.filter(function (part) { return !IMPORT_IGNORED_RE.test(part); });
    const pool = meaningful.length ? meaningful : parts;
    let tail = [pool[pool.length - 1]];
    if (pool.length > 1 && IMPORT_FORMAT_RE.test(tail[0])) {
      tail = [pool[pool.length - 2], tail[0]];
    }
    const name = tail.map(cleanTargetSegment).filter(Boolean).join("/");
    if (!name) return "";
    if (kind === "model") return "01_modelli/01_llm/" + name;
    if (kind === "dataset") return "02_dataset/" + name;
    if (kind === "git") return "03_software/" + name;
    return name;
  }

  function suggestImportTarget() {
    const form = admin.importForm || {};
    if ((form.mode || "copy") === "adopt") return;
    const source = String(form.source || "").trim();
    if (!source) return;
    const current = String(form.target || "").trim();
    const previousAuto = String(admin.importTargetAuto || "");
    if (current && current !== previousAuto) return;
    const guess = guessTargetFromPath(source, form.kind || "manual");
    if (!guess || guess === current) return;
    form.target = guess;
    admin.importTargetAuto = guess;
    const input = $("#importTarget");
    if (input) input.value = guess;
  }

  function pickBrowseFolder() {
    const browse = admin.browse || {};
    if (!browse.path || browse.error) {
      showToast("Choose an accessible folder");
      return;
    }
    if (browse.purpose === "scan" || browse.purpose === "source-path" || browse.purpose === "volume") {
      if (browse.purpose === "scan") {
        const scanInput = $("#scanPath");
        if (scanInput) scanInput.value = browse.path;
        admin.scanPath = browse.path;
      } else if (browse.purpose === "source-path") {
        const sourceInput = $("#sourcePath");
        if (sourceInput) sourceInput.value = browse.path;
      } else {
        admin.volumeForm.root = browse.path;
        const volumeInput = $("#volumeRoot");
        if (volumeInput) volumeInput.value = browse.path;
        const idInput = $("#volumeId");
        if (idInput && !idInput.value.trim()) {
          const guess = guessIdFromPath(browse.path);
          if (guess) {
            idInput.value = guess;
            admin.volumeForm.id = guess;
          }
        }
        admin.volumeCheck = null;
      }
      browseDialog.close();
      showToast("Folder set");
      return;
    }
    if (!admin.importForm) admin.importForm = {};
    admin.importForm.source = browse.path;
    const sourceInput = $("#importSource");
    if (sourceInput) sourceInput.value = browse.path;
    const idInput = $("#importId");
    if (idInput && !idInput.value.trim()) {
      const guess = guessIdFromPath(browse.path);
      if (guess) {
        idInput.value = guess;
        admin.importForm.id = guess;
      }
    }
    browseDialog.close();
    showToast("Folder set");
    suggestImportTarget();
    loadImportSourceUsage(browse.path);
  }

  function guessIdFromPath(path) {
    const parts = pathParts(path);
    if (!parts.length) return "";
    let name = parts[parts.length - 1];
    if (IMPORT_GENERIC_RE.test(name) && parts.length > 1) {
      name = parts[parts.length - 2];
    }
    if (IMPORT_FORMAT_RE.test(name)) {
      let parentIndex = parts.length - 2;
      while (parentIndex >= 0 && (IMPORT_GENERIC_RE.test(parts[parentIndex]) || /^[0-9a-f]{7,40}$/i.test(parts[parentIndex]))) {
        parentIndex -= 1;
      }
      if (parentIndex >= 0) name = parts[parentIndex] + "-" + name;
    }
    return name.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^-+|-+$/g, "");
  }

  function scanIsSelected(key) {
    return !!(admin.scanSelected && admin.scanSelected[key]);
  }

  function scanRows(result) {
    const archiveItems = Array.isArray(result.archive_items) ? result.archive_items : [];
    if (archiveItems.length) {
      return archiveItems.map(function (item) {
        return {
          key: "archive:" + item.id,
          title: item.id,
          subtitle: item.repo || "no repository",
          kind: item.kind || "manual",
          bytes: item.bytes || 0,
          target: item.target || "",
          meta: "revision " + (item.revision || "main") + " · " + (item.has_lock ? "lock" : "no lock") + (item.exists ? (item.has_files === false ? " · folder empty" : "") : " · folder missing"),
          empty: !!item.exists && item.has_files === false,
          importable: !!item.importable,
          selectable: !!item.importable,
          defaultSelected: !!item.importable && !!item.has_lock,
          source: item.source || "",
          id: item.id,
          repo: item.repo || "",
          tier: item.tier || "optional",
          candidateIndex: null,
        };
      });
    }
    const candidates = Array.isArray(result.candidates) ? result.candidates : [];
    return candidates.map(function (candidate, index) {
      const proposal = candidate.proposal || {};
      return {
        key: "candidate:" + index,
        title: candidate.relative || candidate.path || "folder",
        subtitle: Object.keys(candidate.formats || {}).join(", ") || "no known format",
        kind: proposal.kind || "manual",
        bytes: candidate.bytes || 0,
        target: proposal.target || "",
        meta: proposal.id ? "draft " + proposal.id : "draft",
        importable: true,
        selectable: true,
        defaultSelected: false,
        source: candidate.path || "",
        id: proposal.id || "",
        repo: proposal.repo || "",
        tier: proposal.tier || "optional",
        candidateIndex: index,
      };
    });
  }

  function scanSameDrive(left, right) {
    const norm = function (value) {
      return String(value || "").replace(/\\/g, "/").replace(/^\/\/\?\/?/, "").toLowerCase();
    };
    const a = norm(left);
    const b = norm(right);
    if (!a || !b) return false;
    const driveA = a.match(/^([a-z]:)\//);
    const driveB = b.match(/^([a-z]:)\//);
    if (driveA || driveB) return !!driveA && !!driveB && driveA[1] === driveB[1];
    return a.charAt(0) === "/" && b.charAt(0) === "/";
  }

  function scanBatchHTML(result, archiveItems, candidates) {
    if (!archiveItems.length && !candidates.length) {
      return '<div class="empty-files"><strong>No items found</strong><p>The folder contains no recognizable models, datasets or git repositories.</p></div>';
    }
    const rows = scanRows(result);
    const keys = rows.filter(function (row) { return row.selectable; }).map(function (row) { return row.key; });
    const selected = keys.filter(scanIsSelected).length;
    const allSelected = keys.length > 0 && selected === keys.length;
    const volumes = (state.volumes || []).filter(function (volume) { return !volume.read_only; });
    const preferred = admin.scanVolume || (admin.importForm && admin.importForm.volume) || "";
    const volume = volumes.find(function (entry) { return entry.id === preferred; }) || volumes[0] || null;
    const mode = admin.scanMode || (volume && scanSameDrive(result.root, volume.root) ? "hardlink" : "move");
    const volumeOptions = volumes.length
      ? volumes.map(function (entry) {
          return '<option value="' + esc(entry.id) + '"' + (volume && entry.id === volume.id ? " selected" : "") + ">" + esc(entry.id) + " · " + esc(entry.root) + "</option>";
        }).join("")
      : '<option value="">no writable volume</option>';
    const modeOptions = '<option value="hardlink"' + (mode === "hardlink" ? " selected" : "") + ">Hardlink · zero copy, source remains</option>" +
      '<option value="move"' + (mode === "move" ? " selected" : "") + ">Move · source removed after verification</option>";
    const table = '<div class="table-scroll"><table class="api-table admin-table"><thead><tr>' +
      '<th><input type="checkbox" data-scan-select-all' + (allSelected ? " checked" : "") + (keys.length ? "" : " disabled") + ' aria-label="Select all"></th>' +
      "<th>Item / folder</th><th>Kind</th><th>Size</th><th>Target</th><th></th></tr></thead><tbody>" +
      rows.map(function (row) {
        const checked = row.selectable && scanIsSelected(row.key);
        return "<tr><td><input type=\"checkbox\" data-scan-select=\"" + esc(row.key) + "\"" + (checked ? " checked" : "") + (row.selectable ? "" : " disabled") + "></td>" +
          "<td><strong>" + esc(row.title) + '</strong><div class="admin-muted">' + esc(row.subtitle) + "</div></td>" +
          "<td>" + esc(row.kind) + "</td><td>" + fmtBytes(row.bytes) + "</td>" +
          "<td><code>" + esc(row.target || "—") + '</code><div class="admin-muted">' + esc(row.meta) + "</div></td>" +
          "<td>" + (row.candidateIndex == null
            ? (row.selectable ? (row.defaultSelected ? "ready" : "no lock") : (row.empty ? "empty" : "missing"))
            : '<button class="link-btn" type="button" data-scan-import="' + row.candidateIndex + '">Review</button>') +
          "</td></tr>";
      }).join("") + "</tbody></table></div>";
    const busy = admin.scanBusy;
    return table +
      '<div class="admin-inline scan-import-controls">' +
      '<label class="field inline"><span>Mode</span><select class="form-input" id="scanImportMode"' + (busy ? " disabled" : "") + ">" + modeOptions + "</select></label>" +
      '<label class="field inline"><span>Volume</span><select class="form-input" id="scanImportVolume"' + (busy || !volumes.length ? " disabled" : "") + ">" + volumeOptions + "</select></label>" +
      '<button class="btn btn-primary btn-sm" type="button" data-scan-import-selected' + (busy || !volumes.length ? " disabled" : "") + ">Import selected</button>" +
      '<span class="admin-muted" id="scanSelectedCount">' + fmtNum(selected) + " selected</span></div>" +
      '<p class="panel-caption">Each selected item becomes a verified import job. <strong>Hardlink</strong> creates no copies and leaves the source in place; <strong>move</strong> removes the source only after size and SHA-256 checks. Folders without a repository are imported as manual drafts to review later. Select all or only the items you want.</p>';
  }

  function updateScanSelectionUI() {
    const boxes = Array.prototype.slice.call(document.querySelectorAll("[data-scan-select]"));
    const active = boxes.filter(function (box) { return !box.disabled; });
    const checked = active.filter(function (box) { return box.checked; });
    const count = document.getElementById("scanSelectedCount");
    if (count) count.textContent = fmtNum(checked.length) + " selected";
    const all = document.querySelector("[data-scan-select-all]");
    if (all) {
      all.checked = active.length > 0 && checked.length === active.length;
      all.indeterminate = checked.length > 0 && checked.length < active.length;
    }
  }

  function scanImportEntries(result) {
    return scanRows(result).filter(function (row) {
      return row.selectable && scanIsSelected(row.key);
    }).map(function (row) {
      const typed = !!row.repo || row.candidateIndex == null;
      return {
        source: row.source,
        id: row.id,
        target: row.target,
        kind: typed ? row.kind : "manual",
        tier: typed ? row.tier : "optional",
        repo: row.repo,
      };
    });
  }

  async function importSelectedFromScan() {
    if (admin.scanBusy) return;
    const result = admin.scanResult || {};
    const entries = scanImportEntries(result);
    if (!entries.length) {
      showToast("Select at least one item");
      return;
    }
    const mode = ($("#scanImportMode") || {}).value || admin.scanMode || "move";
    const volume = ($("#scanImportVolume") || {}).value || admin.scanVolume || "";
    if (!volume) {
      showToast("No writable volume");
      return;
    }
    const noun = entries.length === 1 ? "selected item" : "selected items";
    const question = "Import " + fmtNum(entries.length) + " " + noun + " into " + volume + " with mode " + mode + "?\n" +
      (mode === "hardlink"
        ? "Hardlink creates no copies and leaves the source in place."
        : "Move removes each source folder only after verification.") +
      "\nEach item is hashed and queued as a separate job.";
    const confirmed = await askConfirm({
      title: "Import " + fmtNum(entries.length) + " " + noun,
      message: question,
      confirmLabel: mode === "hardlink" ? "Hardlink and import" : "Move and import",
      danger: mode !== "hardlink",
    });
    if (!confirmed) return;
    admin.scanBusy = true;
    const button = document.querySelector("[data-scan-import-selected]");
    if (button) {
      button.disabled = true;
      button.textContent = "Queueing…";
    }
    let queued = 0;
    const errors = [];
    for (const entry of entries) {
      try {
        await adminApi("/api/admin/import/apply", {
          method: "POST",
          body: Object.assign({}, entry, { confirm: true, mode: mode, volume: volume, force: false }),
        });
        queued += 1;
      } catch (err) {
        if (err && err.status === 401) {
          handleUnauthorized();
          break;
        }
        errors.push((entry.id || entry.source) + ": " + ((err && err.message) || "not queued"));
      }
    }
    admin.scanBusy = false;
    admin.scanSelected = {};
    if (button) button.textContent = "Import selected";
    if (queued) {
      showToast(queued + " import" + (queued === 1 ? "" : "s") + " queued" + (errors.length ? " · " + errors.length + " failed" : ""));
      await refreshAdminData(true);
      openDownloads("queue");
    } else {
      showToast(errors[0] || "No import queued");
      await refreshAdminData(true);
    }
  }

  function volumeBadges(volume) {
    const badges = [];
    if (volume.available === false) badges.push('<span class="admin-badge error">unavailable</span>');
    else if (volume.available === true) badges.push('<span class="admin-badge ok">available</span>');
    if (volume.read_only) badges.push('<span class="admin-badge paused">read-only</span>');
    if (volume.manifest === false) badges.push('<span class="admin-badge off">no manifest</span>');
    return badges.join(" ");
  }

  const VOLUME_KIND_LABEL = {
    model: "Models",
    dataset: "Datasets",
    git: "Software",
    manual: "Manual",
  };

  function volumeKindLabel(kind) {
    return t(VOLUME_KIND_LABEL[kind] || (kind ? kind : "Other"));
  }

  function volumeKindClass(kind) {
    return Object.prototype.hasOwnProperty.call(VOLUME_KIND_LABEL, kind) ? kind : "other";
  }

  function volumeKindOrder(kind) {
    const order = { model: 0, dataset: 1, git: 2, manual: 3 };
    return order[kind] == null ? 4 : order[kind];
  }

  function volumeCapacity(volume) {
    const total = Number(volume.total_bytes) || 0;
    const free = Math.min(Number(volume.free_bytes) || 0, total);
    const archive = Number(volume.archive_bytes) || 0;
    const used = Math.max(0, total - free);
    const archiveUsed = Math.min(archive, used);
    const otherUsed = Math.max(0, used - archiveUsed);
    const freeShown = Math.max(0, total - archiveUsed - otherUsed);
    return {
      total: total,
      free: freeShown,
      archive: archive,
      archiveUsed: archiveUsed,
      otherUsed: otherUsed,
      hasSpace: total > 0,
    };
  }

  function capacityBarHTML(volume) {
    const capacity = volumeCapacity(volume);
    if (!capacity.hasSpace) {
      return '<div class="capacity-bar is-unknown" role="img" aria-label="' +
        esc(t(volume.available === false ? "disk not mounted" : "space unavailable")) + '"></div>';
    }
    const pct = function (value) { return (value / capacity.total * 100).toFixed(3); };
    const archivePct = pct(capacity.archiveUsed);
    const otherPct = pct(capacity.otherUsed);
    const freePct = pct(capacity.free);
    return '<div class="capacity-bar" role="img" aria-label="' +
      esc(t("Archive") + " " + fmtBytes(capacity.archiveUsed) + ", " + t("Other data") + " " + fmtBytes(capacity.otherUsed) + ", " + t("Free") + " " + fmtBytes(capacity.free)) + '">' +
      '<span class="capacity-seg capacity-archive" data-progress="' + archivePct + '" title="' + esc(t("Archive")) + " " + esc(fmtBytes(capacity.archiveUsed)) + '"></span>' +
      '<span class="capacity-seg capacity-other" data-progress="' + otherPct + '" title="' + esc(t("Other data")) + " " + esc(fmtBytes(capacity.otherUsed)) + '"></span>' +
      '<span class="capacity-seg capacity-free" data-progress="' + freePct + '" title="' + esc(t("Free")) + " " + esc(fmtBytes(capacity.free)) + '"></span>' +
      "</div>";
  }

  function capacityLegendHTML(volume) {
    const capacity = volumeCapacity(volume);
    if (!capacity.hasSpace) {
      return '<p class="panel-caption">' + esc(t(volume.available === false ? "disk not mounted" : "space unavailable")) + "</p>";
    }
    return '<div class="capacity-legend">' +
      '<span><i class="legend-dot capacity-archive"></i>' + esc(t("Archive")) + " " + esc(fmtBytes(capacity.archiveUsed)) + "</span>" +
      '<span><i class="legend-dot capacity-other"></i>' + esc(t("Other data")) + " " + esc(fmtBytes(capacity.otherUsed)) + "</span>" +
      '<span><i class="legend-dot capacity-free"></i>' + esc(t("Free")) + " " + esc(fmtBytes(capacity.free)) + " / " + esc(fmtBytes(capacity.total)) + "</span>" +
      "</div>";
  }

  function donutChartHTML(segments, options) {
    const opts = options || {};
    const list = (segments || []).filter(function (segment) { return Number(segment.value) > 0; });
    const total = list.reduce(function (sum, segment) { return sum + Number(segment.value); }, 0);
    const size = Number(opts.size) || 118;
    if (!total) {
      return '<div class="donut-chart is-empty" data-donut-size="' + size + '">' +
        '<svg viewBox="0 0 100 100" aria-hidden="true"><circle class="donut-track" cx="50" cy="50" r="42"></circle></svg>' +
        '<div class="donut-center"><strong>-</strong><span>' + esc(t("No complete items")) + "</span></div></div>";
    }
    let offset = 0;
    const rings = list.map(function (segment) {
      const value = Number(segment.value);
      const part = value / total * 100;
      const title = (segment.label || segment.kind || "") + ": " + fmtBytes(value);
      const ring = '<circle class="donut-seg kind-' + esc(volumeKindClass(segment.kind)) +
        '" cx="50" cy="50" r="42" pathLength="100" stroke-dasharray="' + part.toFixed(3) + " " + (100 - part).toFixed(3) +
        '" stroke-dashoffset="' + (-offset).toFixed(3) + '"><title>' + esc(title) + "</title></circle>";
      offset += part;
      return ring;
    }).join("");
    return '<div class="donut-chart" data-donut-size="' + size + '">' +
      '<svg viewBox="0 0 100 100" role="img" aria-label="' + esc(opts.label || t("Archive composition")) + '">' +
      '<circle class="donut-track" cx="50" cy="50" r="42"></circle>' + rings + "</svg>" +
      '<div class="donut-center"><strong>' + esc(opts.centerTop || fmtBytes(total)) + "</strong>" +
      (opts.centerBottom ? "<span>" + esc(opts.centerBottom) + "</span>" : "") + "</div></div>";
  }

  function kindLegendHTML(kinds, options) {
    const opts = options || {};
    const list = (kinds || []).filter(function (kind) { return Number(kind.bytes) > 0; });
    if (!list.length) {
      return '<p class="panel-caption">' + esc(t("No complete items")) + "</p>";
    }
    return '<div class="kind-legend">' + list.map(function (kind) {
      return '<div class="kind-legend-row"><span class="kind-name"><i class="legend-dot kind-' +
        esc(volumeKindClass(kind.kind)) + '"></i>' + esc(volumeKindLabel(kind.kind)) + "</span>" +
        "<span><strong>" + esc(fmtBytes(kind.bytes)) + "</strong>" +
        (opts.showCount === false ? "" : ' <span class="admin-muted">' + fmtNum(kind.complete || 0) + "</span>") +
        "</span></div>";
    }).join("") + "</div>";
  }

  function kindSegments(kinds) {
    return (kinds || []).map(function (kind) {
      return { kind: kind.kind, label: volumeKindLabel(kind.kind), value: Number(kind.bytes) || 0 };
    });
  }

  function volumeCompositionHTML(volume) {
    return '<div class="volume-composition">' +
      donutChartHTML(kindSegments(volume.kinds), {
        size: 86,
        label: t("Archive composition") + " " + volume.id,
        centerTop: fmtNum(volume.complete || 0),
        centerBottom: t("ready"),
      }) +
      kindLegendHTML(volume.kinds || [], { showCount: true }) +
      "</div>";
  }

  function archiveTotals(volumes) {
    const totals = { volumes: volumes.length, items: 0, complete: 0, archive: 0, planned: 0, kinds: new Map() };
    volumes.forEach(function (volume) {
      totals.items += Number(volume.items) || 0;
      totals.complete += Number(volume.complete) || 0;
      totals.archive += Number(volume.archive_bytes) || 0;
      totals.planned += Number(volume.planned_bytes) || 0;
      (volume.kinds || []).forEach(function (kind) {
        const current = totals.kinds.get(kind.kind) ||
          { kind: kind.kind, items: 0, complete: 0, bytes: 0, planned_bytes: 0 };
        current.items += Number(kind.items) || 0;
        current.complete += Number(kind.complete) || 0;
        current.bytes += Number(kind.bytes) || 0;
        current.planned_bytes += Number(kind.planned_bytes) || 0;
        totals.kinds.set(kind.kind, current);
      });
    });
    totals.kindList = Array.from(totals.kinds.values()).sort(function (left, right) {
      return volumeKindOrder(left.kind) - volumeKindOrder(right.kind) || left.kind.localeCompare(right.kind, "en");
    });
    return totals;
  }

  function storageOverviewHTML(volumes) {
    const totals = archiveTotals(volumes);
    const segments = kindSegments(totals.kindList);
    return '<section class="panel admin-storage-overview"><div class="panel-head"><h2>Storage overview</h2>' +
      '<span class="panel-note">' + esc(t("Logical sizes from the index")) + "</span></div>" +
      '<div class="storage-overview-grid"><div class="storage-kpis">' +
      '<div class="storage-kpi"><span>' + esc(t("Volumes")) + "</span><strong>" + fmtNum(totals.volumes) + "</strong></div>" +
      '<div class="storage-kpi"><span>' + esc(t("Items")) + "</span><strong>" + fmtNum(totals.complete) + " / " + fmtNum(totals.items) + "</strong><small>" + esc(t("ready")) + "</small></div>" +
      '<div class="storage-kpi"><span>' + esc(t("Archive size")) + "</span><strong>" + esc(fmtBytes(totals.archive)) + "</strong></div>" +
      '<div class="storage-kpi"><span>' + esc(t("Planned")) + "</span><strong>" + esc(fmtBytes(totals.planned)) + "</strong></div>" +
      "</div><div class=\"storage-composition\">" +
      '<div class="storage-composition-head"><h3>' + esc(t("Archive composition")) + '</h3><span class="panel-note">' + esc(t("By type")) + "</span></div>" +
      '<div class="storage-composition-body">' +
      donutChartHTML(segments, {
        size: 132,
        label: t("Archive composition"),
        centerTop: fmtBytes(totals.archive),
        centerBottom: t("archive"),
      }) +
      kindLegendHTML(totals.kindList, { showCount: true }) +
      "</div></div></div>" +
      '<p class="panel-caption">' + esc(t("Archive sizes are logical sizes of complete items from the index. A volume reports the capacity of its filesystem; volumes that share a disk report the same capacity.")) + "</p></section>";
  }

  function volumeCardHTML(volume, index) {
    const capacity = volumeCapacity(volume);
    const analytics = volume.archive_bytes != null && Array.isArray(volume.kinds);
    const nextReadOnly = !volume.read_only;
    const space = capacity.hasSpace
      ? fmtBytes(capacity.free) + " " + t("free of") + " " + fmtBytes(capacity.total)
      : t(volume.available === false ? "disk not mounted" : "space unavailable");
    return '<article class="volume-card admin-volume-card" data-volume-card="' + esc(volume.id) + '">' +
      '<div class="volume-head"><span class="volume-icon" aria-hidden="true">' +
      '<svg viewBox="0 0 24 24"><ellipse cx="12" cy="6" rx="7" ry="3" fill="none" stroke="currentColor" stroke-width="1.5"/>' +
      '<path d="M5 6v6c0 1.7 3.1 3 7 3s7-1.3 7-3V6M5 12v6c0 1.7 3.1 3 7 3s7-1.3 7-3v-6" fill="none" stroke="currentColor" stroke-width="1.5"/></svg>' +
      "</span><div class=\"volume-head-copy\"><h3>" + esc(volume.id) + (index === 0 ? ' <span class="admin-badge">primary</span>' : "") + "</h3>" +
      '<code title="' + esc(volume.root) + '">' + esc(volume.root) + "</code>" +
      '<div class="volume-stats">' + volumeBadges(volume) +
      (volume.archive_name ? '<span class="admin-muted">' + esc(volume.archive_name) + "</span>" : "") + "</div></div></div>" +
      '<div class="volume-metrics">' +
      "<span><strong>" + fmtNum(volume.items || 0) + "</strong> " + esc(t("items")) + "</span>" +
      "<span><strong>" + fmtNum(volume.complete || 0) + "</strong> " + esc(t("ready")) + "</span>" +
      "<span><strong>" + esc(analytics ? fmtBytes(volume.archive_bytes || 0) : "—") + "</strong> " + esc(t("archive")) + "</span>" +
      "<span>" + esc(space) + "</span>" +
      "</div>" +
      (analytics ? '<div class="volume-capacity">' + capacityBarHTML(volume) + capacityLegendHTML(volume) + "</div>" + volumeCompositionHTML(volume) : "") +
      (analytics && Number(volume.planned_bytes) > 0
        ? '<p class="panel-caption volume-planned">' + esc(t("Planned")) + ": " + esc(fmtBytes(volume.planned_bytes)) + "</p>"
        : "") +
      (volume.error ? '<p class="form-error">' + esc(volume.error) + "</p>" : "") +
      '<div class="admin-volume-actions">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-details="' + esc(volume.id) + '">' + esc(t("Details")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-catalog="' + esc(volume.id) + '">' + esc(t("Browse items")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="download" data-volume-download="' +
      esc(volume.id) + '"' + (volume.read_only || volume.available === false ? " disabled" : "") + ">" + esc(t("Add an item")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-toggle="' + esc(volume.id) +
      '" data-volume-read-only="' + (nextReadOnly ? "true" : "false") + '"' + (admin.volumeBusy ? " disabled" : "") + ">" +
      esc(t(volume.read_only ? "Allow writes" : "Make read-only")) + "</button>" +
      "</div></article>";
  }

  function volumeCheckHTML(check) {
    if (!check) return "";
    const warnings = Array.isArray(check.warnings) ? check.warnings : [];
    const flags = [
      check.will_create ? t("folder will be created") : t(check.available ? "reachable" : "not reachable"),
      check.empty ? t("empty") : "",
      check.manifest ? t("manifest found") : "",
      t(check.read_only ? "read-only" : "writable"),
    ].filter(Boolean);
    return '<strong>' + esc(check.id || "volume") + "</strong> · " + esc(flags.join(" · ")) +
      '<div class="admin-muted">' + esc(check.root || "") + "</div>" +
      '<div class="admin-muted">' + fmtNum(check.items || 0) + " items · " +
      (Number(check.total_bytes) ? fmtBytes(check.free_bytes || 0) + " free of " + fmtBytes(check.total_bytes) : "space unavailable") +
      (check.archive_name ? " · " + esc(check.archive_name) : "") + "</div>" +
      (warnings.length ? '<ul class="volume-warnings">' + warnings.map(function (warning) {
        return "<li>" + esc(t(warning)) + "</li>";
      }).join("") + "</ul>" : "");
  }

  function openVolumeDialog() {
    admin.volumeForm = {
      mode: "new",
      id: "",
      root: "",
      archive_name: "",
      create: true,
      read_only: false,
    };
    admin.volumeCheck = null;
    admin.volumeError = "";
    const check = $("#volumeCheck");
    if (check) { check.hidden = true; check.innerHTML = ""; }
    const error = $("#volumeError");
    if (error) { error.hidden = true; error.textContent = ""; }
    const values = {
      volumeMode: "new",
      volumeId: "",
      volumeRoot: "",
      volumeName: "",
    };
    Object.keys(values).forEach(function (id) {
      const field = $("#" + id);
      if (field) field.value = values[id];
    });
    const create = $("#volumeCreate");
    if (create) create.checked = true;
    const readOnly = $("#volumeReadOnly");
    if (readOnly) readOnly.checked = false;
    if (volumeDialog && typeof volumeDialog.showModal === "function") {
      if (!volumeDialog.open) volumeDialog.showModal();
      window.setTimeout(function () {
        const field = $("#volumeId");
        if (field) field.focus();
      }, 30);
    }
  }

  function closeVolumeDialog() {
    if (volumeDialog && volumeDialog.open) volumeDialog.close();
    admin.volumeCheck = null;
  }

  function rememberVolumeField(target) {
    const key = target && target.dataset ? target.dataset.volumeField : "";
    if (!key) return;
    admin.volumeForm[key] = target.type === "checkbox" ? !!target.checked : target.value;
    if (key === "mode") {
      const readOnly = $("#volumeReadOnly");
      if (readOnly) {
        readOnly.checked = target.value === "adopt";
        admin.volumeForm.read_only = target.value === "adopt";
      }
      const create = $("#volumeCreate");
      if (create) create.checked = target.value === "new";
      admin.volumeForm.create = target.value === "new";
    }
    admin.volumeCheck = null;
  }

  function syncVolumeForm() {
    const root = $("#volumeForm");
    if (!root) return;
    const fields = root.querySelectorAll("[data-volume-field]");
    for (let i = 0; i < fields.length; i++) {
      const field = fields[i];
      const key = field.dataset.volumeField;
      if (!key) continue;
      admin.volumeForm[key] = field.type === "checkbox" ? !!field.checked : field.value;
    }
  }

  function volumeError(message) {
    admin.volumeError = message;
    const error = $("#volumeError");
    if (error) {
      error.hidden = !message;
      error.textContent = message || "";
    }
  }

  function showVolumeCheck(check, isError) {
    admin.volumeCheck = check || null;
    const box = $("#volumeCheck");
    if (!box) return;
    box.hidden = false;
    box.classList.toggle("is-error", !!isError);
    box.innerHTML = isError ? esc(check || "Check failed") : volumeCheckHTML(check);
  }

  async function checkVolumeFolder() {
    if (admin.volumeBusy) return;
    syncVolumeForm();
    const form = admin.volumeForm;
    if (!String(form.root || "").trim()) {
      volumeError("Choose the volume folder first.");
      return;
    }
    admin.volumeBusy = "check";
    volumeError("");
    try {
      const data = await adminApi("/api/admin/volumes/check", {
        method: "POST",
        body: {
          id: String(form.id || "").trim(),
          root: String(form.root || "").trim(),
          mode: String(form.mode || "new"),
          create: !!form.create,
          read_only: !!form.read_only,
        },
      });
      showVolumeCheck(data.check || null, false);
    } catch (err) {
      showVolumeCheck((err && err.message) || "The folder cannot be used", true);
    } finally {
      admin.volumeBusy = "";
    }
  }

  async function promptVolumeRestart(message) {
    admin.volumeRestartPending = true;
    admin.volumeNotice = message;
    const confirmed = await askConfirm({
      title: "Restart arcad",
      message: message + "\n\nStop arcad and start it again (Ctrl+C in its terminal, then arcad serve; on Linux: systemctl restart arcad). The page reconnects when the new process is listening.\n\nRestart now?",
      confirmLabel: "Restart now",
      cancelLabel: "Later",
    });
    if (confirmed) {
      showToast("Restart arcad, then reload this page.", "success");
    }
    renderAdmin();
  }

  async function addVolume() {
    if (admin.volumeBusy) return;
    syncVolumeForm();
    const form = admin.volumeForm;
    const id = String(form.id || "").trim();
    const root = String(form.root || "").trim();
    if (!id) {
      volumeError("Enter a volume id.");
      return;
    }
    if (!root) {
      volumeError("Choose the volume folder.");
      return;
    }
    if (!admin.volumeData || !admin.volumeData.sha256) {
      await loadVolumeData(true, true);
    }
    if (!admin.volumeData || !admin.volumeData.sha256) {
      volumeError("Reload the volume list before adding a volume.");
      return;
    }
    admin.volumeBusy = "add";
    volumeError("");
    const button = $("#volumeSave");
    if (button) button.disabled = true;
    try {
      const data = await adminApi("/api/admin/volumes", {
        method: "POST",
        body: {
          id: id,
          root: root,
          mode: String(form.mode || "new"),
          create: !!form.create,
          read_only: !!form.read_only,
          archive_name: String(form.archive_name || "").trim(),
          base_sha256: admin.volumeData.sha256,
        },
      });
      if (data && data.saved && data.saved.sha256) admin.volumeData.sha256 = data.saved.sha256;
      closeVolumeDialog();
      admin.volumeNotice = "Volume " + id + " saved to arca.toml.";
      showToast("Volume " + id + " saved · restart required", "success");
      await loadVolumeData(true, true);
      await promptVolumeRestart("Volume " + id + " is saved. arcad must be restarted before it can use the new volume.");
    } catch (err) {
      const message = (err && err.message) || "The volume was not added";
      if (err && err.status === 409) {
        await loadVolumeData(true, true);
        volumeError("The configuration changed on disk while you were editing. The volume list was reloaded: review it and try again.");
      } else {
        volumeError(message);
      }
      showToast(message, "error");
    } finally {
      admin.volumeBusy = "";
      if (button) button.disabled = false;
      renderAdmin();
    }
  }

  async function toggleVolumeReadOnly(id, readOnly) {
    if (!id || admin.volumeBusy) return;
    const volume = ((admin.volumeData && admin.volumeData.volumes) || []).find(function (entry) {
      return entry.id === id;
    });
    if (!volume) return;
    const confirmed = await askConfirm({
      title: readOnly ? "Make this volume read-only?" : "Allow writes on this volume?",
      message: readOnly
        ? "Arca will stop accepting new downloads and imports on this volume after a restart. Existing files and the manifest stay untouched."
        : "Arca will accept downloads and imports on this volume after a restart. Make sure the disk is healthy and only Arca writes to it.",
      confirmLabel: readOnly ? "Make read-only" : "Allow writes",
    });
    if (!confirmed) return;
    if (!admin.volumeData.sha256) {
      await loadVolumeData(true, true);
      if (!admin.volumeData || !admin.volumeData.sha256) {
        showToast("Reload the volume list first", "error");
        return;
      }
    }
    admin.volumeBusy = "toggle";
    renderAdmin();
    try {
      const data = await adminApi("/api/admin/volumes/" + encodeURIComponent(id), {
        method: "PATCH",
        body: { base_sha256: admin.volumeData.sha256, read_only: !!readOnly },
      });
      if (data && data.saved && data.saved.sha256) admin.volumeData.sha256 = data.saved.sha256;
      showToast("Volume " + id + (readOnly ? " is read-only" : " accepts writes") + " after restart", "success");
      await loadVolumeData(true, true);
      await promptVolumeRestart("The access mode of " + id + " is saved. arcad must be restarted to apply it.");
    } catch (err) {
      const message = (err && err.message) || "The volume was not updated";
      if (err && err.status === 409) {
        await loadVolumeData(true, true);
        showToast("The configuration changed on disk: review the volume list and try again.", "error");
      } else {
        showToast(message, "error");
      }
    } finally {
      admin.volumeBusy = "";
      renderAdmin();
    }
  }

  function volumePanelHTML() {
    const data = admin.volumeData;
    const volumes = data && Array.isArray(data.volumes) ? data.volumes : (state.volumes || []);
    const notice = !admin.volumeRestartPending && admin.volumeError
      ? '<div class="callout admin-notice"><strong>Volumes</strong><p>' + esc(admin.volumeError) + "</p></div>"
      : !admin.volumeRestartPending && admin.volumeNotice
        ? '<div class="callout admin-notice"><strong>Volumes</strong><p>' + esc(t(admin.volumeNotice)) + "</p></div>"
        : "";
    const restart = admin.volumeRestartPending
      ? '<div class="callout admin-notice volume-restart"><strong>Restart required</strong>' +
        "<p>" + (admin.volumeNotice ? esc(t(admin.volumeNotice)) + " " : "") +
        esc(t("arcad is still using its previous configuration. Stop and start arcad, then reload this page.")) + "</p>" +
        '<button class="btn btn-ghost btn-sm" type="button" data-volume-reload>Reload page</button></div>'
      : "";
    const cards = volumes.length
      ? '<div class="volumes-grid admin-volumes-grid">' + volumes.map(volumeCardHTML).join("") + "</div>"
      : '<div class="empty-files"><strong>No volumes yet</strong><p>Add the first volume to create an archive, or adopt an existing Arca folder. Downloads need a writable volume.</p>' +
        '<button class="btn btn-primary btn-sm" type="button" data-volume-add>Add the first volume</button></div>';
    const analytics = !!(admin.volumeData && Array.isArray(admin.volumeData.volumes));
    return (volumes.length && analytics ? storageOverviewHTML(volumes) : "") +
      '<section class="panel admin-volume-list"><div class="panel-head"><h2>Capacity by volume</h2>' +
      '<div class="panel-head-actions"><span class="panel-note">' + fmtNum(volumes.length) + (volumes.length === 1 ? " volume" : " volumes") + "</span>" +
      '<button class="btn btn-primary btn-sm" type="button" data-volume-add>Add volume</button></div></div>' +
      notice + restart + cards +
      '<p class="panel-caption">A volume is an independent archive with its own manifest, locks and checksums. An item lives entirely on one volume. Adding or changing a volume edits <code>arca.toml</code> with a backup and requires an arcad restart.</p></section>';
  }

  function adminVolumesHTML() {
    return volumePanelHTML();
  }

  function currentVolume(id) {
    const volumes = (admin.volumeData && admin.volumeData.volumes) || state.volumes || [];
    return volumes.find(function (volume) { return volume.id === id; }) || null;
  }

  function openVolumeDetail(id) {
    admin.volumeDetailId = id || "";
    renderVolumeDetail();
    if (volumeDetailDialog && typeof volumeDetailDialog.showModal === "function" && !volumeDetailDialog.open) {
      volumeDetailDialog.showModal();
    }
  }

  function closeVolumeDetail() {
    admin.volumeDetailId = "";
    if (volumeDetailDialog && volumeDetailDialog.open) volumeDetailDialog.close();
  }

  function renderVolumeDetail() {
    if (!volumeDetailBody) return;
    const volume = currentVolume(admin.volumeDetailId);
    if (!volume) {
      volumeDetailBody.innerHTML = '<div class="empty-files"><strong>Volume unavailable</strong><p>Reload the volume list and try again.</p></div>';
      return;
    }
    const title = $("#volumeDetailTitle");
    if (title) title.textContent = t("Volume details") + ": " + volume.id;
    const subtitle = $("#volumeDetailSubtitle");
    if (subtitle) subtitle.textContent = volume.root;
    const capacity = volumeCapacity(volume);
    const related = (state.items || []).filter(function (item) { return item.volume === volume.id; });
    const largest = related.slice().sort(function (left, right) {
      return (Number(right.size_bytes) || 0) - (Number(left.size_bytes) || 0);
    }).slice(0, 10);
    const rows = largest.length
      ? largest.map(function (item) {
          return '<tr><td><strong>' + esc(item.id) + "</strong>" +
            (item.repo ? '<div class="admin-muted">' + esc(item.repo) + "</div>" : "") + "</td>" +
            "<td>" + esc(volumeKindLabel(item.kind)) + "</td>" +
            "<td>" + esc(fmtBytes(item.size_bytes || 0)) + "</td>" +
            '<td><span class="admin-badge ' + (item.complete ? "ok" : "warn") + '">' +
            esc(t(item.complete ? "ready" : "planned")) + "</span></td></tr>";
        }).join("")
      : '<tr><td colspan="4"><div class="empty-files"><strong>No items on this volume</strong><p>Use Add an item or Import to populate it.</p></div></td></tr>';
    const nextReadOnly = !volume.read_only;
    volumeDetailBody.innerHTML =
      '<div class="volume-detail-meta">' + volumeBadges(volume) +
      (volume.archive_name ? '<span class="admin-muted">' + esc(volume.archive_name) + "</span>" : "") +
      '<span class="admin-muted">' + esc(volume.root) + "</span></div>" +
      '<div class="admin-grid two volume-detail-grid">' +
      '<section class="volume-detail-card"><h3>' + esc(t("Capacity")) + "</h3>" +
      '<div class="volume-detail-capacity"><strong>' + esc(capacity.hasSpace ? fmtBytes(capacity.free) : t("space unavailable")) + "</strong>" +
      (capacity.hasSpace ? "<span>" + esc(t("free of")) + " " + esc(fmtBytes(capacity.total)) + "</span>" : "") + "</div>" +
      capacityBarHTML(volume) + capacityLegendHTML(volume) + "</section>" +
      '<section class="volume-detail-card"><h3>' + esc(t("Archive composition")) + "</h3>" +
      '<div class="volume-detail-composition">' + donutChartHTML(kindSegments(volume.kinds), {
        size: 118,
        label: t("Archive composition") + " " + volume.id,
        centerTop: fmtBytes(volume.archive_bytes || 0),
        centerBottom: t("archive"),
      }) + kindLegendHTML(volume.kinds || [], { showCount: true }) + "</div></section></div>" +
      '<section class="volume-detail-card"><div class="panel-head"><h3>' + esc(t("Largest items")) + "</h3>" +
      '<span class="panel-note">' + fmtNum(related.length) + " " + esc(t("items")) + "</span></div>" +
      '<div class="table-scroll"><table class="api-table admin-table"><thead><tr><th>ID</th><th>' + esc(t("Type")) +
      "</th><th>" + esc(t("Size")) + "</th><th>" + esc(t("Status")) + "</th></tr></thead><tbody>" + rows + "</tbody></table></div></section>" +
      '<div class="admin-actions volume-detail-actions">' +
      '<button class="btn btn-primary btn-sm" type="button" data-volume-catalog="' + esc(volume.id) + '">' + esc(t("Browse items")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-plan="' + esc(volume.id) + '">' + esc(t("Plan for this volume")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-admin-goto="download" data-volume-download="' +
      esc(volume.id) + '"' + (volume.read_only || volume.available === false ? " disabled" : "") + ">" + esc(t("Add an item")) + "</button>" +
      '<button class="btn btn-ghost btn-sm" type="button" data-volume-toggle="' + esc(volume.id) +
      '" data-volume-read-only="' + (nextReadOnly ? "true" : "false") + '"' + (admin.volumeBusy ? " disabled" : "") + ">" +
      esc(t(volume.read_only ? "Allow writes" : "Make read-only")) + "</button></div>";
  }

  function sourcesAndScanHTML() {
    const control = admin.control || {};
    const sources = Array.isArray(control.sources) ? control.sources : [];
    const volumeList = admin.volumeData && Array.isArray(admin.volumeData.volumes)
      ? admin.volumeData.volumes
      : (state.volumes || []);
    const volumes = volumeList;
    const sourcesHTML = sources.length
      ? sources.map(function (source, index) {
          return '<div class="admin-line"><span class="admin-badge">' + esc(source.kind || "local") + "</span><strong>" + esc(source.id) + "</strong><code>" + esc(source.path || source.url || "") + "</code>" +
            '<button class="link-btn danger" type="button" data-source-remove="' + index + '">Remove</button></div>';
        }).join("")
      : '<p class="panel-caption">No additional sources. Configured volumes remain the primary source.</p>';
    const result = admin.scanResult || {};
    const candidates = Array.isArray(result.candidates) ? result.candidates : [];
    const archiveItems = Array.isArray(result.archive_items) ? result.archive_items : [];
    const archive = result.archive || null;
    const archiveHTML = archive
      ? '<div class="admin-line"><strong>Arca archive</strong><span>' +
        (archive.valid
          ? esc(archive.name || "unnamed") + " · " + fmtNum(archive.items) + " items · " + fmtNum(archive.locks) + " locks · " + fmtBytes(archive.lock_bytes) + " already present"
          : "manifest present but invalid: " + esc((archive.errors || []).join(" · "))) +
        "</span></div>"
      : "";
    const scanHTML = result.root
      ? '<div class="panel-head"><h3>Result</h3><span class="panel-note">' + esc(result.root) + "</span></div>" +
        '<p class="panel-caption">' + fmtBytes(result.total_bytes) + " · " + fmtNum(result.total_files) + " files" + (result.truncated ? " · partial scan" : "") + (result.candidates_truncated ? " · largest 120 folders shown" : "") + " · no copy performed</p>" +
        archiveHTML +
        scanBatchHTML(result, archiveItems, candidates)
      : '<p class="panel-caption">' + (admin.scanJobId ? "Scanning… the result appears here when the job finishes." : "The scan is read-only and queues a job. The result appears here when it finishes.") + "</p>";
    return '<div class="admin-sources-head"><h2>' + esc(t("Discover local material")) + "</h2>" +
      '<p class="panel-caption">' + esc(t("Sources and scans feed Import: they read disks and propose items without copying anything.")) + "</p></div>" +
      '<div class="admin-grid two admin-sources-grid">' +
      '<section class="panel"><div class="panel-head"><h2>Sources</h2><span class="panel-note">' + fmtNum(sources.length) + "</span></div>" + sourcesHTML +
      '<form id="sourceForm" class="admin-form-grid" autocomplete="off">' +
      '<label class="field"><span>ID</span><input class="form-input" id="sourceId" placeholder="external-hdd"></label>' +
      '<label class="field"><span>Type</span><select class="form-input" id="sourceKind"><option value="local">local</option><option value="ollama">Ollama</option><option value="hf">Hugging Face</option></select></label>' +
      '<label class="field wide"><span>Path or URL</span><div class="field-with-btn">' +
      '<input class="form-input" id="sourcePath" placeholder="E:\\models or https://...">' +
      '<button class="btn btn-ghost btn-sm" type="button" data-source-browse>Browse…</button>' +
      "</div></label>" +
      '<label class="field"><span>Arca volume</span><select class="form-input" id="sourceVolume"><option value="">—</option>' + volumes.map(function (v) { return '<option value="' + esc(v.id) + '">' + esc(v.id) + "</option>"; }).join("") + "</select></label>" +
      '<button class="btn btn-ghost btn-sm" type="submit">Add source</button>' +
      "</form></section>" +
      '<section class="panel"><div class="panel-head"><h2>Local scan</h2><span class="panel-note">read-only</span></div>' +
      '<form id="scanForm" class="admin-inline" autocomplete="off"><input class="form-input" id="scanPath" placeholder="E:\\models" value="' + esc(admin.scanPath || "") + '" required>' +
      '<button class="btn btn-ghost btn-sm" type="button" data-scan-browse>Browse</button>' +
      '<label class="field inline"><span>Depth</span><input class="form-input small" type="number" min="1" max="12" id="scanDepth" value="12"></label>' +
      '<button class="btn btn-primary btn-sm" type="submit">Scan</button></form>' +
      '<div class="scan-result">' + scanHTML + "</div></section></div>";
  }

  async function addSource(event) {
    event.preventDefault();
    const id = ($("#sourceId") || {}).value ? $("#sourceId").value.trim() : "";
    const path = ($("#sourcePath") || {}).value ? $("#sourcePath").value.trim() : "";
    if (!id || !path) {
      showToast("ID and path are required");
      return;
    }
    const base = JSON.parse(JSON.stringify(admin.control || {}));
    base.sources = Array.isArray(base.sources) ? base.sources : [];
    if (base.sources.some(function (source) { return source.id === id; })) {
      showToast("Source already present");
      return;
    }
    base.sources.push({
      id: id,
      kind: ($("#sourceKind") || {}).value || "local",
      path: path,
      url: "",
      volume: ($("#sourceVolume") || {}).value || "",
      enabled: true,
    });
    try {
      const result = await adminApi("/api/admin/control", { method: "PUT", body: base });
      admin.control = result.control;
      showToast("Source added");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Source not added");
    }
  }

  async function removeSource(index) {
    const base = JSON.parse(JSON.stringify(admin.control || {}));
    if (!Array.isArray(base.sources) || !base.sources[index]) return;
    base.sources.splice(index, 1);
    try {
      const result = await adminApi("/api/admin/control", { method: "PUT", body: base });
      admin.control = result.control;
      showToast("Source removed");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Removal failed");
    }
  }

  async function scanSource(event) {
    event.preventDefault();
    const path = ($("#scanPath") || {}).value ? $("#scanPath").value.trim() : "";
    if (!path) return;
    admin.scanPath = path;
    try {
      const result = await adminApi("/api/admin/sources/scan", {
        method: "POST",
        body: { path: path, depth: Number(($("#scanDepth") || {}).value) || 4 },
      });
      admin.scanJobId = result.job && result.job.id;
      admin.scanResult = null;
      admin.scanSelected = {};
      admin.scanSelectionFor = "";
      admin.scanMode = "";
      admin.scanVolume = "";
      showToast("Scan queued");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Scan not queued");
    }
  }

  async function rebuildIndex() {
    try {
      const result = await adminApi("/api/admin/index", { method: "POST", body: {} });
      showToast("Index updated: " + fmtNum(result.complete) + " complete");
      await refreshAdminData(true);
    } catch (err) {
      showToast((err && err.message) || "Index not updated");
    }
  }

  async function saveProviderForm() {
    const control = collectControlFromForm();
    const result = await adminApi("/api/admin/control", { method: "PUT", body: control });
    admin.control = result.control;
    return result.control;
  }

  function isChatModel(model) {
    if (!model || !model.id) return false;
    const caps = Array.isArray(model.capabilities) ? model.capabilities : [];
    if (caps.some(function (cap) { return /embed/i.test(String(cap)); })) return false;
    const name = String(model.family || "") + " " + String(model.id);
    return !/embed|nomic-embed|bge|e5-/i.test(name);
  }

  function providerTestModel(provider, control) {
    const tasks = (control && control.tasks) || {};
    const names = ["docs", "tags", "curator"];
    for (const enabledOnly of [true, false]) {
      for (const name of names) {
        const task = tasks[name];
        if (!task || task.provider !== provider.id || !task.model) continue;
        if (enabledOnly && task.enabled === false) continue;
        return task.model;
      }
    }
    const catalog = Array.isArray(provider.model_catalog)
      ? provider.model_catalog.filter(function (m) { return m && m.id && isChatModel(m); })
      : [];
    const sized = catalog.filter(function (m) { return Number(m.size_bytes) > 0; });
    if (sized.length) {
      sized.sort(function (a, b) { return Number(a.size_bytes) - Number(b.size_bytes); });
      return sized[0].id;
    }
    if (catalog.length) return catalog[0].id;
    const legacy = Array.isArray(provider.models) ? provider.models : [];
    const chat = legacy.filter(function (id) { return !/embed/i.test(String(id)); });
    return chat[0] || legacy[0] || "";
  }

  function fmtTestElapsed(seconds) {
    if (seconds < 60) return seconds + "s";
    const minutes = Math.floor(seconds / 60);
    const rest = seconds % 60;
    return minutes + ":" + (rest < 10 ? "0" : "") + rest;
  }

  function startTestProgress(el, label) {
    const noop = { stop: function () {}, setModel: function () {} };
    if (!el) return noop;
    el.textContent = "";
    el.classList.remove("is-ok", "is-error");
    el.title = "";
    const box = document.createElement("div");
    box.className = "test-progress";
    const head = document.createElement("div");
    head.className = "test-progress-head";
    const dot = document.createElement("span");
    dot.className = "test-dot";
    const phase = document.createElement("span");
    phase.className = "test-phase";
    phase.textContent = label || "testing…";
    const clock = document.createElement("span");
    clock.className = "test-elapsed";
    clock.textContent = "0s";
    head.appendChild(dot);
    head.appendChild(phase);
    head.appendChild(clock);
    const bar = document.createElement("div");
    bar.className = "test-bar";
    bar.appendChild(document.createElement("span"));
    const note = document.createElement("div");
    note.className = "test-note";
    note.textContent = "The runner does not report a load percentage. A cold model can take minutes and appears in VRAM only near the end.";
    box.appendChild(head);
    box.appendChild(bar);
    box.appendChild(note);
    el.appendChild(box);
    const started = Date.now();
    const timer = setInterval(function () {
      if (!el.isConnected) {
        clearInterval(timer);
        return;
      }
      const seconds = Math.floor((Date.now() - started) / 1000);
      clock.textContent = fmtTestElapsed(seconds);
      if (seconds >= 180) {
        phase.textContent = "still waiting: the model may be large or the disk slow";
      } else if (seconds >= 20) {
        phase.textContent = "loading the model or running the completion…";
      } else if (seconds >= 5) {
        phase.textContent = "waiting for the runner…";
      }
    }, 500);
    return {
      stop: function () { clearInterval(timer); },
      setModel: function (model) {
        if (!model) return;
        note.textContent = "Model " + model + " · the runner does not report a load percentage. A cold model can take minutes and appears in VRAM only near the end.";
      },
    };
  }

  async function testProvider(button) {
    if (admin.providerBusy) {
      showToast("A provider operation is still running");
      return;
    }
    const card = button.closest("[data-provider-card]");
    if (!card) return;
    const idInput = card.querySelector('[data-provider-field="id"]');
    const result = card.querySelector("[data-provider-result]");
    const name = idInput ? idInput.value.trim() : "";
    if (!name) {
      showToast("Save a provider ID first");
      return;
    }
    const progress = startTestProgress(result, "contacting the provider…");
    button.disabled = true;
    admin.providerBusy = true;
    try {
      const savedControl = await saveProviderForm();
      const provider = (savedControl.providers || []).find(function (p) { return p.id === name; }) || {};
      const model = providerTestModel(provider, savedControl);
      progress.setModel(model);
      const data = await adminApi("/api/admin/providers/test", { method: "POST", body: { provider: name, model: model } });
      progress.stop();
      if (result) {
        const tested = data.model || model;
        result.classList.add("is-ok");
        result.textContent = "OK · " + tested + " · " + data.latency_ms + " ms" + (data.reply ? "" : " · no text reply");
        result.title = data.reply || data.note || "";
      }
      showToast("Provider reachable");
    } catch (err) {
      progress.stop();
      const details = err && err.data && Array.isArray(err.data.details) ? err.data.details : [];
      const message = details.length ? details[0] : ((err && err.message) || "Provider unreachable");
      if (result) {
        result.classList.add("is-error");
        result.textContent = "error: " + message;
      }
      showToast(message);
    } finally {
      admin.providerBusy = false;
      button.disabled = false;
    }
  }

  async function testTask(button) {
    if (admin.providerBusy) {
      showToast("A provider operation is still running");
      return;
    }
    const name = button.dataset.taskTest || "";
    if (!name) return;
    const result = document.querySelector('[data-task-result="' + name + '"]');
    const progress = startTestProgress(result, "contacting the " + name + " task…");
    button.disabled = true;
    admin.providerBusy = true;
    try {
      const savedControl = await saveProviderForm();
      const task = (savedControl.tasks || {})[name] || {};
      if (!task.provider) throw new Error("choose a provider for the " + name + " task");
      const provider = (savedControl.providers || []).find(function (p) { return p.id === task.provider; }) || {};
      const model = task.model || (provider.models && provider.models[0]) || "";
      progress.setModel(model);
      const data = await adminApi("/api/admin/tasks/test", { method: "POST", body: { task: name } });
      progress.stop();
      if (data.ok === false) {
        const message = data.error || "the reply was not valid JSON";
        if (result) {
          result.classList.add("is-error");
          result.textContent = "warning · " + (data.model || model) + " · " + message;
          result.title = data.reply || "";
        }
        showToast("Task replied, but the JSON check failed");
        return;
      }
      if (result) {
        result.classList.add("is-ok");
        result.textContent = "OK · " + (data.model || model) + " · " + data.latency_ms + " ms";
        result.title = data.reply || "";
      }
      showToast(name + " task reachable");
    } catch (err) {
      progress.stop();
      const details = err && err.data && Array.isArray(err.data.details) ? err.data.details : [];
      const message = details.length ? details[0] : ((err && err.message) || "Task test failed");
      if (result) {
        result.classList.add("is-error");
        result.textContent = "error: " + message;
      }
      showToast(message);
    } finally {
      admin.providerBusy = false;
      button.disabled = false;
    }
  }

  async function connectProvider(button) {
    if (admin.providerBusy) {
      showToast("A provider operation is still running");
      return;
    }
    const card = button.closest("[data-provider-card]");
    if (!card) return;
    const idInput = card.querySelector('[data-provider-field="id"]');
    const baseInput = card.querySelector('[data-provider-field="base_url"]');
    const result = card.querySelector("[data-provider-result]");
    const name = idInput ? idInput.value.trim() : "";
    const baseUrl = baseInput ? baseInput.value.trim() : "";
    if (!name) {
      showToast("Save a provider ID first");
      return;
    }
    if (!baseUrl) {
      showToast("Set the provider base URL first");
      return;
    }
    button.disabled = true;
    button.textContent = "Connecting…";
    if (result) result.textContent = "connecting…";
    admin.providerBusy = true;
    let savedControl = null;
    try {
      savedControl = await saveProviderForm();
      const provider = (savedControl.providers || []).find(function (p) { return p.id === name; });
      if (!provider) throw new Error("provider was not saved");
      const data = await adminApi("/api/admin/providers/models", { method: "POST", body: { provider: name } });
      admin.control = data.control || admin.control;
      renderAdmin();
      const warnings = Array.isArray(data.warnings) ? data.warnings : [];
      showToast(fmtNum(data.count) + " models from " + (data.source || "provider") + (warnings.length ? " · " + warnings[0] : ""));
    } catch (err) {
      const details = err && err.data && Array.isArray(err.data.details) ? err.data.details : [];
      const message = details.length ? details[0] : ((err && err.message) || "Model list failed");
      if (savedControl) {
        renderAdmin();
        showToast(message);
        return;
      }
      if (result) result.textContent = "error";
      showToast(message);
      button.disabled = false;
      button.textContent = "Connect";
    } finally {
      admin.providerBusy = false;
    }
  }

  function addProviderCard() {
    const list = $("#providerList");
    if (!list) return;
    const wrapper = document.createElement("div");
    wrapper.innerHTML = providerCardHTML({ enabled: true, allow_private: true, models: [] });
    list.appendChild(wrapper.firstChild);
    const cards = $$("#providerList .provider-card");
    const last = cards[cards.length - 1];
    const input = last ? last.querySelector('[data-provider-field="id"]') : null;
    if (input) input.focus();
  }

  function removeProviderCard(button) {
    const card = button.closest("[data-provider-card]");
    if (card) card.remove();
  }

  async function copyText(text) {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
        return true;
      }
    } catch (err) {
      /* fallback below */
    }
    try {
      const area = document.createElement("textarea");
      area.value = text;
      area.setAttribute("readonly", "");
      area.style.position = "fixed";
      area.style.top = "-1000px";
      area.style.opacity = "0";
      document.body.appendChild(area);
      area.select();
      const ok = document.execCommand("copy");
      document.body.removeChild(area);
      return ok;
    } catch (err) {
      return false;
    }
  }

  function showToast(message, tone) {
    const toast = $("#toast");
    if (!toast) return;
    toast.classList.remove("is-error", "is-success");
    if (tone) toast.classList.add(tone === "error" ? "is-error" : "is-success");
    toast.textContent = translateText(String(message == null ? "" : message), true);
    toast.classList.add("show");
    if (toastTimer) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(function () {
      toast.classList.remove("show");
    }, tone === "error" ? 4200 : 2400);
  }

  /**
   * Styled yes/no dialog. Native confirm blocks the whole page and cannot be
   * translated consistently across browsers, so every destructive action goes
   * through this single promise-based dialog.
   */
  function askConfirm(options) {
    const opts = options || {};
    if (!confirmDialog || typeof confirmDialog.showModal !== "function") {
      return Promise.resolve(window.confirm(t(String(opts.message || ""))));
    }
    if (confirmDialog.open) confirmDialog.close("cancel");
    $("#confirmTitle").textContent = t(String(opts.title || "Confirm"));
    const message = $("#confirmMessage");
    message.textContent = t(String(opts.message || ""));
    $("#confirmOk").textContent = t(String(opts.confirmLabel || "Continue"));
    $("#confirmCancel").textContent = t(String(opts.cancelLabel || "Cancel"));
    confirmDialog.classList.toggle("danger", !!opts.danger);
    confirmDialog.returnValue = "";
    confirmDialog.showModal();
    return new Promise(function (resolve) {
      const onClose = function () {
        confirmDialog.removeEventListener("close", onClose);
        resolve(confirmDialog.returnValue === "ok");
      };
      confirmDialog.addEventListener("close", onClose);
    });
  }

  /* ------------------------------------------------------------------------
     Interface language
     ------------------------------------------------------------------------ */

  function readLang() {
    try {
      return localStorage.getItem(LANG_KEY) === "it" ? "it" : "en";
    } catch (err) {
      return "en";
    }
  }

  function i18nDict() {
    const bundle = window.ARCA_I18N;
    if (!bundle || !bundle[lang]) return null;
    return bundle[lang];
  }

  function escapeRegExp(value) {
    return String(value).replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  }

  function buildPhraseCache() {
    const dict = i18nDict();
    phraseCache = null;
    if (!dict) return;
    const keys = Object.keys(dict)
      .filter(function (key) {
        return key.length >= 4 && /[A-Za-z]/.test(key) && key.indexOf("{{") === -1;
      })
      .sort(function (a, b) { return b.length - a.length; });
    if (!keys.length) return;
    const pattern = keys
      .map(function (key) {
        let part = escapeRegExp(key);
        if (/^[A-Za-z0-9]/.test(key)) part = "\\b" + part;
        if (/[A-Za-z0-9]$/.test(key)) part += "\\b";
        return part;
      })
      .join("|");
    phraseCache = { regex: new RegExp(pattern, "g"), dict: dict };
  }

  function itPattern(text, dict) {
    const items = function (n, singular, plural) {
      return n === "1" ? singular : plural;
    };
    const rules = [
      [/^(.+) \((\d+)\)$/, function (m) {
        return (dict[m[1]] || m[1]) + " (" + m[2] + ")";
      }],
      [/^Arca (.+) · index (.+) · ([\d.,]+) items · ([\d.,]+) volumes$/, function (m) {
        return "Arca " + m[1] + " · indice " + m[2] + " · " + m[3] + " " + items(m[3], "elemento", "elementi") +
          " · " + m[4] + " " + items(m[4], "volume", "volumi");
      }],
      [/^ready out of ([\d.,]+)$/, function (m) { return "pronti su " + m[1]; }],
      [/^([\d.,]+) \/ ([\d.,]+) ready(?: · (.+))?$/, function (m) {
        return m[1] + " / " + m[2] + " " + items(m[2], "pronto", "pronti") + (m[3] ? " · " + m[3] : "");
      }],
      [/^([\d.,]+) ready · ([\d.,]+) planned$/, function (m) {
        return m[1] + " " + items(m[1], "pronto", "pronti") + " · " + m[2] + " " + items(m[2], "pianificato", "pianificati");
      }],
      [/^of ([\d.,]+) (items?)(?: · (\d+) active filters?)?$/, function (m) {
        return "di " + m[1] + " " + items(m[1], "elemento", "elementi") +
          (m[3] ? " · " + m[3] + (m[3] === "1" ? " filtro attivo" : " filtri attivi") : "");
      }],
      [/^([\d.,]+) of ([\d.,]+) (items?)$/, function (m) {
        return m[1] + " di " + m[2] + " " + items(m[2], "elemento", "elementi");
      }],
      [/^([\d.,]+) items?$/, function (m) { return m[1] + " " + items(m[1], "elemento", "elementi"); }],
      [/^([\d.,]+) files?$/, function (m) { return m[1] + " file"; }],
      [/^([\d.,]+) volumes?$/, function (m) { return m[1] + " " + items(m[1], "volume", "volumi"); }],
      [/^([\d.,]+) complete$/, function (m) { return m[1] + " " + items(m[1], "completo", "completi"); }],
      [/^([\d.,]+) served$/, function (m) { return m[1] + " serviti"; }],
      [/^([\d.,]+) planned$/, function (m) { return m[1] + " " + items(m[1], "pianificato", "pianificati"); }],
      [/^([\d.,]+) ready$/, function (m) { return m[1] + " " + items(m[1], "pronto", "pronti"); }],
      [/^([\d.,]+) selected(?: · (.+))?$/, function (m) {
        return m[1] + " selezionati" + (m[2] ? " · " + m[2] : "");
      }],
      [/^([\d.,]+) jobs?$/, function (m) { return m[1] + " job"; }],
      [/^([\d.,]+) of ([\d.,]+) jobs?$/, function (m) { return m[1] + " di " + m[2] + " job"; }],
      [/^([\d.,]+) pieces?$/, function (m) { return m[1] + " " + items(m[1], "pezzo", "pezzi"); }],
      [/^([\d.,]+) live$/, function (m) { return m[1] + " attive"; }],
      [/^([\d.,]+) in parallel$/, function (m) { return m[1] + " in parallelo"; }],
      [/^([\d.,]+) parallel$/, function (m) { return m[1] + " in parallelo"; }],
      [/^([\d.,]+) total$/, function (m) { return m[1] + " totale"; }],
      [/^([\d.,]+) queued$/, function (m) { return m[1] + " in coda"; }],
      [/^([\d.,]+) running · ([\d.,]+) queued$/, function (m) {
        return m[1] + " in esecuzione · " + m[2] + " in coda";
      }],
      [/^([\d.,]+) pending$/, function (m) { return m[1] + " " + items(m[1], "in attesa", "in attesa"); }],
      [/^([\d.,]+) started$/, function (m) { return m[1] + " avviate"; }],
      [/^([\d.,]+) ok · ([\d.,]+) failed$/, function (m) {
        return m[1] + " ok · " + m[2] + " falliti";
      }],
      [/^([\d.,]+) parsed · ([\d.,]+) rejected$/, function (m) {
        return m[1] + " analizzati · " + m[2] + " rifiutati";
      }],
      [/^([\d.,]+) tried · ([\d.,]+) ok · ([\d.,]+) failed$/, function (m) {
        return m[1] + " tentati · " + m[2] + " ok · " + m[3] + " falliti";
      }],
      [/^([\d.,]+) added · ([\d.,]+) renewed · ([\d.,]+) removed$/, function (m) {
        return m[1] + " aggiunti · " + m[2] + " rinnovati · " + m[3] + " rimossi";
      }],
      [/^([\d.,]+) · ([\d.,]+) mapped · ([\d.,]+) direct$/, function (m) {
        return m[1] + " · " + m[2] + " mappati · " + m[3] + " dirette";
      }],
      [/^([\d.,]+) unreachable · ([\d.,]+) gateway missing$/, function (m) {
        return m[1] + " irraggiungibili · " + m[2] + " gateway assente";
      }],
      [/^([\d.,]+) items? · ([\d.,]+) complete$/, function (m) {
        return m[1] + " " + items(m[1], "elemento", "elementi") + " · " + m[2] + " " + items(m[2], "completo", "completi");
      }],
      [/^(.+) served$/, function (m) { return m[1] + " serviti"; }],
      [/^· Pending proposals: ([\d.,]+) · Documents: ([\d.,]+)$/, function (m) {
        return "· Proposte in attesa: " + m[1] + " · Documenti: " + m[2];
      }],
      [/^Budget (core|extended|optional)$/, function (m) {
        return "Budget " + { core: "base", extended: "esteso", optional: "opzionale" }[m[1]];
      }],
      [/^(model|dataset|software|manual) · (core|extended|optional)$/, function (m) {
        const kind = { model: "modello", dataset: "dataset", software: "software", manual: "manuale" }[m[1]];
        const tier = { core: "base", extended: "esteso", optional: "opzionale" }[m[2]];
        return kind + " · " + tier;
      }],
      [/^(model|dataset|software|manual) \/ (core|extended|optional)$/, function (m) {
        const kind = { model: "modello", dataset: "dataset", software: "software", manual: "manuale" }[m[1]];
        const tier = { core: "base", extended: "esteso", optional: "opzionale" }[m[2]];
        return kind + " / " + tier;
      }],
      [/^(.+) · ([^·]+) · (core|extended|optional)$/, function (m) {
        return m[1] + " · " + m[2] + " · " + { core: "base", extended: "esteso", optional: "opzionale" }[m[3]];
      }],
      [/^([\d.,]+) started · ([\d.,]+) stopped$/, function (m) {
        return m[1] + " avviate · " + m[2] + " ferme";
      }],
      [/^([\d.,]+) connected · ([\d.,]+) left$/, function (m) {
        return m[1] + " connessi · " + m[2] + " rimasti";
      }],
      [/^([\d.,]+) verified · ([\d.,]+) failed$/, function (m) {
        return m[1] + " verificati · " + m[2] + " falliti";
      }],
      [/^([\d.,]+) receive · ([\d.,]+) malformed · ([\d.,]+) disk$/, function (m) {
        return m[1] + " ricevuti · " + m[2] + " malformati · " + m[3] + " disco";
      }],
      [/^(.+) down · (.+) up$/, function (m) { return m[1] + " giù · " + m[2] + " su"; }],
      [/^([\d.,]+) \/ ([\d.,]+) published$/, function (m) {
        return m[1] + " / " + m[2] + " " + items(m[2], "pubblicato", "pubblicati");
      }],
      [/^([\d.,]+) \/ ([\d.,]+) variants$/, function (m) {
        return m[1] + " / " + m[2] + " varianti";
      }],
      [/^(docs|download|verify|import|scan) · ([\s\S]+)$/, function (m) {
        const kind = { docs: "documentazione", download: "download", verify: "verifica", import: "import", scan: "scansione" }[m[1]];
        return kind + " · " + m[2];
      }],
      [/^(done|failed|cancelled|queued|running|paused|stale) · ([\d.,]+) \/ ([\d.,]+) (items?)$/, function (m) {
        const status = { done: "completato", failed: "non riuscito", cancelled: "annullato", queued: "in coda", running: "in esecuzione", paused: "in pausa", stale: "obsoleto" }[m[1]];
        return status + " · " + m[2] + " / " + m[3] + " " + items(m[3], "elemento", "elementi");
      }],
      [/^(done|failed|cancelled|queued|running|paused|stale) · ([\s\S]+)$/, function (m) {
        const status = { done: "completato", failed: "non riuscito", cancelled: "annullato", queued: "in coda", running: "in esecuzione", paused: "in pausa", stale: "obsoleto" }[m[1]];
        return status + " · " + m[2];
      }],
      [/^([\d.,]+) active filters?$/, function (m) { return m[1] + (m[1] === "1" ? " filtro attivo" : " filtri attivi"); }],
      [/^([\d.,]+)% complete$/, function (m) { return m[1] + "% completato"; }],
      [/^([\d.,]+) of ([\d.,]+) complete$/, function (m) {
        return m[1] + " di " + m[2] + " completati";
      }],
      [/^updated ([\s\S]+)$/, function (m) { return "aggiornato " + m[1]; }],
      [/^Open (.+)$/, function (m) { return "Apri " + m[1]; }],
      [/^Download (.+)$/, function (m) { return "Scarica " + m[1]; }],
      [/^Volume completion (.+)$/, function (m) { return "Completamento del volume " + m[1]; }],
      [/^Sharing ([^·]+) · session active$/, function (m) { return "Condivisione " + m[1] + " · sessione attiva"; }],
      [/^Sharing ([^·]+) · opted in$/, function (m) { return "Condivisione " + m[1] + " · adesione attiva"; }],
      [/^([\s\S]+) · (core|extended|optional)$/, function (m) {
        const tier = { core: "base", extended: "esteso", optional: "opzionale" }[m[2]];
        return m[1] + " · " + tier;
      }],
      [/^Planned items: ([\d.,]+)\. Use Manifest to edit or remove existing entries\.$/, function (m) {
        return "Elementi pianificati: " + m[1] + ". Usa Manifest per modificare o rimuovere le voci esistenti.";
      }],
      [/^Added (.+) to the manifest on volume (.+)\.$/, function (m) {
        return "Aggiunto " + m[1] + " al manifest sul volume " + m[2] + ".";
      }],
      [/^Added (.+) to the manifest and queued download job (.+)\.$/, function (m) {
        return "Aggiunto " + m[1] + " al manifest e accodato il job di download " + m[2] + ".";
      }],
      [/^Added (.+) to the manifest, but the download could not be queued: ([\s\S]+)$/, function (m) {
        return "Aggiunto " + m[1] + " al manifest, ma non è stato possibile accodare il download: " + m[2];
      }],
      [/^Source inspected at commit (.+)\.$/, function (m) {
        return "Sorgente ispezionata al commit " + m[1] + ".";
      }],
      [/^([\d.,]+) rows$/, function (m) { return m[1] + " " + items(m[1], "riga", "righe"); }],

      [/^Volume (.+) is read-only: choose a writable volume\.$/, function (m) {
        return "Il volume " + m[1] + " è in sola lettura: scegli un volume scrivibile.";
      }],
      [/^Volume (.+) is saved\. arcad must be restarted before it can use the new volume\.$/, function (m) {
        return "Il volume " + m[1] + " è stato salvato. arcad deve essere riavviato prima di poter usare il nuovo volume.";
      }],
      [/^The access mode of (.+) is saved\. arcad must be restarted to apply it\.$/, function (m) {
        return "La modalità di accesso di " + m[1] + " è stata salvata. arcad deve essere riavviato per applicarla.";
      }],
      [/^Volume (.+) saved · restart required$/, function (m) {
        return "Volume " + m[1] + " salvato · riavvio necessario";
      }],
      [/^(.+) free of (.+)$/, function (m) {
        return m[1] + " liberi su " + m[2];
      }],
      [/^Volume (.+) is read-only\.$/, function (m) {
        return "Il volume " + m[1] + " è in sola lettura.";
      }],
      [/^Repository normalised to (.+)$/, function (m) {
        return "Repository normalizzato in " + m[1];
      }],
      [/^Download started for (.+) → (.+) on volume (.+): (.+) metadata bytes, (.+) pieces, (.+) endpoint\(s\)\.$/, function (m) {
        return "Download avviato per " + m[1] + " → " + m[2] + " sul volume " + m[3] + ": " + m[4] +
          " byte di metadati, " + m[5] + " pezzi, " + m[6] + " endpoint.";
      }],
      [/^Sharing download started: (.+)$/, function (m) { return "Download di condivisione avviato: " + m[1]; }],
      [/^Base: (.+) · nothing has been saved yet$/, function (m) {
        return "Base: " + m[1] + " · non è ancora stato salvato nulla";
      }],
      [/^([\d.,]+) peer detail · ([\d.,]+) endpoint detail$/, function (m) {
        return m[1] + " dettagli peer · " + m[2] + " dettagli endpoint";
      }],
      [/^(.+) · ([\d.,]+) blocks · quality (-?[\d.,]+)( · choking us)?$/, function (m) {
        return m[1] + " · " + m[2] + " blocchi · qualità " + m[3] + (m[4] ? " · ci sta limitando" : "");
      }],
      [/^([\d.,]+) connected · ([\d.,]+) connecting$/, function (m) {
        return m[1] + " connessi · " + m[2] + " in connessione";
      }],
      [/^Review (.+)$/, function (m) { return "Rivedi " + m[1]; }],
      [/^Documentation finished with ([\d.,]+) errors?$/, function (m) {
        return "Documentazione completata con " + m[1] + (m[1] === "1" ? " errore" : " errori");
      }],
      [/^Documentation failed: ([\s\S]+)$/, function (m) {
        return "Documentazione non riuscita: " + m[1];
      }],
      [/^generated ([\d.,]+) proposals, ([\d.,]+) errors$/, function (m) {
        return "generate " + m[1] + " proposte, " + m[2] + " errori";
      }],
      [/^Arca ([\w.+-]+) is available\. This instance runs ([\w.+-]+)\.$/, function (m) {
        return "Arca " + m[1] + " è disponibile. Questa istanza esegue " + m[2] + ".";
      }],
      [/^The latest published release is ([\w.+-]+)\.$/, function (m) {
        return "L'ultima release pubblicata è " + m[1] + ".";
      }],
      [/^Download for (.+)$/, function (m) {
        return "Scarica per " + m[1];
      }],
    ];
    for (let i = 0; i < rules.length; i++) {
      const match = rules[i][0].exec(text);
      if (match) return rules[i][1](match);
    }
    return null;
  }

  function translateText(value, usePhrases) {
    const raw = String(value == null ? "" : value);
    if (lang !== "it" || !raw) return raw;
    const parts = /^(\s*)([\s\S]*?)(\s*)$/.exec(raw);
    const body = parts ? parts[2] : raw;
    if (!body) return raw;
    const dict = i18nDict();
    if (!dict) return raw;
    const normalized = body.replace(/\s+/g, " ").trim();
    let translated = dict[normalized];
    if (translated == null) translated = itPattern(normalized, dict);
    if (translated == null && usePhrases && phraseCache) {
      translated = normalized.replace(phraseCache.regex, function (match) {
        return phraseCache.dict[match] || match;
      });
    }
    if (translated == null || translated === body || translated === normalized) return raw;
    return (parts ? parts[1] : "") + translated + (parts ? parts[3] : "");
  }

  function translatableParent(node) {
    const parent = node && node.parentElement;
    if (!parent) return null;
    if (parent.closest("script, style, pre, code, textarea, .tag:not(.cat), .repo, .vol, [data-no-i18n]")) return null;
    return parent;
  }

  function localizeTextNode(node) {
    if (!node || node.nodeType !== 3) return;
    if (!translatableParent(node)) return;
    const current = node.nodeValue;
    if (lang !== "it") {
      if (textLast.has(node) && textLast.get(node) === current) {
        const source = textSource.get(node);
        textSource.delete(node);
        textLast.delete(node);
        if (source != null) node.nodeValue = source;
      }
      return;
    }
    if (textLast.has(node) && textLast.get(node) === current) return;
    textSource.set(node, current);
    const translated = translateText(current);
    if (translated !== current) {
      textLast.set(node, translated);
      node.nodeValue = translated;
    } else {
      textLast.delete(node);
    }
  }

  function localizeAttr(el, name) {
    if (!el || el.nodeType !== 1 || I18N_ATTRS.indexOf(name) === -1) return;
    if (el.closest("script, style, pre, code, .tag, .repo, .vol, [data-no-i18n]")) return;
    const current = el.getAttribute(name);
    if (current == null) return;
    let last = attrLast.get(el);
    if (lang !== "it") {
      if (last && last[name] === current) {
        const source = attrSource.get(el);
        if (source && source[name] != null) el.setAttribute(name, source[name]);
        if (last) delete last[name];
        if (last && !Object.keys(last).length) attrLast.delete(el);
        if (source && !Object.keys(source).length) attrSource.delete(el);
      }
      return;
    }
    if (last && last[name] === current) return;
    const source = attrSource.get(el) || {};
    source[name] = current;
    attrSource.set(el, source);
    const translated = translateText(current);
    last = last || {};
    if (translated !== current) {
      last[name] = translated;
      attrLast.set(el, last);
      el.setAttribute(name, translated);
    } else if (last) {
      delete last[name];
      if (!Object.keys(last).length) attrLast.delete(el);
    }
  }

  function localizeNode(root) {
    if (!root) return;
    if (root.nodeType === 3) {
      localizeTextNode(root);
      return;
    }
    if (root.nodeType !== 1) return;
    if (lang === "it") {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, null);
      let node = walker.nextNode();
      while (node) {
        localizeTextNode(node);
        node = walker.nextNode();
      }
    } else {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, null);
      let node = walker.nextNode();
      while (node) {
        localizeTextNode(node);
        node = walker.nextNode();
      }
    }
    if (root.nodeType === 1) {
      I18N_ATTRS.forEach(function (name) { localizeAttr(root, name); });
      const nodes = root.querySelectorAll("*");
      for (let i = 0; i < nodes.length; i++) {
        I18N_ATTRS.forEach(function (name) { localizeAttr(nodes[i], name); });
      }
    }
  }

  function installI18nObserver() {
    if (typeof MutationObserver !== "function" || i18nObserver) return;
    i18nObserver = new MutationObserver(function (mutations) {
      if (lang !== "it") return;
      mutations.forEach(function (mutation) {
        if (mutation.type === "characterData") {
          localizeTextNode(mutation.target);
        } else if (mutation.type === "attributes") {
          localizeAttr(mutation.target, mutation.attributeName);
        } else {
          for (let i = 0; i < mutation.addedNodes.length; i++) {
            localizeNode(mutation.addedNodes[i]);
          }
        }
      });
    });
    i18nObserver.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
      attributes: true,
      attributeFilter: I18N_ATTRS,
    });
  }

  function paintLangSwitch() {
    $$("#langSwitch [data-lang]").forEach(function (button) {
      const active = button.dataset.lang === lang;
      button.setAttribute("aria-pressed", active ? "true" : "false");
      button.classList.toggle("is-active", active);
    });
    const group = $("#langSwitch");
    if (group) group.setAttribute("aria-label", lang === "it" ? "Lingua" : "Language");
  }

  function applyLanguage(next) {
    lang = next === "it" ? "it" : "en";
    try {
      localStorage.setItem(LANG_KEY, lang);
    } catch (err) {
      /* storage may be disabled */
    }
    phraseCache = null;
    document.documentElement.lang = lang;
    document.title = lang === "it"
      ? "Arca — l'arca offline per i modelli AI"
      : "Arca — the offline ark for AI models";
    const description = document.querySelector('meta[name="description"]');
    if (description) {
      description.setAttribute("content", lang === "it"
        ? "Arca: un archivio locale in sola lettura per modelli AI, dataset e software. L'arca offline per i modelli AI."
        : "Arca: a local read-only store for AI models, datasets and software. The offline ark for AI models.");
    }
    buildPhraseCache();
    paintLangSwitch();
    localizeNode(document.body);
    if (catalogLoaded) {
      updateMeta();
      paintHealth();
      renderCatalog();
      renderVolumes();
      renderCockpit();
      // Documentation summaries depend on the reader language, so refresh the
      // catalog data instead of only retranslating the existing DOM.
      loadCatalog().catch(function () {
        /* keep the current catalog when the refresh fails */
      });
    }
    if (currentDetailId && dialog.open) loadDetailDoc(currentDetailId);
    if (admin.ready) renderAdmin();
  }

  function initI18n() {
    installI18nObserver();
    document.addEventListener("click", function (event) {
      const button = event.target.closest ? event.target.closest("[data-lang]") : null;
      if (!button) return;
      event.preventDefault();
      if (button.dataset.lang !== lang) applyLanguage(button.dataset.lang);
    });
    applyLanguage(lang);
  }

  function t(value) {
    return translateText(value, true);
  }

  /* ------------------------------------------------------------------------
     Formatting
     ------------------------------------------------------------------------ */

  function applyProgressWidths(root) {
    const scope = root && root.querySelectorAll ? root : document;
    const targets = [];
    if (root && root.nodeType === 1 && root.matches("[data-progress]")) targets.push(root);
    const found = scope.querySelectorAll("[data-progress]");
    for (let i = 0; i < found.length; i++) targets.push(found[i]);
    targets.forEach(function (el) {
      const pct = Math.max(0, Math.min(100, Number(el.getAttribute("data-progress")) || 0));
      el.style.width = pct + "%";
      el.removeAttribute("data-progress");
    });
    const donuts = [];
    if (root && root.nodeType === 1 && root.matches("[data-donut-size]")) donuts.push(root);
    const foundDonuts = scope.querySelectorAll("[data-donut-size]");
    for (let i = 0; i < foundDonuts.length; i++) donuts.push(foundDonuts[i]);
    donuts.forEach(function (el) {
      const size = Math.max(0, Number(el.getAttribute("data-donut-size")) || 0);
      if (!size) return;
      el.style.width = size + "px";
      el.style.height = size + "px";
      el.removeAttribute("data-donut-size");
    });
  }

  function installProgressWidths() {
    if (typeof MutationObserver !== "function") return;
    const observer = new MutationObserver(function (mutations) {
      mutations.forEach(function (mutation) {
        for (let i = 0; i < mutation.addedNodes.length; i++) {
          const node = mutation.addedNodes[i];
          if (node.nodeType === 1) applyProgressWidths(node);
        }
      });
    });
    observer.observe(document.body, { childList: true, subtree: true });
    applyProgressWidths(document);
  }

  function esc(value) {
    return String(value == null ? "" : value).replace(/[&<>"']/g, function (ch) {
      return { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[ch];
    });
  }

  function uiLocale() {
    return lang === "it" ? "it-IT" : "en-US";
  }

  function fmtNum(value) {
    const n = Number(value) || 0;
    return n.toLocaleString(uiLocale());
  }

  function fmtBytes(value) {
    const n = Number(value) || 0;
    if (n >= 1e12) {
      return (n / 1e12).toLocaleString(uiLocale(), { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + " TB";
    }
    if (n >= 1e9) {
      return (n / 1e9).toLocaleString(uiLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }) + " GB";
    }
    if (n >= 1e6) {
      return (n / 1e6).toLocaleString(uiLocale(), { minimumFractionDigits: 1, maximumFractionDigits: 1 }) + " MB";
    }
    if (n >= 1e3) {
      return (n / 1e3).toLocaleString(uiLocale(), { maximumFractionDigits: 0 }) + " KB";
    }
    return n.toLocaleString(uiLocale()) + " B";
  }

  function fmtDate(value) {
    if (!value) return "—";
    const date = new Date(value);
    if (isNaN(date.getTime())) return String(value);
    try {
      return new Intl.DateTimeFormat(uiLocale(), { dateStyle: "medium", timeStyle: "short" }).format(date);
    } catch (err) {
      return String(value);
    }
  }

  function categoryLabel(code) {
    if (!code) return "Uncategorized";
    if (CATEGORY_LABEL[code]) return CATEGORY_LABEL[code];
    const clean = String(code).replace(/^\d+_/, "").replace(/_/g, " ");
    return clean.charAt(0).toUpperCase() + clean.slice(1);
  }
})();
