(() => {
  // Purely in-memory offscreen canvases — ZERO DOM/CSS modifications on any webpage,
  // so this extension pairs cleanly alongside WesselKroos/youtube-ambilight without conflicts!
  const BUF_W = 64;
  const BUF_H = 36;
  const GLOW_W = 96;
  const GLOW_H = 54;

  const frameBuf = document.createElement('canvas');
  frameBuf.width = BUF_W;
  frameBuf.height = BUF_H;
  const frameBufCtx = frameBuf.getContext('2d');

  const glowCanvas = document.createElement('canvas');
  glowCanvas.width = GLOW_W;
  glowCanvas.height = GLOW_H;
  const glowCtx = glowCanvas.getContext('2d', { willReadFrequently: true });

  let port = null;
  let cfg = {
    enabled: true,
    directionTop: true,
    directionLeft: true,
    directionRight: true,
    brightness: 100,
    contrast: 100,
    saturation: 100,
    vibrance: 100,
    blur2: 30,
    spread: 17,
    frameFading: 1.5,
    framerateLimit: 60
  };

  let configDirty = true;
  let lastDrawAt = 0;
  let lastBarSendAt = 0;
  let lastVideoTime = -1;
  let isBarActive = false;
  let cachedSamples = null;
  let rafId = null;

  const taintRetryAt = new WeakMap();

  function applyConfigPatch(patch) {
    if (!patch || typeof patch !== 'object') return;
    cfg = { ...cfg, ...patch };
    configDirty = true;
    if (!cfg.enabled) {
      sendBarInactive();
    }
  }

  function connectPort() {
    if (port) return;
    try {
      port = chrome.runtime.connect({ name: 'ambilight-stream' });
      port.onMessage.addListener((msg) => {
        if (msg && msg.type === 'config' && msg.config) {
          applyConfigPatch(msg.config);
        }
      });
      port.onDisconnect.addListener(() => {
        port = null;
        isBarActive = false;
      });
    } catch {
      port = null;
    }
  }

  function sendBarInactive() {
    if (!isBarActive) return;
    isBarActive = false;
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
      if (v.readyState < 2 || v.videoWidth === 0 || v.videoHeight === 0) continue;
      if (v.ended) continue;
      const isPlaying = !v.paused;
      if (!isPlaying && v.currentTime <= 0) continue;

      const r = v.getBoundingClientRect();
      if (r.width < 200 || r.height < 120) continue;
      const visW = Math.max(0, Math.min(r.right, vw) - Math.max(r.left, 0));
      const visH = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0));
      const area = visW * visH;
      if (area > bestArea) {
        bestArea = area;
        best = { video: v, rect: r, isPlaying };
      }
    }
    return best;
  }

  function radialMaskWeight(u, v) {
    const dx = (u - 0.5) / 0.72;
    const dy = (v - 0.44) / 0.70;
    const r = Math.hypot(dx, dy);
    if (r <= 0.44) return 1.0;
    if (r <= 0.68) return 1.0 - 0.35 * ((r - 0.44) / 0.24);
    if (r < 0.98) return 0.65 * (1.0 - (r - 0.68) / 0.30);
    return 0.0;
  }

  function sampleGlowBilinear(data, u, v) {
    if (u < 0 || u > 1 || v < 0 || v > 1) return [0, 0, 0];
    const mask = radialMaskWeight(u, v);
    if (mask <= 0.001) return [0, 0, 0];

    const gx = Math.max(0, Math.min(GLOW_W - 1.001, u * (GLOW_W - 1)));
    const gy = Math.max(0, Math.min(GLOW_H - 1.001, v * (GLOW_H - 1)));
    const x0 = Math.floor(gx);
    const y0 = Math.floor(gy);
    const x1 = Math.min(GLOW_W - 1, x0 + 1);
    const y1 = Math.min(GLOW_H - 1, y0 + 1);
    const fx = gx - x0;
    const fy = gy - y0;

    const i00 = (y0 * GLOW_W + x0) * 4;
    const i10 = (y0 * GLOW_W + x1) * 4;
    const i01 = (y1 * GLOW_W + x0) * 4;
    const i11 = (y1 * GLOW_W + x1) * 4;

    const w00 = (1 - fx) * (1 - fy);
    const w10 = fx * (1 - fy);
    const w01 = (1 - fx) * fy;
    const w11 = fx * fy;

    const a00 = data[i00 + 3] / 255;
    const a10 = data[i10 + 3] / 255;
    const a01 = data[i01 + 3] / 255;
    const a11 = data[i11 + 3] / 255;

    const r =
      data[i00] * a00 * w00 +
      data[i10] * a10 * w10 +
      data[i01] * a01 * w01 +
      data[i11] * a11 * w11;
    const g =
      data[i00 + 1] * a00 * w00 +
      data[i10 + 1] * a10 * w10 +
      data[i01 + 1] * a01 * w01 +
      data[i11 + 1] * a11 * w11;
    const b =
      data[i00 + 2] * a00 * w00 +
      data[i10 + 2] * a10 * w10 +
      data[i01 + 2] * a01 * w01 +
      data[i11 + 2] * a11 * w11;

    return [
      Math.max(0, Math.min(255, Math.round(r * mask))),
      Math.max(0, Math.min(255, Math.round(g * mask))),
      Math.max(0, Math.min(255, Math.round(b * mask)))
    ];
  }

  function renderOffscreenAndSampleSeam(video, rect, now, isPlaying) {
    if (!frameBufCtx || !glowCtx) return null;

    const dtSec = Math.min(0.2, Math.max(0.008, (now - lastDrawAt) / 1000));
    lastDrawAt = now;

    const fading = Math.max(0, Number(cfg.frameFading) || 0);
    const tau = fading > 0.01 ? Math.max(0.09, fading * 0.18) : 0.09;
    const blendAlpha = isPlaying ? 1 - Math.exp(-dtSec / tau) : 1.0;

    frameBufCtx.globalAlpha = blendAlpha;
    frameBufCtx.drawImage(video, 0, 0, BUF_W, BUF_H);
    frameBufCtx.globalAlpha = 1;

    const blurVal = Math.max(6, Number(cfg.blur2) || 30);
    const canvasBlurPx = Math.max(2.5, Math.min(10, 2.2 + blurVal * 0.095));
    const brightness = Math.max(30, Number(cfg.brightness) || 100);
    const contrast = Math.max(50, Number(cfg.contrast) || 100);
    const vibranceFactor = 1 + ((Number(cfg.vibrance) || 100) - 100) * 0.006;
    const sat = Math.max(0, Math.round((Number(cfg.saturation) || 100) * vibranceFactor));

    glowCtx.clearRect(0, 0, GLOW_W, GLOW_H);
    glowCtx.filter = `blur(${canvasBlurPx.toFixed(1)}px) brightness(${brightness}%) contrast(${contrast}%) saturate(${sat}%)`;
    glowCtx.drawImage(frameBuf, 14, 8, GLOW_W - 28, GLOW_H - 16);
    glowCtx.filter = 'none';

    const spreadFrac = Math.max(0.06, (Number(cfg.spread) || 17) / 100);
    const expandX = Math.max(rect.width * (0.18 + spreadFrac * 0.95), blurVal * 3.2);
    const expandTop = Math.max(rect.height * (0.22 + spreadFrac * 0.95), blurVal * 3.5, 180);
    const expandBottom = Math.max(rect.height * (0.20 + spreadFrac * 0.9), blurVal * 3.2);

    const padLeft = cfg.directionLeft ? expandX : 0;
    const padRight = cfg.directionRight ? expandX : 0;
    const padTop = cfg.directionTop ? expandTop : 0;
    const padBottom = expandBottom;

    const boxLeft = rect.left - padLeft;
    const boxTop = rect.top - padTop;
    const boxW = Math.max(1, rect.width + padLeft + padRight);
    const boxH = Math.max(1, rect.height + padTop + padBottom);

    const data = glowCtx.getImageData(0, 0, GLOW_W, GLOW_H).data;
    const vw = Math.max(1, window.innerWidth);
    const vh = Math.max(1, window.innerHeight);

    const topSamples = new Array(32 * 3);
    const vTopSeam = (0 - boxTop) / boxH;
    for (let i = 0; i < 32; i++) {
      const sx = ((i + 0.5) / 32) * vw;
      const u = (sx - boxLeft) / boxW;
      const [r, g, b] = sampleGlowBilinear(data, u, vTopSeam);
      topSamples[i * 3] = r;
      topSamples[i * 3 + 1] = g;
      topSamples[i * 3 + 2] = b;
    }

    const leftSamples = new Array(16 * 3);
    const uLeftSeam = (0 - boxLeft) / boxW;
    for (let i = 0; i < 16; i++) {
      const sy = ((i + 0.5) / 16) * vh;
      const v = (sy - boxTop) / boxH;
      const [r, g, b] = sampleGlowBilinear(data, uLeftSeam, v);
      leftSamples[i * 3] = r;
      leftSamples[i * 3 + 1] = g;
      leftSamples[i * 3 + 2] = b;
    }

    return { topSamples, leftSamples };
  }

  function postBarFrame(rect, samples, sampleFromDesktop, preProcessed) {
    connectPort();
    if (!port) return;

    const dpr = window.devicePixelRatio || 1;
    const vw = Math.max(1, window.innerWidth);
    const topChromeHintPx = Math.max(0, Math.round((window.outerHeight - window.innerHeight) * dpr));
    const leftChromeHintPx = Math.max(0, Math.round((window.outerWidth - window.innerWidth) * dpr));

    isBarActive = true;
    try {
      port.postMessage({
        type: 'frame',
        active: true,
        sampleFromDesktop: Boolean(sampleFromDesktop),
        preProcessed: Boolean(preProcessed),
        videoLeftRatio: Math.max(0, Math.min(1, rect.left / vw)),
        videoRightRatio: Math.max(0, Math.min(1, rect.right / vw)),
        videoTopPx: rect.top * dpr,
        videoHeightPx: rect.height * dpr,
        topChromeHintPx,
        leftChromeHintPx,
        topSamples: samples ? samples.topSamples : undefined,
        leftSamples: samples ? samples.leftSamples : undefined
      });
    } catch {
      port = null;
      isBarActive = false;
    }
  }

  function tick(now) {
    rafId = requestAnimationFrame(tick);

    if (!cfg.enabled || document.hidden || document.fullscreenElement) {
      sendBarInactive();
      return;
    }

    const primary = findPrimaryVideo();
    if (!primary) {
      sendBarInactive();
      return;
    }

    const { video, rect, isPlaying } = primary;
    const limit = Math.max(15, Math.min(60, Number(cfg.framerateLimit) || 60));
    const barInterval = isPlaying ? 1000 / limit : 1000;
    const videoChanged = video.currentTime !== lastVideoTime;

    if (!configDirty && now - lastBarSendAt < barInterval) return;
    lastBarSendAt = now;
    const wasConfigDirty = configDirty;
    configDirty = false;

    const retryAt = taintRetryAt.get(video) || 0;
    if (retryAt > now) {
      postBarFrame(rect, null, true, false);
      return;
    }

    if (isPlaying || videoChanged || wasConfigDirty || !cachedSamples) {
      try {
        cachedSamples = renderOffscreenAndSampleSeam(video, rect, now, isPlaying);
        lastVideoTime = video.currentTime;
      } catch {
        taintRetryAt.set(video, now + 2000);
        postBarFrame(rect, null, true, false);
        return;
      }
    }

    postBarFrame(rect, cachedSamples, false, true);
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) sendBarInactive();
  });
  document.addEventListener('fullscreenchange', () => {
    if (document.fullscreenElement) sendBarInactive();
  });
  window.addEventListener('scroll', () => {
    configDirty = true;
  }, { passive: true });
  window.addEventListener('resize', () => {
    configDirty = true;
  }, { passive: true });
  window.addEventListener('beforeunload', sendBarInactive);

  try {
    chrome.storage.local.get(cfg, (stored) => {
      if (!chrome.runtime.lastError && stored) {
        applyConfigPatch(stored);
      }
    });
    chrome.storage.onChanged.addListener((changes, area) => {
      if (area !== 'local') return;
      const patch = {};
      for (const [key, { newValue }] of Object.entries(changes)) {
        if (key in cfg) patch[key] = newValue;
      }
      if (Object.keys(patch).length > 0) {
        applyConfigPatch(patch);
      }
    });
  } catch {
    // Ignore
  }

  connectPort();
  rafId = requestAnimationFrame(tick);
  void rafId;
})();
