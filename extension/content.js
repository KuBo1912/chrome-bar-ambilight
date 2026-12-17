(() => {
  const BUF_W = 64;
  const BUF_H = 36;
  const GLOW_W = 96;
  const GLOW_H = 54;
  const CSS_W = 160;
  const CSS_H = 90;

  const isYouTube = /(^|\.)youtube\.com$/i.test(location.hostname);

  // Single low-res offscreen buffer shared by BOTH page glow AND Chrome bar edge sampling
  // => 1 drawImage/frame + 100% identical colors & smoothing between page and Chrome bars!
  const frameBuf = document.createElement('canvas');
  frameBuf.width = BUF_W;
  frameBuf.height = BUF_H;
  const frameBufCtx = frameBuf.getContext('2d', { willReadFrequently: true });

  let glowLayer = null;
  let glowCanvas = null;
  let glowCtx = null;
  let pageGlowVisible = false;

  // Cached DOM styles so we never trigger redundant style/layout recalculations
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

  let lastGlowDrawAt = 0;
  let lastBarSendAt = 0;
  let lastVideoTime = -1;
  let isBarActive = false;
  let cachedSamples = null;
  let rafId = null;

  // Cooldown map instead of permanent blacklist (Twitch pre-roll ads can switch to normal streams on the same <video>)
  const taintRetryAt = new WeakMap();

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
      glowCtx = glowCanvas.getContext('2d');
      glowLayer.appendChild(glowCanvas);
      document.body.prepend(glowLayer);
    } else {
      glowCanvas = glowLayer.querySelector('#cba-page-glow-canvas');
      glowCtx = glowCanvas ? glowCanvas.getContext('2d') : null;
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
          cfg = { ...cfg, ...msg.config };
          if (!cfg.enabled) {
            sendBarInactive();
            setPageGlowActive(false);
          } else if (!cfg.pageGlowEnabled) {
            setPageGlowActive(false);
          }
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
      // Support paused videos (with decoded frame) on ALL sites so pausing keeps ambient smoothly lit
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

  // Extract 32 top samples (weighted top ~28% of video) + 16 left samples (weighted left ~25%)
  // directly from the ALREADY-SMOOTHED frameBuf so Chrome bars match the page glow 100%!
  function extractEdgeSamplesFromFrameBuf() {
    const data = frameBufCtx.getImageData(0, 0, BUF_W, BUF_H).data;

    const topRows = 10; // ~28% of 36 rows — blends video body colors cleanly past thin HUD bars
    const topSamples = new Array(32 * 3);
    for (let i = 0; i < 32; i++) {
      const x0 = i * 2;
      let r = 0;
      let g = 0;
      let b = 0;
      let wSum = 0;
      for (let y = 0; y < topRows; y++) {
        // Gentle top-biased weights (1.4 at y=0 -> 0.6 at y=9)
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

    const leftCols = 16; // 25% of 64 cols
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

    // Identical exponential temporal smoothing curve to Rust renderer.rs
    const fading = Math.max(0, Number(cfg.frameFading) || 0);
    const tau = fading > 0.01 ? Math.max(0.11, fading * 0.22) : 0.11;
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
      return;
    }

    ensureGlowLayer();
    if (!glowCanvas || !glowCtx) return;

    // Low-res offscreen blur on 96x54 canvas (<0.05ms GPU!) then hardware bilinear upscale — ZERO HiDPI stutter!
    const blurVal = Math.max(6, Number(cfg.blur2) || 30);
    const canvasBlurPx = Math.max(2.5, Math.min(10, 2.2 + blurVal * 0.095));
    const brightness = Math.max(30, Number(cfg.brightness) || 100);
    const contrast = Math.max(50, Number(cfg.contrast) || 100);
    // Match Rust renderer.rs baseline (100% saturation + 100% vibrance = 100% neutral)
    const vibranceFactor = 1 + ((Number(cfg.vibrance) || 100) - 100) * 0.006;
    const sat = Math.max(0, Math.round((Number(cfg.saturation) || 100) * vibranceFactor));

    glowCtx.clearRect(0, 0, GLOW_W, GLOW_H);
    glowCtx.filter = `blur(${canvasBlurPx.toFixed(1)}px) brightness(${brightness}%) contrast(${contrast}%) saturate(${sat}%)`;
    // Draw frameBuf inset inside 96x54 so blur feathers smoothly inside canvas bounds with zero clipped edges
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
    const effectiveOpacity = Math.min(1, baseOpacity * (lightMode ? 0.42 : 0.88)).toFixed(3);
    if (effectiveOpacity !== lastOpacityCss) {
      glowCanvas.style.opacity = effectiveOpacity;
      lastOpacityCss = effectiveOpacity;
    }

    const maskCss = isYouTube
      ? 'radial-gradient(ellipse 72% 70% at 50% 42%, #000 44%, rgba(0,0,0,0.65) 68%, transparent 98%)'
      : 'radial-gradient(ellipse 72% 70% at 50% 50%, #000 42%, rgba(0,0,0,0.6) 70%, transparent 98%)';
    if (maskCss !== lastMaskCss) {
      glowCanvas.style.webkitMaskImage = maskCss;
      glowCanvas.style.maskImage = maskCss;
      lastMaskCss = maskCss;
    }

    // On non-YouTube pages (Twitch, Bilibili, etc.), punch out exact video rect so additive screen glow never washes out video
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
  }

  function postBarFrame(rect, samples, sampleFromDesktop) {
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

    // 1. Update page glow at configured framerate (skip redundant redraws when paused and video time unchanged)
    const limit = Math.max(15, Math.min(60, Number(cfg.framerateLimit) || 60));
    const glowInterval = 1000 / limit;
    const videoChanged = video.currentTime !== lastVideoTime;

    if (isPlaying || videoChanged || !pageGlowVisible) {
      if (now - lastGlowDrawAt >= glowInterval || !pageGlowVisible) {
        if (updateFrameBuffer(video, now, isPlaying)) {
          lastVideoTime = video.currentTime;
          renderPageGlow(rect);
        }
      }
    }

    // 2. Stream Chrome bar samples at 30 Hz when playing, or 1 Hz keep-alive heartbeat when paused
    //    (prevents Rust app's 3.5s HEARTBEAT_TIMEOUT from turning off bars after pausing!)
    const barInterval = isPlaying ? 33 : 1000;
    if (now - lastBarSendAt < barInterval) return;
    lastBarSendAt = now;

    const retryAt = taintRetryAt.get(video) || 0;
    if (retryAt > now) {
      // Currently in CORS-fallback cooldown -> let Rust GPU sample live video edges directly from DesktopTex!
      postBarFrame(rect, null, true);
      return;
    }

    if (isPlaying || !cachedSamples || videoChanged) {
      try {
        cachedSamples = extractEdgeSamplesFromFrameBuf();
      } catch {
        // Cross-origin / DRM video: retry in 2s and fall back to GPU DesktopTex sampling immediately!
        taintRetryAt.set(video, now + 2000);
        postBarFrame(rect, null, true);
        return;
      }
    }

    postBarFrame(rect, cachedSamples, false);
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
  window.addEventListener('scroll', updateScrollState, { passive: true });
  window.addEventListener('beforeunload', () => {
    sendBarInactive();
    setPageGlowActive(false);
  });

  try {
    chrome.storage.local.get(cfg, (stored) => {
      if (!chrome.runtime.lastError && stored) {
        cfg = { ...cfg, ...stored };
      }
    });
  } catch {
    // Ignore
  }

  connectPort();
  rafId = requestAnimationFrame(tick);
  void rafId;
})();
