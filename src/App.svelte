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
    const savedTheme = localStorage.getItem("loaddiwah_theme") a
