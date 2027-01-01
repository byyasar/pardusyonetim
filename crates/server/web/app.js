(() => {
  "use strict";

  const MAX_ANNOUNCEMENT_CHARS = 1000;
  const MAX_QUICK_REPLIES = 6;
  const MAX_QUICK_REPLY_CHARS = 40;

  function escapeHtml(value) {
    return String(value == null ? "" : value)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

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

  const DEVICE_ACTION_LABELS = {
    shutdown: "Kapat",
    reboot: "Yeniden Başlat",
    cancel_shutdown: "Kapatmayı İptal Et",
    lock_screen: "Ekranı Kilitle",
    logout: "Oturumu Kapat",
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
    recActive: false,
    recStream: null,
    recAudioCtx: null,
    recSource: null,
    recProcessor: null,
    recChunks: [],
    recStartedAtMs: null,
    recTimerInterval: null,
    recWavBlob: null,
    recPreviewUrl: null,
    recordings: [],
    activeFileTransferId: null,
    fileTransferResults: new Map(),
    groups: [],
    boardGroupFilter: "__all__",
    boardSearchQuery: "",
    activePage: "messages",
    activeMainTab: "messages",
    theme: "light",
    screensGroupFilter: "__all__",
    screensOnlineOnly: true,
    screensIntervalSecs: 10,
    screensRunning: false,
    screensTimer: null,
    screenshots: new Map(),
    lightboxBoardId: null,
    dcTargetBoardIds: [],
    activeSignageTab: "lockscreen",
    signage: {
      settings: null,
      lockscreen_posters: [],
      break_schedules: [],
      break_media: [],
      tickers: [],
      manual_override: null,
      board_statuses: [],
      capabilities: { pdf_converter: null, office_converter: null },
    },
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
    serverIpPill: document.getElementById("server-ip-pill"),
    voiceLiveBanner: document.getElementById("voice-live-banner"),
    voiceLiveBannerText: document.getElementById("voice-live-banner-text"),
    topbarVoiceStopBtn: document.getElementById("topbar-voice-stop-btn"),
    currentUser: document.getElementById("current-user"),
    logoutBtn: document.getElementById("logout-btn"),

    screensView: document.getElementById("screens-view"),
    signageView: document.getElementById("signage-view"),

    pageTitle: document.getElementById("page-title"),
    pageSubtitle: document.getElementById("page-subtitle"),
    appStatusText: document.getElementById("app-status-text"),
    themeToggleBtn: document.getElementById("theme-toggle-btn"),
    themeToggleIcon: document.getElementById("theme-toggle-icon"),
    themeToggleLabel: document.getElementById("theme-toggle-label"),
    boardSearchInput: document.getElementById("board-search-input"),
    selectOfflineBtn: document.getElementById("select-offline-btn"),
    boardsOnlineCount: document.getElementById("boards-online-count"),
    boardsOfflineCount: document.getElementById("boards-offline-count"),
    boardsTotalCount: document.getElementById("boards-total-count"),
    pageMessages: document.getElementById("page-messages"),
    pageVoice: document.getElementById("page-voice"),
    pageScreens: document.getElementById("page-screens"),
    pageSignage: document.getElementById("page-signage"),
    pageTools: document.getElementById("page-tools"),
    pagePower: document.getElementById("page-power"),
    powerLogoutBtn: document.getElementById("power-logout-btn"),
    powerCancelShutdownBtn: document.getElementById("power-cancel-shutdown-btn"),
    powerVncBtn: document.getElementById("power-vnc-btn"),
    powerVncLockBtn: document.getElementById("power-vnc-lock-btn"),

    manualBreakMins: document.getElementById("manual-break-mins"),
    manualBreakTarget: document.getElementById("manual-break-target"),
    manualBreakStartBtn: document.getElementById("manual-break-start-btn"),
    manualBreakStopBtn: document.getElementById("manual-break-stop-btn"),
    manualBreakStatus: document.getElementById("manual-break-status"),
    signageSettingsBtn: document.getElementById("signage-settings-btn"),
    signageSettingsModal: document.getElementById("signage-settings-modal"),
    signageSettingsForm: document.getElementById("signage-settings-form"),

    lockscreenUploadForm: document.getElementById("lockscreen-upload-form"),
    lsTitle: document.getElementById("ls-title"),
    lsFile: document.getElementById("ls-file"),
    lsStartsAt: document.getElementById("ls-starts-at"),
    lsEndsAt: document.getElementById("ls-ends-at"),
    lsPriority: document.getElementById("ls-priority"),
    lsTarget: document.getElementById("ls-target"),
    lsUploadBtn: document.getElementById("ls-upload-btn"),
    lsCountBadge: document.getElementById("ls-count-badge"),
    lockscreenPostersList: document.getElementById("lockscreen-posters-list"),
    signageBoardStatuses: document.getElementById("signage-board-statuses"),

    seedSchedulesBtn: document.getElementById("seed-schedules-btn"),
    scheduleCreateForm: document.getElementById("schedule-create-form"),
    schLabel: document.getElementById("sch-label"),
    schTarget: document.getElementById("sch-target"),
    schStart: document.getElementById("sch-start"),
    schEnd: document.getElementById("sch-end"),
    schDaysGroup: document.getElementById("sch-days-group"),
    schedulesList: document.getElementById("schedules-list"),

    signageCapsBadges: document.getElementById("signage-caps-badges"),
    mediaUploadForm: document.getElementById("media-upload-form"),
    bmTitle: document.getElementById("bm-title"),
    bmDuration: document.getElementById("bm-duration"),
    bmFile: document.getElementById("bm-file"),
    bmStartsAt: document.getElementById("bm-starts-at"),
    bmEndsAt: document.getElementById("bm-ends-at"),
    bmTarget: document.getElementById("bm-target"),
    bmUploadBtn: document.getElementById("bm-upload-btn"),
    breakMediaList: document.getElementById("break-media-list"),

    tickerCreateForm: document.getElementById("ticker-create-form"),
    tkText: document.getElementById("tk-text"),
    tkStartsAt: document.getElementById("tk-starts-at"),
    tkEndsAt: document.getElementById("tk-ends-at"),
    tkPriority: document.getElementById("tk-priority"),
    tkTarget: document.getElementById("tk-target"),
    tkCountBadge: document.getElementById("tk-count-badge"),
    tickersList: document.getElementById("tickers-list"),

    boardGroupFilter: document.getElementById("board-group-filter"),
    manageGroupsBtn: document.getElementById("manage-groups-btn"),
    bulkGroupBar: document.getElementById("bulk-group-bar"),
    bulkAssignGroupSelect: document.getElementById("bulk-assign-group-select"),
    bulkAssignGroupBtn: document.getElementById("bulk-assign-group-btn"),
    bulkControlBar: document.getElementById("bulk-control-bar"),
    bulkWolBtn: document.getElementById("bulk-wol-btn"),
    bulkLockBtn: document.getElementById("bulk-lock-btn"),
    bulkRebootBtn: document.getElementById("bulk-reboot-btn"),
    bulkShutdownBtn: document.getElementById("bulk-shutdown-btn"),

    screensSummary: document.getElementById("screens-summary"),
    screensLastRefresh: document.getElementById("screens-last-refresh"),
    screensGroupFilter: document.getElementById("screens-group-filter"),
    screensOnlineOnly: document.getElementById("screens-online-only"),
    screensIntervalSelect: document.getElementById("screens-interval-select"),
    screensSizeSelect: document.getElementById("screens-size-select"),
    screensToggleBtn: document.getElementById("screens-toggle-btn"),
    screensRefreshBtn: document.getElementById("screens-refresh-btn"),
    screensGrid: document.getElementById("screens-grid"),

    renameBoardGroup: document.getElementById("rename-board-group"),
    renameBoardMac: document.getElementById("rename-board-mac"),
    renameBoardBroadcast: document.getElementById("rename-board-broadcast"),
    renameBoardSubnet: document.getElementById("rename-board-subnet"),
    deviceControlModal: document.getElementById("device-control-modal"),
    deviceControlForm: document.getElementById("device-control-form"),
    dcTargetSummary: document.getElementById("dc-target-summary"),
    dcActionSelect: document.getElementById("dc-action-select"),
    dcDelayWrap: document.getElementById("dc-delay-wrap"),
    dcDelaySelect: document.getElementById("dc-delay-select"),
    dcMessageWrap: document.getElementById("dc-message-wrap"),
    dcMessageInput: document.getElementById("dc-message-input"),
    dcError: document.getElementById("dc-error"),
    dcSubmitBtn: document.getElementById("dc-submit-btn"),
    groupsModal: document.getElementById("groups-modal"),
    groupCreateForm: document.getElementById("group-create-form"),
    groupNameInput: document.getElementById("group-name-input"),
    groupColorInput: document.getElementById("group-color-input"),
    groupsError: document.getElementById("groups-error"),
    groupsManageList: document.getElementById("groups-manage-list"),

    screenLightboxModal: document.getElementById("screen-lightbox-modal"),
    lightboxTitle: document.getElementById("lightbox-title"),
    lightboxMeta: document.getElementById("lightbox-meta"),
    lightboxRefreshBtn: document.getElementById("lightbox-refresh-btn"),
    lightboxVncBtn: document.getElementById("lightbox-vnc-btn"),
    lightboxDownloadLink: document.getElementById("lightbox-download-link"),
    lightboxImage: document.getElementById("lightbox-image"),
    lightboxEmpty: document.getElementById("lightbox-empty"),

    textComposePane: document.getElementById("text-compose-pane"),
    voiceComposePane: document.getElementById("voice-compose-pane"),
    fileComposePane: document.getElementById("file-compose-pane"),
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

    recTimer: document.getElementById("rec-timer"),
    recNameInput: document.getElementById("rec-name-input"),
    recStartBtn: document.getElementById("rec-start-btn"),
    recStopBtn: document.getElementById("rec-stop-btn"),
    recPreviewArea: document.getElementById("rec-preview-area"),
    recAudioPreview: document.getElementById("rec-audio-preview"),
    recSendBtn: document.getElementById("rec-send-btn"),
    recClearBtn: document.getElementById("rec-clear-btn"),
    recHistoryWrap: document.getElementById("rec-history-wrap"),
    recHistoryList: document.getElementById("rec-history-list"),

    desktopFileInput: document.getElementById("desktop-file-input"),
    desktopFileOverwrite: document.getElementById("desktop-file-overwrite"),
    desktopFileInfo: document.getElementById("desktop-file-info"),
    fileAlert: document.getElementById("file-alert"),
    fileHint: document.getElementById("file-hint"),
    sendDesktopFileBtn: document.getElementById("send-desktop-file-btn"),
    fileResultsWrap: document.getElementById("file-results-wrap"),
    fileResultsSummary: document.getElementById("file-results-summary"),
    fileResultsList: document.getElementById("file-results-list"),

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
    deleteAnnouncementBtn: document.getElementById("delete-announcement-btn"),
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

  function setStatusText(text) {
    if (dom.appStatusText) {
      dom.appStatusText.textContent = text || "Hazır";
    }
  }

  function applyTheme(theme) {
    const next = theme === "dark" ? "dark" : "light";
    state.theme = next;
    if (next === "dark") {
      document.documentElement.setAttribute("data-theme", "dark");
    } else {
      document.documentElement.removeAttribute("data-theme");
    }
    if (dom.themeToggleIcon) {
      dom.themeToggleIcon.textContent = next === "dark" ? "☀️" : "🌙";
    }
    if (dom.themeToggleLabel) {
      dom.themeToggleLabel.textContent =
        next === "dark" ? "Açık temaya geç" : "Koyu temaya geç";
    }
    try {
      window.localStorage.setItem("etap_mys_theme", next);
    } catch {
      // ignore storage errors
    }
  }

  function initTheme() {
    let saved = "light";
    try {
      saved = window.localStorage.getItem("etap_mys_theme") || "light";
    } catch {
      saved = "light";
    }
    applyTheme(saved);
  }

  function showToast(message, type = "info") {
    setStatusText(message);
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
    initTheme();
    bindEvents();
    switchPage("messages");
    try {
      const me = await apiRequest("/api/me");
      await enterApp(me);
    } catch {
      dom.appView.classList.add("hidden");
      dom.loginView.classList.remove("hidden");
      dom.loginUsername.focus();
    }
  }

  function updateServerIpBadge(userInfo) {
    if (!dom.serverIpPill) return;
    const ip = userInfo && userInfo.server_ip ? String(userInfo.server_ip).trim() : "";
    const port = userInfo && userInfo.server_port ? Number(userInfo.server_port) : null;
    const addr = ip
      ? port
        ? `${ip}:${port}`
        : ip
      : window.location.host;
    if (!addr) {
      dom.serverIpPill.classList.add("hidden");
      return;
    }
    dom.serverIpPill.dataset.addr = addr;
    dom.serverIpPill.textContent = `🌐 ${addr}`;
    dom.serverIpPill.title = `Sunucu IP: ${addr} (kopyalamak için tıklayın)`;
    dom.serverIpPill.classList.remove("hidden");
  }

  async function enterApp(userInfo) {
    const username = typeof userInfo === "string" ? userInfo : userInfo.username;
    state.user = username;
    dom.currentUser.textContent = username;
    updateServerIpBadge(typeof userInfo === "object" ? userInfo : null);
    hideAlert(dom.loginError);
    dom.loginView.classList.add("hidden");
    dom.appView.classList.remove("hidden");

    await refreshAllData();
    connectWs();
  }

  async function refreshAllData() {
    const [boards, announcements, recent, quickReplies, voiceStatus, recordings, groups, shotMetas] =
      await Promise.all([
        apiRequest("/api/boards"),
        apiRequest("/api/announcements?limit=100"),
        apiRequest("/api/messages/recent"),
        apiRequest("/api/settings/quick-replies"),
        apiRequest("/api/voice/status").catch(() => null),
        apiRequest("/api/voice/recordings").catch(() => []),
        apiRequest("/api/groups").catch(() => []),
        apiRequest("/api/screenshots/meta").catch(() => []),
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
    state.recordings = Array.isArray(recordings) ? recordings : [];
    state.groups = Array.isArray(groups) ? groups : [];
    if (Array.isArray(shotMetas)) {
      for (const m of shotMetas) {
        if (m && m.board_id) {
          state.screenshots.set(m.board_id, m);
        }
      }
    }

    syncGroupSelects();
    renderBoards();
    renderRecentMessages();
    renderQuickRepliesPreview();
    renderAnnouncementsList();
    updateComposeState();
    renderVoiceUi();
    renderRecordingHistory();
    renderFileSendUi();
    if (state.activeMainTab === "screens") {
      renderScreensGrid();
    }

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
      renderFileSendUi();
      if (state.activeMainTab === "screens") {
        renderScreensGrid();
      }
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
    } else if (evt.type === "AnnouncementDeleted") {
      removeAnnouncementLocally(evt.id);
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
    } else if (evt.type === "FileTransferUpdated") {
      if (evt.transfer_id === state.activeFileTransferId) {
        state.fileTransferResults.set(evt.board_id, evt);
        renderFileTransferResults();
      }
    } else if (evt.type === "GroupsUpdated") {
      const list = Array.isArray(evt)
        ? evt
        : Object.keys(evt)
            .filter((k) => k !== "type")
            .map((k) => evt[k]);
      if (Array.isArray(list)) {
        // Serde adjacently/externally tagged veya array payload desteği
        apiRequest("/api/groups")
          .then((fresh) => {
            state.groups = Array.isArray(fresh) ? fresh : [];
            syncGroupSelects();
            renderGroupsManageList();
          })
          .catch(() => {});
      }
    } else if (evt.type === "ScreenshotUpdated") {
      if (evt.board_id) {
        state.screenshots.set(evt.board_id, evt);
        if (state.activeMainTab === "screens") {
          renderScreensGrid();
        }
        if (state.lightboxBoardId === evt.board_id) {
          updateLightboxDisplay(evt.board_id);
        }
      }
    } else if (evt.type === "SignageUpdated") {
      if (state.activeMainTab === "signage") {
        loadSignageOverview();
      }
    } else if (evt.type === "SignageBoardStatusUpdated") {
      if (evt.board_id) {
        const list = state.signage.board_statuses || [];
        const idx = list.findIndex((s) => s.board_id === evt.board_id);
        if (idx >= 0) list[idx] = evt;
        else list.push(evt);
        state.signage.board_statuses = list;
        if (state.activeMainTab === "signage") {
          renderSignageBoardStatuses();
        }
      }
    } else if (evt.type === "DeviceControlUpdated") {
      const label = DEVICE_ACTION_LABELS[evt.action] || evt.action || "Komut";
      if (evt.ok) {
        showToast(`${evt.board_name}: "${label}" komutu uygulandı.`, "success");
      } else {
        showToast(
          `${evt.board_name}: "${label}" başarısız — ${evt.error || "Bilinmeyen hata"}`,
          "error"
        );
      }
    } else if (evt.type === "WolResultUpdated") {
      if (evt.relay_ok === true) {
        showToast(
          `${evt.board_name}: VLAN rölesi (${evt.relay_board_name || "ajan"}) üzerinden uyandırma paketi gönderildi.`,
          "success"
        );
      } else if (evt.relay_ok === false) {
        showToast(
          `${evt.board_name}: VLAN rölesi WoL hatası — ${evt.error || "Gönderilemedi"}`,
          "error"
        );
      }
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

  function getFilteredBoards(filterValue, searchQuery = state.boardSearchQuery) {
    const sorted = sortBoards(state.boards);
    let filtered = sorted;
    if (filterValue === "__ungrouped__") {
      filtered = sorted.filter((b) => !b.group_id);
    } else if (filterValue && filterValue !== "__all__") {
      filtered = sorted.filter((b) => b.group_id === filterValue);
    }
    const q = String(searchQuery || "").trim().toLocaleLowerCase("tr");
    if (!q) {
      return filtered;
    }
    return filtered.filter((b) => {
      const hay = [
        b.name,
        b.hostname,
        b.ip,
        b.active_user,
        b.group_name,
        b.mac_address,
      ]
        .filter(Boolean)
        .join(" ")
        .toLocaleLowerCase("tr");
      return hay.includes(q);
    });
  }

  function renderBoards() {
    const visible = getFilteredBoards(state.boardGroupFilter, state.boardSearchQuery);
    const totalOnline = state.boards.filter((b) => b.online).length;
    const totalOffline = state.boards.length - totalOnline;

    if (dom.boardsSummary) {
      dom.boardsSummary.textContent = `${totalOnline} / ${state.boards.length} çevrimiçi`;
    }
    if (dom.boardsOnlineCount) {
      dom.boardsOnlineCount.textContent = String(totalOnline);
    }
    if (dom.boardsOfflineCount) {
      dom.boardsOfflineCount.textContent = String(totalOffline);
    }
    if (dom.boardsTotalCount) {
      dom.boardsTotalCount.textContent = String(state.boards.length);
    }
    if (dom.selectedCountBadge) {
      dom.selectedCountBadge.textContent = `${state.selectedBoardIds.size} cihaz seçili`;
    }
    if (dom.bulkGroupBar) {
      dom.bulkGroupBar.classList.toggle("hidden", state.selectedBoardIds.size === 0);
    }

    dom.boardsList.replaceChildren();

    if (visible.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent =
        state.boards.length === 0
          ? "Henüz kayıtlı akıllı tahta yok."
          : state.boardSearchQuery.trim()
            ? "Aramayla eşleşen tahta bulunamadı."
            : "Bu grupta kayıtlı tahta bulunmuyor.";
      dom.boardsList.appendChild(empty);
      return;
    }

    const fragment = document.createDocumentFragment();

    for (const board of visible) {
      const isSelected = state.selectedBoardIds.has(board.id);

      const item = document.createElement("div");
      item.className = `board-item${isSelected ? " selected" : ""}${
        board.online ? "" : " offline"
      }`;
      item.setAttribute("role", "listitem");
      item.setAttribute("tabindex", "0");
      item.setAttribute("aria-selected", String(isSelected));
      item.title = [
        board.name,
        board.ip ? `IP: ${board.ip}` : "",
        board.group_name ? `Grup: ${board.group_name}` : "",
        board.active_user ? `Kullanıcı: ${board.active_user}` : "",
        board.agent_version ? `Sürüm: v${board.agent_version}` : "",
      ]
        .filter(Boolean)
        .join(" · ");
      item.addEventListener("click", () => {
        toggleBoardSelection(board.id, !state.selectedBoardIds.has(board.id));
      });
      item.addEventListener("keydown", (e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          toggleBoardSelection(board.id, !state.selectedBoardIds.has(board.id));
        }
      });

      const dot = document.createElement("span");
      dot.className = `status-dot board-row-dot ${board.online ? "dot-online" : "dot-offline"}`;
      dot.title = board.online ? "Açık" : "Kapalı";

      const info = document.createElement("div");
      info.className = "board-row-info";

      const topRow = document.createElement("div");
      topRow.className = "board-row-top";

      const nameEl = document.createElement("span");
      nameEl.className = "board-row-name";
      nameEl.textContent = board.name;
      topRow.appendChild(nameEl);

      const metaEl = document.createElement("div");
      metaEl.className = "board-row-meta";
      const metaParts = [];
      if (board.ip) metaParts.push(board.ip);
      if (board.group_name) metaParts.push(board.group_name);
      else if (board.agent_version) metaParts.push(`v${board.agent_version}`);
      metaEl.textContent = metaParts.join(" · ") || (board.hostname || "—");

      info.appendChild(topRow);
      info.appendChild(metaEl);

      const right = document.createElement("div");
      right.className = "board-row-right";

      const statusPill = document.createElement("span");
      if (!board.online) {
        statusPill.className = "board-status-pill pill-closed";
        statusPill.textContent = "kapalı";
      } else if (board.is_locked) {
        statusPill.className = "board-status-pill pill-locked";
        statusPill.textContent = "kilitli";
      } else if (board.active_user) {
        statusPill.className = "board-status-pill pill-user";
        statusPill.textContent = board.active_user;
      } else {
        statusPill.className = "board-status-pill pill-open";
        statusPill.textContent = "açık";
      }
      right.appendChild(statusPill);

      const actions = document.createElement("div");
      actions.className = "board-row-actions";

      if (board.online) {
        const vncBtn = document.createElement("button");
        vncBtn.type = "button";
        vncBtn.className = "btn-icon btn-icon-vnc";
        vncBtn.title = "VNC ile bağlan";
        vncBtn.setAttribute("aria-label", `${board.name} VNC bağlantısı`);
        vncBtn.textContent = "🖥️";
        vncBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          openVncTab(board, false);
        });
        actions.appendChild(vncBtn);
      } else {
        const wolBtn = document.createElement("button");
        wolBtn.type = "button";
        wolBtn.className = "btn-icon btn-icon-wol";
        wolBtn.title = board.mac_address
          ? `Wake-on-LAN ile uyandır (${board.mac_address})`
          : "Wake-on-LAN (MAC adresi tanımlı değil)";
        wolBtn.setAttribute("aria-label", `${board.name} uyandır`);
        wolBtn.textContent = "⚡";
        wolBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          sendWolForBoards([board.id]);
        });
        actions.appendChild(wolBtn);
      }

      const editBtn = document.createElement("button");
      editBtn.type = "button";
      editBtn.className = "btn-icon";
      editBtn.title = "Sınıf adı, grup ve MAC bilgilerini düzenle";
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
      right.appendChild(actions);

      item.appendChild(dot);
      item.appendChild(info);
      item.appendChild(right);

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
    renderFileSendUi();
  }

  /* ==================== CANLI SESLİ ANONS ==================== */

  const VOICE_TARGET_SAMPLE_RATE = 16000;

  function switchComposeTab(tab) {
    if (tab === "voice") {
      switchPage("voice");
    } else if (tab === "file") {
      switchPage("tools");
    } else {
      switchPage("messages");
    }
  }

  function getSelectedVoicePlaybackMode() {
    const checked = document.querySelector('input[name="voice_playback_mode"]:checked');
    return checked && checked.value === "player" ? "player" : "auto_play";
  }

  function getSelectedRecPlaybackMode() {
    return getSelectedVoicePlaybackMode();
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
          playback_mode: getSelectedVoicePlaybackMode(),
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

  /* ==================== SES KAYDI OLUŞTUR & GÖNDER ==================== */

  function encodeWavPcm16(chunks, sampleRate) {
    let totalSamples = 0;
    for (const c of chunks) {
      totalSamples += c.length;
    }
    const dataBytes = totalSamples * 2;
    const buffer = new ArrayBuffer(44 + dataBytes);
    const view = new DataView(buffer);

    const writeStr = (offset, str) => {
      for (let i = 0; i < str.length; i++) {
        view.setUint8(offset + i, str.charCodeAt(i));
      }
    };

    writeStr(0, "RIFF");
    view.setUint32(4, 36 + dataBytes, true);
    writeStr(8, "WAVE");
    writeStr(12, "fmt ");
    view.setUint32(16, 16, true);
    view.setUint16(20, 1, true); // PCM
    view.setUint16(22, 1, true); // mono
    view.setUint32(24, sampleRate, true);
    view.setUint32(28, sampleRate * 2, true);
    view.setUint16(32, 2, true);
    view.setUint16(34, 16, true);
    writeStr(36, "data");
    view.setUint32(40, dataBytes, true);

    let offset = 44;
    for (const chunk of chunks) {
      for (let i = 0; i < chunk.length; i++) {
        view.setInt16(offset, chunk[i], true);
        offset += 2;
      }
    }
    return new Blob([buffer], { type: "audio/wav" });
  }

  function cleanupRecordingCapture() {
    state.recActive = false;
    if (state.recTimerInterval) {
      window.clearInterval(state.recTimerInterval);
      state.recTimerInterval = null;
    }
    if (state.recProcessor) {
      try {
        state.recProcessor.disconnect();
        state.recProcessor.onaudioprocess = null;
      } catch {
        // ignore
      }
      state.recProcessor = null;
    }
    if (state.recSource) {
      try {
        state.recSource.disconnect();
      } catch {
        // ignore
      }
      state.recSource = null;
    }
    if (state.recAudioCtx) {
      try {
        state.recAudioCtx.close();
      } catch {
        // ignore
      }
      state.recAudioCtx = null;
    }
    if (state.recStream) {
      for (const track of state.recStream.getTracks()) {
        try {
          track.stop();
        } catch {
          // ignore
        }
      }
      state.recStream = null;
    }
    dom.recStartBtn.classList.remove("hidden");
    dom.recStopBtn.classList.add("hidden");
  }

  async function startVoiceRecording() {
    hideAlert(dom.voiceAlert);
    if (state.voiceLocalActive) {
      showAlert(dom.voiceAlert, "Canlı yayın sürerken ses kaydı alınamaz.");
      return;
    }
    if (!navigator.mediaDevices || !navigator.mediaDevices.getUserMedia) {
      showAlert(
        dom.voiceAlert,
        "Mikrofon erişimi için paneli http://localhost:8080 veya HTTPS üzerinden açın."
      );
      return;
    }

    clearRecordedAudio();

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
      return;
    }

    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    const audioCtx = new AudioCtx();
    const source = audioCtx.createMediaStreamSource(stream);
    const processor = audioCtx.createScriptProcessor(2048, 1, 1);
    const silentGain = audioCtx.createGain();
    silentGain.gain.value = 0;

    state.recChunks = [];
    state.recStream = stream;
    state.recAudioCtx = audioCtx;
    state.recSource = source;
    state.recProcessor = processor;
    state.recActive = true;
    state.recStartedAtMs = Date.now();

    processor.onaudioprocess = (audioEvent) => {
      if (!state.recActive) return;
      const input = audioEvent.inputBuffer.getChannelData(0);
      let sumSq = 0;
      for (let i = 0; i < input.length; i++) {
        sumSq += input[i] * input[i];
      }
      const pct = Math.min(100, Math.round(Math.sqrt(sumSq / input.length) * 320));
      dom.voiceVuBar.style.width = `${pct}%`;
      dom.voiceLevelPct.textContent = `${pct}%`;

      const pcm16 = downsampleFloat32ToPcm16(
        input,
        audioCtx.sampleRate,
        VOICE_TARGET_SAMPLE_RATE
      );
      state.recChunks.push(pcm16);
    };

    source.connect(processor);
    processor.connect(silentGain);
    silentGain.connect(audioCtx.destination);

    dom.recStartBtn.classList.add("hidden");
    dom.recStopBtn.classList.remove("hidden");
    dom.recTimer.textContent = "00:00";
    state.recTimerInterval = window.setInterval(() => {
      if (state.recStartedAtMs) {
        dom.recTimer.textContent = formatDurationMMSS(Date.now() - state.recStartedAtMs);
      }
    }, 300);
  }

  function stopVoiceRecording() {
    if (!state.recActive) return;
    const chunks = state.recChunks;
    cleanupRecordingCapture();
    dom.voiceVuBar.style.width = "0%";
    dom.voiceLevelPct.textContent = "0%";

    if (!chunks || chunks.length === 0) {
      showAlert(dom.voiceAlert, "Boş ses kaydı oluşturulamadı.");
      return;
    }

    const wavBlob = encodeWavPcm16(chunks, VOICE_TARGET_SAMPLE_RATE);
    state.recWavBlob = wavBlob;
    state.recPreviewUrl = URL.createObjectURL(wavBlob);
    dom.recAudioPreview.src = state.recPreviewUrl;
    dom.recPreviewArea.classList.remove("hidden");
  }

  function clearRecordedAudio() {
    if (state.recPreviewUrl) {
      URL.revokeObjectURL(state.recPreviewUrl);
      state.recPreviewUrl = null;
    }
    state.recWavBlob = null;
    state.recChunks = [];
    dom.recAudioPreview.removeAttribute("src");
    dom.recPreviewArea.classList.add("hidden");
    dom.recTimer.textContent = "00:00";
  }

  async function sendRecordedAudio() {
    hideAlert(dom.voiceAlert);
    if (!state.recWavBlob) {
      showAlert(dom.voiceAlert, "Önce bir ses kaydı oluşturun.");
      return;
    }
    const targetBoards = getSelectedOnlineBoardIds();
    if (targetBoards.length === 0) {
      showAlert(dom.voiceAlert, "Ses kaydını göndermek için en az bir açık tahta seçin.");
      return;
    }

    dom.recSendBtn.disabled = true;
    try {
      const recMode = getSelectedRecPlaybackMode();
      const params = new URLSearchParams({
        board_ids: targetBoards.join(","),
        chime: String(dom.voiceChimeCheckbox.checked),
        playback_mode: recMode,
      });
      const recName = dom.recNameInput.value.trim();
      if (recName) {
        params.set("name", recName);
      }

      const res = await fetch(`/api/voice/recordings?${params.toString()}`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "audio/wav" },
        body: state.recWavBlob,
      });
      const payload = await res.json().catch(() => null);
      if (!res.ok) {
        throw new Error((payload && payload.error) || `HTTP ${res.status}`);
      }

      if (payload && payload.clip) {
        state.recordings.unshift(payload.clip);
        if (state.recordings.length > 20) state.recordings.length = 20;
        renderRecordingHistory();
      }
      dom.recNameInput.value = "";
      showToast(
        recMode === "player"
          ? `Sesli mesaj oynatıcısı ${payload ? payload.sent_count : targetBoards.length} tahtada açıldı.`
          : `Ses kaydı ${payload ? payload.sent_count : targetBoards.length} tahtaya gönderildi.`,
        "success"
      );
    } catch (err) {
      showAlert(dom.voiceAlert, err.message || "Ses kaydı gönderilemedi.");
    } finally {
      dom.recSendBtn.disabled = false;
    }
  }

  async function replaySavedRecording(clip) {
    hideAlert(dom.voiceAlert);
    const targetBoards = getSelectedOnlineBoardIds();
    if (targetBoards.length === 0) {
      showAlert(dom.voiceAlert, "Tekrar çalmak için sol listeden en az bir açık tahta seçin.");
      return;
    }
    try {
      const recMode = getSelectedRecPlaybackMode();
      const res = await apiRequest(`/api/voice/recordings/${encodeURIComponent(clip.id)}/play`, {
        method: "POST",
        body: JSON.stringify({
          board_ids: targetBoards,
          chime: dom.voiceChimeCheckbox.checked,
          playback_mode: recMode,
        }),
      });
      showToast(
        recMode === "player"
          ? `"${clip.name}" ${res.sent_count} tahtada oynatıcı olarak açıldı.`
          : `"${clip.name}" ${res.sent_count} tahtada çalınıyor.`,
        "success"
      );
    } catch (err) {
      showAlert(dom.voiceAlert, err.message || "Kayıt çalınamadı.");
    }
  }

  async function deleteSavedRecording(clip) {
    hideAlert(dom.voiceAlert);
    try {
      await apiRequest(`/api/voice/recordings/${encodeURIComponent(clip.id)}`, {
        method: "DELETE",
      });
      state.recordings = state.recordings.filter((c) => c.id !== clip.id);
      renderRecordingHistory();
      showToast(`"${clip.name}" kaydı silindi.`, "info");
    } catch (err) {
      showAlert(dom.voiceAlert, err.message || "Kayıt silinemedi.");
    }
  }

  function renderRecordingHistory() {
    dom.recHistoryList.replaceChildren();
    if (!state.recordings || state.recordings.length === 0) {
      dom.recHistoryWrap.classList.add("hidden");
      return;
    }
    dom.recHistoryWrap.classList.remove("hidden");
    for (const clip of state.recordings.slice(0, 8)) {
      const wrap = document.createElement("div");
      wrap.className = "rec-history-item";

      const playBtn = document.createElement("button");
      playBtn.type = "button";
      playBtn.className = "rec-history-chip";
      playBtn.title = "Seçili açık tahtalarda tekrar çal";
      playBtn.textContent = `🔊 ${clip.name}`;
      playBtn.addEventListener("click", () => replaySavedRecording(clip));

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "rec-history-del-btn";
      delBtn.title = `"${clip.name}" kaydını sil`;
      delBtn.setAttribute("aria-label", `${clip.name} kaydını sil`);
      delBtn.textContent = "✕";
      delBtn.addEventListener("click", (e) => {
        e.stopPropagation();
        deleteSavedRecording(clip);
      });

      wrap.appendChild(playBtn);
      wrap.appendChild(delBtn);
      dom.recHistoryList.appendChild(wrap);
    }
  }

  /* ==================== MASAÜSTÜNE DOSYA GÖNDER ==================== */

  function formatFileSize(bytes) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
    return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
  }

  function renderFileSendUi() {
    const file =
      dom.desktopFileInput && dom.desktopFileInput.files
        ? dom.desktopFileInput.files[0]
        : null;
    const selectedCount = state.selectedBoardIds.size;

    if (file) {
      dom.desktopFileInfo.textContent = `${file.name} (${formatFileSize(file.size)})`;
    } else {
      dom.desktopFileInfo.textContent = "Dosya seçilmedi";
    }

    dom.sendDesktopFileBtn.disabled = !file || selectedCount === 0;

    if (selectedCount === 0) {
      dom.fileHint.textContent = "Sol listeden en az bir tahta seçin.";
    } else if (!file) {
      dom.fileHint.textContent = `${selectedCount} tahta seçili. Gönderilecek dosyayı seçin.`;
    } else {
      dom.fileHint.textContent = `"${file.name}" dosyası ${selectedCount} seçili tahtanın masaüstüne gönderilecek.`;
    }
  }

  async function handleSendDesktopFile() {
    hideAlert(dom.fileAlert);
    const file =
      dom.desktopFileInput && dom.desktopFileInput.files
        ? dom.desktopFileInput.files[0]
        : null;
    const boardIds = [...state.selectedBoardIds];

    if (!file || boardIds.length === 0) {
      showAlert(dom.fileAlert, "Dosya ve en az bir hedef tahta seçilmelidir.");
      return;
    }

    if (file.size > 100 * 1024 * 1024) {
      showAlert(dom.fileAlert, "Dosya boyutu 100 MB sınırını aşıyor.");
      return;
    }

    dom.sendDesktopFileBtn.disabled = true;
    dom.sendDesktopFileBtn.textContent = "Gönderiliyor...";

    try {
      const params = new URLSearchParams({
        board_ids: boardIds.join(","),
        file_name: file.name,
        overwrite: String(dom.desktopFileOverwrite.checked),
      });

      const res = await fetch(`/api/files/send?${params.toString()}`, {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/octet-stream" },
        body: file,
      });
      const payload = await res.json().catch(() => null);
      if (!res.ok) {
        throw new Error((payload && payload.error) || `HTTP ${res.status}`);
      }

      state.activeFileTransferId = payload.transfer_id;
      state.fileTransferResults.clear();

      for (const id of payload.sent_boards || []) {
        const board = state.boards.find((b) => b.id === id);
        state.fileTransferResults.set(id, {
          transfer_id: payload.transfer_id,
          board_id: id,
          board_name: board ? board.name : id,
          file_name: payload.file_name,
          ok: null,
          saved_path: null,
          error: null,
        });
      }
      for (const id of payload.offline_boards || []) {
        const board = state.boards.find((b) => b.id === id);
        state.fileTransferResults.set(id, {
          transfer_id: payload.transfer_id,
          board_id: id,
          board_name: board ? board.name : id,
          file_name: payload.file_name,
          ok: false,
          saved_path: null,
          error: "Tahta çevrimdışı",
        });
      }

      renderFileTransferResults();
      showToast(
        `"${payload.file_name}" ${payload.sent_count} açık tahtaya gönderildi.`,
        "success"
      );
    } catch (err) {
      showAlert(dom.fileAlert, err.message || "Dosya gönderilemedi.");
    } finally {
      dom.sendDesktopFileBtn.textContent = "📤 Masaüstüne Gönder";
      renderFileSendUi();
    }
  }

  function renderFileTransferResults() {
    const items = [...state.fileTransferResults.values()];
    if (items.length === 0) {
      dom.fileResultsWrap.classList.add("hidden");
      return;
    }
    dom.fileResultsWrap.classList.remove("hidden");

    const okCount = items.filter((i) => i.ok === true).length;
    const errCount = items.filter((i) => i.ok === false).length;
    dom.fileResultsSummary.textContent = `${okCount} başarılı • ${errCount} hatalı / toplam ${items.length}`;

    dom.fileResultsList.replaceChildren();
    for (const item of items) {
      const row = document.createElement("div");
      row.className = "file-result-row";

      const left = document.createElement("span");
      left.textContent = `${item.board_name} — ${item.file_name}`;

      const badge = document.createElement("span");
      if (item.ok === true) {
        badge.className = "badge badge-online";
        badge.textContent = "Masaüstüne kaydedildi";
        if (item.saved_path) badge.title = item.saved_path;
      } else if (item.ok === false) {
        badge.className = "badge badge-offline";
        badge.textContent = item.error || "Hata";
      } else {
        badge.className = "badge badge-neutral";
        badge.textContent = "Gönderiliyor...";
      }

      row.appendChild(left);
      row.appendChild(badge);
      dom.fileResultsList.appendChild(row);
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
    dom.deleteAnnouncementBtn.disabled = true;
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
    dom.deleteAnnouncementBtn.disabled = false;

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

  function removeAnnouncementLocally(id) {
    if (!id) return;
    const wasSelected = state.selectedAnnouncementId === id;
    state.announcements = state.announcements.filter((a) => a.id !== id);
    renderAnnouncementsList();
    if (wasSelected) {
      if (state.announcements.length > 0) {
        loadAnnouncementDetail(state.announcements[0].id);
      } else {
        clearAnnouncementDetail();
      }
    }
    apiRequest("/api/messages/recent")
      .then((recent) => {
        state.recentMessages = Array.isArray(recent) ? recent : [];
        renderRecentMessages();
      })
      .catch(() => {});
  }

  async function handleDeleteAnnouncement() {
    const id = state.selectedAnnouncementId;
    if (!id) return;
    const confirmed = window.confirm(
      "Bu duyuruyu ve tüm teslimat/cevap kayıtlarını kalıcı olarak silmek istediğinize emin misiniz?"
    );
    if (!confirmed) return;

    dom.deleteAnnouncementBtn.disabled = true;
    try {
      await apiRequest(`/api/announcements/${encodeURIComponent(id)}`, {
        method: "DELETE",
      });
      removeAnnouncementLocally(id);
      showToast("Duyuru silindi.", "success");
    } catch (err) {
      showToast(err.message || "Duyuru silinemedi.", "error");
      dom.deleteAnnouncementBtn.disabled = false;
    }
  }

  /* ==================== MODALLAR ==================== */

  function openModal(modalEl) {
    modalEl.classList.remove("hidden");
  }

  function closeModal(modalEl) {
    modalEl.classList.add("hidden");
    if (modalEl === dom.screenLightboxModal) {
      state.lightboxBoardId = null;
    }
  }

  function openRenameModal(board) {
    dom.renameBoardId.value = board.id;
    dom.renameBoardInput.value = board.name;
    syncGroupSelects();
    dom.renameBoardGroup.value = board.group_id || "";
    if (dom.renameBoardMac) dom.renameBoardMac.value = board.mac_address || "";
    if (dom.renameBoardBroadcast) dom.renameBoardBroadcast.value = board.broadcast_ip || "";
    if (dom.renameBoardSubnet) dom.renameBoardSubnet.value = board.subnet_cidr || "";
    hideAlert(dom.renameError);
    openModal(dom.renameModal);
    dom.renameBoardInput.focus();
    dom.renameBoardInput.select();
  }

  async function handleRenameSubmit(event) {
    event.preventDefault();
    const id = dom.renameBoardId.value;
    const name = dom.renameBoardInput.value.trim();
    const groupId = dom.renameBoardGroup.value || null;
    const macAddress = dom.renameBoardMac ? dom.renameBoardMac.value.trim() || null : null;
    const broadcastIp = dom.renameBoardBroadcast
      ? dom.renameBoardBroadcast.value.trim() || null
      : null;
    const subnetCidr = dom.renameBoardSubnet
      ? dom.renameBoardSubnet.value.trim() || null
      : null;

    if (!name) {
      showAlert(dom.renameError, "Sınıf / tahta adı boş olamaz.");
      return;
    }

    try {
      await apiRequest(`/api/boards/${encodeURIComponent(id)}`, {
        method: "PATCH",
        body: JSON.stringify({ name }),
      });
      await apiRequest(`/api/boards/${encodeURIComponent(id)}/group`, {
        method: "PATCH",
        body: JSON.stringify({ group_id: groupId }),
      });
      const updated = await apiRequest(
        `/api/boards/${encodeURIComponent(id)}/network`,
        {
          method: "PATCH",
          body: JSON.stringify({
            mac_address: macAddress,
            broadcast_ip: broadcastIp,
            subnet_cidr: subnetCidr,
          }),
        }
      );
      upsertBoard(updated);
      renderBoards();
      if (state.activeMainTab === "screens") {
        renderScreensGrid();
      }
      closeModal(dom.renameModal);
      showToast("Tahta bilgileri güncellendi.", "success");
    } catch (err) {
      showAlert(dom.renameError, err.message || "Tahta güncellenemedi.");
    }
  }

  /* ==================== VNC, WAKE-ON-LAN & CİHAZ KONTROLÜ ==================== */

  async function openVncTab(board, viewOnly = false) {
    if (!board || !board.online) {
      showToast("VNC bağlantısı yalnızca çevrimiçi tahtalar için açılabilir.", "error");
      return;
    }
    const win = window.open("about:blank", "_blank");
    if (!win) {
      showToast("Tarayıcı yeni sekme açılmasını engelledi. Lütfen açılır pencerelere izin verin.", "error");
      return;
    }
    try {
      const data = await apiRequest(
        `/api/boards/${encodeURIComponent(board.id)}/vnc/session`,
        {
          method: "POST",
          body: JSON.stringify({ view_only: Boolean(viewOnly) }),
        }
      );
      win.location.href = data.url;
    } catch (err) {
      try {
        win.close();
      } catch {
        // ignore
      }
      showToast(err.message || "VNC oturumu başlatılamadı.", "error");
    }
  }

  async function sendWolForBoards(boardIds) {
    const ids = [...new Set(boardIds)].filter(Boolean);
    if (ids.length === 0) {
      showToast("Uyandırmak için en az bir tahta seçin.", "error");
      return;
    }
    try {
      const data = await apiRequest("/api/boards/wol", {
        method: "POST",
        body: JSON.stringify({ board_ids: ids }),
      });
      const results = Array.isArray(data && data.results) ? data.results : [];
      let okCount = 0;
      let relayCount = 0;
      const errors = [];
      for (const r of results) {
        if (r.error) {
          errors.push(`${r.board_name}: ${r.error}`);
        } else {
          okCount++;
          if (r.relay_board_id) relayCount++;
        }
      }
      if (okCount > 0) {
        const relayNote =
          relayCount > 0
            ? ` (${relayCount} tahta için VLAN rölesi kullanıldı)`
            : " (sunucudan gönderildi; aynı VLAN'da açık röle tahta bulunamadı)";
        showToast(`${okCount} tahtaya uyandırma paketi gönderildi${relayNote}.`, "success");
      }
      for (const errMsg of errors.slice(0, 3)) {
        showToast(errMsg, "error");
      }
    } catch (err) {
      showToast(err.message || "Wake-on-LAN gönderilemedi.", "error");
    }
  }

  function updateDeviceControlModalVisibility() {
    if (!dom.dcActionSelect) return;
    const action = dom.dcActionSelect.value;
    const hasDelay = action === "shutdown" || action === "reboot";
    if (dom.dcDelayWrap) dom.dcDelayWrap.classList.toggle("hidden", !hasDelay);
    if (dom.dcMessageWrap) dom.dcMessageWrap.classList.toggle("hidden", !hasDelay);
  }

  function openDeviceControlModal(boardIds, initialAction = "shutdown") {
    const ids = [...new Set(boardIds)].filter(Boolean);
    if (ids.length === 0) {
      showToast("Cihaz kontrolü için en az bir tahta seçin.", "error");
      return;
    }
    state.dcTargetBoardIds = ids;
    const names = ids
      .map((id) => {
        const b = state.boards.find((x) => x.id === id);
        return b ? b.name : id;
      })
      .slice(0, 5);
    const extra = ids.length > 5 ? ` ve +${ids.length - 5} tahta` : "";
    dom.dcTargetSummary.textContent = `Hedef (${ids.length} tahta): ${names.join(", ")}${extra}`;
    dom.dcActionSelect.value = initialAction;
    dom.dcDelaySelect.value = initialAction === "shutdown" || initialAction === "reboot" ? "30" : "0";
    dom.dcMessageInput.value = "";
    hideAlert(dom.dcError);
    updateDeviceControlModalVisibility();
    openModal(dom.deviceControlModal);
  }

  async function handleDeviceControlSubmit(event) {
    event.preventDefault();
    hideAlert(dom.dcError);
    const boardIds = state.dcTargetBoardIds || [];
    if (boardIds.length === 0) return;

    const action = dom.dcActionSelect.value;
    const hasDelay = action === "shutdown" || action === "reboot";
    const delaySecs = hasDelay ? Number(dom.dcDelaySelect.value) || 0 : 0;
    const message = hasDelay ? dom.dcMessageInput.value.trim() || null : null;

    dom.dcSubmitBtn.disabled = true;
    try {
      const data = await apiRequest("/api/boards/control", {
        method: "POST",
        body: JSON.stringify({
          board_ids: boardIds,
          action,
          delay_secs: delaySecs,
          message,
        }),
      });
      closeModal(dom.deviceControlModal);
      const sent = (data.sent_boards || []).length;
      const offline = (data.offline_boards || []).length;
      const label = DEVICE_ACTION_LABELS[action] || action;
      if (sent > 0) {
        showToast(
          `"${label}" komutu ${sent} açık tahtaya gönderildi${
            offline > 0 ? ` (${offline} çevrimdışı atlandı)` : ""
          }.`,
          "success"
        );
      } else {
        showToast("Seçili tahtaların hiçbiri çevrimiçi değil.", "error");
      }
    } catch (err) {
      showAlert(dom.dcError, err.message || "Cihaz kontrol komutu gönderilemedi.");
    } finally {
      dom.dcSubmitBtn.disabled = false;
    }
  }

  /* ==================== BİLGİSAYAR GRUPLARI ==================== */

  function populateGroupSelect(selectEl, includeAllAndUngrouped, currentValue) {
    if (!selectEl) return;
    selectEl.replaceChildren();

    if (includeAllAndUngrouped) {
      const allOpt = document.createElement("option");
      allOpt.value = "__all__";
      allOpt.textContent = "Tüm Gruplar";
      selectEl.appendChild(allOpt);

      const unOpt = document.createElement("option");
      unOpt.value = "__ungrouped__";
      unOpt.textContent = "Grupsuz";
      selectEl.appendChild(unOpt);
    } else {
      const noneOpt = document.createElement("option");
      noneOpt.value = "";
      noneOpt.textContent = "Grupsuz";
      selectEl.appendChild(noneOpt);
    }

    for (const grp of state.groups) {
      const opt = document.createElement("option");
      opt.value = grp.id;
      opt.textContent = grp.name;
      selectEl.appendChild(opt);
    }

    if (
      currentValue !== undefined &&
      [...selectEl.options].some((o) => o.value === currentValue)
    ) {
      selectEl.value = currentValue;
    }
  }

  function syncGroupSelects() {
    populateGroupSelect(dom.boardGroupFilter, true, state.boardGroupFilter);
    populateGroupSelect(dom.screensGroupFilter, true, state.screensGroupFilter);
    populateGroupSelect(
      dom.bulkAssignGroupSelect,
      false,
      dom.bulkAssignGroupSelect ? dom.bulkAssignGroupSelect.value : ""
    );
    populateGroupSelect(
      dom.renameBoardGroup,
      false,
      dom.renameBoardGroup ? dom.renameBoardGroup.value : ""
    );
  }

  function openGroupsModal() {
    hideAlert(dom.groupsError);
    dom.groupNameInput.value = "";
    renderGroupsManageList();
    openModal(dom.groupsModal);
    dom.groupNameInput.focus();
  }

  function renderGroupsManageList() {
    if (!dom.groupsManageList) return;
    dom.groupsManageList.replaceChildren();

    if (state.groups.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz grup oluşturulmadı. Yukarıdan yeni grup ekleyebilirsiniz.";
      dom.groupsManageList.appendChild(empty);
      return;
    }

    for (const grp of state.groups) {
      const count = state.boards.filter((b) => b.group_id === grp.id).length;
      const row = document.createElement("div");
      row.className = "group-manage-row";

      const colorInput = document.createElement("input");
      colorInput.type = "color";
      colorInput.className = "color-picker-input";
      colorInput.value = grp.color || "#2563eb";

      const nameInput = document.createElement("input");
      nameInput.type = "text";
      nameInput.maxLength = 60;
      nameInput.value = grp.name;

      const countTag = document.createElement("span");
      countTag.className = "group-count-tag";
      countTag.textContent = `${count} tahta`;

      const saveBtn = document.createElement("button");
      saveBtn.type = "button";
      saveBtn.className = "btn btn-secondary btn-sm";
      saveBtn.textContent = "Kaydet";
      saveBtn.addEventListener("click", async () => {
        hideAlert(dom.groupsError);
        const newName = nameInput.value.trim();
        if (!newName) {
          showAlert(dom.groupsError, "Grup adı boş olamaz.");
          return;
        }
        try {
          await apiRequest(`/api/groups/${encodeURIComponent(grp.id)}`, {
            method: "PATCH",
            body: JSON.stringify({ name: newName, color: colorInput.value }),
          });
          const [freshGroups, freshBoards] = await Promise.all([
            apiRequest("/api/groups"),
            apiRequest("/api/boards"),
          ]);
          state.groups = Array.isArray(freshGroups) ? freshGroups : [];
          state.boards = Array.isArray(freshBoards) ? freshBoards : [];
          syncGroupSelects();
          renderGroupsManageList();
          renderBoards();
          if (state.activeMainTab === "screens") renderScreensGrid();
          showToast("Grup güncellendi.", "success");
        } catch (err) {
          showAlert(dom.groupsError, err.message || "Grup güncellenemedi.");
        }
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-ghost btn-sm";
      delBtn.title = "Grubu sil (tahtalar Grupsuz olur)";
      delBtn.textContent = "🗑️";
      delBtn.addEventListener("click", async () => {
        hideAlert(dom.groupsError);
        try {
          await apiRequest(`/api/groups/${encodeURIComponent(grp.id)}`, {
            method: "DELETE",
          });
          const [freshGroups, freshBoards] = await Promise.all([
            apiRequest("/api/groups"),
            apiRequest("/api/boards"),
          ]);
          state.groups = Array.isArray(freshGroups) ? freshGroups : [];
          state.boards = Array.isArray(freshBoards) ? freshBoards : [];
          if (state.boardGroupFilter === grp.id) state.boardGroupFilter = "__all__";
          if (state.screensGroupFilter === grp.id) state.screensGroupFilter = "__all__";
          syncGroupSelects();
          renderGroupsManageList();
          renderBoards();
          if (state.activeMainTab === "screens") renderScreensGrid();
          showToast(`"${grp.name}" grubu silindi.`, "info");
        } catch (err) {
          showAlert(dom.groupsError, err.message || "Grup silinemedi.");
        }
      });

      row.appendChild(colorInput);
      row.appendChild(nameInput);
      row.appendChild(countTag);
      row.appendChild(saveBtn);
      row.appendChild(delBtn);
      dom.groupsManageList.appendChild(row);
    }
  }

  async function handleCreateGroup(event) {
    event.preventDefault();
    hideAlert(dom.groupsError);
    const name = dom.groupNameInput.value.trim();
    const color = dom.groupColorInput.value || "#2563eb";
    if (!name) {
      showAlert(dom.groupsError, "Grup adı boş olamaz.");
      return;
    }

    try {
      await apiRequest("/api/groups", {
        method: "POST",
        body: JSON.stringify({ name, color }),
      });
      dom.groupNameInput.value = "";
      const freshGroups = await apiRequest("/api/groups");
      state.groups = Array.isArray(freshGroups) ? freshGroups : [];
      syncGroupSelects();
      renderGroupsManageList();
      showToast(`"${name}" grubu oluşturuldu.`, "success");
    } catch (err) {
      showAlert(dom.groupsError, err.message || "Grup oluşturulamadı.");
    }
  }

  async function handleBulkAssignGroup() {
    const ids = [...state.selectedBoardIds];
    if (ids.length === 0) return;
    const groupId = dom.bulkAssignGroupSelect.value || null;

    dom.bulkAssignGroupBtn.disabled = true;
    try {
      const updated = await apiRequest("/api/boards/assign-group", {
        method: "POST",
        body: JSON.stringify({ board_ids: ids, group_id: groupId }),
      });
      if (Array.isArray(updated)) {
        for (const b of updated) upsertBoard(b);
      }
      renderBoards();
      if (state.activeMainTab === "screens") renderScreensGrid();
      showToast(`${ids.length} tahtanın grubu güncellendi.`, "success");
    } catch (err) {
      showToast(err.message || "Grup atanamadı.", "error");
    } finally {
      dom.bulkAssignGroupBtn.disabled = false;
    }
  }

  /* ==================== EKRAN ÖNİZLEME SEKMESİ ==================== */

  const PAGE_META = {
    messages: {
      title: "Mesajlar",
      subtitle: "Tahtaların ekranında açılır pencereyle mesaj gönderin; öğretmenlerin cevaplarını görün.",
    },
    voice: {
      title: "Sesli Anons",
      subtitle: "Seçili çevrimiçi tahtaların hoparlörlerinden canlı anons yapın veya ses kaydı gönderin.",
    },
    screens: {
      title: "Sınıf Görünümü",
      subtitle: "Açık tahtaların ekranlarını tek bakışta görün. Kartlara tıklayarak büyütün veya VNC ile bağlanın.",
    },
    signage: {
      title: "Duyuru Panosu",
      subtitle: "Okul duyurularını kilit ekranında yayınlayın; teneffüslerde tam ekran slayt, video ve kayan yazı gösterin.",
    },
    tools: {
      title: "Araçlar",
      subtitle: "Seçili tahtaların masaüstüne dosya gönderin ve aktarım durumunu takip edin.",
    },
    power: {
      title: "Güç ve Uzaktan Erişim",
      subtitle: "Kapatma, yeniden başlatma, oturum kilitleme, Wake-on-LAN ve VNC uzaktan erişim işlemleri.",
    },
  };

  function switchPage(page) {
    const valid = Object.prototype.hasOwnProperty.call(PAGE_META, page)
      ? page
      : "messages";
    state.activePage = valid;
    state.activeMainTab = valid;

    for (const btn of document.querySelectorAll("[data-page]")) {
      const active = btn.getAttribute("data-page") === valid;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
    }

    const sections = {
      messages: dom.pageMessages,
      voice: dom.pageVoice,
      screens: dom.pageScreens,
      signage: dom.pageSignage,
      tools: dom.pageTools,
      power: dom.pagePower,
    };
    for (const [key, el] of Object.entries(sections)) {
      if (el) {
        el.classList.toggle("hidden", key !== valid);
      }
    }

    const meta = PAGE_META[valid];
    if (dom.pageTitle) dom.pageTitle.textContent = meta.title;
    if (dom.pageSubtitle) dom.pageSubtitle.textContent = meta.subtitle;

    if (valid === "screens") {
      renderScreensGrid();
      updateScreensToggleUi();
    } else {
      stopScreensPreview();
    }

    if (valid === "signage") {
      syncSignageTargetSelects();
      loadSignageOverview();
    } else if (valid === "voice") {
      refreshMicrophoneList(false);
      renderVoiceUi();
    } else if (valid === "tools") {
      renderFileSendUi();
    }
  }

  function switchMainTab(tab) {
    if (tab === "screens") {
      switchPage("screens");
    } else if (tab === "signage") {
      switchPage("signage");
    } else {
      switchPage("messages");
    }
  }

  /* ==================== PANO & TENEFFÜS SEKMESİ ==================== */

  function parseTargetSelectValue(val) {
    if (!val || val === "all") return { target_type: "all", target_id: null };
    if (val.startsWith("group:")) {
      return { target_type: "group", target_id: val.slice(6) };
    }
    if (val.startsWith("board:")) {
      return { target_type: "board", target_id: val.slice(6) };
    }
    return { target_type: "all", target_id: null };
  }

  function formatTargetLabel(targetType, targetId) {
    if (targetType === "group" && targetId) {
      const grp = state.groups.find((g) => g.id === targetId);
      return grp ? `Grup: ${grp.name}` : "Grup";
    }
    if (targetType === "board" && targetId) {
      const b = state.boards.find((x) => x.id === targetId);
      return b ? `Tahta: ${b.name}` : "Tahta";
    }
    return "Tüm Tahtalar";
  }

  function syncSignageTargetSelects() {
    const selects = [
      dom.manualBreakTarget,
      dom.lsTarget,
      dom.schTarget,
      dom.bmTarget,
      dom.tkTarget,
    ].filter(Boolean);

    for (const sel of selects) {
      const prev = sel.value || "all";
      sel.replaceChildren();
      const allOpt = document.createElement("option");
      allOpt.value = "all";
      allOpt.textContent = "Tüm Tahtalar";
      sel.appendChild(allOpt);

      if (state.groups.length > 0) {
        const og = document.createElement("optgroup");
        og.label = "Gruplar";
        for (const g of state.groups) {
          const opt = document.createElement("option");
          opt.value = `group:${g.id}`;
          opt.textContent = `📁 ${g.name}`;
          og.appendChild(opt);
        }
        sel.appendChild(og);
      }

      if (state.boards.length > 0) {
        const ob = document.createElement("optgroup");
        ob.label = "Tahtalar";
        for (const b of sortBoards(state.boards)) {
          const opt = document.createElement("option");
          opt.value = `board:${b.id}`;
          opt.textContent = `🖥️ ${b.name}`;
          ob.appendChild(opt);
        }
        sel.appendChild(ob);
      }

      sel.value = [...sel.options].some((o) => o.value === prev) ? prev : "all";
    }
  }

  function switchSignageTab(tab) {
    state.activeSignageTab = tab;
    for (const btn of document.querySelectorAll("[data-signage-tab]")) {
      const active = btn.getAttribute("data-signage-tab") === tab;
      btn.classList.toggle("active", active);
      btn.setAttribute("aria-selected", String(active));
    }
    for (const name of ["lockscreen", "breaks", "tickers"]) {
      const pane = document.getElementById(`signage-pane-${name}`);
      if (pane) pane.classList.toggle("hidden", name !== tab);
    }
  }

  function formatDaysMask(mask) {
    const names = ["Pzt", "Sal", "Çar", "Per", "Cum", "Cmt", "Paz"];
    if (mask === 31) return "Hafta İçi";
    if (mask === 127) return "Her Gün";
    return names.filter((_, i) => (mask & (1 << i)) !== 0).join(", ") || "-";
  }

  function dateRangeStatusBadge(startsAt, endsAt, enabled) {
    if (!enabled) return { text: "Pasif", cls: "pill-muted" };
    const now = Date.now();
    if (startsAt) {
      const s = Date.parse(startsAt);
      if (!Number.isNaN(s) && now < s) return { text: "Planlandı", cls: "pill-info" };
    }
    if (endsAt) {
      const e = Date.parse(endsAt);
      if (!Number.isNaN(e) && now > e) return { text: "Süresi Doldu", cls: "pill-danger" };
    }
    return { text: "Aktif", cls: "pill-success" };
  }

  function formatDateRangeText(startsAt, endsAt) {
    if (!startsAt && !endsAt) return "Süresiz (Her zaman)";
    const fmt = (v) => (v ? v.replace("T", " ").slice(0, 16) : "—");
    return `${fmt(startsAt)} → ${fmt(endsAt)}`;
  }

  async function loadSignageOverview() {
    try {
      const data = await apiRequest("/api/signage/overview");
      state.signage = {
        settings: data.settings || null,
        lockscreen_posters: Array.isArray(data.lockscreen_posters) ? data.lockscreen_posters : [],
        break_schedules: Array.isArray(data.break_schedules) ? data.break_schedules : [],
        break_media: Array.isArray(data.break_media) ? data.break_media : [],
        tickers: Array.isArray(data.tickers) ? data.tickers : [],
        manual_override: data.manual_override || null,
        board_statuses: Array.isArray(data.board_statuses) ? data.board_statuses : [],
        capabilities: data.capabilities || { pdf_converter: null, office_converter: null },
      };
      renderSignageAll();
    } catch (err) {
      showToast(err.message || "Pano verileri yüklenemedi.", "error");
    }
  }

  function renderSignageAll() {
    syncSignageTargetSelects();
    renderManualBreakUi();
    renderSignageCapabilities();
    renderLockscreenPosters();
    renderSignageBoardStatuses();
    renderBreakSchedules();
    renderBreakMediaList();
    renderTickersList();
  }

  function renderManualBreakUi() {
    const ov = state.signage.manual_override;
    const active = Boolean(ov && ov.active);
    dom.manualBreakStopBtn.classList.toggle("hidden", !active);
    if (active) {
      const endStr = ov.ends_at_utc ? formatTimeShort(ov.ends_at_utc) : "";
      const targetStr = formatTargetLabel(ov.target_type, ov.target_id);
      dom.manualBreakStatus.textContent = `🟢 Manuel Teneffüs Panosu yayında (${targetStr}) — Bitiş: ${endStr}`;
      dom.manualBreakStatus.classList.remove("hidden");
    } else {
      dom.manualBreakStatus.classList.add("hidden");
    }
  }

  function renderSignageCapabilities() {
    if (!dom.signageCapsBadges) return;
    const caps = state.signage.capabilities || {};
    dom.signageCapsBadges.replaceChildren();

    const pdfBadge = document.createElement("span");
    pdfBadge.className = `pill ${caps.pdf_converter ? "pill-success" : "pill-danger"}`;
    pdfBadge.textContent = caps.pdf_converter ? "PDF: Hazır" : "PDF: pdftoppm yok";
    dom.signageCapsBadges.appendChild(pdfBadge);

    const offBadge = document.createElement("span");
    offBadge.className = `pill ${caps.office_converter ? "pill-success" : "pill-muted"}`;
    offBadge.textContent = caps.office_converter
      ? "PPTX/ODP: Hazır"
      : "PPTX/ODP: LibreOffice gerekli";
    offBadge.title = caps.office_converter
      ? caps.office_converter
      : "PPTX/ODP yüklemek için sunucuya LibreOffice (soffice) kurun veya PDF yükleyin.";
    dom.signageCapsBadges.appendChild(offBadge);
  }

  function renderLockscreenPosters() {
    const list = state.signage.lockscreen_posters || [];
    dom.lsCountBadge.textContent = `${list.length} görsel`;
    dom.lockscreenPostersList.replaceChildren();

    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz kilit ekranı duyuru görseli eklenmedi.";
      dom.lockscreenPostersList.appendChild(empty);
      return;
    }

    for (const p of list) {
      const card = document.createElement("div");
      card.className = `signage-card${p.enabled ? "" : " disabled"}`;

      const thumb = document.createElement("div");
      thumb.className = "signage-card-thumb";
      const img = document.createElement("img");
      img.src = `/api/signage/lockscreen/${encodeURIComponent(p.id)}/preview`;
      img.alt = p.title;
      thumb.appendChild(img);

      const body = document.createElement("div");
      body.className = "signage-card-body";

      const titleRow = document.createElement("div");
      titleRow.style.display = "flex";
      titleRow.style.justifyContent = "space-between";
      titleRow.style.gap = "6px";
      const title = document.createElement("div");
      title.className = "signage-card-title";
      title.textContent = p.title;
      const badgeInfo = dateRangeStatusBadge(p.starts_at, p.ends_at, p.enabled);
      const badge = document.createElement("span");
      badge.className = `pill ${badgeInfo.cls}`;
      badge.textContent = badgeInfo.text;
      titleRow.append(title, badge);

      const meta = document.createElement("div");
      meta.className = "signage-card-meta";
      meta.innerHTML = `
        <span>📅 ${escapeHtml(formatDateRangeText(p.starts_at, p.ends_at))}</span>
        <span>🎯 ${escapeHtml(formatTargetLabel(p.target_type, p.target_id))} • Öncelik: ${p.priority}</span>
      `;

      const actions = document.createElement("div");
      actions.className = "signage-card-actions";
      const toggleBtn = document.createElement("button");
      toggleBtn.type = "button";
      toggleBtn.className = "btn btn-secondary btn-xs";
      toggleBtn.textContent = p.enabled ? "Pasif Yap" : "Aktif Yap";
      toggleBtn.addEventListener("click", async () => {
        try {
          await apiRequest(`/api/signage/lockscreen/${encodeURIComponent(p.id)}`, {
            method: "PATCH",
            body: JSON.stringify({ enabled: !p.enabled }),
          });
          await loadSignageOverview();
        } catch (err) {
          showToast(err.message || "Güncellenemedi.", "error");
        }
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-danger btn-xs";
      delBtn.textContent = "Sil";
      delBtn.addEventListener("click", async () => {
        if (!window.confirm(`"${p.title}" görselini silmek istiyor musunuz?`)) return;
        try {
          await apiRequest(`/api/signage/lockscreen/${encodeURIComponent(p.id)}`, {
            method: "DELETE",
          });
          await loadSignageOverview();
          showToast("Kilit ekranı görseli silindi.", "success");
        } catch (err) {
          showToast(err.message || "Silinemedi.", "error");
        }
      });

      actions.append(toggleBtn, delBtn);
      body.append(titleRow, meta, actions);
      card.append(thumb, body);
      dom.lockscreenPostersList.appendChild(card);
    }
  }

  function renderSignageBoardStatuses() {
    if (!dom.signageBoardStatuses) return;
    const list = state.signage.board_statuses || [];
    dom.signageBoardStatuses.replaceChildren();
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "muted-text";
      empty.textContent = "Henüz tahtalardan pano senkronizasyon raporu gelmedi.";
      dom.signageBoardStatuses.appendChild(empty);
      return;
    }

    for (const st of list) {
      const row = document.createElement("div");
      row.className = "board-sig-row";
      const left = document.createElement("div");
      left.innerHTML = `<strong>${escapeHtml(st.board_name)}</strong>`;
      const right = document.createElement("div");
      right.style.display = "flex";
      right.style.gap = "8px";
      right.style.flexWrap = "wrap";

      if (st.lockscreen_error) {
        const errSpan = document.createElement("span");
        errSpan.className = "pill pill-danger";
        errSpan.textContent = `🔒 ${st.lockscreen_error}`;
        right.appendChild(errSpan);
      } else if (st.lockscreen_active_id) {
        const okSpan = document.createElement("span");
        okSpan.className = "pill pill-success";
        okSpan.textContent = "🔒 Kilit Görseli Aktif";
        right.appendChild(okSpan);
      } else {
        const defSpan = document.createElement("span");
        defSpan.className = "pill pill-muted";
        defSpan.textContent = "🔒 Varsayılan";
        right.appendChild(defSpan);
      }

      if (st.break_board_error) {
        const bErr = document.createElement("span");
        bErr.className = "pill pill-danger";
        bErr.textContent = `⏱️ ${st.break_board_error}`;
        right.appendChild(bErr);
      } else if (st.break_board_active) {
        const bAct = document.createElement("span");
        bAct.className = "pill pill-info";
        bAct.textContent = "⏱️ Teneffüs Panosu Açık";
        right.appendChild(bAct);
      }

      row.append(left, right);
      dom.signageBoardStatuses.appendChild(row);
    }
  }

  function renderBreakSchedules() {
    const list = state.signage.break_schedules || [];
    dom.schedulesList.replaceChildren();
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz teneffüs saati tanımlanmadı. Yukarıdan ekleyin veya 'Örnek Program Ekle'ye basın.";
      dom.schedulesList.appendChild(empty);
      return;
    }

    for (const s of list) {
      const row = document.createElement("div");
      row.className = `schedule-row${s.enabled ? "" : " disabled"}`;

      const left = document.createElement("div");
      left.innerHTML = `
        <div><strong>${escapeHtml(s.label)}</strong> <span class="schedule-time-pill">${escapeHtml(s.start_time)} – ${escapeHtml(s.end_time)}</span></div>
        <div class="muted-text" style="font-size:11.5px;margin-top:2px;">${escapeHtml(formatDaysMask(s.days_mask))} • ${escapeHtml(formatTargetLabel(s.target_type, s.target_id))}</div>
      `;

      const actions = document.createElement("div");
      actions.style.display = "flex";
      actions.style.gap = "6px";

      const toggleBtn = document.createElement("button");
      toggleBtn.type = "button";
      toggleBtn.className = "btn btn-secondary btn-xs";
      toggleBtn.textContent = s.enabled ? "Kapat" : "Aç";
      toggleBtn.addEventListener("click", async () => {
        try {
          await apiRequest(`/api/signage/schedules/${encodeURIComponent(s.id)}`, {
            method: "PATCH",
            body: JSON.stringify({ enabled: !s.enabled }),
          });
          await loadSignageOverview();
        } catch (err) {
          showToast(err.message || "Güncellenemedi.", "error");
        }
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-danger btn-xs";
      delBtn.textContent = "Sil";
      delBtn.addEventListener("click", async () => {
        try {
          await apiRequest(`/api/signage/schedules/${encodeURIComponent(s.id)}`, {
            method: "DELETE",
          });
          await loadSignageOverview();
        } catch (err) {
          showToast(err.message || "Silinemedi.", "error");
        }
      });

      actions.append(toggleBtn, delBtn);
      row.append(left, actions);
      dom.schedulesList.appendChild(row);
    }
  }

  function renderBreakMediaList() {
    const list = state.signage.break_media || [];
    dom.breakMediaList.replaceChildren();
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz teneffüs panosu medyası eklenmedi (Resim, Video, PDF, PPTX, ODP).";
      dom.breakMediaList.appendChild(empty);
      return;
    }

    list.forEach((m, index) => {
      const card = document.createElement("div");
      card.className = `signage-card${m.enabled ? "" : " disabled"}`;

      const thumb = document.createElement("div");
      thumb.className = "signage-card-thumb";
      if (m.media_type === "video") {
        const vid = document.createElement("video");
        vid.src = `/api/signage/media/${encodeURIComponent(m.id)}/preview`;
        vid.muted = true;
        vid.preload = "metadata";
        thumb.appendChild(vid);
      } else {
        const img = document.createElement("img");
        img.src = `/api/signage/media/${encodeURIComponent(m.id)}/preview`;
        img.alt = m.title;
        thumb.appendChild(img);
      }

      const body = document.createElement("div");
      body.className = "signage-card-body";

      const typeLabel =
        m.media_type === "video"
          ? "🎬 Video"
          : m.media_type === "presentation"
          ? `📊 Sunum (${m.slide_count} slayt)`
          : "🖼️ Resim";

      const title = document.createElement("div");
      title.className = "signage-card-title";
      title.textContent = m.title;

      const meta = document.createElement("div");
      meta.className = "signage-card-meta";
      meta.innerHTML = `
        <span>${escapeHtml(typeLabel)} • ${m.media_type === "video" ? "Doğal süre" : `${m.duration_secs} sn`}</span>
        <span>🎯 ${escapeHtml(formatTargetLabel(m.target_type, m.target_id))}</span>
        <span>📅 ${escapeHtml(formatDateRangeText(m.starts_at, m.ends_at))}</span>
      `;

      const actions = document.createElement("div");
      actions.className = "signage-card-actions";

      const moveWrap = document.createElement("div");
      moveWrap.style.display = "flex";
      moveWrap.style.gap = "4px";
      const upBtn = document.createElement("button");
      upBtn.type = "button";
      upBtn.className = "btn btn-ghost btn-xs";
      upBtn.textContent = "↑";
      upBtn.disabled = index === 0;
      upBtn.addEventListener("click", async () => {
        await apiRequest(`/api/signage/media/${encodeURIComponent(m.id)}`, {
          method: "PATCH",
          body: JSON.stringify({ sort_order: m.sort_order - 15 }),
        });
        await loadSignageOverview();
      });
      const downBtn = document.createElement("button");
      downBtn.type = "button";
      downBtn.className = "btn btn-ghost btn-xs";
      downBtn.textContent = "↓";
      downBtn.disabled = index === list.length - 1;
      downBtn.addEventListener("click", async () => {
        await apiRequest(`/api/signage/media/${encodeURIComponent(m.id)}`, {
          method: "PATCH",
          body: JSON.stringify({ sort_order: m.sort_order + 15 }),
        });
        await loadSignageOverview();
      });
      moveWrap.append(upBtn, downBtn);

      const rightWrap = document.createElement("div");
      rightWrap.style.display = "flex";
      rightWrap.style.gap = "4px";
      const toggleBtn = document.createElement("button");
      toggleBtn.type = "button";
      toggleBtn.className = "btn btn-secondary btn-xs";
      toggleBtn.textContent = m.enabled ? "Pasif" : "Aktif";
      toggleBtn.addEventListener("click", async () => {
        await apiRequest(`/api/signage/media/${encodeURIComponent(m.id)}`, {
          method: "PATCH",
          body: JSON.stringify({ enabled: !m.enabled }),
        });
        await loadSignageOverview();
      });
      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-danger btn-xs";
      delBtn.textContent = "Sil";
      delBtn.addEventListener("click", async () => {
        if (!window.confirm(`"${m.title}" medyasını silmek istiyor musunuz?`)) return;
        await apiRequest(`/api/signage/media/${encodeURIComponent(m.id)}`, {
          method: "DELETE",
        });
        await loadSignageOverview();
        showToast("Medya silindi.", "success");
      });
      rightWrap.append(toggleBtn, delBtn);

      actions.append(moveWrap, rightWrap);
      body.append(title, meta, actions);
      card.append(thumb, body);
      dom.breakMediaList.appendChild(card);
    });
  }

  function renderTickersList() {
    const list = state.signage.tickers || [];
    dom.tkCountBadge.textContent = `${list.length} duyuru`;
    dom.tickersList.replaceChildren();
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = "Henüz kayan duyuru eklenmedi.";
      dom.tickersList.appendChild(empty);
      return;
    }

    for (const t of list) {
      const row = document.createElement("div");
      row.className = `ticker-row${t.enabled ? "" : " disabled"}`;
      const left = document.createElement("div");
      left.innerHTML = `
        <div><strong>${escapeHtml(t.text)}</strong></div>
        <div class="muted-text" style="font-size:11.5px;margin-top:3px;">
          🎯 ${escapeHtml(formatTargetLabel(t.target_type, t.target_id))} • 📅 ${escapeHtml(formatDateRangeText(t.starts_at, t.ends_at))}
        </div>
      `;

      const actions = document.createElement("div");
      actions.style.display = "flex";
      actions.style.gap = "6px";
      actions.style.flexShrink = "0";

      const toggleBtn = document.createElement("button");
      toggleBtn.type = "button";
      toggleBtn.className = "btn btn-secondary btn-xs";
      toggleBtn.textContent = t.enabled ? "Pasif" : "Aktif";
      toggleBtn.addEventListener("click", async () => {
        await apiRequest(`/api/signage/tickers/${encodeURIComponent(t.id)}`, {
          method: "PATCH",
          body: JSON.stringify({ enabled: !t.enabled }),
        });
        await loadSignageOverview();
      });

      const delBtn = document.createElement("button");
      delBtn.type = "button";
      delBtn.className = "btn btn-danger btn-xs";
      delBtn.textContent = "Sil";
      delBtn.addEventListener("click", async () => {
        await apiRequest(`/api/signage/tickers/${encodeURIComponent(t.id)}`, {
          method: "DELETE",
        });
        await loadSignageOverview();
      });

      actions.append(toggleBtn, delBtn);
      row.append(left, actions);
      dom.tickersList.appendChild(row);
    }
  }

  function openSignageSettingsModal() {
    const s = state.signage.settings || {};
    document.getElementById("set-school-name").value = s.school_name || "ETAP Akıllı Tahta Panosu";
    document.getElementById("set-theme").value = s.theme || "dark";
    document.getElementById("set-ticker-speed").value = s.ticker_speed || "normal";
    document.getElementById("set-lockscreen-enabled").checked = s.lockscreen_enabled !== false;
    document.getElementById("set-break-enabled").checked = s.break_board_enabled !== false;
    document.getElementById("set-show-clock").checked = s.show_clock !== false;
    document.getElementById("set-show-countdown").checked = s.show_countdown !== false;
    document.getElementById("set-video-muted").checked = s.video_muted !== false;
    document.getElementById("set-allow-dismiss").checked = s.allow_teacher_dismiss !== false;
    openModal(dom.signageSettingsModal);
  }

  function getScreenPreviewBoards() {
    let list = getFilteredBoards(state.screensGroupFilter);
    if (state.screensOnlineOnly) {
      list = list.filter((b) => b.online);
    }
    return list;
  }

  function updateScreensToggleUi() {
    if (!dom.screensToggleBtn) return;
    if (state.screensRunning) {
      dom.screensToggleBtn.textContent = "⏹️ Önizlemeyi Durdur";
      dom.screensToggleBtn.classList.remove("btn-primary");
      dom.screensToggleBtn.classList.add("btn-danger");
    } else {
      dom.screensToggleBtn.textContent = "▶️ Önizlemeyi Başlat";
      dom.screensToggleBtn.classList.remove("btn-danger");
      dom.screensToggleBtn.classList.add("btn-primary");
    }
  }

  function stopScreensTimer() {
    if (state.screensTimer) {
      window.clearInterval(state.screensTimer);
      state.screensTimer = null;
    }
  }

  function startScreensPreview() {
    state.screensRunning = true;
    updateScreensToggleUi();
    requestVisibleScreenshots(true);
    restartScreensTimer();
  }

  function stopScreensPreview() {
    state.screensRunning = false;
    stopScreensTimer();
    updateScreensToggleUi();
  }

  function restartScreensTimer() {
    stopScreensTimer();
    if (!state.screensRunning || state.activeMainTab !== "screens") return;
    const secs = state.screensIntervalSecs;
    if (!secs || secs <= 0) return;

    state.screensTimer = window.setInterval(() => {
      if (state.screensRunning && state.activeMainTab === "screens" && !document.hidden) {
        requestVisibleScreenshots(false);
      }
    }, secs * 1000);
  }

  async function requestVisibleScreenshots(force) {
    const boards = getScreenPreviewBoards().filter((b) => b.online);
    if (boards.length === 0) return;

    try {
      await apiRequest("/api/screenshots/request", {
        method: "POST",
        body: JSON.stringify({
          board_ids: boards.map((b) => b.id),
          max_width: 640,
          quality: 65,
          force: Boolean(force),
        }),
      });
      dom.screensLastRefresh.textContent = `Son istek: ${formatTimeShort(
        new Date().toISOString()
      )}`;
    } catch {
      // Sessizce yok say
    }
  }

  async function requestSingleHighResScreenshot(boardId) {
    try {
      await apiRequest("/api/screenshots/request", {
        method: "POST",
        body: JSON.stringify({
          board_ids: [boardId],
          max_width: 1280,
          quality: 78,
          force: true,
        }),
      });
    } catch {
      // Sessizce yok say
    }
  }

  function renderScreensGrid() {
    const boards = getScreenPreviewBoards();
    const onlineCount = boards.filter((b) => b.online).length;
    dom.screensSummary.textContent = `${onlineCount} açık / ${boards.length} tahta`;
    dom.screensGrid.replaceChildren();

    if (boards.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty-state";
      empty.textContent = state.screensOnlineOnly
        ? "Bu filtrede çevrimiçi tahta bulunmuyor."
        : "Gösterilecek tahta bulunmuyor.";
      dom.screensGrid.appendChild(empty);
      return;
    }

    const fragment = document.createDocumentFragment();
    for (const board of boards) {
      const meta = state.screenshots.get(board.id);
      const card = document.createElement("article");
      card.className = `screen-card${board.online ? "" : " offline"}`;
      card.addEventListener("click", () => openScreenLightbox(board.id));

      const head = document.createElement("div");
      head.className = "screen-card-head";

      const titleWrap = document.createElement("div");
      titleWrap.className = "screen-card-title";
      const dot = document.createElement("span");
      dot.className = `status-dot ${board.online ? "dot-online" : "dot-offline"}`;
      const nameSpan = document.createElement("span");
      nameSpan.textContent = board.name;
      titleWrap.appendChild(dot);
      titleWrap.appendChild(nameSpan);

      head.appendChild(titleWrap);

      if (board.group_name) {
        const grp = document.createElement("span");
        grp.className = "badge badge-group";
        const gdot = document.createElement("span");
        gdot.className = "group-dot";
        gdot.style.backgroundColor = board.group_color || "#2563eb";
        const gtxt = document.createElement("span");
        gtxt.textContent = board.group_name;
        grp.appendChild(gdot);
        grp.appendChild(gtxt);
        head.appendChild(grp);
      }

      const stage = document.createElement("div");
      stage.className = "screen-preview-stage";

      if (!board.online) {
        const ph = document.createElement("div");
        ph.className = "screen-placeholder";
        ph.textContent = "Tahta çevrimdışı";
        stage.appendChild(ph);
      } else if (meta && meta.error) {
        const ph = document.createElement("div");
        ph.className = "screen-placeholder";
        ph.textContent = meta.error;
        stage.appendChild(ph);
      } else if (meta && meta.size_bytes > 0) {
        const img = document.createElement("img");
        img.className = "screen-preview-img";
        img.alt = `${board.name} ekran görüntüsü`;
        img.src = `/api/boards/${encodeURIComponent(
          board.id
        )}/screenshot?t=${encodeURIComponent(meta.captured_at)}`;
        stage.appendChild(img);
      } else {
        const ph = document.createElement("div");
        ph.className = "screen-placeholder";
        ph.textContent = "Ekran görüntüsü bekleniyor...";
        stage.appendChild(ph);
      }

      const foot = document.createElement("div");
      foot.className = "screen-card-foot";

      const leftInfo = document.createElement("span");
      const parts = [];
      if (board.active_user) parts.push(board.active_user);
      if (board.is_locked) parts.push("🔒 Kilitli");
      leftInfo.textContent = parts.join(" • ") || (board.online ? "Açık" : "Kapalı");

      const rightInfo = document.createElement("span");
      rightInfo.className = "screen-card-foot-right";
      if (board.online) {
        const cardVncBtn = document.createElement("button");
        cardVncBtn.type = "button";
        cardVncBtn.className = "btn btn-primary btn-xs";
        cardVncBtn.textContent = "🖥️ VNC";
        cardVncBtn.title = "Yeni sekmede VNC ile bağlan";
        cardVncBtn.addEventListener("click", (e) => {
          e.stopPropagation();
          openVncTab(board, false);
        });
        rightInfo.appendChild(cardVncBtn);
      }
      const timeSpan = document.createElement("span");
      timeSpan.textContent = meta && meta.captured_at ? formatTimeShort(meta.captured_at) : "—";
      rightInfo.appendChild(timeSpan);

      foot.appendChild(leftInfo);
      foot.appendChild(rightInfo);

      card.appendChild(head);
      card.appendChild(stage);
      card.appendChild(foot);
      fragment.appendChild(card);
    }

    dom.screensGrid.appendChild(fragment);
  }

  function openScreenLightbox(boardId) {
    state.lightboxBoardId = boardId;
    updateLightboxDisplay(boardId);
    openModal(dom.screenLightboxModal);
    const board = state.boards.find((b) => b.id === boardId);
    if (board && board.online) {
      requestSingleHighResScreenshot(boardId);
    }
  }

  function updateLightboxDisplay(boardId) {
    const board = state.boards.find((b) => b.id === boardId);
    const meta = state.screenshots.get(boardId);
    dom.lightboxTitle.textContent = board ? `${board.name} — Ekran Önizleme` : "Ekran Önizleme";

    if (meta && meta.captured_at) {
      const dims = meta.width && meta.height ? ` • ${meta.width}×${meta.height}` : "";
      dom.lightboxMeta.textContent = `Son kare: ${formatTimeShort(meta.captured_at)}${dims}`;
    } else {
      dom.lightboxMeta.textContent = board && !board.online ? "Tahta çevrimdışı" : "Yükleniyor...";
    }

    if (meta && !meta.error && meta.size_bytes > 0) {
      const url = `/api/boards/${encodeURIComponent(
        boardId
      )}/screenshot?t=${encodeURIComponent(meta.captured_at)}`;
      dom.lightboxImage.src = url;
      dom.lightboxImage.classList.remove("hidden");
      dom.lightboxEmpty.classList.add("hidden");
      dom.lightboxDownloadLink.href = url;
      dom.lightboxDownloadLink.download = `${(board ? board.name : boardId).replace(/\s+/g, "_")}.jpg`;
    } else {
      dom.lightboxImage.classList.add("hidden");
      dom.lightboxEmpty.classList.remove("hidden");
      dom.lightboxEmpty.textContent =
        meta && meta.error
          ? meta.error
          : board && !board.online
          ? "Tahta çevrimdışı."
          : "Yüksek çözünürlüklü kare isteniyor...";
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
        await enterApp(res);
      } catch (err) {
        showAlert(dom.loginError, err.message || "Giriş yapılamadı.");
      } finally {
        dom.loginSubmit.disabled = false;
      }
    });

    dom.logoutBtn.addEventListener("click", async () => {
      stopScreensPreview();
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
      state.selectedBoardIds = new Set(
        getFilteredBoards(state.boardGroupFilter, state.boardSearchQuery).map((b) => b.id)
      );
      renderBoards();
      updateComposeState();
      renderVoiceUi();
      renderFileSendUi();
    });

    dom.selectOnlineBtn.addEventListener("click", () => {
      state.selectedBoardIds = new Set(
        getFilteredBoards(state.boardGroupFilter, state.boardSearchQuery)
          .filter((b) => b.online)
          .map((b) => b.id)
      );
      renderBoards();
      updateComposeState();
      renderVoiceUi();
      renderFileSendUi();
    });

    if (dom.selectOfflineBtn) {
      dom.selectOfflineBtn.addEventListener("click", () => {
        state.selectedBoardIds = new Set(
          getFilteredBoards(state.boardGroupFilter, state.boardSearchQuery)
            .filter((b) => !b.online)
            .map((b) => b.id)
        );
        renderBoards();
        updateComposeState();
        renderVoiceUi();
        renderFileSendUi();
      });
    }

    dom.selectClearBtn.addEventListener("click", () => {
      state.selectedBoardIds.clear();
      renderBoards();
      updateComposeState();
      renderVoiceUi();
      renderFileSendUi();
    });

    if (dom.boardSearchInput) {
      dom.boardSearchInput.addEventListener("input", () => {
        state.boardSearchQuery = dom.boardSearchInput.value;
        renderBoards();
      });
    }

    if (dom.themeToggleBtn) {
      dom.themeToggleBtn.addEventListener("click", () => {
        applyTheme(state.theme === "dark" ? "light" : "dark");
      });
    }

    // Sol kenar menüsü sayfa geçişleri
    for (const pageBtn of document.querySelectorAll("[data-page]")) {
      pageBtn.addEventListener("click", () => {
        switchPage(pageBtn.getAttribute("data-page"));
      });
    }

    // Eski üst sekme uyumluluğu
    for (const navBtn of document.querySelectorAll("[data-main-tab]")) {
      navBtn.addEventListener("click", () => {
        switchMainTab(navBtn.getAttribute("data-main-tab"));
      });
    }

    if (dom.serverIpPill) {
      dom.serverIpPill.addEventListener("click", async () => {
        const addr = dom.serverIpPill.dataset.addr;
        if (!addr) return;
        try {
          await navigator.clipboard.writeText(addr);
          showToast(`Sunucu adresi kopyalandı: ${addr}`, "success");
        } catch {
          showToast(`Sunucu adresi: ${addr}`, "info");
        }
      });
    }

    // Bilgisayar grupları olayları
    dom.boardGroupFilter.addEventListener("change", () => {
      state.boardGroupFilter = dom.boardGroupFilter.value;
      renderBoards();
    });
    dom.manageGroupsBtn.addEventListener("click", openGroupsModal);
    dom.groupCreateForm.addEventListener("submit", handleCreateGroup);
    dom.bulkAssignGroupBtn.addEventListener("click", handleBulkAssignGroup);

    // Ekran Önizleme sekmesi olayları
    dom.screensGroupFilter.addEventListener("change", () => {
      state.screensGroupFilter = dom.screensGroupFilter.value;
      renderScreensGrid();
      if (state.screensRunning) {
        requestVisibleScreenshots(false);
      }
    });
    dom.screensOnlineOnly.addEventListener("change", () => {
      state.screensOnlineOnly = dom.screensOnlineOnly.checked;
      renderScreensGrid();
    });
    dom.screensIntervalSelect.addEventListener("change", () => {
      state.screensIntervalSecs = Number(dom.screensIntervalSelect.value) || 10;
      if (state.screensRunning) {
        restartScreensTimer();
      }
    });
    dom.screensSizeSelect.addEventListener("change", () => {
      const sz = dom.screensSizeSelect.value;
      dom.screensGrid.classList.remove(
        "screens-size-sm",
        "screens-size-md",
        "screens-size-lg"
      );
      dom.screensGrid.classList.add(`screens-size-${sz}`);
    });
    dom.screensToggleBtn.addEventListener("click", () => {
      if (state.screensRunning) {
        stopScreensPreview();
      } else {
        startScreensPreview();
      }
    });
    dom.screensRefreshBtn.addEventListener("click", () => {
      requestVisibleScreenshots(true);
    });
    dom.lightboxRefreshBtn.addEventListener("click", () => {
      if (state.lightboxBoardId) {
        requestSingleHighResScreenshot(state.lightboxBoardId);
      }
    });
    if (dom.lightboxVncBtn) {
      dom.lightboxVncBtn.addEventListener("click", () => {
        if (!state.lightboxBoardId) return;
        const board = state.boards.find((b) => b.id === state.lightboxBoardId);
        if (board) openVncTab(board, false);
      });
    }
    if (dom.bulkWolBtn) {
      dom.bulkWolBtn.addEventListener("click", () => {
        sendWolForBoards([...state.selectedBoardIds]);
      });
    }
    if (dom.bulkLockBtn) {
      dom.bulkLockBtn.addEventListener("click", () => {
        openDeviceControlModal([...state.selectedBoardIds], "lock_screen");
      });
    }
    if (dom.bulkRebootBtn) {
      dom.bulkRebootBtn.addEventListener("click", () => {
        openDeviceControlModal([...state.selectedBoardIds], "reboot");
      });
    }
    if (dom.bulkShutdownBtn) {
      dom.bulkShutdownBtn.addEventListener("click", () => {
        openDeviceControlModal([...state.selectedBoardIds], "shutdown");
      });
    }
    if (dom.powerLogoutBtn) {
      dom.powerLogoutBtn.addEventListener("click", () => {
        openDeviceControlModal([...state.selectedBoardIds], "logout");
      });
    }
    if (dom.powerCancelShutdownBtn) {
      dom.powerCancelShutdownBtn.addEventListener("click", () => {
        openDeviceControlModal([...state.selectedBoardIds], "cancel_shutdown");
      });
    }
    function openSelectedBoardVnc(viewOnly) {
      const selectedOnline = sortBoards(state.boards).filter(
        (b) => state.selectedBoardIds.has(b.id) && b.online
      );
      if (selectedOnline.length === 0) {
        showToast("VNC için önce orta listeden çevrimiçi bir tahta seçin.", "error");
        return;
      }
      if (selectedOnline.length > 1) {
        showToast(
          `İlk seçili çevrimiçi tahtaya bağlanılıyor: ${selectedOnline[0].name}`,
          "info"
        );
      }
      openVncTab(selectedOnline[0], viewOnly);
    }
    if (dom.powerVncBtn) {
      dom.powerVncBtn.addEventListener("click", () => openSelectedBoardVnc(false));
    }
    if (dom.powerVncLockBtn) {
      dom.powerVncLockBtn.addEventListener("click", () => openSelectedBoardVnc(true));
    }
    if (dom.dcActionSelect) {
      dom.dcActionSelect.addEventListener("change", updateDeviceControlModalVisibility);
    }
    if (dom.deviceControlForm) {
      dom.deviceControlForm.addEventListener("submit", handleDeviceControlSubmit);
    }
    document.addEventListener("visibilitychange", () => {
      if (document.hidden) {
        stopScreensTimer();
      } else if (state.screensRunning && state.activeMainTab === "screens") {
        requestVisibleScreenshots(false);
        restartScreensTimer();
      }
    });

    // Yazılı Duyuru / Sesli Anons / Dosya Gönder sekme geçişi
    for (const tabBtn of document.querySelectorAll("[data-compose-tab]")) {
      tabBtn.addEventListener("click", () => {
        const tab = tabBtn.getAttribute("data-compose-tab");
        switchComposeTab(tab);
      });
    }

    // Pano & Teneffüs alt sekmeleri ve formları
    for (const sTab of document.querySelectorAll("[data-signage-tab]")) {
      sTab.addEventListener("click", () => {
        switchSignageTab(sTab.getAttribute("data-signage-tab"));
      });
    }

    if (dom.signageSettingsBtn) {
      dom.signageSettingsBtn.addEventListener("click", openSignageSettingsModal);
    }

    if (dom.signageSettingsForm) {
      dom.signageSettingsForm.addEventListener("submit", async (e) => {
        e.preventDefault();
        try {
          const payload = {
            school_name: document.getElementById("set-school-name").value.trim(),
            theme: document.getElementById("set-theme").value,
            ticker_speed: document.getElementById("set-ticker-speed").value,
            lockscreen_enabled: document.getElementById("set-lockscreen-enabled").checked,
            break_board_enabled: document.getElementById("set-break-enabled").checked,
            show_clock: document.getElementById("set-show-clock").checked,
            show_countdown: document.getElementById("set-show-countdown").checked,
            video_muted: document.getElementById("set-video-muted").checked,
            allow_teacher_dismiss: document.getElementById("set-allow-dismiss").checked,
          };
          await apiRequest("/api/signage/settings", {
            method: "PUT",
            body: JSON.stringify(payload),
          });
          closeModal(dom.signageSettingsModal);
          await loadSignageOverview();
          showToast("Pano ayarları kaydedildi ve tahtalara iletildi.", "success");
        } catch (err) {
          showToast(err.message || "Ayarlar kaydedilemedi.", "error");
        }
      });
    }

    if (dom.manualBreakStartBtn) {
      dom.manualBreakStartBtn.addEventListener("click", async () => {
        const mins = Math.max(1, Number(dom.manualBreakMins.value) || 10);
        const target = parseTargetSelectValue(dom.manualBreakTarget.value);
        try {
          await apiRequest("/api/signage/break/manual", {
            method: "POST",
            body: JSON.stringify({
              active: true,
              duration_mins: mins,
              label: `Teneffüs Panosu (${mins} dk)`,
              target_type: target.target_type,
              target_id: target.target_id,
            }),
          });
          await loadSignageOverview();
          showToast(`Teneffüs panosu ${mins} dakikalığına başlatıldı.`, "success");
        } catch (err) {
          showToast(err.message || "Başlatılamadı.", "error");
        }
      });
    }

    if (dom.manualBreakStopBtn) {
      dom.manualBreakStopBtn.addEventListener("click", async () => {
        try {
          await apiRequest("/api/signage/break/manual", {
            method: "POST",
            body: JSON.stringify({ active: false }),
          });
          await loadSignageOverview();
          showToast("Manuel teneffüs panosu durduruldu.", "success");
        } catch (err) {
          showToast(err.message || "Durdurulamadı.", "error");
        }
      });
    }

    if (dom.lockscreenUploadForm) {
      dom.lockscreenUploadForm.addEventListener("submit", async (e) => {
        e.preventDefault();
        const file = dom.lsFile.files && dom.lsFile.files[0];
        if (!file) {
          showToast("Lütfen bir görsel dosyası seçin.", "error");
          return;
        }
        const target = parseTargetSelectValue(dom.lsTarget.value);
        const qs = new URLSearchParams({
          file_name: file.name,
          title: dom.lsTitle.value.trim() || file.name,
          priority: String(Number(dom.lsPriority.value) || 0),
          target_type: target.target_type,
        });
        if (dom.lsStartsAt.value) qs.set("starts_at", dom.lsStartsAt.value);
        if (dom.lsEndsAt.value) qs.set("ends_at", dom.lsEndsAt.value);
        if (target.target_id) qs.set("target_id", target.target_id);

        dom.lsUploadBtn.disabled = true;
        try {
          const resp = await fetch(`/api/signage/lockscreen?${qs.toString()}`, {
            method: "POST",
            body: file,
            credentials: "same-origin",
          });
          if (!resp.ok) {
            const errData = await resp.json().catch(() => ({}));
            throw new Error(errData.error || "Yükleme başarısız.");
          }
          dom.lockscreenUploadForm.reset();
          await loadSignageOverview();
          showToast("Kilit ekranı görseli yüklendi ve tahtalara iletildi.", "success");
        } catch (err) {
          showToast(err.message || "Görsel yüklenemedi.", "error");
        } finally {
          dom.lsUploadBtn.disabled = false;
        }
      });
    }

    if (dom.seedSchedulesBtn) {
      dom.seedSchedulesBtn.addEventListener("click", async () => {
        try {
          const res = await apiRequest("/api/signage/schedules/seed-default", {
            method: "POST",
          });
          await loadSignageOverview();
          showToast(`${res.added || 7} örnek teneffüs saati eklendi.`, "success");
        } catch (err) {
          showToast(err.message || "Örnek program eklenemedi.", "error");
        }
      });
    }

    if (dom.scheduleCreateForm) {
      dom.scheduleCreateForm.addEventListener("submit", async (e) => {
        e.preventDefault();
        let daysMask = 0;
        for (const cb of dom.schDaysGroup.querySelectorAll("input[type='checkbox']:checked")) {
          daysMask |= Number(cb.value) || 0;
        }
        const target = parseTargetSelectValue(dom.schTarget.value);
        try {
          await apiRequest("/api/signage/schedules", {
            method: "POST",
            body: JSON.stringify({
              label: dom.schLabel.value.trim(),
              days_mask: daysMask,
              start_time: dom.schStart.value,
              end_time: dom.schEnd.value,
              target_type: target.target_type,
              target_id: target.target_id,
              enabled: true,
            }),
          });
          dom.schLabel.value = "";
          await loadSignageOverview();
          showToast("Teneffüs zaman dilimi eklendi.", "success");
        } catch (err) {
          showToast(err.message || "Eklenemedi.", "error");
        }
      });
    }

    if (dom.mediaUploadForm) {
      dom.mediaUploadForm.addEventListener("submit", async (e) => {
        e.preventDefault();
        const file = dom.bmFile.files && dom.bmFile.files[0];
        if (!file) {
          showToast("Lütfen bir medya veya sunum dosyası seçin.", "error");
          return;
        }
        const target = parseTargetSelectValue(dom.bmTarget.value);
        const nextOrder = (state.signage.break_media.length + 1) * 10;
        const qs = new URLSearchParams({
          file_name: file.name,
          title: dom.bmTitle.value.trim() || file.name,
          duration_secs: String(Math.max(3, Number(dom.bmDuration.value) || 10)),
          sort_order: String(nextOrder),
          target_type: target.target_type,
        });
        if (dom.bmStartsAt.value) qs.set("starts_at", dom.bmStartsAt.value);
        if (dom.bmEndsAt.value) qs.set("ends_at", dom.bmEndsAt.value);
        if (target.target_id) qs.set("target_id", target.target_id);

        dom.bmUploadBtn.disabled = true;
        dom.bmUploadBtn.textContent = "⏳ Yükleniyor / Dönüştürülüyor...";
        try {
          const resp = await fetch(`/api/signage/media?${qs.toString()}`, {
            method: "POST",
            body: file,
            credentials: "same-origin",
          });
          if (!resp.ok) {
            const errData = await resp.json().catch(() => ({}));
            throw new Error(errData.error || "Medya yüklenemedi.");
          }
          dom.mediaUploadForm.reset();
          dom.bmDuration.value = "10";
          await loadSignageOverview();
          showToast("Medya başarıyla yüklendi ve tahtalara iletildi.", "success");
        } catch (err) {
          showToast(err.message || "Medya yüklenemedi.", "error");
        } finally {
          dom.bmUploadBtn.disabled = false;
          dom.bmUploadBtn.textContent = "⬆️ Medyayı Yükle";
        }
      });
    }

    if (dom.tickerCreateForm) {
      dom.tickerCreateForm.addEventListener("submit", async (e) => {
        e.preventDefault();
        const target = parseTargetSelectValue(dom.tkTarget.value);
        try {
          await apiRequest("/api/signage/tickers", {
            method: "POST",
            body: JSON.stringify({
              text: dom.tkText.value.trim(),
              priority: Number(dom.tkPriority.value) || 0,
              starts_at: dom.tkStartsAt.value || null,
              ends_at: dom.tkEndsAt.value || null,
              target_type: target.target_type,
              target_id: target.target_id,
              enabled: true,
            }),
          });
          dom.tickerCreateForm.reset();
          await loadSignageOverview();
          showToast("Kayan duyuru eklendi.", "success");
        } catch (err) {
          showToast(err.message || "Kayan duyuru eklenemedi.", "error");
        }
      });
    }

    dom.voiceRefreshMicsBtn.addEventListener("click", () => {
      refreshMicrophoneList(true);
    });
    dom.voiceStartBtn.addEventListener("click", startVoiceBroadcast);
    dom.voiceStopBtn.addEventListener("click", stopVoiceBroadcast);
    dom.topbarVoiceStopBtn.addEventListener("click", stopVoiceBroadcast);

    dom.recStartBtn.addEventListener("click", startVoiceRecording);
    dom.recStopBtn.addEventListener("click", stopVoiceRecording);
    dom.recSendBtn.addEventListener("click", sendRecordedAudio);
    dom.recClearBtn.addEventListener("click", clearRecordedAudio);

    dom.desktopFileInput.addEventListener("change", renderFileSendUi);
    dom.sendDesktopFileBtn.addEventListener("click", handleSendDesktopFile);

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
    dom.deleteAnnouncementBtn.addEventListener("click", handleDeleteAnnouncement);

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
