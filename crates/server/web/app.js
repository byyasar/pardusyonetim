(() => {
  "use strict";

  const MAX_ANNOUNCEMENT_CHARS = 1000;
  const MAX_QUICK_REPLIES = 6;
  const MAX_QUICK_REPLY_CHARS = 40;

  const STATUS_LABELS = {
    Pending: "Bekleniyor",
    Unreachable: "Ulaşılamadı",
    NoActiveSession: "Oturum Yok",
    ScreenLocked: "Ekran Kilitli",
    Read: "Okundu",
    Replied: "Cevaplandı",
    Dismissed: "Kapatıldı",
    TimedOut: "Süre Doldu",
  };

  const REPLY_TYPE_LABELS = {
    AckOnly: "Cevapsız",
    FreeText: "Cevap yazılsın",
    YesNo: "Evet / Hayır",
  };

  const state = {
    user: null,
    boards: [],
    selectedBoardIds: new Set(),
    announcements: [],
    selectedAnnouncementId: null,
    selectedAnnouncement: null,
    deliveries: [],
    recentMessages: [],
    quickReplies: [],
    disabledQuickReplies: new Set(),
    ws: null,
    wsReconnectTimer: null,
    wsBackoffMs: 1000,
    wsShouldReconnect: false,
    voiceServerState: {
      active: false,
      session_id: null,
      started_by: null,
      board_ids: [],
      started_at: null,
    },
    voiceLocalActive: false,
    voiceWs: null,
    voiceStream: null,
    voiceAudioCtx: null,
    voiceProcessor: null,
    voiceSource: null,
    voiceStartedAtMs: null,
    voiceTimerInterval: null,
  };

  const dom = {
    loginView: document.getElementById("login-view"),
    appView: document.getElementById("app-view"),
    loginForm: document.getElementById("login-form"),
    loginUsername: document.getElementById("login-username"),
    loginPassword: document.getElementById("login-password"),
    loginError: document.getElementById("login-error"),
    loginSubmit: document.getElementById("login-submit"),

    wsStatus: document.getElementById("ws-status"),
    wsStatusText: document.getElementById("ws-status-text"),
    voiceLiveBanner: document.getElementById("voice-live-banner"),
    voiceLiveBannerText: document.getElementById("voice-live-banner-text"),
    topbarVoiceStopBtn: document.getElementById("topbar-voice-stop-btn"),
    currentUser: document.getElementById("current-user"),
    logoutBtn: document.getElementById("logout-btn"),

    tabBtnText: document.getElementById("tab-btn-text"),
    tabBtnVoice: document.getElementById("tab-btn-voice"),
    textComposePane: document.getElementById("text-compose-pane"),
    voiceComposePane: document.getElementById("voice-compose-pane"),
    voiceStatusPill: document.getElementById("voice-status-pill"),
    voiceStatusLabel: document.getElementById("voice-status-label"),
    voiceTimer: document.getElementById("voice-timer"),
    voiceMicSelect: document.getElementById("voice-mic-select"),
    voiceRefreshMicsBtn: document.getElementById("voice-refresh-mics-btn"),
    voiceChimeCheckbox: document.getElementById("voice-chime-checkbox"),
    voiceLevelPct: document.getElementById("voice-level-pct"),
    voiceVuBar: document.getElementById("voice-vu-bar"),
    voiceAlert: document.getElementById("voice-alert"),
    voiceHint: document.getElementById("voice-hint"),
    voiceStartBtn: document.getElementById("voice-start-btn"),
    voiceStopBtn: document.getElementById("voice-stop-btn"),

    boardsSummary: document.getElementById("boards-summary"),
    selectedCountBadge: document.getElementById("selected-count-badge"),
    selectAllBtn: document.getElementById("select-all-btn"),
    selectOnlineBtn: document.getElementById("select-online-btn"),
    selectClearBtn: document.getElementById("select-clear-btn"),
    boardsList: document.getElementById("boards-list"),

    recentMessagesSelect: document.getElementById("recent-messages-select"),
    announcementForm: document.getElementById("announcement-form"),
    announcementBody: document.getElementById("announcement-body"),
    charCounter: document.getElementById("char-counter"),
    announcementImportant: document.getElementById("announcement-important"),
    announcementTimeoutSecs: document.getElementById("announcement-timeout-secs"),
    timeoutSecsWrap: document.getElementById("timeout-secs-wrap"),
    editQuickRepliesBtn: document.getElementById("edit-quick-replies-btn"),
    quickRepliesPreview: document.getElementById("quick-replies-preview"),
    quickRepliesChips: document.getElementById("quick-replies-chips"),
    composeHint: document.getElementById("compose-hint"),
    sendAnnouncementBtn: document.getElementById("send-announcement-btn"),

    retryBtn: document.getElementById("retry-btn"),
    exportCsvBtn: document.getElementById("export-csv-btn"),
    announcementsList: document.getElementById("announcements-list"),
    noAnnouncementSelected: document.getElementById("no-announcement-selected"),
    announcementDetailContent: document.getElementById("announcement-detail-content"),
    detailImportantBadge: document.getElementById("detail-important-badge"),
    detailReplyType: document.getElementById("detail-reply-type"),
    detailMetaInfo: document.getElementById("detail-meta-info"),
    detailBody: document.getElementById("detail-body"),
    countRead: document.getElementById("count-read"),
    countReplied: document.getElementById("count-replied"),
    countYes: document.getElementById("count-yes"),
    countNo: document.getElementById("count-no"),
    countPending: document.getElementById("count-pending"),
    countUnreachable: document.getElementById("count-unreachable"),
    deliveriesTbody: document.getElementById("deliveries-tbody"),

    renameModal: document.getElementById("rename-modal"),
    renameForm: document.getElementById("rename-form"),
    renameBoardId: document.getElementById("rename-board-id"),
    renameBoardInput: document.getElementById("rename-board-input"),
    renameError: document.getElementById("rename-error"),

    deleteModal: document.getElementById("delete-modal"),
    deleteBoardId: document.getElementById("delete-board-id"),
    deleteModalMessage: document.getElementById("delete-modal-message"),
    confirmDeleteBtn: document.getElementById("confirm-delete-btn"),

    quickRepliesModal: document.getElementById("quick-replies-modal"),
    quickRepliesForm: document.getElementById("quick-replies-form"),
    qrInputsContainer: document.getElementById("qr-inputs-container"),
    qrAddBtn: document.getElementById("qr-add-btn"),
    qrCountInfo: document.getElementById("qr-count-info"),
    qrError: document.getElementById("qr-error"),

    toastContainer: document.getElementById("toast-container"),
  };

  function unicodeLen(str) {
    return [...(str || "")].length;
  }

  function formatDateTime(isoString) {
    if (!isoString) return "—";
    const date = new Date(isoString);
    if (Number.isNaN(date.getTime())) return isoString;
    return date.toLocaleString("tr-TR", {
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  }

  function formatTimeShort(isoString) {
    if (!isoString) return "—";
    const date = new Date(isoString);
    if (Number.isNaN(date.getTime())) return isoString;
    return date.toLocaleTimeString("tr-TR", {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
    });
  }

  function showToast(message, type = "info") {
    const toast = document.createElement("div");
    toast.className = `toast toast-${type}`;
    toast.textContent = message;
    dom.toastContainer.appendChild(toast);
    window.setTimeout(() => {
      toast.remove();
    }, 3500);
  }

  function showAlert(el, message) {
    el.textContent = message;
    el.classList.remove("hidden");
  }

  function hideAlert(el) {
    el.textContent = "";
    el.classList.add("hidden");
  }

  async function apiRequest(url, options = {}) {
    const headers = new Headers(options.headers || {});
    if (options.body !== undefined && !headers.has("Content-Type")) {
      headers.set("Content-Type", "application/json");
    }

    const response = await fetch(url, {
      credentials: "same-origin",
      ...options,
      headers,
    });

    const contentType = response.headers.get("content-type") || "";
    const isJson = contentType.includes("application/json");
    const payload = isJson ? await response.json().catch(() => null) : null;

    if (!response.ok) {
      if (response.status === 401 && url !== "/api/login" && url !== "/api/me") {
        handleUnauthorized();
      }
      const errMessage =
        (payload && payload.error) ||
        `Sunucu hatası (HTTP ${response.status}).`;
      const error = new Error(errMessage);
      error.status = response.status;
      throw error;
    }

    return payload;
  }

  function handleUnauthorized() {
    disconnectWs();
    state.user = null;
    dom.appView.classList.add("hidden");
    dom.loginView.classList.remove("hidden");
    showAlert(dom.loginError, "Oturumunuz sona erdi. Lütfen tekrar giriş yapın.");
  }

  /* ==================== GİRİŞ / ÇIKIŞ ==================== */

  async function init() {
    bindEvents();
    try {
      const me = await apiRequest("/api/me");
      await enterApp(me.username);
    } catch {
      dom.appView.classList.add("hidden");
      dom.loginView.classList.remove("hidden");
      dom.loginUsername.focus();
    }
  }

  async function enterApp(username) {
    state.user = username;
    dom.currentUser.textContent = username;
    hideAlert(dom.loginError);
    dom.loginView.classList.add("hidden");
    dom.appView.classList.remove("hidden");

    await refreshAllData();
    connectWs();
  }

  async function refreshAllData() {
    const [boards, announcements, recent, quickReplies, voiceStatus] =
      await Promise.all([
        apiRequest("/api/boards"),
        apiRequest("/api/announcements?limit=100"),
        apiRequest("/api/messages/recent"),
        apiRequest("/api/settings/quick-replies"),
        apiRequest("/api/voice/status").catch(() => null),
      ]);

    state.boards = Array.isArray(boards) ? boards : [];
    const existingIds = new Set(state.boards.map((b) => b.id));
    for (const id of [...state.selectedBoardIds]) {
      if (!existingIds.has(id)) {
        state.selectedBoardIds.delete(id);
      }
    }

    state.announcements = Array.isArray(announcements) ? announcements : [];
    state.recentMessages = Array.isArray(recent) ? recent : [];
    state.quickReplies = Array.isArray(quickReplies) ? quickReplies : [];
    if (voiceStatus && typeof voiceStatus === "object") {
      state.voiceServerState = voiceStatus;
    }

    renderBoards();
    renderRecentMessages();
    renderQuickRepliesPreview();
    renderAnnouncementsList();
    updateComposeState();
    renderVoiceUi();

    if (
      state.selectedAnnouncementId &&
      state.announcements.some((a) => a.id === state.selectedAnnouncementId)
    ) {
      await loadAnnouncementDetail(state.selectedAnnouncementId);
    } else if (state.announcements.length > 0) {
      await loadAnnouncementDetail(state.announcements[0].id);
    } else {
      clearAnnouncementDetail();
    }
  }

  /* ==================== WEBSOCKET (/ws/ui) ==================== */

  function setWsIndicator(mode, label) {
    dom.wsStatus.classList.remove(
      "ws-connected",
      "ws-reconnecting",
      "ws-disconnected"
    );
    dom.wsStatus.classList.add(`ws-${mode}`);
    dom.wsStatusText.textContent = label;
  }

  function connectWs() {
    disconnectWs();
    state.wsShouldReconnect = true;
    openWsSocket();
  }

  function openWsSocket() {
    if (!state.wsShouldReconnect) return;

    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const wsUrl = `${proto}//${window.location.host}/ws/ui`;

    setWsIndicator("reconnecting", "Bağlanıyor...");
    let socket;
    try {
      socket = new WebSocket(wsUrl);
    } catch {
      scheduleWsReconnect();
      return;
    }

    state.ws = socket;

    socket.addEventListener("open", () => {
      const wasReconnect = state.wsBackoffMs > 1000;
      state.wsBackoffMs = 1000;
      setWsIndicator("connected", "Canlı Bağlantı");
      if (wasReconnect) {
        refreshAllData().catch(() => {});
      }
    });

    socket.addEventListener("message", (event) => {
      try {
        const parsed = JSON.parse(event.data);
        handleUiEvent(parsed);
      } catch {
        // Geçersiz JSON yok sayılır
      }
    });

    socket.addEventListener("close", () => {
      if (state.ws === socket) {
        state.ws = null;
      }
      if (state.wsShouldReconnect) {
        scheduleWsReconnect();
      } else {
        setWsIndicator("disconnected", "Bağlantı Kesildi");
      }
    });

    socket.addEventListener("error", () => {
      // close olayı yeniden bağlanmayı tetikler
    });
  }

  function scheduleWsReconnect() {
    if (!state.wsShouldReconnect) return;
    if (state.wsReconnectTimer) {
      window.clearTimeout(state.wsReconnectTimer);
    }
    const delay = state.wsBackoffMs;
    const secs = Math.round(delay / 1000);
    setWsIndicator("reconnecting", `Yeniden bağlanıyor (${secs} sn)...`);

    state.wsReconnectTimer = window.setTimeout(() => {
      state.wsReconnectTimer = null;
      openWsSocket();
    }, delay);

    state.wsBackoffMs = Math.min(state.wsBackoffMs * 2, 15000);
  }

  function disconnectWs() {
    state.wsShouldReconnect = false;
    if (state.wsReconnectTimer) {
      window.clearTimeout(state.wsReconnectTimer);
      state.wsReconnectTimer = null;
    }
    if (state.ws) {
      try {
        state.ws.close();
      } catch {
        // ignore
      }
      state.ws = null;
    }
    setWsIndicator("disconnected", "Bağlantı Kesildi");
  }

  function handleUiEvent(evt) {
    if (!evt || typeof evt.type !== "string") return;

    if (evt.type === "BoardUpdated") {
      upsertBoard(evt);
      renderBoards();
      updateComposeState();
      renderVoiceUi();
    } else if (evt.type === "AnnouncementCreated") {
      const exists = state.announcements.some((a) => a.id === evt.id);
      if (!exists) {
        state.announcements.unshift(evt);
        if (state.announcements.length > 100) {
          state.announcements.length = 100;
        }
        renderAnnouncementsList();
      }
      apiRequest("/api/messages/recent")
        .then((recent) => {
          state.recentMessages = Array.isArray(recent) ? recent : [];
          renderRecentMessages();
        })
        .catch(() => {});
    } else if (evt.type === "DeliveryUpdated") {
      if (evt.announcement_id === state.selectedAnnouncementId) {
        upsertDelivery(evt);
        renderDeliveriesTable();
      }
    } else if (evt.type === "VoiceStateChanged") {
      state.voiceServerState = {
        active: Boolean(evt.active),
        session_id: evt.session_id || null,
        started_by: evt.started_by || null,
        board_ids: Array.isArray(evt.board_ids) ? evt.board_ids : [],
        started_at: evt.started_at || null,
      };
      if (!state.voiceServerState.active && state.voiceLocalActive) {
        cleanupLocalVoiceCapture();
      }
      renderVoiceUi();
    }
  }

  /* ==================== CİHAZ LİSTESİ ==================== */

  function upsertBoard(board) {
    const idx = state.boards.findIndex((b) => b.id === board.id);
    if (idx >= 0) {
      state.boards[idx] = board;
    } else {
      state.boards.push(board);
    }
  }

  function sortBoards(boards) {
    return [...boards].sort((a, b) => {
      if (a.online !== b.online) {
        return a.online ? -1 : 1;
      }
      return (a.name || "").localeCompare(b.name || "", "tr");
    });
  }

  function renderBoards() {
    const sorted = sortBoards(state.boards);
    const onlineCount = sorted.filter((b) => b.online).length;

    dom.boardsSummary.textContent = `${onlineCount} / ${sorted.length} çevrimiçi`;
    dom.selectedCountBadge.textContent = `${state.selectedBoardIds.size} seçili`;

    dom.boardsList.replaceChildren();

    if (sorted.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz kayıtlı akıllı tahta yok.";
      dom.boardsList.appendChild(empty);
      return;
    }

    const fragment = document.createDocumentFragment();

    for (const board of sorted) {
      const isSelected = state.selectedBoardIds.has(board.id);

      const item = document.createElement("div");
      item.className = `board-item${isSelected ? " selected" : ""}${
        board.online ? "" : " offline"
      }`;
      item.setAttribute("role", "listitem");

      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.className = "board-checkbox";
      checkbox.checked = isSelected;
      checkbox.setAttribute("aria-label", `${board.name} tahtasını seç`);
      checkbox.addEventListener("change", () => {
        toggleBoardSelection(board.id, checkbox.checked);
      });

      const main = document.createElement("div");
      main.className = "board-main";
      main.title = `${board.hostname || ""} (${board.ip || ""})`.trim();
      main.addEventListener("click", () => {
        toggleBoardSelection(board.id, !state.selectedBoardIds.has(board.id));
      });

      const titleRow = document.createElement("div");
      titleRow.className = "board-title-row";

      const dot = document.createElement("span");
      dot.className = `status-dot ${board.online ? "dot-online" : "dot-offline"}`;
      dot.title = board.online ? "Çevrimiçi" : "Çevrimdışı";

      const nameEl = document.createElement("span");
      nameEl.className = "board-name";
      nameEl.textContent = board.name;

      titleRow.appendChild(dot);
      titleRow.appendChild(nameEl);

      const badges = document.createElement("div");
      badges.className = "board-badges";

      const stateBadge = document.createElement("span");
      stateBadge.className = `badge ${board.online ? "badge-online" : "badge-offline"}`;
      stateBadge.textContent = board.online ? "Açık" : "Kapalı";
      badges.appendChild(stateBadge);

      if (board.agent_version) {
        const verBadge = document.createElement("span");
        verBadge.className = "badge badge-version";
        verBadge.title = "Ajan sürümü";
        verBadge.textContent = `v${board.agent_version}`;
        badges.appendChild(verBadge);
      }

      if (board.active_user) {
        const userBadge = document.createElement("span");
        userBadge.className = "badge badge-user";
        userBadge.textContent = board.active_user;
        badges.appendChild(userBadge);
      }

      if (board.is_locked) {
        const lockBadge = document.createElement("span");
        lockBadge.className = "badge badge-locked";
        lockBadge.textContent = "Kilitli";
        badges.appendChild(lockBadge);
      }

      main.appendChild(titleRow);
      main.appendChild(badges);

      const actions = document.createElement("div");
      actions.className = "board-actions";

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.className = "btn-icon";
      editBtn.title = "Sınıf adını düzenle";
      editBtn.setAttribute("aria-label", `${board.name} adını düzenle`);
      editBtn.textContent = "✎";
      editBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        openRenameModal(board);
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn-icon btn-icon-danger";
      delBtn.title = "Listeden kaldır";
      delBtn.setAttribute("aria-label", `${board.name} tahtasını kaldır`);
      delBtn.textContent = "🗑";
      delBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        openDeleteModal(board);
      });

      actions.appendChild(editBtn);
      actions.appendChild(delBtn);

      item.appendChild(checkbox);
      item.appendChild(main);
      item.appendChild(actions);

      fragment.appendChild(item);
    }

    dom.boardsList.appendChild(fragment);
  }

  function toggleBoardSelection(boardId, selected) {
    if (selected) {
      state.selectedBoardIds.add(boardId);
    } else {
      state.selectedBoardIds.delete(boardId);
    }
    renderBoards();
    updateComposeState();
    renderVoiceUi();
  }

  /* ==================== CANLI SESLİ ANONS ==================== */

  const VOICE_TARGET_SAMPLE_RATE = 16000;

  function switchComposeTab(tab) {
    const isVoice = tab === "voice";
    dom.tabBtnText.classList.toggle("active", !isVoice);
    dom.tabBtnText.setAttribute("aria-selected", String(!isVoice));
    dom.tabBtnVoice.classList.toggle("active", isVoice);
    dom.tabBtnVoice.setAttribute("aria-selected", String(isVoice));
    dom.textComposePane.classList.toggle("hidden", isVoice);
    dom.voiceComposePane.classList.toggle("hidden", !isVoice);

    if (isVoice) {
      refreshMicrophoneList(false);
      renderVoiceUi();
    }
  }

  function getSelectedOnlineBoardIds() {
    const onlineSet = new Set(
      state.boards.filter((b) => b.online).map((b) => b.id)
    );
    return [...state.selectedBoardIds].filter((id) => onlineSet.has(id));
  }

  async function refreshMicrophoneList(showErrorOnFailure) {
    if (!navigator.mediaDevices || !navigator.mediaDevices.enumerateDevices) {
      return;
    }
    try {
      const devices = await navigator.mediaDevices.enumerateDevices();
      const mics = devices.filter((d) => d.kind === "audioinput");
      const currentVal = dom.voiceMicSelect.value;

      dom.voiceMicSelect.replaceChildren();
      const defOpt = document.createElement("option");
      defOpt.value = "";
      defOpt.textContent = "Varsayılan Mikrofon";
      dom.voiceMicSelect.appendChild(defOpt);

      mics.forEach((mic, idx) => {
        const opt = document.createElement("option");
        opt.value = mic.deviceId;
        opt.textContent = mic.label || `Mikrofon ${idx + 1}`;
        dom.voiceMicSelect.appendChild(opt);
      });

      if (mics.some((m) => m.deviceId === currentVal)) {
        dom.voiceMicSelect.value = currentVal;
      }
    } catch {
      if (showErrorOnFailure) {
        showAlert(dom.voiceAlert, "Mikrofon listesi alınamadı.");
      }
    }
  }

  function formatDurationMMSS(ms) {
    const totalSecs = Math.max(0, Math.floor(ms / 1000));
    const mins = String(Math.floor(totalSecs / 60)).padStart(2, "0");
    const secs = String(totalSecs % 60).padStart(2, "0");
    return `${mins}:${secs}`;
  }

  function updateVoiceTimerDisplay() {
    const startMs =
      state.voiceStartedAtMs ||
      (state.voiceServerState.started_at
        ? Date.parse(state.voiceServerState.started_at)
        : null);
    if (!startMs || Number.isNaN(startMs)) {
      dom.voiceTimer.textContent = "00:00";
      return;
    }
    dom.voiceTimer.textContent = formatDurationMMSS(Date.now() - startMs);
  }

  function renderVoiceUi() {
    const serverActive = Boolean(state.voiceServerState.active);
    const isLive = state.voiceLocalActive || serverActive;
    const onlineSelected = getSelectedOnlineBoardIds();

    // Üst çubuk canlı anons bandı
    if (isLive) {
      const targetCount = state.voiceServerState.board_ids.length || onlineSelected.length;
      dom.voiceLiveBannerText.textContent = `Canlı Anons (${targetCount} tahta)`;
      dom.voiceLiveBanner.classList.remove("hidden");
    } else {
      dom.voiceLiveBanner.classList.add("hidden");
    }

    // Sekme içi durum rozeti
    dom.voiceStatusPill.classList.toggle("live", isLive);
    if (state.voiceLocalActive) {
      dom.voiceStatusLabel.textContent = "CANLI YAYIN";
      dom.voiceTimer.classList.remove("hidden");
      updateVoiceTimerDisplay();
    } else if (serverActive) {
      const by = state.voiceServerState.started_by || "Yönetici";
      dom.voiceStatusLabel.textContent = `Yayında (${by})`;
      dom.voiceTimer.classList.remove("hidden");
      updateVoiceTimerDisplay();
    } else {
      dom.voiceStatusLabel.textContent = "Hazır";
      dom.voiceTimer.classList.add("hidden");
      dom.voiceVuBar.style.width = "0%";
      dom.voiceLevelPct.textContent = "0%";
    }

    // Buton ve ipucu durumları
    if (state.voiceLocalActive) {
      dom.voiceStartBtn.classList.add("hidden");
      dom.voiceStopBtn.classList.remove("hidden");
      dom.voiceMicSelect.disabled = true;
      dom.voiceChimeCheckbox.disabled = true;
      dom.voiceHint.textContent = `Canlı ses ${
        state.voiceServerState.board_ids.length || onlineSelected.length
      } açık tahtaya aktarılıyor...`;
    } else {
      dom.voiceStartBtn.classList.remove("hidden");
      dom.voiceStopBtn.classList.toggle("hidden", !serverActive);
      dom.voiceMicSelect.disabled = false;
      dom.voiceChimeCheckbox.disabled = false;
      dom.voiceStartBtn.disabled = onlineSelected.length === 0;

      if (onlineSelected.length === 0) {
        dom.voiceHint.textContent = "Sol listeden en az bir açık tahta seçin.";
      } else if (serverActive) {
        dom.voiceHint.textContent =
          "Başka bir oturumda canlı anons sürüyor. Başlatırsanız mevcut yayın kesilip yenisi başlar.";
      } else {
        dom.voiceHint.textContent = `${onlineSelected.length} açık tahtaya canlı sesli anons yapılacak.`;
      }
    }
  }

  function downsampleFloat32ToPcm16(input, inputRate, outputRate) {
    if (outputRate === inputRate) {
      const out = new Int16Array(input.length);
      for (let i = 0; i < input.length; i++) {
        const s = Math.max(-1, Math.min(1, input[i]));
        out[i] = s < 0 ? s * 0x8000 : s * 0x7fff;
      }
      return out;
    }
    const ratio = inputRate / outputRate;
    const outLen = Math.max(1, Math.floor(input.length / ratio));
    const out = new Int16Array(outLen);
    for (let i = 0; i < outLen; i++) {
      const pos = i * ratio;
      const idx = Math.floor(pos);
      const frac = pos - idx;
      const s0 = input[idx] || 0;
      const s1 = input[Math.min(idx + 1, input.length - 1)] || 0;
      const sample = Math.max(-1, Math.min(1, s0 + (s1 - s0) * frac));
      out[i] = sample < 0 ? sample * 0x8000 : sample * 0x7fff;
    }
    return out;
  }

  function cleanupLocalVoiceCapture() {
    state.voiceLocalActive = false;
    state.voiceStartedAtMs = null;

    if (state.voiceTimerInterval) {
      window.clearInterval(state.voiceTimerInterval);
      state.voiceTimerInterval = null;
    }

    if (state.voiceProcessor) {
      try {
        state.voiceProcessor.disconnect();
        state.voiceProcessor.onaudioprocess = null;
      } catch {
        // ignore
      }
      state.voiceProcessor = null;
    }

    if (state.voiceSource) {
      try {
        state.voiceSource.disconnect();
      } catch {
        // ignore
      }
      state.voiceSource = null;
    }

    if (state.voiceAudioCtx) {
      try {
        state.voiceAudioCtx.close();
      } catch {
        // ignore
      }
      state.voiceAudioCtx = null;
    }

    if (state.voiceStream) {
      for (const track of state.voiceStream.getTracks()) {
        try {
          track.stop();
        } catch {
          // ignore
        }
      }
      state.voiceStream = null;
    }

    if (state.voiceWs) {
      const ws = state.voiceWs;
      state.voiceWs = null;
      try {
        if (ws.readyState === WebSocket.OPEN) {
          ws.send(JSON.stringify({ type: "Stop" }));
        }
        ws.close();
      } catch {
        // ignore
      }
    }

    dom.voiceVuBar.style.width = "0%";
    dom.voiceLevelPct.textContent = "0%";
    renderVoiceUi();
  }

  async function startVoiceBroadcast() {
    hideAlert(dom.voiceAlert);

    const targetBoards = getSelectedOnlineBoardIds();
    if (targetBoards.length === 0) {
      showAlert(dom.voiceAlert, "Canlı anons için en az bir açık tahta seçmelisiniz.");
      return;
    }

    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      showAlert(
        dom.voiceAlert,
        "Tarayıcı güvenlik kısıtlaması nedeniyle mikrofon erişilemiyor. Paneli sunucuda http://localhost:8080 adresinden veya HTTPS üzerinden açın."
      );
      return;
    }

    dom.voiceStartBtn.disabled = true;

    let stream;
    try {
      const micId = dom.voiceMicSelect.value;
      const audioConstraints = {
        echoCancellation: true,
        noiseSuppression: true,
        autoGainControl: true,
      };
      if (micId) {
        audioConstraints.deviceId = { exact: micId };
      }
      stream = await navigator.mediaDevices.getUserMedia({ audio: audioConstraints });
      refreshMicrophoneList(false);
    } catch (err) {
      showAlert(
        dom.voiceAlert,
        `Mikrofon izni alınamadı: ${err && err.message ? err.message : "Erişim reddedildi"}`
      );
      renderVoiceUi();
      return;
    }

    const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
    const wsUrl = `${proto}//${window.location.host}/ws/voice`;
    const ws = new WebSocket(wsUrl);
    ws.binaryType = "arraybuffer";

    state.voiceStream = stream;
    state.voiceWs = ws;

    ws.addEventListener("open", () => {
      ws.send(
        JSON.stringify({
          type: "Start",
          board_ids: targetBoards,
          sample_rate: VOICE_TARGET_SAMPLE_RATE,
          chime: dom.voiceChimeCheckbox.checked,
        })
      );
    });

    ws.addEventListener("message", (event) => {
      if (typeof event.data !== "string") return;
      let msg;
      try {
        msg = JSON.parse(event.data);
      } catch {
        return;
      }

      if (msg.type === "Error") {
        showAlert(dom.voiceAlert, msg.message || "Sesli anons başlatılamadı.");
        cleanupLocalVoiceCapture();
      } else if (msg.type === "Started") {
        beginAudioCapturePipeline(stream, ws);
        showToast(
          `Canlı sesli anons başladı (${msg.board_count || targetBoards.length} tahta).`,
          "success"
        );
      } else if (msg.type === "Stopped") {
        cleanupLocalVoiceCapture();
        showToast("Canlı sesli anons durduruldu.", "info");
      }
    });

    ws.addEventListener("error", () => {
      if (state.voiceWs === ws) {
        showAlert(dom.voiceAlert, "Sesli anons WebSocket bağlantısında hata oluştu.");
        cleanupLocalVoiceCapture();
      }
    });

    ws.addEventListener("close", () => {
      if (state.voiceWs === ws) {
        cleanupLocalVoiceCapture();
      }
    });
  }

  function beginAudioCapturePipeline(stream, ws) {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) {
      showAlert(dom.voiceAlert, "Bu tarayıcı Web Audio API desteklemiyor.");
      cleanupLocalVoiceCapture();
      return;
    }

    const audioCtx = new AudioCtx();
    const source = audioCtx.createMediaStreamSource(stream);
    // 2048 örnek @ 48 kHz ≈ 42 ms paket aralığı
    const processor = audioCtx.createScriptProcessor(2048, 1, 1);

    // Çıkışı sessizleştir (kendi sesinin hoparlörden yankılanmasını önle)
    const silentGain = audioCtx.createGain();
    silentGain.gain.value = 0;

    processor.onaudioprocess = (audioEvent) => {
      if (!state.voiceLocalActive || ws.readyState !== WebSocket.OPEN) {
        return;
      }
      const input = audioEvent.inputBuffer.getChannelData(0);

      // Anlık RMS seviyesi -> VU metre
      let sumSq = 0;
      for (let i = 0; i < input.length; i++) {
        sumSq += input[i] * input[i];
      }
      const rms = Math.sqrt(sumSq / input.length);
      const pct = Math.min(100, Math.round(rms * 320));
      dom.voiceVuBar.style.width = `${pct}%`;
      dom.voiceLevelPct.textContent = `${pct}%`;

      // WebSocket tamponu aşırı biriktiyse paketi atla (düşük gecikme)
      if (ws.bufferedAmount > 64 * 1024) {
        return;
      }

      const pcm16 = downsampleFloat32ToPcm16(
        input,
        audioCtx.sampleRate,
        VOICE_TARGET_SAMPLE_RATE
      );
      ws.send(pcm16.buffer);
    };

    source.connect(processor);
    processor.connect(silentGain);
    silentGain.connect(audioCtx.destination);

    state.voiceAudioCtx = audioCtx;
    state.voiceSource = source;
    state.voiceProcessor = processor;
    state.voiceLocalActive = true;
    state.voiceStartedAtMs = Date.now();
    state.voiceTimerInterval = window.setInterval(updateVoiceTimerDisplay, 500);
    renderVoiceUi();
  }

  async function stopVoiceBroadcast() {
    const hadLocal = state.voiceLocalActive || Boolean(state.voiceWs);
    cleanupLocalVoiceCapture();

    if (state.voiceServerState.active || hadLocal) {
      try {
        const res = await apiRequest("/api/voice/stop", { method: "POST" });
        if (res && typeof res === "object") {
          state.voiceServerState = res;
        }
      } catch {
        // ignore
      }
      renderVoiceUi();
    }
  }

  /* ==================== YENİ DUYURU ==================== */

  function getSelectedReplyType() {
    const checked = dom.announcementForm.querySelector(
      'input[name="reply_type"]:checked'
    );
    return checked ? checked.value : "AckOnly";
  }

  function renderRecentMessages() {
    dom.recentMessagesSelect.replaceChildren();

    const defaultOpt = document.createElement("option");
    defaultOpt.value = "";
    defaultOpt.textContent = "Son 10 Mesaj...";
    dom.recentMessagesSelect.appendChild(defaultOpt);

    for (const msg of state.recentMessages) {
      const opt = document.createElement("option");
      opt.value = msg;
      const chars = [...msg];
      opt.textContent =
        chars.length > 55 ? `${chars.slice(0, 55).join("")}…` : msg;
      dom.recentMessagesSelect.appendChild(opt);
    }
  }

  function getSelectedDurationMode() {
    const checked = dom.announcementForm.querySelector(
      'input[name="duration_mode"]:checked'
    );
    return checked ? checked.value : "timed";
  }

  function syncDefaultTimeoutForReplyType() {
    const replyType = getSelectedReplyType();
    dom.announcementTimeoutSecs.value = replyType === "AckOnly" ? "30" : "300";
  }

  function updateDurationControls() {
    const unlimited = getSelectedDurationMode() === "unlimited";
    dom.announcementTimeoutSecs.disabled = unlimited;
    dom.timeoutSecsWrap.classList.toggle("hidden", unlimited);
  }

  function renderQuickRepliesPreview() {
    const replyType = getSelectedReplyType();
    if (replyType !== "FreeText") {
      dom.quickRepliesPreview.classList.add("hidden");
      return;
    }

    dom.quickRepliesPreview.classList.remove("hidden");
    dom.quickRepliesChips.replaceChildren();

    if (state.quickReplies.length === 0) {
      const empty = document.createElement("span");
      empty.className = "muted-text";
      empty.textContent = "Tanımlı hızlı cevap yok.";
      dom.quickRepliesChips.appendChild(empty);
      return;
    }

    for (const qr of state.quickReplies) {
      const isChecked = !state.disabledQuickReplies.has(qr);
      const chip = document.createElement("label");
      chip.className = `qr-chip qr-chip-toggle${isChecked ? " is-checked" : ""}`;

      const checkbox = document.createElement("input");
      checkbox.type = "checkbox";
      checkbox.checked = isChecked;
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) {
          state.disabledQuickReplies.delete(qr);
        } else {
          state.disabledQuickReplies.add(qr);
        }
        chip.classList.toggle("is-checked", checkbox.checked);
      });

      const labelText = document.createElement("span");
      labelText.textContent = qr;

      chip.append(checkbox, labelText);
      dom.quickRepliesChips.appendChild(chip);
    }
  }

  function updateComposeState() {
    const text = dom.announcementBody.value;
    const len = unicodeLen(text);
    const trimmedLen = unicodeLen(text.trim());
    const selectedCount = state.selectedBoardIds.size;

    dom.charCounter.textContent = `${len} / ${MAX_ANNOUNCEMENT_CHARS}`;
    dom.charCounter.classList.toggle("over-limit", len > MAX_ANNOUNCEMENT_CHARS);

    if (selectedCount === 0) {
      dom.composeHint.textContent = "Sol listeden en az bir tahta seçin.";
      dom.sendAnnouncementBtn.textContent = "Seçili Tahtalara Gönder";
    } else {
      dom.composeHint.textContent = `${selectedCount} tahta seçildi.`;
      dom.sendAnnouncementBtn.textContent = `Seçili Tahtalara Gönder (${selectedCount})`;
    }

    const canSend =
      selectedCount > 0 &&
      trimmedLen > 0 &&
      len <= MAX_ANNOUNCEMENT_CHARS;
    dom.sendAnnouncementBtn.disabled = !canSend;
  }

  async function handleSendAnnouncement(event) {
    event.preventDefault();

    const boardIds = [...state.selectedBoardIds];
    const body = dom.announcementBody.value;
    const replyType = getSelectedReplyType();
    const important = dom.announcementImportant.checked;

    if (boardIds.length === 0) {
      showToast("En az bir hedef tahta seçmelisiniz.", "error");
      return;
    }
    if (unicodeLen(body.trim()) === 0) {
      showToast("Duyuru metni boş olamaz.", "error");
      return;
    }
    if (unicodeLen(body.trim()) > MAX_ANNOUNCEMENT_CHARS) {
      showToast(
        `Duyuru metni en fazla ${MAX_ANNOUNCEMENT_CHARS} karakter olabilir.`,
        "error"
      );
      return;
    }

    const activeQuickReplies =
      replyType === "FreeText"
        ? state.quickReplies.filter((qr) => !state.disabledQuickReplies.has(qr))
        : null;

    let timeoutSecs = 0;
    if (getSelectedDurationMode() === "timed") {
      const parsed = parseInt(dom.announcementTimeoutSecs.value, 10);
      if (Number.isNaN(parsed) || parsed < 5 || parsed > 3600) {
        showToast("Gösterim süresi 5 ile 3600 saniye arasında olmalıdır.", "error");
        return;
      }
      timeoutSecs = parsed;
    }

    dom.sendAnnouncementBtn.disabled = true;
    try {
      const result = await apiRequest("/api/announcements", {
        method: "POST",
        body: JSON.stringify({
          board_ids: boardIds,
          body,
          reply_type: replyType,
          important,
          quick_replies: activeQuickReplies,
          timeout_secs: timeoutSecs,
        }),
      });

      dom.announcementBody.value = "";
      dom.announcementImportant.checked = false;
      dom.recentMessagesSelect.value = "";
      updateComposeState();

      if (result && result.announcement) {
        const ann = result.announcement;
        if (!state.announcements.some((a) => a.id === ann.id)) {
          state.announcements.unshift(ann);
          if (state.announcements.length > 100) {
            state.announcements.length = 100;
          }
        }
        state.selectedAnnouncementId = ann.id;
        state.selectedAnnouncement = ann;
        state.deliveries = Array.isArray(result.deliveries)
          ? result.deliveries
          : [];
        renderAnnouncementsList();
        renderAnnouncementDetail();
      }

      apiRequest("/api/messages/recent")
        .then((recent) => {
          state.recentMessages = Array.isArray(recent) ? recent : [];
          renderRecentMessages();
        })
        .catch(() => {});

      showToast("Duyuru seçili tahtalara gönderildi.", "success");
    } catch (err) {
      showToast(err.message || "Duyuru gönderilemedi.", "error");
    } finally {
      updateComposeState();
    }
  }

  /* ==================== GÖNDERİLEN DUYURULAR VE CANLI TABLO ==================== */

  function renderAnnouncementsList() {
    dom.announcementsList.replaceChildren();

    if (state.announcements.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz gönderilmiş duyuru yok.";
      dom.announcementsList.appendChild(empty);
      return;
    }

    const fragment = document.createDocumentFragment();

    for (const ann of state.announcements) {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = `announcement-item${
        ann.id === state.selectedAnnouncementId ? " active" : ""
      }`;
      btn.setAttribute("role", "listitem");
      btn.addEventListener("click", () => {
        loadAnnouncementDetail(ann.id);
      });

      const top = document.createElement("div");
      top.className = "announcement-item-top";

      const typeBadge = document.createElement("span");
      typeBadge.className = "badge badge-neutral";
      typeBadge.textContent = REPLY_TYPE_LABELS[ann.reply_type] || ann.reply_type;
      top.appendChild(typeBadge);

      if (ann.timeout_secs === 0) {
        const unlimBadge = document.createElement("span");
        unlimBadge.className = "badge badge-neutral";
        unlimBadge.textContent = "Süresiz";
        top.appendChild(unlimBadge);
      }

      if (ann.important) {
        const impBadge = document.createElement("span");
        impBadge.className = "badge badge-important";
        impBadge.textContent = "⚠ ÖNEMLİ";
        top.appendChild(impBadge);
      }

      const snippet = document.createElement("div");
      snippet.className = "announcement-snippet";
      snippet.textContent = ann.body;

      const meta = document.createElement("div");
      meta.className = "announcement-meta";
      meta.textContent = `${ann.created_by} • ${formatDateTime(ann.created_at)}`;

      btn.appendChild(top);
      btn.appendChild(snippet);
      btn.appendChild(meta);
      fragment.appendChild(btn);
    }

    dom.announcementsList.appendChild(fragment);
  }

  async function loadAnnouncementDetail(announcementId) {
    state.selectedAnnouncementId = announcementId;
    renderAnnouncementsList();

    try {
      const detail = await apiRequest(
        `/api/announcements/${encodeURIComponent(announcementId)}`
      );
      if (state.selectedAnnouncementId !== announcementId) {
        return;
      }
      state.selectedAnnouncement = detail.announcement;
      state.deliveries = Array.isArray(detail.deliveries)
        ? detail.deliveries
        : [];
      renderAnnouncementDetail();
    } catch (err) {
      showToast(err.message || "Duyuru ayrıntıları alınamadı.", "error");
    }
  }

  function clearAnnouncementDetail() {
    state.selectedAnnouncementId = null;
    state.selectedAnnouncement = null;
    state.deliveries = [];
    dom.noAnnouncementSelected.classList.remove("hidden");
    dom.announcementDetailContent.classList.add("hidden");
    dom.retryBtn.disabled = true;
    dom.exportCsvBtn.disabled = true;
  }

  function upsertDelivery(delivery) {
    const idx = state.deliveries.findIndex(
      (d) =>
        d.announcement_id === delivery.announcement_id &&
        d.board_id === delivery.board_id
    );
    if (idx >= 0) {
      state.deliveries[idx] = delivery;
    } else {
      state.deliveries.push(delivery);
    }
  }

  function renderAnnouncementDetail() {
    const ann = state.selectedAnnouncement;
    if (!ann) {
      clearAnnouncementDetail();
      return;
    }

    dom.noAnnouncementSelected.classList.add("hidden");
    dom.announcementDetailContent.classList.remove("hidden");

    dom.detailImportantBadge.classList.toggle("hidden", !ann.important);
    dom.detailReplyType.textContent =
      REPLY_TYPE_LABELS[ann.reply_type] || ann.reply_type;
    dom.detailMetaInfo.textContent = `${ann.created_by} • ${formatDateTime(
      ann.created_at
    )}`;
    dom.detailBody.textContent = ann.body;
    dom.exportCsvBtn.disabled = false;

    renderDeliveriesTable();
  }

  function renderDeliveriesTable() {
    const rows = [...state.deliveries].sort((a, b) =>
      (a.board_name_snapshot || "").localeCompare(
        b.board_name_snapshot || "",
        "tr"
      )
    );

    let readCount = 0;
    let repliedCount = 0;
    let yesCount = 0;
    let noCount = 0;
    let pendingCount = 0;
    let unreachableCount = 0;

    for (const d of rows) {
      if (d.status === "Read") readCount += 1;
      if (d.status === "Replied") {
        repliedCount += 1;
        const normalized = (d.reply_text || "").trim().toLocaleLowerCase("tr-TR");
        if (normalized === "evet") yesCount += 1;
        if (normalized === "hayır") noCount += 1;
      }
      if (d.status === "Pending") pendingCount += 1;
      if (d.status === "Unreachable") unreachableCount += 1;
    }

    dom.countRead.textContent = String(readCount);
    dom.countReplied.textContent = String(repliedCount);
    dom.countYes.textContent = String(yesCount);
    dom.countNo.textContent = String(noCount);
    dom.countPending.textContent = String(pendingCount);
    dom.countUnreachable.textContent = String(unreachableCount);

    dom.retryBtn.disabled = !state.selectedAnnouncementId || unreachableCount === 0;

    dom.deliveriesTbody.replaceChildren();

    if (rows.length === 0) {
      const tr = document.createElement("tr");
      const td = document.createElement("td");
      td.colSpan = 5;
      td.className = "muted-text";
      td.textContent = "Bu duyuru için teslimat kaydı bulunmuyor.";
      tr.appendChild(td);
      dom.deliveriesTbody.appendChild(tr);
      return;
    }

    const fragment = document.createDocumentFragment();

    for (const d of rows) {
      const tr = document.createElement("tr");

      const tdClass = document.createElement("td");
      tdClass.textContent = d.board_name_snapshot || d.board_id;

      const tdTeacher = document.createElement("td");
      tdTeacher.textContent = d.teacher_name || "—";

      const tdStatus = document.createElement("td");
      const statusBadge = document.createElement("span");
      statusBadge.className = `status-badge status-${d.status}`;
      statusBadge.textContent = STATUS_LABELS[d.status] || d.status;
      tdStatus.appendChild(statusBadge);

      const tdReply = document.createElement("td");
      tdReply.textContent = d.reply_text || "—";

      const tdTime = document.createElement("td");
      tdTime.textContent = formatTimeShort(d.updated_at);
      tdTime.title = formatDateTime(d.updated_at);

      tr.appendChild(tdClass);
      tr.appendChild(tdTeacher);
      tr.appendChild(tdStatus);
      tr.appendChild(tdReply);
      tr.appendChild(tdTime);
      fragment.appendChild(tr);
    }

    dom.deliveriesTbody.appendChild(fragment);
  }

  async function handleRetryUnreachable() {
    const id = state.selectedAnnouncementId;
    if (!id) return;

    dom.retryBtn.disabled = true;
    try {
      const res = await apiRequest(
        `/api/announcements/${encodeURIComponent(id)}/retry`,
        { method: "POST" }
      );
      const retried = Array.isArray(res && res.retried) ? res.retried : [];
      for (const delivery of retried) {
        upsertDelivery(delivery);
      }
      renderDeliveriesTable();

      if (retried.length > 0) {
        showToast(
          `${retried.length} tahtaya tekrar gönderim başlatıldı.`,
          "success"
        );
      } else {
        showToast(
          "Ulaşılamayan tahtalardan şu an çevrimiçi olan bulunamadı.",
          "info"
        );
      }
    } catch (err) {
      showToast(err.message || "Tekrar gönderim başarısız oldu.", "error");
    } finally {
      renderDeliveriesTable();
    }
  }

  function handleExportCsv() {
    const id = state.selectedAnnouncementId;
    if (!id) return;
    window.location.assign(
      `/api/announcements/${encodeURIComponent(id)}/export.csv`
    );
  }

  /* ==================== MODALLAR ==================== */

  function openModal(modalEl) {
    modalEl.classList.remove("hidden");
  }

  function closeModal(modalEl) {
    modalEl.classList.add("hidden");
  }

  function openRenameModal(board) {
    dom.renameBoardId.value = board.id;
    dom.renameBoardInput.value = board.name;
    hideAlert(dom.renameError);
    openModal(dom.renameModal);
    dom.renameBoardInput.focus();
    dom.renameBoardInput.select();
  }

  async function handleRenameSubmit(event) {
    event.preventDefault();
    const id = dom.renameBoardId.value;
    const name = dom.renameBoardInput.value.trim();

    if (!name) {
      showAlert(dom.renameError, "Sınıf / tahta adı boş olamaz.");
      return;
    }

    try {
      const updated = await apiRequest(
        `/api/boards/${encodeURIComponent(id)}`,
        {
          method: "PATCH",
          body: JSON.stringify({ name }),
        }
      );
      upsertBoard(updated);
      renderBoards();
      closeModal(dom.renameModal);
      showToast("Sınıf adı güncellendi.", "success");
    } catch (err) {
      showAlert(dom.renameError, err.message || "Ad güncellenemedi.");
    }
  }

  function openDeleteModal(board) {
    dom.deleteBoardId.value = board.id;
    dom.deleteModalMessage.textContent = `"${board.name}" tahtasını cihaz listesinden kaldırmak istediğinize emin misiniz?`;
    openModal(dom.deleteModal);
  }

  async function handleDeleteConfirm() {
    const id = dom.deleteBoardId.value;
    if (!id) return;

    try {
      await apiRequest(`/api/boards/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
      state.boards = state.boards.filter((b) => b.id !== id);
      state.selectedBoardIds.delete(id);
      renderBoards();
      updateComposeState();
      closeModal(dom.deleteModal);
      showToast("Tahta listeden kaldırıldı.", "success");
    } catch (err) {
      showToast(err.message || "Tahta kaldırılamadı.", "error");
    }
  }

  function openQuickRepliesModal() {
    hideAlert(dom.qrError);
    dom.qrInputsContainer.replaceChildren();
    for (const item of state.quickReplies) {
      addQuickReplyRow(item);
    }
    updateQuickRepliesModalMeta();
    openModal(dom.quickRepliesModal);
  }

  function addQuickReplyRow(initialValue = "") {
    if (dom.qrInputsContainer.children.length >= MAX_QUICK_REPLIES) {
      return;
    }

    const row = document.createElement("div");
    row.className = "qr-row";

    const input = document.createElement("input");
    input.type = "text";
    input.placeholder = "Hızlı cevap metni (en fazla 40 karakter)";
    input.value = initialValue;

    const charTag = document.createElement("span");
    charTag.className = "qr-char-tag";

    const updateCharTag = () => {
      const len = unicodeLen(input.value);
      charTag.textContent = `${len}/${MAX_QUICK_REPLY_CHARS}`;
      charTag.classList.toggle("over-limit", len > MAX_QUICK_REPLY_CHARS);
    };
    input.addEventListener("input", updateCharTag);
    updateCharTag();

    const removeBtn = document.createElement("button");
    removeBtn.type = "button";
    removeBtn.className = "btn-icon btn-icon-danger";
    removeBtn.title = "Seçeneği sil";
    removeBtn.setAttribute("aria-label", "Seçeneği sil");
    removeBtn.textContent = "✕";
    removeBtn.addEventListener("click", () => {
      row.remove();
      updateQuickRepliesModalMeta();
    });

    row.appendChild(input);
    row.appendChild(charTag);
    row.appendChild(removeBtn);
    dom.qrInputsContainer.appendChild(row);
    updateQuickRepliesModalMeta();
  }

  function updateQuickRepliesModalMeta() {
    const count = dom.qrInputsContainer.children.length;
    dom.qrCountInfo.textContent = `${count} / ${MAX_QUICK_REPLIES}`;
    dom.qrAddBtn.disabled = count >= MAX_QUICK_REPLIES;
  }

  async function handleQuickRepliesSubmit(event) {
    event.preventDefault();
    hideAlert(dom.qrError);

    const inputs = [...dom.qrInputsContainer.querySelectorAll("input")];
    if (inputs.length > MAX_QUICK_REPLIES) {
      showAlert(
        dom.qrError,
        `En fazla ${MAX_QUICK_REPLIES} hızlı cevap ekleyebilirsiniz.`
      );
      return;
    }

    const values = [];
    for (const input of inputs) {
      const trimmed = input.value.trim();
      if (!trimmed) {
        showAlert(dom.qrError, "Boş hızlı cevap seçeneği bırakılamaz.");
        return;
      }
      if (unicodeLen(trimmed) > MAX_QUICK_REPLY_CHARS) {
        showAlert(
          dom.qrError,
          `Her hızlı cevap en fazla ${MAX_QUICK_REPLY_CHARS} karakter olabilir.`
        );
        return;
      }
      values.push(trimmed);
    }

    try {
      const saved = await apiRequest("/api/settings/quick-replies", {
        method: "PUT",
        body: JSON.stringify({ quick_replies: values }),
      });
      state.quickReplies = Array.isArray(saved) ? saved : values;
      renderQuickRepliesPreview();
      closeModal(dom.quickRepliesModal);
      showToast("Hızlı cevaplar kaydedildi.", "success");
    } catch (err) {
      showAlert(dom.qrError, err.message || "Hızlı cevaplar kaydedilemedi.");
    }
  }

  /* ==================== OLAY BAĞLANTILARI ==================== */

  function bindEvents() {
    dom.loginForm.addEventListener("submit", async (event) => {
      event.preventDefault();
      hideAlert(dom.loginError);

      const username = dom.loginUsername.value.trim();
      const password = dom.loginPassword.value;
      if (!username || !password) {
        showAlert(dom.loginError, "Kullanıcı adı ve şifre gereklidir.");
        return;
      }

      dom.loginSubmit.disabled = true;
      try {
        const res = await apiRequest("/api/login", {
          method: "POST",
          body: JSON.stringify({ username, password }),
        });
        dom.loginPassword.value = "";
        await enterApp(res.username);
      } catch (err) {
        showAlert(dom.loginError, err.message || "Giriş yapılamadı.");
      } finally {
        dom.loginSubmit.disabled = false;
      }
    });

    dom.logoutBtn.addEventListener("click", async () => {
      await stopVoiceBroadcast();
      disconnectWs();
      try {
        await apiRequest("/api/logout", { method: "POST" });
      } catch {
        // ignore
      }
      state.user = null;
      state.selectedBoardIds.clear();
      dom.appView.classList.add("hidden");
      dom.loginView.classList.remove("hidden");
      dom.loginUsername.focus();
    });

    dom.selectAllBtn.addEventListener("click", () => {
      state.selectedBoardIds = new Set(state.boards.map((b) => b.id));
      renderBoards();
      updateComposeState();
      renderVoiceUi();
    });

    dom.selectOnlineBtn.addEventListener("click", () => {
      state.selectedBoardIds = new Set(
        state.boards.filter((b) => b.online).map((b) => b.id)
      );
      renderBoards();
      updateComposeState();
      renderVoiceUi();
    });

    dom.selectClearBtn.addEventListener("click", () => {
      state.selectedBoardIds.clear();
      renderBoards();
      updateComposeState();
      renderVoiceUi();
    });

    // Yazılı Duyuru / Canlı Sesli Anons sekme geçişi
    for (const tabBtn of document.querySelectorAll("[data-compose-tab]")) {
      tabBtn.addEventListener("click", () => {
        const tab = tabBtn.getAttribute("data-compose-tab");
        switchComposeTab(tab);
      });
    }

    dom.voiceRefreshMicsBtn.addEventListener("click", () => {
      refreshMicrophoneList(true);
    });
    dom.voiceStartBtn.addEventListener("click", startVoiceBroadcast);
    dom.voiceStopBtn.addEventListener("click", stopVoiceBroadcast);
    dom.topbarVoiceStopBtn.addEventListener("click", stopVoiceBroadcast);

    window.addEventListener("beforeunload", () => {
      if (state.voiceLocalActive) {
        cleanupLocalVoiceCapture();
      }
    });

    dom.recentMessagesSelect.addEventListener("change", () => {
      const value = dom.recentMessagesSelect.value;
      if (value) {
        dom.announcementBody.value = value;
        updateComposeState();
        dom.announcementBody.focus();
      }
    });

    dom.announcementBody.addEventListener("input", updateComposeState);

    for (const radio of dom.announcementForm.querySelectorAll(
      'input[name="reply_type"]'
    )) {
      radio.addEventListener("change", () => {
        syncDefaultTimeoutForReplyType();
        renderQuickRepliesPreview();
      });
    }

    for (const radio of dom.announcementForm.querySelectorAll(
      'input[name="duration_mode"]'
    )) {
      radio.addEventListener("change", updateDurationControls);
    }
    updateDurationControls();

    dom.announcementForm.addEventListener("submit", handleSendAnnouncement);
    dom.editQuickRepliesBtn.addEventListener("click", openQuickRepliesModal);

    dom.retryBtn.addEventListener("click", handleRetryUnreachable);
    dom.exportCsvBtn.addEventListener("click", handleExportCsv);

    dom.renameForm.addEventListener("submit", handleRenameSubmit);
    dom.confirmDeleteBtn.addEventListener("click", handleDeleteConfirm);

    dom.qrAddBtn.addEventListener("click", () => {
      addQuickReplyRow("");
      const lastInput = dom.qrInputsContainer.querySelector(
        ".qr-row:last-child input"
      );
      if (lastInput) lastInput.focus();
    });
    dom.quickRepliesForm.addEventListener("submit", handleQuickRepliesSubmit);

    // Modal kapatma düğmeleri ve arka plan tıklaması
    for (const btn of document.querySelectorAll("[data-close-modal]")) {
      btn.addEventListener("click", () => {
        const modalId = btn.getAttribute("data-close-modal");
        const modal = modalId ? document.getElementById(modalId) : null;
        if (modal) closeModal(modal);
      });
    }

    for (const backdrop of document.querySelectorAll(".modal-backdrop")) {
      backdrop.addEventListener("click", (event) => {
        if (event.target === backdrop) {
          closeModal(backdrop);
        }
      });
    }

    document.addEventListener("keydown", (event) => {
      if (event.key === "Escape") {
        for (const modal of document.querySelectorAll(
          ".modal-backdrop:not(.hidden)"
        )) {
          closeModal(modal);
        }
      }
    });
  }

  init();
})();
