(() => {
  const THEMES = ["light", "dark", "midnight"];
  const THEME_LABELS = { light: "亮色", dark: "暗色", midnight: "午夜" };
  const THEME_COLORS = { light: "#faf6f0", dark: "#201b18", midnight: "#0c1321" };
  const STORAGE_KEY = "moon-site-theme";

  const root = document.documentElement;
  const themeMeta = document.querySelector('meta[name="theme-color"]');
  const themeStatus = document.getElementById("theme-status");
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");

  function readStoredTheme() {
    try {
      return window.localStorage.getItem(STORAGE_KEY);
    } catch {
      return null;
    }
  }

  function storeTheme(theme) {
    try {
      window.localStorage.setItem(STORAGE_KEY, theme);
    } catch {
      /* 隐私模式下无法写入本地存储时忽略 */
    }
  }

  const storedTheme = readStoredTheme();
  const systemTheme = window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
  let currentTheme = THEMES.includes(storedTheme) ? storedTheme : systemTheme;

  function applyTheme(theme, { animate = true } = {}) {
    if (!THEMES.includes(theme)) return;
    const previous = currentTheme;
    currentTheme = theme;
    root.dataset.theme = theme;
    if (themeMeta) themeMeta.setAttribute("content", THEME_COLORS[theme]);

    document.querySelectorAll("[data-theme-choice]").forEach((control) => {
      const selected = control.dataset.themeChoice === theme;
      control.setAttribute("aria-pressed", String(selected));
    });

    const shouldAnimate = animate && previous !== theme && !reduceMotion.matches;
    document.querySelectorAll(".shot[data-shot-theme]").forEach((image) => {
      const incoming = image.dataset.shotTheme === theme;
      image.classList.remove("is-entering");
      image.classList.toggle("is-active", incoming);
      if (incoming) {
        image.removeAttribute("aria-hidden");
        if (shouldAnimate) {
          void image.offsetWidth;
          image.classList.add("is-entering");
        }
      } else {
        image.setAttribute("aria-hidden", "true");
      }
    });

    if (previous !== theme && themeStatus) {
      themeStatus.textContent = `已切换到${THEME_LABELS[theme]}主题`;
    }
    storeTheme(theme);
  }

  document.querySelectorAll(".shot").forEach((image) => {
    image.addEventListener("animationend", () => image.classList.remove("is-entering"));
  });

  document.querySelectorAll("[data-theme-choice]").forEach((control) => {
    control.addEventListener("click", () => applyTheme(control.dataset.themeChoice));
  });

  applyTheme(currentTheme, { animate: false });

  const primaryDownload = document.getElementById("primary-download");
  const primaryLabel = document.getElementById("primary-download-label");

  const DOWNLOADS = {
    windows: { datasetKey: "win", label: "下载 Moon · Windows x64" },
    "mac-arm": { datasetKey: "macArm", label: "下载 Moon · macOS (Apple Silicon)" },
    "mac-x64": { datasetKey: "macX64", label: "下载 Moon · macOS (Intel)" },
    "linux-appimage": { datasetKey: "linux", label: "下载 Moon · Linux x64" },
  };

  function detectPlatform() {
    const userAgent = navigator.userAgent || "";
    if (/Android|iPhone|iPad|iPod/i.test(userAgent)) return null;
    if (/Macintosh/i.test(userAgent) && navigator.maxTouchPoints > 1) return null;
    if (/Windows/i.test(userAgent)) return "windows";
    if (/Macintosh|Mac OS X/i.test(userAgent)) return "mac-arm";
    if (/Linux/i.test(userAgent) && !/Android/i.test(userAgent)) return "linux-appimage";
    return null;
  }

  function highlightPlatform(key) {
    const config = DOWNLOADS[key];
    if (!config || !primaryDownload) return;
    const href = primaryDownload.dataset[config.datasetKey];
    if (!href) return;
    primaryDownload.setAttribute("href", href);
    if (primaryLabel) primaryLabel.textContent = config.label;

    document.querySelectorAll(".platform-row").forEach((row) => {
      const matched = row.dataset.platform === key;
      row.classList.toggle("is-detected", matched);
      const badge = row.querySelector(".platform-detected");
      if (badge) badge.hidden = !matched;
      const action = row.querySelector(".platform-action");
      if (action) {
        action.classList.toggle("btn-primary", matched);
        action.classList.toggle("btn-ghost", !matched);
      }
    });
  }

  const platform = detectPlatform();
  if (platform) highlightPlatform(platform);

  if (platform && platform.startsWith("mac")) {
    const data = navigator.userAgentData;
    if (data && typeof data.getHighEntropyValues === "function") {
      data
        .getHighEntropyValues(["architecture"])
        .then((values) => {
          if (values && values.architecture === "x86") highlightPlatform("mac-x64");
        })
        .catch(() => {});
    }
  }
})();
