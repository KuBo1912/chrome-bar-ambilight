const WS_URL = 'ws://127.0.0.1:28765';
const PING_URL = 'http://127.0.0.1:28765/ping';
const PROTOCOL_VERSION = 3;

const DEFAULT_CONFIG = {
  enabled: true,
  directionTop: true,
  directionLeft: true,
  directionRight: true,
  isDarkTheme: true,
  fixedPosition: false,
  hideTabOnHover: true,
  blendMode: 0, // 0 = Auto (Smart Override), 1 = Force Smart Override, 2 = Soft Tint
  brightness: 100,
  contrast: 100,
  saturation: 100,
  vibrance: 100,
  blur2: 30,
  spread: 17,
  spreadFadeStart: 15,
  spreadFadeCurve: 35,
  frameFading: 1.5,
  flickerReduction: 0,
  barOpacity: 100,
  framerateLimit: 60
};

let currentConfig = { ...DEFAULT_CONFIG };
let ws = null;
let connecting = false;
let reconnectTimer = null;
let activeSenderKey = null;
const connectedPorts = new Map(); // `${tabId}:${frameId}` -> Port

function writeMagic(view, packetType) {
  view.setUint8(0, 0x59); // 'Y'
  view.setUint8(1, 0x54); // 'T'
  view.setUint8(2, 0x41); // 'A'
  view.setUint8(3, 0x4c); // 'L'
  view.setUint8(4, PROTOCOL_VERSION);
  view.setUint8(5, packetType);
}

function encodeConfigPacket(cfg) {
  const buf = new ArrayBuffer(54);
  const view = new DataView(buf);
  writeMagic(view, 2);

  let flags = 0;
  if (cfg.enabled) flags |= 1 << 0;
  if (cfg.directionTop) flags |= 1 << 1;
  if (cfg.directionLeft) flags |= 1 << 2;
  if (cfg.directionRight) flags |= 1 << 3;
  if (cfg.isDarkTheme) flags |= 1 << 4;
  if (cfg.fixedPosition) flags |= 1 << 5;
  if (cfg.hideTabOnHover) flags |= 1 << 6;

  view.setUint8(6, flags);
  view.setUint8(7, Number(cfg.blendMode) & 0xff);
  view.setFloat32(8, Number(cfg.brightness) || 100, true);
  view.setFloat32(12, Number(cfg.contrast) || 100, true);
  view.setFloat32(16, Number(cfg.saturation) || 100, true);
  view.setFloat32(20, Number(cfg.vibrance) || 100, true);
  view.setFloat32(24, Number(cfg.blur2) || 30, true);
  view.setFloat32(28, Number(cfg.spread) || 17, true);
  view.setFloat32(32, Number(cfg.spreadFadeStart) || 15, true);
  view.setFloat32(36, Number(cfg.spreadFadeCurve) || 35, true);
  view.setFloat32(40, Number(cfg.frameFading) || 0, true);
  view.setFloat32(44, Number(cfg.flickerReduction) || 0, true);
  view.setFloat32(48, Number(cfg.barOpacity) || 100, true);
  view.setUint16(52, Math.min(120, Math.max(0, Math.round(Number(cfg.framerateLimit) || 60))), true);
  return buf;
}

function encodeFramePacket(msg) {
  const buf = new ArrayBuffer(172);
  const view = new DataView(buf);
  const bytes = new Uint8Array(buf);
  writeMagic(view, 1);

  const frameFlags =
    (msg.active ? 1 : 0) | (msg.sampleFromDesktop ? 2 : 0) | (msg.preProcessed ? 4 : 0);
  view.setUint8(6, frameFlags);
  view.setUint8(7, 0);
  view.setFloat32(8, Number(msg.videoLeftRatio) || 0, true);
  view.setFloat32(12, Number(msg.videoRightRatio) || 1, true);
  view.setFloat32(16, Number(msg.videoTopPx) || 0, true);
  view.setFloat32(20, Number(msg.videoHeightPx) || 540, true);
  view.setUint16(24, Math.max(0, Math.min(65535, Math.round(Number(msg.topChromeHintPx) || 0))), true);
  view.setUint16(26, Math.max(0, Math.min(65535, Math.round(Number(msg.leftChromeHintPx) || 0))), true);

  if (Array.isArray(msg.topSamples)) {
    const len = Math.min(96, msg.topSamples.length);
    for (let i = 0; i < len; i++) {
      bytes[28 + i] = msg.topSamples[i] & 0xff;
    }
  }
  if (Array.isArray(msg.leftSamples)) {
    const len = Math.min(48, msg.leftSamples.length);
    for (let i = 0; i < len; i++) {
      bytes[124 + i] = msg.leftSamples[i] & 0xff;
    }
  }
  return buf;
}

function encodeInactivePacket() {
  const buf = new ArrayBuffer(8);
  const view = new DataView(buf);
  writeMagic(view, 3);
  view.setUint8(6, 0);
  view.setUint8(7, 0);
  return buf;
}

function sendBinary(buf) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    try {
      ws.send(buf);
    } catch {
      // Ignore transient socket close
    }
  }
}

function scheduleReconnect() {
  if (reconnectTimer !== null) return;
  reconnectTimer = setTimeout(() => {
    reconnectTimer = null;
    if (connectedPorts.size > 0 || currentConfig.enabled) {
      ensureSocket();
    }
  }, 2500);
}

async function ensureSocket() {
  if (connecting) return;
  if (ws && (ws.readyState === WebSocket.OPEN || ws.readyState === WebSocket.CONNECTING)) {
    return;
  }
  connecting = true;
  try {
    // Silent pre-check prevents red ERR_CONNECTION_REFUSED logs in chrome://extensions
    await fetch(PING_URL, { mode: 'no-cors', cache: 'no-store' });
  } catch {
    connecting = false;
    scheduleReconnect();
    return;
  }

  try {
    const socket = new WebSocket(WS_URL);
    socket.binaryType = 'arraybuffer';
    ws = socket;

    socket.onopen = () => {
      connecting = false;
      sendBinary(encodeConfigPacket(currentConfig));
    };

    socket.onclose = () => {
      if (ws === socket) ws = null;
      connecting = false;
      scheduleReconnect();
    };

    socket.onerror = () => {
      connecting = false;
      try {
        socket.close();
      } catch {
        // Ignore
      }
    };
  } catch {
    ws = null;
    connecting = false;
    scheduleReconnect();
  }
}

function loadConfig() {
  chrome.storage.local.get(DEFAULT_CONFIG, (stored) => {
    currentConfig = { ...DEFAULT_CONFIG, ...stored };
    if (ws && ws.readyState === WebSocket.OPEN) {
      sendBinary(encodeConfigPacket(currentConfig));
    }
  });
}

loadConfig();

chrome.storage.onChanged.addListener((changes, area) => {
  if (area !== 'local') return;
  for (const [key, { newValue }] of Object.entries(changes)) {
    if (key in DEFAULT_CONFIG) {
      currentConfig[key] = newValue;
    }
  }
  ensureSocket();
  sendBinary(encodeConfigPacket(currentConfig));
  for (const port of connectedPorts.values()) {
    try {
      port.postMessage({ type: 'config', config: currentConfig });
    } catch {
      // Ignore disconnected ports
    }
  }
});

chrome.runtime.onConnect.addListener((port) => {
  if (port.name !== 'ambilight-stream') return;
  const tabId = port.sender?.tab?.id;
  if (typeof tabId !== 'number') return;
  const frameId = port.sender?.frameId ?? 0;
  const senderKey = `${tabId}:${frameId}`;

  connectedPorts.set(senderKey, port);
  ensureSocket();
  try {
    port.postMessage({ type: 'config', config: currentConfig });
  } catch {
    // Ignore
  }

  port.onMessage.addListener((msg) => {
    if (!msg || typeof msg !== 'object') return;
    if (msg.type === 'frame') {
      activeSenderKey = senderKey;
      if (!ws || ws.readyState !== WebSocket.OPEN) {
        ensureSocket();
        return;
      }
      sendBinary(encodeFramePacket(msg));
    } else if (msg.type === 'inactive') {
      if (activeSenderKey === senderKey) {
        activeSenderKey = null;
        sendBinary(encodeInactivePacket());
      }
    }
  });

  port.onDisconnect.addListener(() => {
    if (connectedPorts.get(senderKey) === port) {
      connectedPorts.delete(senderKey);
    }
    if (activeSenderKey === senderKey) {
      activeSenderKey = null;
      sendBinary(encodeInactivePacket());
    }
  });
});

chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (msg && msg.type === 'getStatus') {
    ensureSocket();
    sendResponse({
      connected: Boolean(ws && ws.readyState === WebSocket.OPEN),
      config: currentConfig
    });
    return true;
  }
  return false;
});

if (chrome.tabs?.onActivated) {
  chrome.tabs.onActivated.addListener((activeInfo) => {
    if (activeSenderKey && !activeSenderKey.startsWith(`${activeInfo.tabId}:`)) {
      activeSenderKey = null;
      sendBinary(encodeInactivePacket());
    }
  });
}

if (chrome.windows?.onFocusChanged) {
  chrome.windows.onFocusChanged.addListener((windowId) => {
    if (windowId === chrome.windows.WINDOW_ID_NONE && activeSenderKey !== null) {
      activeSenderKey = null;
      sendBinary(encodeInactivePacket());
    }
  });
}
