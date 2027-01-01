import RFB from "/vendor/novnc/core/rfb.js";

const params = new URLSearchParams(window.location.search);
const sessionId = (params.get("session") || "").trim();
const boardName = (params.get("board") || "Akıllı Tahta").trim();
const initialViewOnly = params.get("view_only") === "1";

const boardNameEl = document.getElementById("vnc-board-name");
const statusBadge = document.getElementById("vnc-status-badge");
const screenEl = document.getElementById("vnc-screen");
const overlayEl = document.getElementById("vnc-overlay");
const overlaySpinner = document.getElementById("vnc-overlay-spinner");
const overlayTitle = document.getElementById("vnc-overlay-title");
const overlayMessage = document.getElementById("vnc-overlay-message");
const closeTabBtn = document.getElementById("btn-close-tab");

const btnViewOnly = document.getElementById("btn-view-only");
const btnScale = document.getElementById("btn-scale");
const btnZoomOut = document.getElementById("btn-zoom-out");
const btnZoomReset = document.getElementById("btn-zoom-reset");
const btnZoomIn = document.getElementById("btn-zoom-in");
const btnCad = document.getElementById("btn-cad");
const btnFullscreen = document.getElementById("btn-fullscreen");
const btnDisconnect = document.getElementById("btn-disconnect");

boardNameEl.textContent = boardName;
document.title = `${boardName} — ETAP MYS VNC`;

let rfb = null;
let viewOnly = initialViewOnly;
let scaleViewport = true;
let zoomPercent = 100;
const MIN_ZOOM = 50;
const MAX_ZOOM = 250;
const ZOOM_STEP = 25;

function setStatus(label, kind) {
  statusBadge.textContent = label;
  statusBadge.className = `vnc-badge vnc-badge-${kind}`;
}

function showOverlay(title, message, showSpinner, showClose) {
  overlayTitle.textContent = title;
  overlayMessage.textContent = message;
  overlaySpinner.classList.toggle("hidden", !showSpinner);
  closeTabBtn.classList.toggle("hidden", !showClose);
  overlayEl.classList.remove("hidden");
}

function hideOverlay() {
  overlayEl.classList.add("hidden");
}

function applyZoom() {
  if (zoomPercent === 100) {
    screenEl.style.width = "100%";
    screenEl.style.height = "100%";
  } else {
    screenEl.style.width = `${zoomPercent}%`;
    screenEl.style.height = `${zoomPercent}%`;
  }
  if (rfb) {
    rfb.scaleViewport = zoomPercent !== 100 ? true : scaleViewport;
    window.dispatchEvent(new Event("resize"));
  }
  if (btnZoomReset) btnZoomReset.textContent = `${zoomPercent}%`;
  if (btnZoomOut) btnZoomOut.disabled = zoomPercent <= MIN_ZOOM;
  if (btnZoomIn) btnZoomIn.disabled = zoomPercent >= MAX_ZOOM;
}

function updateToolbarButtons() {
  btnViewOnly.textContent = viewOnly ? "👁️ Salt İzleme" : "🖱️ Kontrol Aktif";
  btnViewOnly.classList.toggle("vnc-btn-active", viewOnly);
  btnCad.disabled = viewOnly || !rfb;

  btnScale.textContent = scaleViewport ? "📐 Ekrana Sığdır" : "🔍 1:1 Ölçek";
  btnScale.classList.toggle("vnc-btn-active", scaleViewport && zoomPercent === 100);
  applyZoom();
}

updateToolbarButtons();

if (!sessionId) {
  setStatus("Oturum Yok", "error");
  showOverlay(
    "Geçersiz VNC Oturumu",
    "Oturum kimliği bulunamadı. Lütfen yönetim panelinden tekrar VNC bağlantısı başlatın.",
    false,
    true
  );
} else {
  const proto = window.location.protocol === "https:" ? "wss:" : "ws:";
  const wsUrl = `${proto}//${window.location.host}/ws/vnc-ui/${encodeURIComponent(sessionId)}`;

  try {
    rfb = new RFB(screenEl, wsUrl, {
      wsProtocols: ["binary"],
    });
    rfb.viewOnly = viewOnly;
    rfb.scaleViewport = scaleViewport;
    rfb.resizeSession = false;
    rfb.showDotCursor = true;
    rfb.background = "#0f172a";

    rfb.addEventListener("connect", () => {
      setStatus("Bağlandı", "connected");
      hideOverlay();
      updateToolbarButtons();
    });

    rfb.addEventListener("disconnect", (e) => {
      const clean = Boolean(e && e.detail && e.detail.clean);
      setStatus("Bağlantı Kesildi", clean ? "disconnected" : "error");
      showOverlay(
        clean ? "VNC Oturumu Sonlandı" : "VNC Bağlantısı Kesildi",
        clean
          ? "Uzaktan erişim bağlantısı kapatıldı. Yeni bir bağlantı için yönetim panelinden tekrar açabilirsiniz."
          : "Tahta ile VNC bağlantısı kurulamadı veya kesildi. Tahtada x11vnc / VNC sunucusunun kurulu ve aktif oturumun açık olduğundan emin olun.",
        false,
        true
      );
      rfb = null;
      updateToolbarButtons();
    });

    rfb.addEventListener("securityfailure", (e) => {
      const reason = (e && e.detail && e.detail.reason) || "Kimlik doğrulama reddedildi.";
      setStatus("Yetki Hatası", "error");
      showOverlay("VNC Güvenlik Hatası", reason, false, true);
    });

    rfb.addEventListener("desktopname", (e) => {
      if (e && e.detail && e.detail.name) {
        boardNameEl.textContent = `${boardName} (${e.detail.name})`;
      }
    });
  } catch (err) {
    setStatus("Hata", "error");
    showOverlay(
      "VNC Başlatılamadı",
      err && err.message ? err.message : "Beklenmeyen bir hata oluştu.",
      false,
      true
    );
  }
}

btnViewOnly.addEventListener("click", () => {
  viewOnly = !viewOnly;
  if (rfb) {
    rfb.viewOnly = viewOnly;
  }
  updateToolbarButtons();
});

btnScale.addEventListener("click", () => {
  zoomPercent = 100;
  scaleViewport = !scaleViewport;
  if (rfb) {
    rfb.scaleViewport = scaleViewport;
  }
  updateToolbarButtons();
});

btnZoomOut.addEventListener("click", () => {
  zoomPercent = Math.max(MIN_ZOOM, zoomPercent - ZOOM_STEP);
  updateToolbarButtons();
});

btnZoomIn.addEventListener("click", () => {
  zoomPercent = Math.min(MAX_ZOOM, zoomPercent + ZOOM_STEP);
  updateToolbarButtons();
});

btnZoomReset.addEventListener("click", () => {
  zoomPercent = 100;
  scaleViewport = true;
  updateToolbarButtons();
});

btnCad.addEventListener("click", () => {
  if (rfb && !viewOnly) {
    rfb.sendCtrlAltDel();
  }
});

btnFullscreen.addEventListener("click", () => {
  if (!document.fullscreenElement) {
    document.documentElement.requestFullscreen?.().catch(() => {});
  } else {
    document.exitFullscreen?.().catch(() => {});
  }
});

btnDisconnect.addEventListener("click", () => {
  if (rfb) {
    rfb.disconnect();
  }
});

closeTabBtn.addEventListener("click", () => {
  window.close();
});

window.addEventListener("beforeunload", () => {
  if (rfb) {
    try {
      rfb.disconnect();
    } catch {
      // ignore
    }
  }
});
