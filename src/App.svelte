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
    fps: number;
    label: string;
    est_size_bytes: number;
  }

  interface VideoInfo {
    title: string;
    uploader: string;
    thumbnail: string;
    duration_str: string;
    duration_sec: number;
    qualities: QualityOption[];
    audio_size_bytes: number;
  }

  interface DownloadJob {
    id: string;
    url: string;
    title: string;
    thumbnail: string;
    height: number;
    fps: number;
    quality: string;
    format: string;
    rawFormat: string;
    audioQuality: string;
    outputDir: string;
    filePath?: string;
    percent: number;
    downloaded?: string;
    total?: string;
    speed: string;
    eta: string;
    status: "downloading" | "merging" | "paused" | "done" | "error" | "cancelled";
    message: string;
  }

  const audioQualities = [
    { value: "320K", label: "320 kbps", sub: "ดีที่สุด", kbps: 320 },
    { value: "256K", label: "256 kbps", sub: "คุณภาพสูง", kbps: 256 },
    { value: "192K", label: "192 kbps", sub: "มาตรฐาน", kbps: 192 },
    { value: "128K", label: "128 kbps", sub: "ไฟล์เล็ก", kbps: 128 },
  ];

  let theme = $state<"dark" | "light">("dark");
  let outputDir = $state<string>("");
  let speedLimit = $state<string>("");
  let browserCookies = $state<string>("");
  let soundEnabled = $state<boolean>(true);
  let isAnalyzing = $state<boolean>(false);
  let errorToast = $state<string>("");

  let pendingUrl = $state<string>("");
  let videoInfo = $state<VideoInfo | null>(null);
  let selectedHeight = $state<number>(1080);
  let selectedFps = $state<number>(60);
  let selectedFormat = $state<"mp4" | "mkv" | "webm" | "mp3">("mp4");
  let selectedAudioQuality = $state<string>("320K");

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

  function estimateMp3Bytes(kbps: number): number {
    if (!videoInfo) return 0;
    if (videoInfo.duration_sec > 0) {
      return Math.round(((kbps * 1000) / 8) * videoInfo.duration_sec);
    }
    return videoInfo.audio_size_bytes;
  }

  let currentEstSize = $derived.by(() => {
    if (!videoInfo) return "";
    if (selectedFormat === "mp3") {
      const aq = audioQualities.find((x) => x.value === selectedAudioQuality) ?? audioQualities[0];
      return formatBytes(estimateMp3Bytes(aq.kbps));
    }
    const q = videoInfo.qualities.find((x) => x.height === selectedHeight && x.fps === selectedFps);
    return formatBytes(q?.est_size_bytes ?? 0);
  });

  function saveJobsToStorage(list: DownloadJob[]) {
    try {
      localStorage.setItem("loaddiwah_jobs", JSON.stringify(list.slice(0, 100)));
    } catch {}
  }

  function playDoneSound() {
    if (!soundEnabled) return;
    try {
      const ctx = new AudioContext();
      const now = ctx.currentTime;
      [880, 1318.5].forEach((freq, idx) => {
        const osc = ctx.createOscillator();
        const gain = ctx.createGain();
        osc.type = "sine";
        osc.frequency.setValueAtTime(freq, now + idx * 0.11);
        gain.gain.setValueAtTime(0.001, now + idx * 0.11);
        gain.gain.exponentialRampToValueAtTime(0.14, now + idx * 0.11 + 0.02);
        gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.11 + 0.42);
        osc.connect(gain);
        gain.connect(ctx.destination);
        osc.start(now + idx * 0.11);
        osc.stop(now + idx * 0.11 + 0.45);
      });
    } catch {}
  }

  function showError(msg: string) {
    errorToast = msg;
    setTimeout(() => {
      if (errorToast === msg) errorToast = "";
    }, 6000);
  }

  function saveBrowser() {
    localStorage.setItem("loaddiwah_browser", browserCookies);
  }

  function saveSpeed() {
    localStorage.setItem("loaddiwah_speed", speedLimit);
  }

  function toggleSound() {
    soundEnabled = !soundEnabled;
    localStorage.setItem("loaddiwah_sound", soundEnabled ? "1" : "0");
    if (soundEnabled) playDoneSound();
  }

  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    localStorage.setItem("loaddiwah_theme", theme);
  }

  async function pickFolder() {
    const selected = await open({ directory: true, multiple: false, title: "เลือกโฟลเดอร์เก็บไฟล์" });
    if (typeof selected === "string") {
      outputDir = selected;
      localStorage.setItem("loaddiwah_dir", selected);
    }
  }

  async function openJobFolder(job: DownloadJob) {
    if (!job.outputDir && !job.filePath) return;
    try {
      await invoke("open_folder", {
        path: job.outputDir ?? "",
        filePath: job.filePath ?? "",
        title: job.title ?? "",
      });
    } catch (e: any) {
      showError(String(e));
    }
  }

  function clearHistory() {
    jobs = jobs.filter((j) => j.status === "downloading" || j.status === "merging" || j.status === "paused");
    saveJobsToStorage(jobs);
  }

  async function pauseJob(job: DownloadJob) {
    jobs = jobs.map((j) =>
      j.id === job.id ? { ...j, status: "paused", message: "หยุดชั่วคราว" } : j
    );
    saveJobsToStorage(jobs);
    try {
      await invoke("pause_download", { id: job.id });
    } catch (e: any) {
      showError(String(e));
    }
  }

  async function resumeJob(job: DownloadJob) {
    jobs = jobs.map((j) =>
      j.id === job.id ? { ...j, status: "downloading", speed: "กำลังเชื่อมต่อ...", eta: "--:--", message: "" } : j
    );
    try {
      await invoke("start_download", {
        req: {
          id: job.id,
          url: job.url,
          height: job.height,
          fps: job.fps,
          quality_label: job.quality,
          format: job.rawFormat,
          audio_quality: job.audioQuality,
          output_dir: job.outputDir,
          speed_limit: speedLimit,
          browser: browserCookies,
        },
      });
    } catch (e: any) {
      showError(String(e));
    }
  }

  async function cancelJob(job: DownloadJob) {
    jobs = jobs.map((j) =>
      j.id === job.id ? { ...j, status: "cancelled", message: "ยกเลิกแล้ว", percent: 0 } : j
    );
    saveJobsToStorage(jobs);
    try {
      await invoke("cancel_download", { id: job.id });
    } catch (e: any) {
      showError(String(e));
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
      selectedFps = info.qualities[0]?.fps ?? 30;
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

    const q = videoInfo.qualities.find((x) => x.height === selectedHeight && x.fps === selectedFps);
    const aq = audioQualities.find((x) => x.value === selectedAudioQuality) ?? audioQualities[0];
    const qualityLabel =
      selectedFormat === "mp3"
        ? `MP3 ${aq.label}`
        : (q?.label ?? `${selectedHeight}p ${selectedFps}fps`);
    const id = crypto.randomUUID();
    const targetDir = outputDir;

    const urlToLoad = pendingUrl;
    const heightToLoad = selectedHeight;
    const fpsToLoad = selectedFps;
    const fmtToLoad = selectedFormat;
    const audioQToLoad = selectedAudioQuality;

    jobs = [
      {
        id,
        url: urlToLoad,
        title: videoInfo.title,
        thumbnail: videoInfo.thumbnail,
        height: heightToLoad,
        fps: fpsToLoad,
        quality: qualityLabel,
        format: fmtToLoad.toUpperCase(),
        rawFormat: fmtToLoad,
        audioQuality: audioQToLoad,
        outputDir: targetDir,
        filePath: "",
        percent: 0,
        downloaded: "",
        total: "",
        speed: "กำลังเริ่ม...",
        eta: "--:--",
        status: "downloading",
        message: "",
      },
      ...jobs,
    ];
    saveJobsToStorage(jobs);
    videoInfo = null;

    try {
      await invoke("start_download", {
        req: {
          id,
          url: urlToLoad,
          height: heightToLoad,
          fps: fpsToLoad,
          quality_label: qualityLabel,
          format: fmtToLoad,
          audio_quality: audioQToLoad,
          output_dir: targetDir,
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
    const savedSpeed = localStorage.getItem("loaddiwah_speed");
    if (savedSpeed !== null) speedLimit = savedSpeed;
    const savedSound = localStorage.getItem("loaddiwah_sound");
    if (savedSound !== null) soundEnabled = savedSound === "1";

    const savedJobs = localStorage.getItem("loaddiwah_jobs");
    if (savedJobs) {
      try {
        const parsed: DownloadJob[] = JSON.parse(savedJobs);
        jobs = parsed.map((j) =>
          j.status === "downloading" || j.status === "merging"
            ? { ...j, status: "paused", message: "หยุดชั่วคราว (กดโหลดต่อได้)" }
            : j
        );
      } catch {}
    }

    const unlistenPromise = listen<any>("download-progress", (event) => {
      const p = event.payload;
      let finishedNow = false;
      jobs = jobs.map((j) => {
        if (j.id !== p.id) return j;
        // ถ้าผู้ใช้กดหยุดหรือยกเลิกไปแล้ว ไม่ให้ event เก่าที่ค้างในท่อมาทับ
        if ((j.status === "paused" || j.status === "cancelled") && p.status === "downloading") {
          return j;
        }
        if (p.status === "done" && j.status !== "done") finishedNow = true;
        return {
          ...j,
          percent: p.percent >= 0 ? p.percent : j.percent,
          downloaded: p.downloaded || j.downloaded,
          total: p.total || j.total,
          speed: p.speed || j.speed,
          eta: p.eta || j.eta,
          status: p.status,
          message: p.message,
          filePath: p.file_path || j.filePath,
        };
      });
      if (finishedNow) {
        playDoneSound();
        saveJobsToStorage(jobs);
      } else if (p.status === "error" || p.status === "paused" || p.status === "cancelled") {
        saveJobsToStorage(jobs);
      }
    });

    checkForUpdates(true);

    return () => {
      unlistenPromise.then((fn) => fn());
    };
  });
</script>

<div class="app" data-theme={theme}>
  <header class="topbar glass">
    <div class="brand">
      <img src="/app-icon.png" alt="LoadDiWah" class="logo-img" />
      <div>
        <h1>LoadDiWah</h1>
        <span class="subtitle">Lossless YouTube Downloader</span>
      </div>
    </div>

    <div class="actions">
      <button class="pill-btn" onclick={pickFolder} title={outputDir || "ยังไม่ได้เลือกโฟลเดอร์"}>
        📁 {outputDir ? outputDir.split("\\").pop() : "เลือกที่เก็บไฟล์"}
      </button>

      <select class="pill-select" bind:value={browserCookies} onchange={saveBrowser} title="ใช้คุกกี้จากบราวเซอร์">
        <option value="">🍪 โหมด: ออโต้</option>
        <option value="edge">🍪 Edge</option>
        <option value="chrome">🍪 Chrome</option>
        <option value="firefox">🍪 Firefox</option>
        <option value="brave">🍪 Brave</option>
      </select>

      <select class="pill-select" bind:value={speedLimit} onchange={saveSpeed} title="จำกัดความเร็วโหลด">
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
          🔄 เช็ก...
        {:else}
          ✨ อัปเดต
        {/if}
      </button>

      <button class="icon-btn" onclick={toggleSound} title={soundEnabled ? "ปิดเสียงแจ้งเตือน" : "เปิดเสียงแจ้งเตือน"}>
        {soundEnabled ? "🔔" : "🔇"}
      </button>

      <button class="icon-btn" onclick={toggleTheme} title="สลับธีมมืด/สว่าง">
        {theme === "dark" ? "☀️" : "🌙"}
      </button>
    </div>
  </header>

  <section class="hero">
    <button class="smash-btn" onclick={pasteAndAnalyze} disabled={isAnalyzing}>
      {#if isAnalyzing}
        <span class="spinner"></span> กำลังวิเคราะห์ความละเอียด & FPS...
      {:else}
        <span class="plus">＋</span> วางลิงก์ & โหลดดิวะ!
      {/if}
    </button>
    <p class="hint">แค่ก๊อป URL จาก YouTube แล้วกดปุ่มนี้ได้เลย — รองรับ 4K 60fps และโหลดพร้อมกันหลายคลิป</p>
  </section>

  <div class="queue-header">
    <span>รายการดาวน์โหลด ({jobs.length})</span>
    {#if jobs.some((j) => j.status === "done" || j.status === "error" || j.status === "cancelled")}
      <button class="clear-btn" onclick={clearHistory}>🗑️ เคลียร์ประวัติ</button>
    {/if}
  </div>

  <main class="queue">
    {#if jobs.length === 0}
      <div class="empty"><p>ยังไม่มีรายการดาวน์โหลด</p></div>
    {:else}
      {#each jobs as job (job.id)}
        <div class="job-card glass">
          <img src={job.thumbnail} alt="" class="thumb" />
          <div class="job-info">
            <div class="job-title">{job.title}</div>
            <div class="job-meta">
              <span class="tag">{job.quality}</span>
              <span class="tag">{job.format}</span>
              {#if job.status === "downloading"}
                <span class="live-stat">
                  {#if job.downloaded && job.total}
                    {job.downloaded} / {job.total} •
                  {/if}
                  {job.speed}
                  {#if job.eta && job.eta !== "--:--"}
                    • เหลือ {job.eta}
                  {/if}
                </span>
              {:else if job.status === "merging"}
                <span>⚙️ กำลังรวมภาพและเสียง (Lossless)...</span>
              {:else if job.status === "paused"}
                <span class="paused">
                  ⏸ หยุดชั่วคราว ({job.percent.toFixed(1)}%{job.downloaded && job.total ? ` • ${job.downloaded} / ${job.total}` : ""})
                </span>
              {:else if job.status === "done"}
                <span class="ok">✅ โหลดเสร็จแล้ว{job.total ? ` • ${job.total}` : ""}</span>
              {:else if job.status === "cancelled"}
                <span class="muted">🚫 ยกเลิกแล้ว</span>
              {:else}
                <span class="err">❌ {job.message}</span>
              {/if}
            </div>

            {#if job.status === "downloading" || job.status === "merging" || job.status === "paused"}
              <div class="bar-bg">
                <div
                  class="bar-fill"
                  class:paused-bar={job.status === "paused"}
                  style="width: {job.percent}%"
                ></div>
              </div>
            {/if}
          </div>

          <div class="job-right">
            {#if job.status === "downloading" || job.status === "merging"}
              <div class="pct">{job.percent.toFixed(1)}%</div>
              <button class="ctrl-btn pause" onclick={() => pauseJob(job)} title="หยุดชั่วคราวทันที">⏸</button>
              <button class="ctrl-btn cancel" onclick={() => cancelJob(job)} title="ยกเลิกทันที">✕</button>
            {:else if job.status === "paused"}
              <button class="ctrl-btn resume" onclick={() => resumeJob(job)} title="โหลดต่อจากเดิม">▶ โหลดต่อ</button>
              <button class="ctrl-btn cancel" onclick={() => cancelJob(job)} title="ยกเลิก">✕</button>
            {:else if job.status === "done"}
              <button class="open-btn" onclick={() => openJobFolder(job)} title="เปิดโฟลเดอร์และตีกรอบเลือกไฟล์นี้">
                📂 เปิดหาไฟล์
              </button>
            {:else}
              <button class="ctrl-btn resume" onclick={() => resumeJob(job)} title="ลองโหลดใหม่">↻ ลองใหม่</button>
            {/if}
          </div>
        </div>
      {/each}
    {/if}
  </main>

  {#if videoInfo}
    <div class="modal-backdrop" role="dialog">
      <div class="modal glass">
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

        {#if selectedFormat === "mp3"}
          <div class="field">
            <label for="aq">คุณภาพเสียง MP3 (Audio Quality)</label>
            <div class="qual-grid" id="aq">
              {#each audioQualities as aq}
                <button
                  class="qual-btn"
                  class:active={selectedAudioQuality === aq.value}
                  onclick={() => (selectedAudioQuality = aq.value)}
                >
                  <strong>{aq.label}</strong>
                  <span>{aq.sub} • {formatBytes(estimateMp3Bytes(aq.kbps))}</span>
                </button>
              {/each}
            </div>
          </div>
        {:else}
          <div class="field">
            <label for="qual">ความละเอียด & FPS (ตามจริงของคลิป)</label>
            <div class="qual-grid" id="qual">
              {#each videoInfo.qualities as q}
                <button
                  class="qual-btn"
                  class:active={selectedHeight === q.height && selectedFps === q.fps}
                  onclick={() => {
                    selectedHeight = q.height;
                    selectedFps = q.fps;
                  }}
                >
                  <strong>{q.label}</strong>
                  <span>{formatBytes(q.est_size_bytes)}</span>
                </button>
              {/each}
            </div>
          </div>
        {/if}

        <div class="field">
          <label for="dir-row">ที่เก็บไฟล์</label>
          <div class="dir-row" id="dir-row">
            <span class="dir-path" title={outputDir}>{outputDir || "ยังไม่ได้เลือกโฟลเดอร์"}</span>
            <button class="dir-pick-btn" onclick={pickFolder}>📁 เปลี่ยนโฟลเดอร์</button>
          </div>
        </div>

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
    <div class="toast glass" onclick={() => (errorToast = "")} role="button" tabindex="0">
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
    --bg: rgba(16, 16, 22, 0.56);
    --card: rgba(34, 34, 44, 0.52);
    --modal-bg: rgba(28, 28, 36, 0.78);
    --border: rgba(255, 255, 255, 0.16);
    --highlight: rgba(255, 255, 255, 0.14);
    --text: #f5f5f7;
    --sub: #b4b4be;
    --accent: #ff2d55;
    height: 100vh;
    display: flex;
    flex-direction: column;
    background: radial-gradient(circle at top left, rgba(255, 45, 85, 0.14), transparent 45%), var(--bg);
    color: var(--text);
    padding: 16px 20px;
    box-sizing: border-box;
    transition: background 0.25s ease, color 0.25s ease;
  }
  .app[data-theme="light"] {
    --bg: rgba(242, 244, 250, 0.62);
    --card: rgba(255, 255, 255, 0.62);
    --modal-bg: rgba(255, 255, 255, 0.84);
    --border: rgba(255, 255, 255, 0.75);
    --highlight: rgba(255, 255, 255, 0.9);
    --text: #1d1d1f;
    --sub: #5c5c66;
  }
  .glass {
    background: var(--card);
    backdrop-filter: blur(22px) saturate(165%);
    -webkit-backdrop-filter: blur(22px) saturate(165%);
    border: 1px solid var(--border);
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.18), inset 0 1px 0 var(--highlight);
  }
  .topbar {
    display: flex; justify-content: space-between; align-items: center; gap: 10px;
    padding: 10px 14px; border-radius: 18px; margin-bottom: 16px;
  }
  .brand { display: flex; align-items: center; gap: 10px; }
  .logo-img {
    width: 38px; height: 38px; border-radius: 10px; object-fit: cover;
    box-shadow: 0 4px 14px rgba(0, 0, 0, 0.35);
  }
  h1 { margin: 0; font-size: 17px; font-weight: 700; letter-spacing: -0.3px; }
  .subtitle { font-size: 11px; color: var(--sub); }
  .actions { display: flex; align-items: center; gap: 7px; flex-wrap: wrap; }
  .pill-btn, .pill-select, .icon-btn {
    background: rgba(255, 255, 255, 0.08); color: var(--text); border: 1px solid var(--border);
    border-radius: 999px; padding: 6px 12px; font-size: 12px; cursor: pointer;
    transition: transform 0.15s ease, background 0.15s ease;
  }
  .app[data-theme="light"] .pill-btn,
  .app[data-theme="light"] .pill-select,
  .app[data-theme="light"] .icon-btn { background: rgba(255, 255, 255, 0.65); border-color: rgba(0, 0, 0, 0.08); }
  .pill-select option { background: #1c1c1e; color: #fff; }
  .pill-btn:hover, .icon-btn:hover { transform: translateY(-1px); background: rgba(255, 255, 255, 0.16); }
  .hero { display: flex; flex-direction: column; align-items: center; margin-bottom: 14px; }
  .smash-btn {
    background: linear-gradient(135deg, var(--accent), #ff5e3a);
    color: #fff; border: 1px solid rgba(255, 255, 255, 0.25); border-radius: 18px; padding: 14px 34px;
    font-size: 16px; font-weight: 700; cursor: pointer; display: flex; align-items: center; gap: 10px;
    box-shadow: 0 10px 28px rgba(255, 45, 85, 0.4), inset 0 1px 0 rgba(255, 255, 255, 0.35);
    transition: transform 0.12s cubic-bezier(0.34, 1.56, 0.64, 1);
  }
  .smash-btn:hover { transform: scale(1.03); }
  .smash-btn:active { transform: scale(0.95); }
  .smash-btn:disabled { opacity: 0.7; cursor: wait; }
  .hint { margin: 8px 0 0; font-size: 12px; color: var(--sub); }
  .queue-header {
    display: flex; justify-content: space-between; align-items: center;
    font-size: 12px; font-weight: 600; color: var(--sub); margin: 0 4px 8px;
  }
  .clear-btn {
    background: rgba(255, 69, 58, 0.14); color: #ff453a; border: 1px solid rgba(255, 69, 58, 0.28);
    border-radius: 999px; padding: 4px 11px; font-size: 11px; font-weight: 600; cursor: pointer;
  }
  .clear-btn:hover { background: rgba(255, 69, 58, 0.24); }
  .queue { flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 10px; padding-right: 4px; }
  .empty { margin: auto; color: var(--sub); font-size: 14px; }
  .job-card { display: flex; align-items: center; gap: 14px; border-radius: 16px; padding: 12px; }
  .thumb { width: 96px; height: 54px; object-fit: cover; border-radius: 10px; background: #000; }
  .job-info { flex: 1; min-width: 0; }
  .job-title { font-size: 14px; font-weight: 600; white-space: nowrap; overflow: hidden; text-overflow: ellipsis; margin-bottom: 5px; }
  .job-meta { display: flex; align-items: center; gap: 7px; font-size: 11px; color: var(--sub); flex-wrap: wrap; }
  .live-stat { font-variant-numeric: tabular-nums; color: var(--text); opacity: 0.9; }
  .tag { background: rgba(255, 45, 85, 0.18); color: var(--accent); padding: 2px 7px; border-radius: 6px; font-weight: 600; }
  .ok { color: #30d158; font-weight: 600; }
  .err { color: #ff453a; font-weight: 600; }
  .paused { color: #ff9f0a; font-weight: 600; }
  .muted { color: var(--sub); font-weight: 600; }
  .bar-bg { height: 6px; background: rgba(128, 128, 140, 0.22); border-radius: 999px; overflow: hidden; margin-top: 8px; }
  .bar-fill { height: 100%; background: linear-gradient(90deg, #ff2d55, #ff9f0a); border-radius: 999px; transition: width 0.12s linear; }
  .bar-fill.paused-bar { background: #ff9f0a; opacity: 0.7; }
  .job-right { display: flex; align-items: center; gap: 6px; }
  .pct { font-size: 13px; font-weight: 700; min-width: 48px; text-align: right; font-variant-numeric: tabular-nums; }
  .ctrl-btn {
    border-radius: 9px; padding: 6px 10px; font-size: 12px; font-weight: 700;
    cursor: pointer; border: 1px solid var(--border); white-space: nowrap; transition: transform 0.12s ease;
  }
  .ctrl-btn:hover { transform: translateY(-1px); }
  .ctrl-btn.pause { background: rgba(255, 159, 10, 0.16); color: #ff9f0a; border-color: rgba(255, 159, 10, 0.35); }
  .ctrl-btn.resume { background: rgba(10, 132, 255, 0.18); color: #0a84ff; border-color: rgba(10, 132, 255, 0.35); }
  .ctrl-btn.cancel { background: rgba(255, 69, 58, 0.16); color: #ff453a; border-color: rgba(255, 69, 58, 0.35); }
  .open-btn {
    background: rgba(48, 209, 88, 0.16); color: #30d158; border: 1px solid rgba(48, 209, 88, 0.35);
    border-radius: 10px; padding: 6px 11px; font-size: 12px; font-weight: 600; cursor: pointer; white-space: nowrap;
  }
  .open-btn:hover { background: rgba(48, 209, 88, 0.28); }
  .modal-backdrop {
    position: fixed; inset: 0; background: rgba(0, 0, 0, 0.48);
    backdrop-filter: blur(16px); display: grid; place-items: center; z-index: 50;
  }
  .modal {
    width: min(580px, 92vw); background: var(--modal-bg);
    border-radius: 24px; padding: 20px; box-shadow: 0 28px 70px rgba(0, 0, 0, 0.5);
  }
  .modal-head { display: flex; gap: 14px; align-items: center; margin-bottom: 16px; }
  .modal-thumb { width: 112px; height: 63px; border-radius: 12px; object-fit: cover; }
  .modal h2 { margin: 0 0 4px; font-size: 15px; line-height: 1.3; }
  .modal-sub { margin: 0; font-size: 12px; color: var(--sub); }
  .field { margin-bottom: 14px; }
  .field label { display: block; font-size: 12px; color: var(--sub); margin-bottom: 6px; }
  .seg-group {
    display: grid; grid-template-columns: repeat(4, 1fr); gap: 6px;
    background: rgba(128, 128, 140, 0.18); padding: 4px; border-radius: 12px;
  }
  .seg-btn { border: none; background: transparent; color: var(--text); padding: 8px; border-radius: 9px; font-weight: 600; font-size: 12px; cursor: pointer; }
  .seg-btn.active { background: var(--accent); color: #fff; box-shadow: 0 2px 10px rgba(255, 45, 85, 0.35); }
  .qual-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(150px, 1fr)); gap: 8px; max-height: 175px; overflow-y: auto; }
  .qual-btn {
    display: flex; flex-direction: column; align-items: flex-start; padding: 10px 12px;
    border-radius: 12px; border: 1px solid var(--border); background: rgba(255, 255, 255, 0.04);
    color: var(--text); cursor: pointer; font-size: 12px;
  }
  .qual-btn span { color: var(--sub); font-size: 11px; margin-top: 2px; }
  .qual-btn.active { border-color: var(--accent); background: rgba(255, 45, 85, 0.18); }
  .dir-row {
    display: flex; align-items: center; justify-content: space-between; gap: 10px;
    background: rgba(128, 128, 140, 0.14); border: 1px solid var(--border);
    border-radius: 12px; padding: 8px 12px;
  }
  .dir-path { font-size: 12px; color: var(--text); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
  .dir-pick-btn {
    background: rgba(255, 255, 255, 0.12); border: 1px solid var(--border); color: var(--text);
    padding: 6px 12px; border-radius: 9px; font-size: 12px; font-weight: 600; cursor: pointer; white-space: nowrap;
  }
  .modal-footer { display: flex; justify-content: space-between; align-items: center; margin-top: 18px; }
  .size-preview { font-size: 13px; color: var(--sub); }
  .modal-btns { display: flex; gap: 8px; }
  .cancel-btn { background: transparent; border: 1px solid var(--border); color: var(--text); padding: 9px 16px; border-radius: 12px; cursor: pointer; }
  .confirm-btn { background: var(--accent); border: none; color: #fff; padding: 9px 20px; border-radius: 12px; font-weight: 700; cursor: pointer; }
  .toast {
    position: fixed; bottom: 20px; left: 50%; transform: translateX(-50%);
    color: var(--text); padding: 12px 18px; border-radius: 16px;
    font-size: 12px; z-index: 100; max-width: 82vw; max-height: 140px;
    overflow-y: auto; display: flex; gap: 12px; align-items: flex-start; cursor: pointer;
  }
  .toast-text { flex: 1; line-height: 1.4; user-select: text; }
  .toast-close { opacity: 0.6; font-weight: 700; }
  .spinner {
    width: 14px; height: 14px; border: 2px solid rgba(255, 255, 255, 0.4);
    border-top-color: #fff; border-radius: 50%; animation: spin 0.7s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
</style>
