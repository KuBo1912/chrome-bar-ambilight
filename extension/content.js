(() => {
  const BUF_W = 64;
  const BUF_H = 36;
  const GLOW_W = 96;
  const GLOW_H = 54;
  const CSS_W = 160;
  const CSS_H = 90;

  const isYouTube = /(^|\.)youtube\.com$/i.test(location.hostname);

  const frameBuf = document.createElement('canvas');
  frameBuf.width = BUF_W;
  frameBuf.height = BUF_H;
  const frameBufCtx = frameBuf.getContext('2d', { willReadFrequently: true });

  let glowLayer = null;
  let glowCanvas = null;
  let glowCtx = null;
  let pageGlowVisible = false;

  let lastTransformCss = '';
  let lastOpacityCss = '';
  let lastClipCss = '';
  let lastMaskCss = '';

  let port = null;
  let cfg = {
    enabled: true,
    pageGlowEnabled: true,
    pageOpacity: 90,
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
  let lastGlowDrawAt = 0;
  let lastBarSendAt = 0;
  let lastVideoTime = -1;
  let isBarActive = false;
  let cachedSamples = null;
  let cachedPreProcessed = false;
  let rafId = null;

  const taintRetryAt = new WeakMap();

  function applyConfigPatch(patch) {
    if (!patch || typeof patch !== 'object') return;
    cfg = { ...cfg, ...patch };
    configDirty = true;
    if (!cfg.enabled) {
      sendBarInactive();
      setPageGlowActive(false);
    } else if (!cfg.pageGlowEnabled) {
      setPageGlowActive(false);
    }
  }

  function ensureGlowLayer() {
    if (glowLayer && glowLayer.isConnected) return;
    if (!document.body) return;

    glowLayer = document.getElementById('cba-page-glow-layer');
    if (!glowLayer) {
      glowLayer = document.createElement('div');
      glowLayer.id = 'cba-page-glow-layer';
      if (!isYouTube) {
        glowLayer.classList.add('cba-overlay-mode');
      }
      glowCanvas = document.createElement('canvas');
      glowCanvas.id = 'cba-page-glow-canvas';
      glowCanvas.width = GLOW_W;
      glowCanvas.height = GLOW_H;
      glowCtx = glowCanvas.getContext('2d', { willReadFrequently: true });
      glowLayer.appendChild(glowCanvas);
      document.body.prepend(glowLayer);
    } else {
      glowCanvas = glowLayer.querySelector('#cba-page-glow-canvas');
      glowCtx = glowCanvas ? glowCanvas.getContext('2d', { willReadFrequently: true }) : null;
    }
  }

  function isYouTubeLightMode() {
    if (!isYouTube) return false;
    return !document.documentElement.hasAttribute('dark');
  }

  function setPageGlowActive(active) {
    if (pageGlowVisible === active) return;
    pageGlowVisible = active;
    if (isYouTube) {
      document.documentElement.classList.toggle('cba-yt-ambient', active);
      if (active) {
        document.documentElement.classList.toggle('cba-yt-light', isYouTubeLightMode());
      } else {
        document.documentElement.classList.remove('cba-yt-light', 'cba-scrolled');
      }
    }
    if (glowLayer) {
      glowLayer.classList.toggle('cba-visible', active);
    }
  }

  function updateScrollState() {
    if (!isYouTube || !pageGlowVisible) return;
    document.documentElement.classList.toggle('cba-scrolled', window.scrollY > 40);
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

  // Exact match to CSS radial-gradient mask applied to #cba-page-glow-canvas
  function radialMaskWeight(u, v) {
    const cy = isYouTube ? 0.42 : 0.50;
    const dx = (u - 0.5) / 0.72;
    const dy = (v - cy) / 0.70;
    const r = Math.hypot(dx, dy);
    if (isYouTube) {
      if (r <= 0.44) return 1.0;
      if (r <= 0.68) return 1.0 - 0.35 * ((r - 0.44) / 0.24);
      if (r < 0.98) return 0.65 * (1.0 - (r - 0.68) / 0.30);
      return 0.0;
    }
    if (r <= 0.42) return 1.0;
    if (r <= 0.70) return 1.0 - 0.40 * ((r - 0.42) / 0.28);
    if (r < 0.98) return 0.60 * (1.0 - (r - 0.70) / 0.28);
    return 0.0;
  }

  function sampleGlowBilinear(data, u, v, effectiveOpacity) {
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

    const gain = mask * effectiveOpacity;
    return [
      Math.max(0, Math.min(255, Math.round(r * gain))),
      Math.max(0, Math.min(255, Math.round(g * gain))),
      Math.max(0, Math.min(255, Math.round(b * gain)))
    ];
  }

  // Samples the EXACT post-blur, post-filter RGB rendered on screen along the top seam (y = 0)
  // and left seam (x = 0) so Chrome's top/left bars match YouTube pixel-for-pixel at 0ms lag!
  function sampleSeamFromGlowCanvas(geom) {
    const data = glowCtx.getImageData(0, 0, GLOW_W, GLOW_H).data;
    const vw = Math.max(1, window.innerWidth);
    const vh = Math.max(1, window.innerHeight);
    const { boxLeft, boxTop, boxW, boxH, effectiveOpacity } = geom;

    const topSamples = new Array(32 * 3);
    const vTopSeam = (0 - boxTop) / boxH;
    for (let i = 0; i < 32; i++) {
      const sx = ((i + 0.5) / 32) * vw;
      const u = (sx - boxLeft) / boxW;
      const [r, g, b] = sampleGlowBilinear(data, u, vTopSeam, effectiveOpacity);
      topSamples[i * 3] = r;
      topSamples[i * 3 + 1] = g;
      topSamples[i * 3 + 2] = b;
    }

    const leftSamples = new Array(16 * 3);
    const uLeftSeam = (0 - boxLeft) / boxW;
    for (let i = 0; i < 16; i++) {
      const sy = ((i + 0.5) / 16) * vh;
      const v = (sy - boxTop) / boxH;
      const [r, g, b] = sampleGlowBilinear(data, uLeftSeam, v, effectiveOpacity);
      leftSamples[i * 3] = r;
      leftSamples[i * 3 + 1] = g;
      leftSamples[i * 3 + 2] = b;
    }

    return { topSamples, leftSamples };
  }

  // Fallback raw edge sampler when Page Ambient Glow is turned off by the user
  function extractEdgeSamplesFromFrameBuf() {
    const data = frameBufCtx.getImageData(0, 0, BUF_W, BUF_H).data;
    const topRows = 10;
    const topSamples = new Array(32 * 3);
    for (let i = 0; i < 32; i++) {
      const x0 = i * 2;
      let r = 0;
      let g = 0;
      let b = 0;
      let wSum = 0;
      for (let y = 0; y < topRows; y++) {
        const w = 1.4 - (y / topRows) * 0.8;
        for (let dx = 0; dx < 2; dx++) {
          const idx = (y * BUF_W + x0 + dx) * 4;
          r += data[idx] * w;
          g += data[idx + 1] * w;
          b += data[idx + 2] * w;
          wSum += w;
        }
      }
      topSamples[i * 3] = Math.round(r / wSum);
      topSamples[i * 3 + 1] = Math.round(g / wSum);
      topSamples[i * 3 + 2] = Math.round(b / wSum);
    }

    const leftCols = 16;
    const leftSamples = new Array(16 * 3);
    for (let i = 0; i < 16; i++) {
      const y0 = Math.floor((i * BUF_H) / 16);
      const y1 = Math.max(y0 + 1, Math.floor(((i + 1) * BUF_H) / 16));
      let r = 0;
      let g = 0;
      let b = 0;
      let wSum = 0;
      for (let y = y0; y < y1; y++) {
        for (let x = 0; x < leftCols; x++) {
          const w = 1.4 - (x / leftCols) * 0.8;
          const idx = (y * BUF_W + x) * 4;
          r += data[idx] * w;
          g += data[idx + 1] * w;
          b += data[idx + 2] * w;
          wSum += w;
        }
      }
      leftSamples[i * 3] = Math.round(r / wSum);
      leftSamples[i * 3 + 1] = Math.round(g / wSum);
      leftSamples[i * 3 + 2] = Math.round(b / wSum);
    }
    return { topSamples, leftSamples };
  }

  function updateFrameBuffer(video, now, isPlaying) {
    if (!frameBufCtx) return false;
    const dtSec = Math.min(0.2, Math.max(0.008, (now - lastGlowDrawAt) / 1000));
    lastGlowDrawAt = now;

    const fading = Math.max(0, Number(cfg.frameFading) || 0);
    const tau = fading > 0.01 ? Math.max(0.09, fading * 0.18) : 0.09;
    const blendAlpha = isPlaying ? 1 - Math.exp(-dtSec / tau) : 1.0;

    try {
      frameBufCtx.globalAlpha = blendAlpha;
      frameBufCtx.drawImage(video, 0, 0, BUF_W, BUF_H);
      frameBufCtx.globalAlpha = 1;
      return true;
    } catch {
      return false;
    }
  }

  function renderPageGlow(rect) {
    if (!cfg.pageGlowEnabled || Number(cfg.pageOpacity) <= 0) {
      setPageGlowActive(false);
      return null;
    }

    ensureGlowLayer();
    if (!glowCanvas || !glowCtx) return null;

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

    const boxLeft = Math.round(rect.left - padLeft);
    const boxTop = Math.round(rect.top - padTop);
    const boxW = Math.max(1, Math.round(rect.width + padLeft + padRight));
    const boxH = Math.max(1, Math.round(rect.height + padTop + padBottom));

    const sx = (boxW / CSS_W).toFixed(4);
    const sy = (boxH / CSS_H).toFixed(4);
    const transformCss = `translate3d(${boxLeft}px, ${boxTop}px, 0) scale(${sx}, ${sy})`;
    if (transformCss !== lastTransformCss) {
      glowCanvas.style.transform = transformCss;
      lastTransformCss = transformCss;
    }

    const lightMode = isYouTubeLightMode();
    const baseOpacity = Math.max(0, Math.min(1.5, (Number(cfg.pageOpacity) || 90) / 100));
    const effectiveOpacity = Math.min(1, baseOpacity * (lightMode ? 0.42 : 0.9));
    const opacityCss = effectiveOpacity.toFixed(3);
    if (opacityCss !== lastOpacityCss) {
      glowCanvas.style.opacity = opacityCss;
      lastOpacityCss = opacityCss;
    }

    const maskCss = isYouTube
      ? 'radial-gradient(ellipse 72% 70% at 50% 42%, #000 44%, rgba(0,0,0,0.65) 68%, transparent 98%)'
      : 'radial-gradient(ellipse 72% 70% at 50% 50%, #000 42%, rgba(0,0,0,0.60) 70%, transparent 98%)';
    if (maskCss !== lastMaskCss) {
      glowCanvas.style.webkitMaskImage = maskCss;
      glowCanvas.style.maskImage = maskCss;
      lastMaskCss = maskCss;
    }

    if (!isYouTube && glowLayer) {
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const l = Math.max(0, Math.round(rect.left));
      const t = Math.max(0, Math.round(rect.top));
      const r = Math.min(vw, Math.round(rect.right));
      const b = Math.min(vh, Math.round(rect.bottom));
      const clipCss = `polygon(evenodd, 0 0, ${vw}px 0, ${vw}px ${vh}px, 0 ${vh}px, 0 0, ${l}px ${t}px, ${r}px ${t}px, ${r}px ${b}px, ${l}px ${b}px, ${l}px ${t}px)`;
      if (clipCss !== lastClipCss) {
        glowLayer.style.clipPath = clipCss;
        lastClipCss = clipCss;
      }
    }

    setPageGlowActive(true);
    updateScrollState();
    return { boxLeft, boxTop, boxW, boxH, effectiveOpacity };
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
      setPageGlowActive(false);
      return;
    }

    const primary = findPrimaryVideo();
    if (!primary) {
      sendBarInactive();
      setPageGlowActive(false);
      return;
    }

    const { video, rect, isPlaying } = primary;

    const limit = Math.max(15, Math.min(60, Number(cfg.framerateLimit) || 60));
    const glowInterval = 1000 / limit;
    const videoChanged = video.currentTime !== lastVideoTime;
    let glowGeom = null;
    let drewNow = false;

    if (isPlaying || videoChanged || configDirty || !pageGlowVisible) {
      if (now - lastGlowDrawAt >= glowInterval || configDirty || !pageGlowVisible) {
        if (updateFrameBuffer(video, now, isPlaying)) {
          lastVideoTime = video.currentTime;
          glowGeom = renderPageGlow(rect);
          drewNow = true;
        }
      }
    }

    // Stream at 60 Hz (same frame as page glow!) while playing or on config change, 1 Hz keep-alive while paused
    const barInterval = isPlaying ? glowInterval : 1000;
    if (!configDirty && now - lastBarSendAt < barInterval) return;
    lastBarSendAt = now;
    const wasConfigDirty = configDirty;
    configDirty = false;

    const retryAt = taintRetryAt.get(video) || 0;
    if (retryAt > now) {
      postBarFrame(rect, null, true, false);
      return;
    }

    if (drewNow || wasConfigDirty || !cachedSamples) {
      try {
        if (glowGeom && glowCtx) {
          cachedSamples = sampleSeamFromGlowCanvas(glowGeom);
          cachedPreProcessed = true;
        } else {
          cachedSamples = extractEdgeSamplesFromFrameBuf();
          cachedPreProcessed = false;
        }
      } catch {
        taintRetryAt.set(video, now + 2000);
        postBarFrame(rect, null, true, false);
        return;
      }
    }

    postBarFrame(rect, cachedSamples, false, cachedPreProcessed);
  }

  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      sendBarInactive();
      setPageGlowActive(false);
    }
  });
  document.addEventListener('fullscreenchange', () => {
    if (document.fullscreenElement) {
      sendBarInactive();
      setPageGlowActive(false);
    }
  });
  window.addEventListener('scroll', () => {
    updateScrollState();
    configDirty = true;
  }, { passive: true });
  window.addEventListener('resize', () => {
    configDirty = true;
  }, { passive: true });
  window.addEventListener('beforeunload', () => {
    sendBarInactive();
    setPageGlowActive(false);
  });

  // Listen directly to chrome.storage.onChanged so Popup sliders ALWAYS update YouTube ambient immediately!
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
