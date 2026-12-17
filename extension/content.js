(() => {
  const TOP_W = 32;
  const TOP_H = 4;
  const LEFT_W = 4;
  const LEFT_H = 16;

  const topCanvas = document.createElement('canvas');
  topCanvas.width = TOP_W;
  topCanvas.height = TOP_H;
  const topCtx = topCanvas.getContext('2d', { willReadFrequently: true });

  const leftCanvas = document.createElement('canvas');
  leftCanvas.width = LEFT_W;
  leftCanvas.height = LEFT_H;
  const leftCtx = leftCanvas.getContext('2d', { willReadFrequently: true });

  let port = null;
  let enabled = true;
  let framerateLimit = 60;
  let lastSentAt = 0;
  let isCurrentlyActive = false;
  let rafId = null;
  const taintedVideos = new WeakSet();

  function connectPort() {
    if (port) return;
    try {
      port = chrome.runtime.connect({ name: 'ambilight-stream' });
      port.onMessage.addListener((msg) => {
        if (msg && msg.type === 'config' && msg.config) {
          enabled = Boolean(msg.config.enabled);
          framerateLimit = Math.max(10, Math.min(120, Number(msg.config.framerateLimit) || 60));
          if (!enabled) {
            sendInactive();
          }
        }
      });
      port.onDisconnect.addListener(() => {
        port = null;
        isCurrentlyActive = false;
      });
    } catch {
      port = null;
    }
  }

  function sendInactive() {
    if (!isCurrentlyActive) return;
    isCurrentlyActive = false;
    if (port) {
      try {
        port.postMessage({ type: 'inactive' });
      } catch {
        port = null;
      }
    }
  }

  function findPrimaryVideo() {
    const videos = document.querySelectorAll('video');
    let best = null;
    let bestArea = 0;
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    for (const v of videos) {
      if (taintedVideos.has(v)) continue;
      if (v.readyState < 2 || v.videoWidth === 0 || v.videoHeight === 0) continue;
      if (v.paused || v.ended) continue;

      const r = v.getBoundingClientRect();
      if (r.width < 200 || r.height < 120) continue;
      const visW = Math.max(0, Math.min(r.right, vw) - Math.max(r.left, 0));
      const visH = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0));
      const area = visW * visH;
      if (area > bestArea) {
        bestArea = area;
        best = { video: v, rect: r };
      }
    }
    return best;
  }

  function sampleEdgeColors(video) {
    const vw = video.videoWidth;
    const vh = video.videoHeight;
    const topStripH = Math.max(4, Math.round(vh * 0.12));
    const leftStripW = Math.max(4, Math.round(vw * 0.12));

    topCtx.drawImage(video, 0, 0, vw, topStripH, 0, 0, TOP_W, TOP_H);
    leftCtx.drawImage(video, 0, 0, leftStripW, vh, 0, 0, LEFT_W, LEFT_H);

    const topData = topCtx.getImageData(0, 0, TOP_W, TOP_H).data;
    const leftData = leftCtx.getImageData(0, 0, LEFT_W, LEFT_H).data;

    const topSamples = new Array(TOP_W * 3);
    for (let x = 0; x < TOP_W; x++) {
      let r = 0;
      let g = 0;
      let b = 0;
      for (let y = 0; y < TOP_H; y++) {
        const idx = (y * TOP_W + x) * 4;
        r += topData[idx];
        g += topData[idx + 1];
        b += topData[idx + 2];
      }
      topSamples[x * 3] = Math.round(r / TOP_H);
      topSamples[x * 3 + 1] = Math.round(g / TOP_H);
      topSamples[x * 3 + 2] = Math.round(b / TOP_H);
    }

    const leftSamples = new Array(LEFT_H * 3);
    for (let y = 0; y < LEFT_H; y++) {
      let r = 0;
      let g = 0;
      let b = 0;
      for (let x = 0; x < LEFT_W; x++) {
        const idx = (y * LEFT_W + x) * 4;
        r += leftData[idx];
        g += leftData[idx + 1];
        b += leftData[idx + 2];
      }
      leftSamples[y * 3] = Math.round(r / LEFT_W);
      leftSamples[y * 3 + 1] = Math.round(g / LEFT_W);
      leftSamples[y * 3 + 2] = Math.round(b / LEFT_W);
    }

    return { topSamples, leftSamples };
  }

  function tick(now) {
    rafId = requestAnimationFrame(tick);

    if (!enabled || document.hidden || document.fullscreenElement) {
      sendInactive();
      return;
    }

    const minInterval = 1000 / framerateLimit;
    if (now - lastSentAt < minInterval) return;

    const primary = findPrimaryVideo();
    if (!primary) {
      sendInactive();
      return;
    }

    lastSentAt = now;
    connectPort();
    if (!port) return;

    let sampled;
    try {
      sampled = sampleEdgeColors(primary.video);
    } catch {
      // Cross-origin DRM or CORS-restricted video: skip gracefully
      taintedVideos.add(primary.video);
      sendInactive();
      return;
    }

    const dpr = window.devicePixelRatio || 1;
    const vw = Math.max(1, window.innerWidth);
    const { rect } = primary;

    const topChromeHintPx = Math.max(0, Math.round((window.outerHeight - window.innerHeight) * dpr));
    const leftChromeHintPx = Math.max(0, Math.round((window.outerWidth - window.innerWidth) * dpr));

    isCurrentlyActive = true;
    try {
      port.postMessage({
        type: 'frame',
        active: true,
        videoLeftRatio: Math.max(0, Math.min(1, rect.left / vw)),
        videoRightRatio: Math.max(0, Math.min(1, rect.right / vw)),
        videoTopPx: rect.top * dpr,
        videoHeightPx: rect.height * dpr,
        topChromeHintPx,
        leftChromeHintPx,
        topSamples: sampled.topSamples,
        leftSamples: sampled.leftSamples
      });
    } catch {
      port = null;
      isCurrentlyActive = false;
    }
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) sendInactive();
  });
  document.addEventListener('fullscreenchange', () => {
    if (document.fullscreenElement) sendInactive();
  });
  window.addEventListener('beforeunload', sendInactive);

  connectPort();
  rafId = requestAnimationFrame(tick);
  void rafId;
})();
