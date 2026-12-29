use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_shell::process::{CommandChild, CommandEvent};
use tauri_plugin_shell::ShellExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

struct ActiveJob {
    pid: u32,
    child: Option<CommandChild>,
    action: Option<String>, // "paused" | "cancelled"
}

#[derive(Default)]
struct DownloadManager {
    jobs: Mutex<HashMap<String, ActiveJob>>,
    last_client: Mutex<Option<String>>,
}

#[derive(Serialize, Clone)]
pub struct QualityOption {
    height: u64,
    fps: u64,
    label: String,
    est_size_bytes: u64,
}

#[derive(Serialize, Clone)]
pub struct VideoInfo {
    title: String,
    uploader: String,
    thumbnail: String,
    duration_str: String,
    duration_sec: f64,
    qualities: Vec<QualityOption>,
    audio_size_bytes: u64,
}

#[derive(Deserialize)]
pub struct DownloadRequest {
    id: String,
    url: String,
    height: u64,
    fps: u64,
    quality_label: String,
    format: String,
    audio_quality: String,
    output_dir: String,
    speed_limit: String,
    browser: String,
    #[serde(default)]
    cookies_file: String,
}

#[derive(Serialize, Clone)]
struct ProgressPayload {
    id: String,
    percent: f64,
    downloaded: String,
    total: String,
    speed: String,
    eta: String,
    status: String,
    message: String,
    file_path: String,
}

fn quality_label(height: u64, fps: u64) -> String {
    let base = match height {
        h if h >= 4320 => format!("8K ({}p)", h),
        h if h >= 2160 => format!("4K ({}p)", h),
        h if h >= 1440 => format!("2K ({}p)", h),
        h if h >= 1080 => format!("Full HD ({}p)", h),
        h if h >= 720 => format!("HD ({}p)", h),
        h => format!("{}p", h),
    };
    format!("{} {}fps", base, fps)
}

fn normalize_fps(raw_fps: f64) -> u64 {
    if raw_fps >= 55.0 {
        60
    } else if raw_fps >= 45.0 {
        50
    } else if raw_fps >= 28.0 {
        30
    } else if raw_fps > 0.0 {
        raw_fps.round() as u64
    } else {
        30
    }
}

fn get_exe_dir() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_string_lossy().to_string()))
        .unwrap_or_default()
}

fn push_cookie_args(args: &mut Vec<String>, cookies_file: &str, browser: &str) {
    let cf = cookies_file.trim();
    if !cf.is_empty() && Path::new(cf).exists() {
        args.push("--cookies".into());
        args.push(cf.to_string());
    } else if !browser.trim().is_empty() {
        args.push("--cookies-from-browser".into());
        args.push(browser.trim().to_string());
    }
}

fn force_kill_tree(pid: u32, child: Option<CommandChild>) {
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    if let Some(c) = child {
        let _ = c.kill();
    }
}

#[tauri::command]
fn open_folder(path: String, file_path: String, title: String) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let mut target_file = file_path.trim().replace('/', "\\");
        let clean_dir = path.trim().replace('/', "\\");

        if target_file.is_empty() || !Path::new(&target_file).exists() {
            if let Ok(entries) = std::fs::read_dir(&clean_dir) {
                let key: String = title
                    .chars()
                    .filter(|c| c.is_alphanumeric() || (*c >= '\u{0E00}' && *c <= '\u{0E7F}'))
                    .take(12)
                    .collect();
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                            let clean_name: String = name
                                .chars()
                                .filter(|c| {
                                    c.is_alphanumeric() || (*c >= '\u{0E00}' && *c <= '\u{0E7F}')
                                })
                                .collect();
                            if !key.is_empty() && clean_name.contains(&key) {
                                target_file = p.to_string_lossy().to_string();
                                break;
                            }
                        }
                    }
                }
            }
        }

        if !target_file.is_empty() && Path::new(&target_file).exists() {
            std::process::Command::new("explorer.exe")
                .raw_arg(format!("/select,\"{}\"", target_file))
                .spawn()
                .map_err(|e| format!("เปิดหาไฟล์ไม่ได้: {}", e))?;
        } else {
            std::process::Command::new("explorer.exe")
                .arg(&clean_dir)
                .spawn()
                .map_err(|e| format!("เปิดโฟลเดอร์ไม่ได้: {}", e))?;
        }
    }
    Ok(())
}

#[tauri::command]
fn pause_download(
    app: AppHandle,
    state: State<'_, DownloadManager>,
    id: String,
) -> Result<(), String> {
    let kill_info = {
        let mut map = state.jobs.lock().map_err(|_| "ล็อกสถานะไม่ได้".to_string())?;
        if let Some(job) = map.get_mut(&id) {
            job.action = Some("paused".into());
            Some((job.pid, job.child.take()))
        } else {
            None
        }
    };

    if let Some((pid, child)) = kill_info {
        force_kill_tree(pid, child);
    }

    let _ = app.emit(
        "download-progress",
        ProgressPayload {
            id,
            percent: -1.0,
            downloaded: String::new(),
            total: String::new(),
            speed: String::new(),
            eta: String::new(),
            status: "paused".into(),
            message: "หยุดชั่วคราว".into(),
            file_path: String::new(),
        },
    );
    Ok(())
}

#[tauri::command]
fn cancel_download(
    app: AppHandle,
    state: State<'_, DownloadManager>,
    id: String,
) -> Result<(), String> {
    let kill_info = {
        let mut map = state.jobs.lock().map_err(|_| "ล็อกสถานะไม่ได้".to_string())?;
        if let Some(job) = map.get_mut(&id) {
            job.action = Some("cancelled".into());
            Some((job.pid, job.child.take()))
        } else {
            None
        }
    };

    if let Some((pid, child)) = kill_info {
        force_kill_tree(pid, child);
    }

    let _ = app.emit(
        "download-progress",
        ProgressPayload {
            id,
            percent: 0.0,
            downloaded: String::new(),
            total: String::new(),
            speed: String::new(),
            eta: String::new(),
            status: "cancelled".into(),
            message: "ยกเลิกแล้ว".into(),
            file_path: String::new(),
        },
    );
    Ok(())
}

async fn run_ytdlp_info(
    app: &AppHandle,
    url: &str,
    exe_dir: &str,
    cookies_file: &str,
    browser: &str,
    player_client: Option<&str>,
) -> Result<Vec<u8>, String> {
    let mut args: Vec<String> = vec![
        "-J".into(),
        "--no-playlist".into(),
        "-4".into(),
        "--sleep-requests".into(),
        "1".into(),
    ];

    if !exe_dir.is_empty() {
        args.push("--js-runtimes".into());
        args.push(format!("deno:{}\\deno.exe", exe_dir));
    }

    if let Some(pc) = player_client {
        args.push("--extractor-args".into());
        args.push(format!("youtube:player_client={}", pc));
    }

    push_cookie_args(&mut args, cookies_file, browser);
    args.push(url.to_string());

    let output = app
        .shell()
        .sidecar("yt-dlp")
        .map_err(|e| format!("ไม่พบเอนจิน yt-dlp: {}", e))?
        .env("PYTHONIOENCODING", "utf-8")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("ดึงข้อมูลคลิปไม่สำเร็จ: {}", e))?;

    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).to_string())
    }
}

#[tauri::command]
async fn fetch_video_info(
    app: AppHandle,
    state: State<'_, DownloadManager>,
    url: String,
    browser: String,
    cookies_file: Option<String>,
) -> Result<VideoInfo, String> {
    let exe_dir = get_exe_dir();
    let cookies_file = cookies_file.unwrap_or_default();
    let no_cookie_mode = cookies_file.trim().is_empty() && browser.trim().is_empty();

    let strategies: Vec<Option<&str>> = if no_cookie_mode {
        vec![
            None,
            Some("tv_downgraded,web_safari"),
            Some("ios_producer,mweb"),
        ]
    } else {
        vec![None]
    };

    let mut stdout_bytes: Option<Vec<u8>> = None;
    let mut winning_client: Option<String> = None;
    let mut last_err = String::new();

    for strat in strategies {
        match run_ytdlp_info(&app, &url, &exe_dir, &cookies_file, &browser, strat).await {
            Ok(bytes) => {
                stdout_bytes = Some(bytes);
                winning_client = strat.map(|s| s.to_string());
                break;
            }
            Err(e) => {
                last_err = e;
            }
        }
    }

    let stdout = stdout_bytes.ok_or_else(|| format!("ดึงข้อมูลคลิปไม่ได้: {}", last_err))?;

    if let Ok(mut lc) = state.last_client.lock() {
        *lc = winning_client;
    }

    let json: Value = serde_json::from_slice(&stdout)
        .map_err(|e| format!("แปลงข้อมูลคลิปไม่ได้: {}", e))?;

    let title = json["title"].as_str().unwrap_or("Untitled Video").to_string();
    let uploader = json["uploader"].as_str().unwrap_or("YouTube").to_string();
    let thumbnail = json["thumbnail"].as_str().unwrap_or("").to_string();
    let duration_sec = json["duration"].as_f64().unwrap_or(0.0);
    let duration_str = json["duration_string"]
        .as_str()
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            let mins = (duration_sec as u64) / 60;
            let secs = (duration_sec as u64) % 60;
            format!("{}:{:02}", mins, secs)
        });

    let formats = json["formats"].as_array().cloned().unwrap_or_default();

    let mut best_audio_size: u64 = 0;
    for f in &formats {
        let vcodec = f["vcodec"].as_str().unwrap_or("none");
        let acodec = f["acodec"].as_str().unwrap_or("none");
        if vcodec == "none" && acodec != "none" {
            let sz = f["filesize"]
                .as_u64()
                .or_else(|| f["filesize_approx"].as_u64())
                .unwrap_or_else(|| {
                    let abr = f["abr"].as_f64().unwrap_or(128.0);
                    ((abr * 1000.0 / 8.0) * duration_sec) as u64
                });
            if sz > best_audio_size {
                best_audio_size = sz;
            }
        }
    }

    let mut combos: BTreeMap<(u64, u64), u64> = BTreeMap::new();
    for f in &formats {
        let vcodec = f["vcodec"].as_str().unwrap_or("none");
        if vcodec == "none" {
            continue;
        }
        if let Some(h) = f["height"].as_u64() {
            if h < 240 {
                continue;
            }
            let fps = normalize_fps(f["fps"].as_f64().unwrap_or(30.0));
            let v_size = f["filesize"]
                .as_u64()
                .or_else(|| f["filesize_approx"].as_u64())
                .unwrap_or_else(|| {
                    let vbr = f["vbr"]
                        .as_f64()
                        .or_else(|| f["tbr"].as_f64())
                        .unwrap_or(1500.0);
                    ((vbr * 1000.0 / 8.0) * duration_sec) as u64
                });
            let total = v_size + best_audio_size;
            combos
                .entry((h, fps))
                .and_modify(|e| {
                    if total > *e {
                        *e = total;
                    }
                })
                .or_insert(total);
        }
    }

    let mut qualities: Vec<QualityOption> = combos
        .into_iter()
        .rev()
        .map(|((h, fps), sz)| QualityOption {
            height: h,
            fps,
            label: quality_label(h, fps),
            est_size_bytes: sz,
        })
        .collect();

    if qualities.is_empty() {
        qualities.push(QualityOption {
            height: 1080,
            fps: 30,
            label: "Best Available".to_string(),
            est_size_bytes: 0,
        });
    }

    Ok(VideoInfo {
        title,
        uploader,
        thumbnail,
        duration_str,
        duration_sec,
        qualities,
        audio_size_bytes: best_audio_size,
    })
}

fn clean_na(s: &str) -> String {
    let t = s.trim();
    if t.is_empty() || t == "NA" || t == "N/A" || t == "Unknown" {
        String::new()
    } else {
        t.to_string()
    }
}

fn parse_and_emit(
    line: &str,
    app_handle: &AppHandle,
    job_id: &str,
    last_emit: &mut Instant,
    final_filepath: &mut String,
) {
    let trimmed = line.trim();
    if let Some(fp) = trimmed.strip_prefix("FILEPATH:") {
        *final_filepath = fp.trim().to_string();
        return;
    }

    if let Some(rest) = trimmed.strip_prefix("PROG|") {
        let parts: Vec<&str> = rest.split('|').collect();
        if parts.len() >= 6 {
            let pct_str = parts
                .first()
                .copied()
                .unwrap_or("0")
                .trim()
                .trim_end_matches('%');
            let percent = pct_str.parse::<f64>().unwrap_or(0.0).clamp(0.0, 100.0);
            let downloaded = clean_na(parts.get(1).copied().unwrap_or(""));
            let total = {
                let t1 = clean_na(parts.get(2).copied().unwrap_or(""));
                if !t1.is_empty() {
                    t1
                } else {
                    clean_na(parts.get(3).copied().unwrap_or(""))
                }
            };
            let speed = clean_na(parts.get(4).copied().unwrap_or(""));
            let eta = clean_na(parts.get(5).copied().unwrap_or(""));

            if last_emit.elapsed() >= Duration::from_millis(120) || percent >= 100.0 {
                *last_emit = Instant::now();
                let _ = app_handle.emit(
                    "download-progress",
                    ProgressPayload {
                        id: job_id.to_string(),
                        percent,
                        downloaded,
                        total,
                        speed,
                        eta,
                        status: if percent >= 100.0 {
                            "merging".into()
                        } else {
                            "downloading".into()
                        },
                        message: String::new(),
                        file_path: String::new(),
                    },
                );
            }
        }
    }
}

#[tauri::command]
async fn start_download(
    app: AppHandle,
    state: State<'_, DownloadManager>,
    req: DownloadRequest,
) -> Result<(), String> {
    let exe_dir = get_exe_dir();

    let mut args: Vec<String> = vec![
        "-4".into(),
        "--sleep-requests".into(),
        "1".into(),
        "--progress".into(),
        "--newline".into(),
        "--no-playlist".into(),
        "--continue".into(),
        "--no-simulate".into(),
        "--print".into(),
        "after_move:FILEPATH:%(filepath)s".into(),
        "--progress-template".into(),
        "download:PROG|%(progress._percent_str)s|%(progress._downloaded_bytes_str)s|%(progress._total_bytes_str)s|%(progress._total_bytes_estimate_str)s|%(progress._speed_str)s|%(progress._eta_str)s".into(),
    ];

    if !exe_dir.is_empty() {
        args.push("--js-runtimes".into());
        args.push(format!("deno:{}\\deno.exe", exe_dir));
        args.push("--ffmpeg-location".into());
        args.push(exe_dir);
    }

    if req.cookies_file.trim().is_empty() && req.browser.trim().is_empty() {
        if let Ok(lc) = state.last_client.lock() {
            if let Some(pc) = lc.as_deref() {
                args.push("--extractor-args".into());
                args.push(format!("youtube:player_client={}", pc));
            }
        }
    }

    push_cookie_args(&mut args, &req.cookies_file, &req.browser);

    let out_tmpl = format!("{}/%(title)s.%(ext)s", req.output_dir);
    args.push("-o".into());
    args.push(out_tmpl);

    if req.format == "mp3" {
        let aq = if req.audio_quality.trim().is_empty() {
            "320K".to_string()
        } else {
            req.audio_quality.trim().to_string()
        };
        args.extend([
            "-x".into(),
            "--audio-format".into(),
            "mp3".into(),
            "--audio-quality".into(),
            aq,
        ]);
    } else {
        let fps_cap = if req.fps > 0 { req.fps + 2 } else { 62 };
        let fmt_selector = format!(
            "bestvideo[height<={}][fps<={}]+bestaudio/bestvideo[height<={}]+bestaudio/best[height<={}]",
            req.height, fps_cap, req.height, req.height
        );
        args.extend([
            "-f".into(),
            fmt_selector,
            "--merge-output-format".into(),
            req.format.clone(),
        ]);
    }

    if !req.speed_limit.trim().is_empty() {
        args.push("--limit-rate".into());
        args.push(req.speed_limit.trim().to_string());
    }

    args.push(req.url.clone());

    let (mut rx, child) = app
        .shell()
        .sidecar("yt-dlp")
        .map_err(|e| format!("เปิด yt-dlp ไม่ได้: {}", e))?
        .env("PYTHONIOENCODING", "utf-8")
        .args(args)
        .spawn()
        .map_err(|e| format!("เริ่มดาวน์โหลดไม่ได้: {}", e))?;

    let pid = child.pid();
    {
        let mut map = state.jobs.lock().map_err(|_| "ล็อกสถานะไม่ได้".to_string())?;
        map.insert(
            req.id.clone(),
            ActiveJob {
                pid,
                child: Some(child),
                action: None,
            },
        );
    }

    let app_handle = app.clone();
    let job_id = req.id.clone();

    tauri::async_runtime::spawn(async move {
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let mut final_filepath = String::new();

        while let Some(event) = rx.recv().await {
            match event {
                CommandEvent::Stdout(bytes) | CommandEvent::Stderr(bytes) => {
                    let line = String::from_utf8_lossy(&bytes);
                    parse_and_emit(
                        &line,
                        &app_handle,
                        &job_id,
                        &mut last_emit,
                        &mut final_filepath,
                    );
                }
                CommandEvent::Terminated(payload) => {
                    let action = {
                        let mgr = app_handle.state::<DownloadManager>();
                        let mut map = mgr.jobs.lock().ok();
                        map.as_mut()
                            .and_then(|m| m.remove(&job_id))
                            .and_then(|j| j.action)
                    };

                    if action.is_some() {
                        continue;
                    }

                    let ok = payload.code == Some(0);
                    let _ = app_handle.emit(
                        "download-progress",
                        ProgressPayload {
                            id: job_id.clone(),
                            percent: if ok { 100.0 } else { 0.0 },
                            downloaded: String::new(),
                            total: String::new(),
                            speed: String::new(),
                            eta: String::new(),
                            status: if ok { "done".into() } else { "error".into() },
                            message: if ok {
                                "เสร็จสมบูรณ์".into()
                            } else {
                                "ดาวน์โหลดไม่สำเร็จ".into()
                            },
                            file_path: if ok {
                                final_filepath.clone()
                            } else {
                                String::new()
                            },
                        },
                    );
                }
                _ => {}
            }
        }
    });

    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(DownloadManager::default())
        .plugin(tauri_plugin_shell::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_process::init())
        .setup(|app| {
            #[cfg(target_os = "windows")]
            {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window_vibrancy::apply_mica(&window, None);
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            fetch_video_info,
            start_download,
            pause_download,
            cancel_download,
            open_folder
        ])
        .run(tauri::generate_context!())
        .expect("error while running LoadDiWah");
}
