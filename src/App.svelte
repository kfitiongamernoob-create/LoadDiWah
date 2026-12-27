<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen } from "@tauri-apps/api/event";
  import { readText } from "@tauri-apps/plugin-clipboard-manager";
  import { open } from "@tauri-apps/plugin-dialog";
  import { check } from "@tauri-apps/plugin-updater";
  import { relaunch } from "@tauri-apps/plugin-process";

  interface QualityOption {
    height: number;
    label: string;
    est_size_bytes: number;
  }

  interface VideoInfo {
    title: string;
    uploader: string;
    thumbnail: string;
    duration_str: string;
    qualities: QualityOption[];
    audio_size_bytes: number;
  }

  interface DownloadJob {
    id: string;
    title: string;
    thumbnail: string;
    quality: string;
    format: string;
    percent: number;
    speed: string;
    eta: string;
    status: "downloading" | "merging" | "done" | "error";
    message: string;
  }

  let theme = $state<"dark" | "light">("dark");
  let outputDir = $state<string>("");
  let speedLimit = $state<string>("");
  let browserCookies = $state<string>("");
  let isAnalyzing = $state<boolean>(false);
  let errorToast = $state<string>("");

  let pendingUrl = $state<string>("");
  let videoInfo = $state<VideoInfo | null>(null);
  let selectedHeight = $state<number>(1080);
  let selectedFormat = $state<"mp4" | "mkv" | "webm" | "mp3">("mp4");

  let jobs = $state<DownloadJob[]>([]);

  let updateState = $state<"idle" | "checking" | "downloading">("idle");
  let updatePercent = $state<number>(0);

  function formatBytes(bytes: number): string {
    if (!bytes || bytes <= 0) return "ไม่ทราบขนาด";
    const units = ["B", "KB", "MB", "GB"];
    let i = 0;
    let val = bytes;
    while (val >= 1024 && i < units.length - 1) {
      val /= 1024;
      i++;
    }
    return `~${val.toFixed(1)} ${units[i]}`;
  }

  let currentEstSize = $derived.by(() => {
    if (!videoInfo) return "";
    if (selectedFormat === "mp3") return formatBytes(videoInfo.audio_size_bytes);
    const q = videoInfo.qualities.find((x) => x.height === selectedHeight);
    return formatBytes(q?.est_size_bytes ?? 0);
  });

  function showError(msg: string) {
    errorToast = msg;
    setTimeout(() => {
      if (errorToast === msg) errorToast = "";
    }, 6000);
  }

  function saveBrowser() {
    localStorage.setItem("loaddiwah_browser", browserCookies);
  }

  async function pickFolder() {
    const selected = await open({ directory: true, multiple: false, title: "เลือกโฟลเดอร์เก็บไฟล์" });
    if (typeof selected === "string") {
      outputDir = selected;
      localStorage.setItem("loaddiwah_dir", selected);
    }
  }

  async function pasteAndAnalyze() {
    try {
      const clip = (await readText())?.trim() ?? "";
      if (!clip.startsWith("http")) {
        showError("ไม่พบลิงก์ YouTube ในคลิปบอร์ด — ก๊อปลิงก์มาก่อนแล้วกดปุ่มนี้ได้เลย");
        return;
      }
      isAnalyzing = true;
      pendingUrl = clip;
      const info = await invoke<VideoInfo>("fetch_video_info", {
        url: clip,
        browser: browserCookies,
      });
      videoInfo = info;
      selectedHeight = info.qualities[0]?.height ?? 1080;
      selectedFormat = "mp4";
    } catch (e: any) {
      showError(String(e));
    } finally {
      isAnalyzing = false;
    }
  }

  async function confirmDownload() {
    if (!videoInfo) return;
    if (!outputDir) {
      await pickFolder();
      if (!outputDir) return;
    }

    const q = videoInfo.qualities.find((x) => x.height === selectedHeight);
    const qualityLabel = selectedFormat === "mp3" ? "MP3 320k" : (q?.label ?? `${selectedHeight}p`);
    const id = crypto.randomUUID();

    jobs = [
      {
        id,
        title: videoInfo.title,
        thumbnail: videoInfo.thumbnail,
        quality: qualityLabel,
        format: selectedFormat.toUpperCase(),
        percent: 0,
        speed: "กำลังเริ่ม...",
        eta: "--:--",
        status: "downloading",
        message: "",
      },
      ...jobs,
    ];

    const urlToLoad = pendingUrl;
    const heightToLoad = selectedHeight;
    const fmtToLoad = selectedFormat;
    videoInfo = null;

    try {
      await invoke("start_download", {
        req: {
          id,
          url: urlToLoad,
          height: heightToLoad,
          quality_label: qualityLabel,
          format: fmtToLoad,
          output_dir: outputDir,
          speed_limit: speedLimit,
          browser: browserCookies,
        },
      });
    } catch (e: any) {
      showError(String(e));
    }
  }

  async function checkForUpdates(silent = false) {
    try {
      updateState = "checking";
      const update = await check();
      if (update) {
        updateState = "downloading";
        updatePercent = 0;
        let downloaded = 0;
        let total = 0;
        await update.downloadAndInstall((event) => {
          if (event.event === "Started") {
            total = event.data.contentLength ?? 0;
          } else if (event.event === "Progress") {
            downloaded += event.data.chunkLength;
            if (total > 0) updatePercent = Math.min(100, Math.round((downloaded / total) * 100));
          } else if (event.event === "Finished") {
            updatePercent = 100;
          }
        });
        await relaunch();
      } else {
        updateState = "idle";
        if (!silent) showError("LoadDiWah เป็นเวอร์ชันล่าสุดแล้ว ✅");
      }
    } catch (e: any) {
      updateState = "idle";
      if (!silent) showError(`เช็กอัปเดตไม่สำเร็จ: ${String(e)}`);
    }
  }

  onMount(() => {
    const savedDir = localStorage.getItem("loaddiwah_dir");
    if (savedDir) outputDir = savedDir;
    const savedTheme = localStorage.getItem("loaddiwah_theme") as "dark" | "light" | null;
    if (savedTheme) theme = savedTheme;
    const savedBrowser = localStorage.getItem("loaddiwah_browser");
    if (savedBrowser) browserCookies = savedBrowser;

    const unlistenPromise = listen<any>("download-progress", (event) => {
      const p = event.payload;
      jobs = jobs.map((j) =>
        j.id === p.id
          ? {
              ...j,
              percent: p.percent,
              speed: p.speed || j.speed,
              eta: p.eta || j.eta,
              status: p.status,
              message: p.message,
            }
          : j
      );
    });

    checkForUpdates(true);

    return () => {
      unlistenPromise.then((fn) => fn());
    };
  });

  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    localStorage.setItem("loaddiwah_theme", theme);
  }
</script>

<div class="app" data-theme={theme}>
  <header class="topbar">
    <div class="brand">
      <div class="logo-badge">⬇</div>
      <div>
        <h1>LoadDiWah</h1>
        <span class="subtitle">Lossless YouTube Downloader</span>
      </div>
    </div>

    <div class="actions">
      <button class="pill-btn" onclick={pickFolder} title={outputDir || "ยังไม่ได้เลือกโฟลเดอร์"}>
        📁 {outputDir ? outputDir.split("\\").pop() : "เลือกที่เก็บไฟล์"}
      </button>

      <select class="pill-select" bind:value={browserCookies} onchange={saveBrowser} title="ใช้คุกกี้จากบราวเซอร์ (กรณีติดกันบอท YouTube)">
        <option value="">🍪 โหมด: ออโต้</option>
        <option value="edge">🍪 Edge</option>
        <option value="chrome">🍪 Chrome</option>
        <option value="firefox">🍪 Firefox</option>
        <option value="brave">🍪 Brave</option>
      </select>

      <select class="pill-select" bind:value={speedLimit} title="จำกัดความเร็วโหลด">
        <option value="">⚡ สปีด: อิสระ</option>
        <option value="20M">⚡ สูงสุด 20 MB/s</option>
        <option value="10M">⚡ สูงสุด 10 MB/s</option>
        <option value="5M">⚡ สูงสุด 5 MB/s</option>
        <option value="2M">⚡ สูงสุด 2 MB/s</option>
      </select>

      <button class="pill-btn" onclick={() => checkForUpdates(false)} disabled={updateState !== "idle"}>
        {#if updateState === "downloading"}
          🔄 อัปเดต {updatePercent}%
        {:else if updateState === "checking"}
          🔄 เช็กอัปเดต...
        {:else}
          ✨ อัปเดต
        {/if}
      </button>

      <button class="icon-btn" onclick={toggleTheme} title="สลับธีมมืด/สว่าง">
        {theme === "dark" ? "☀️" : "🌙"}
      </button>
    </div>
  </header>

  <section class="hero">
    <button class="smash-btn" onclick={pasteAndAnalyze} disabled={isAnalyzing}>
      {#if isAnalyzing}
        <span class="spinner"></span> กำลังวิเคราะห์ความละเอียดคลิป...
      {:else}
        <span class="plus">＋</span> วางลิงก์ & โหลดดิวะ!
      {/if}
    </button>
    <p class="hint">แค่ก๊อป URL จาก YouTube แล้วกดปุ่มนี้ได้เลย — รองรับโหลดพร้อมกันหลายคลิป</p>
  </section>

  <main class="queue">
    {#if jobs.length === 0}
      <div class="empty"><p>ยังไม่มีรายการดาวน์โหลด</p></div>
    {:else}
      {#each jobs as job (job.id)}
        <div class="job-card">
          <img src={job.thumbnail} alt="" class="thumb" />
          <div class="job-info">
            <div class="job-title">{job.title}</div>
            <div class="job-meta">
              <span class="tag">{job.quality}</span>
              <span class="tag">{job.format}</span>
              {#if job.status === "downloading"}
                <span>{job.speed} • เหลือ {job.eta}</span>
              {:else if job.status === "merging"}
                <span>⚙️ กำลังรวมภาพและเสียง (Lossless)...</span>
              {:else if job.status === "done"}
                <span class="ok">✅ โหลดเสร็จแล้ว</span>
              {:else}
                <span class="err">❌ {job.message}</span>
              {/if}
            </div>
            <div class="bar-bg">
              <div class="bar-fill" class:done={job.status === "done"} style="width: {job.percent}%"></div>
            </div>
          </div>
          <div class="pct">{Math.round(job.percent)}%</div>
        </div>
      {/each}
    {/if}
  </main>

  {#if videoInfo}
    <div class="modal-backdrop" role="dialog">
      <div class="modal">
        <div class="modal-head">
          <img src={videoInfo.thumbnail} alt="" class="modal-thumb" />
          <div>
            <h2>{videoInfo.title}</h2>
            <p class="modal-sub">{videoInfo.uploader} • {videoInfo.duration_str}</p>
          </div>
        </div>

        <div class="field">
          <label for="fmt">สกุลไฟล์</label>
          <div class="seg-group" id="fmt">
            {#each ["mp4", "mkv", "webm", "mp3"] as fmt}
              <button class="seg-btn" class:active={selectedFormat === fmt} onclick={() => (selectedFormat = fmt as any)}>
                {fmt.toUpperCase()}
              </button>
            {/each}
          </div>
        </div>

        {#if selectedFormat !== "mp3"}
          <div class="field">
            <label for="qual">ความละเอียดที่มีให้โหลด (ตามจริงของคลิป)</label>
            <div class="qual-grid" id="qual">
              {#each videoInfo.qualities as q}
                <button class="qual-btn" class:active={selectedHeight === q.height} onclick={() => (selectedHeight = q.height)}>
                  <strong>{q.label}</strong>
                  <span>{formatBytes(q.est_size_bytes)}</span>
                </button>
              {/each}
            </div>
          </div>
        {/if}

        <div class="modal-footer">
          <div class="size-preview">ขนาดไฟล์โดยประมาณ: <strong>{currentEstSize}</strong></div>
          <div class="modal-btns">
            <button class="cancel-btn" onclick={() => (videoInfo = null)}>ยกเลิก</button>
            <button class="confirm-btn" onclick={confirmDownload}>เริ่มโหลดเลย</button>
          </div>
        </div>
      </div>
    </div>
  {/if}

  {#if errorToast}
    <div class="toast" onclick={() => (errorToast = "")} role="button" tabindex="0">
      <div class="toast-text">{errorToast}</div>
      <span class="toast-close">✕</span>
    </div>
  {/if}
</div>

<style>
  :global(body) {
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "SF Pro Display", "Segoe UI", sans-serif;
    background: transparent;
    user-select: none;
    overflow: hidden;
  }
  .app {
    --bg: rgba(20, 20, 24, 0.78);
    --card: rgba(38, 38, 44, 0.72);
    --border: rgba(255, 255, 255, 0.1);
    --text: #f5f5f7;
    --sub: #a1a1aa;
    --accent: #ff2d55;
    height: 100vh;
    display: flex;
    flex-direction: column;
    background: var(--bg);
    color: var(--text);
    padding: 18px 22px;
    box-sizing: border-box;
    transition: background 0.25s ease, color 0.25s ease;
  }
  .app[data-theme="light"] {
    --bg: rgba(245, 245, 247, 0.85);
    --card: rgba(255, 255, 255, 0.82);
    --border: rgba(0, 0, 0, 0.08);
    --text: #1d1d1f;
    --sub: #6e6e73;
  }
  .topbar { display: flex; justify-content: space-between; align-items: center; gap: 12px; margin-bottom: 18px; }
  .brand { display: flex; align-items: center; gap: 10px; }
  .logo-badge {
    width: 38px; height: 38px; border-radius: 11px;
    background: linear-gradient(135deg, #ff2d55, #ff5e3a);
    color: #fff; display: grid; place-items: center; font-weight: 800; font-size: 18px;
    box-shadow: 0 4px 14px rgba(255, 45, 85, 0.35);
  }
  h1 { margin: 0; font-size: 18px; font-weight: 700; letter-spacing: -0.3px; }
  .subtitle { font-size: 11px; color: var(--sub); }
  .actions { display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }
  .pill-btn, .pill-select, .icon-btn {
    background: var(--card); color: var(--text); border: 1px solid var(--border);
    border-radius: 999px; padding: 7px 13px; font-size: 12px; cursor: pointer;
    transition: transform 0.15s ease;
  }
  .pill-select option { background: #1c1c1e; color: #fff; }
  .pill-btn:hover, .icon-btn:hover { transform: translateY(-1px); }
  .hero { display: flex; flex-direction: column; align-items: center; margin-bottom: 18px; }
  .smash-btn {
    background: linear-gradient(135deg, var(--accent), #ff5e3a);
    color: #fff; border: none; border-radius: 18px; padding: 15px 34px;
    font-size: 16px; font-weight: 700; cursor: pointer; display: flex; align-items: center; gap: 10px;
    box-shadow: 0 10px 26px rgba(255, 45, 85, 0.35);
    transition: transform 0.12s cubic-bezier(0.34, 1.56, 0.64, 1);
  }
  .smash-btn:hover { transform: scale(1.03); }
  .smash-btn:active { transform: scale(0.95); }
  .smash-btn:disabled { opacity: 0.7; cursor: wait; }
  .hint { margin: 8px 0 0; font-size: 12px; color: var(--sub); }
  .queue { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 10px; padding-right: 4px; }
  .empty { margin: auto; color: var(--sub); font-size: 14px; }
  .job-card {
    display: flex; align-items: center; gap: 14px; background: var(--card);
    border: 1px solid var(--border); border-radius: 16px; padding: 12px;
  }
  .thumb { width: 96px; height: 54px; object-fit: cover; border-radius: 10px; background: #000; }
  .job-info { flex: 1; min-width: 0; }
  .job-title { font-size: 14px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-bottom: 5px; }
  .job-meta { display: flex; align-items: center; gap: 8px; font-size: 11px; color: var(--sub); margin-bottom: 8px; }
  .tag { background: rgba(255, 45, 85, 0.16); color: var(--accent); padding: 2px 7px; border-radius: 6px; font-weight: 600; }
  .ok { color: #30d158; font-weight: 600; }
  .err { color: #ff453a; font-weight: 600; }
  .bar-bg { height: 6px; background: var(--border); border-radius: 999px; overflow: hidden; }
  .bar-fill { height: 100%; background: linear-gradient(90deg, #ff2d55, #ff9f0a); border-radius: 999px; transition: width 0.16s linear; }
  .bar-fill.done { background: #30d158; }
  .pct { font-size: 14px; font-weight: 700; width: 46px; text-align: right; }
  .modal-backdrop {
    position: fixed; inset: 0; background: rgba(0, 0, 0, 0.55);
    backdrop-filter: blur(12px); display: grid; place-items: center; z-index: 50;
  }
  .modal {
    width: min(560px, 92vw); background: var(--card); border: 1px solid var(--border);
    border-radius: 22px; padding: 20px; box-shadow: 0 24px 60px rgba(0, 0, 0, 0.45);
  }
  .modal-head { display: flex; gap: 14px; align-items: center; margin-bottom: 16px; }
  .modal-thumb { width: 112px; height: 63px; border-radius: 12px; object-fit: cover; }
  .modal h2 { margin: 0 0 4px; font-size: 15px; line-height: 1.3; }
  .modal-sub { margin: 0; font-size: 12px; color: var(--sub); }
  .field { margin-bottom: 14px; }
  .field label { display: block; font-size: 12px; color: var(--sub); margin-bottom: 6px; }
  .seg-group { display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px; background: var(--border); padding: 4px; border-radius: 12px; }
  .seg-btn { border: none; background: transparent; color: var(--text); padding: 8px; border-radius: 9px; font-weight: 600; font-size: 12px; cursor: pointer; }
  .seg-btn.active { background: var(--accent); color: #fff; }
  .qual-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(125px, 1fr)); gap: 8px; max-height: 180px; overflow-y: auto; }
  .qual-btn {
    display: flex; flex-direction: column; align-items: flex-start; padding: 10px 12px;
    border-radius: 12px; border: 1px solid var(--border); background: transparent; color: var(--text); cursor: pointer; font-size: 12px;
  }
  .qual-btn span { color: var(--sub); font-size: 11px; margin-top: 2px; }
  .qual-btn.active { border-color: var(--accent); background: rgba(255, 45, 85, 0.14); }
  .modal-footer { display: flex; justify-content: space-between; align-items: center; margin-top: 18px; }
  .size-preview { font-size: 13px; color: var(--sub); }
  .modal-btns { display: flex; gap: 8px; }
  .cancel-btn { background: transparent; border: 1px solid var(--border); color: var(--text); padding: 9px 16px; border-radius: 12px; cursor: pointer; }
  .confirm-btn { background: var(--accent); border: none; color: #fff; padding: 9px 20px; border-radius: 12px; font-weight: 700; cursor: pointer; }
  .toast {
    position: fixed; bottom: 20px; left: 50%; transform: translateX(-50%);
    background: #1c1c1e; color: #fff; padding: 12px 18px; border-radius: 16px;
    font-size: 12px; box-shadow: 0 8px 24px rgba(0, 0, 0, 0.45); z-index: 100;
    max-width: 82vw; max-height: 140px; overflow-y: auto; display: flex; gap: 12px; align-items: flex-start; cursor: pointer;
    border: 1px solid rgba(255, 255, 255, 0.12);
  }
  .toast-text { flex: 1; line-height: 1.4; user-select: text; }
  .toast-close { opacity: 0.6; font-weight: 700; }
  .spinner {
    width: 14px; height: 14px; border: 2px solid rgba(255, 255, 255, 0.4);
    border-top-color: #fff; border-radius: 50%; animation: spin 0.7s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
