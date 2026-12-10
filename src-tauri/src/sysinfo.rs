//! Small platform queries for the system panel.

use std::sync::OnceLock;

use wwta_core::types::GpuDevice;

/// Command-line flag that turns the executable into the GPU probe (see `probe_gpus`).
const PROBE_GPUS_ARG: &str = "--wwta-probe-gpus";

/// GPUs as whisper.cpp sees them, probed once per launch in a child process: listing them
/// initializes ggml's Vulkan backend, which loads the graphics drivers (often hundreds of MB,
/// and on hybrid laptops it wakes the discrete GPU) and keeps them for the life of the process.
/// The app only needs that when it actually transcribes with Whisper.
pub fn gpu_devices_cached() -> Vec<GpuDevice> {
    static DEVICES: OnceLock<Vec<GpuDevice>> = OnceLock::new();
    DEVICES.get_or_init(probe_gpus).clone()
}

/// The child side of `gpu_devices_cached`: when the process was started as the probe, print
/// the GPUs as JSON and return the exit code. Called first thing in `run`.
pub fn gpu_probe_main() -> Option<i32> {
    if std::env::args_os().nth(1).as_deref() != Some(std::ffi::OsStr::new(PROBE_GPUS_ARG)) {
        return None;
    }
    let devices = wwta_core::asr::whisper::gpu_devices();
    let json = serde_json::to_string(&devices).unwrap_or_else(|_| "[]".into());
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let ok = writeln!(out, "{json}").and_then(|_| out.flush()).is_ok();
    Some(if ok { 0 } else { 1 })
}

fn probe_gpus() -> Vec<GpuDevice> {
    use wwta_core::asr::whisper;
    if whisper::GPU_BACKEND == "none" || !whisper::runtime_available() {
        return vec![];
    }
    match probe_gpus_in_child() {
        Ok(devices) => devices,
        Err(e) => {
            log::warn!("GPU probe failed: {e:#}");
            vec![]
        }
    }
}

fn probe_gpus_in_child() -> anyhow::Result<Vec<GpuDevice>> {
    use std::io::Read;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};
    let exe = std::env::current_exe()?;
    let mut cmd = Command::new(exe);
    cmd.arg(PROBE_GPUS_ARG)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn()?;
    let mut stdout = child.stdout.take().expect("piped stdout");
    let reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stdout.read_to_string(&mut s);
        s
    });
    // A broken driver can hang in vkCreateInstance; don't let it hold the app's GPU info.
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("timed out");
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        anyhow::bail!("exited with {status}");
    }
    let line = out.lines().last().unwrap_or("[]");
    Ok(serde_json::from_str(line)?)
}

/// Give memory freed by a large native workload (a speech model, an audio buffer) back to the
/// OS: glibc keeps freed heap pages mapped, so the process would stay at its peak size.
pub fn release_free_memory() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        extern "C" {
            fn malloc_trim(pad: usize) -> i32;
        }
        // SAFETY: plain glibc call; it only returns free pages to the kernel.
        unsafe {
            malloc_trim(0);
        }
    }
}

#[cfg(target_os = "linux")]
pub fn total_memory() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<u64>().ok())
        })
        .map(|kb| kb * 1024)
        .unwrap_or(0)
}

#[cfg(windows)]
pub fn total_memory() -> u64 {
    #[repr(C)]
    struct MemoryStatusEx {
        length: u32,
        memory_load: u32,
        total_phys: u64,
        avail_phys: u64,
        total_page_file: u64,
        avail_page_file: u64,
        total_virtual: u64,
        avail_virtual: u64,
        avail_extended_virtual: u64,
    }
    extern "system" {
        fn GlobalMemoryStatusEx(buf: *mut MemoryStatusEx) -> i32;
    }
    let mut m = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        memory_load: 0,
        total_phys: 0,
        avail_phys: 0,
        total_page_file: 0,
        avail_page_file: 0,
        total_virtual: 0,
        avail_virtual: 0,
        avail_extended_virtual: 0,
    };
    // SAFETY: plain Win32 call with a correctly sized, initialized struct.
    if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
        m.total_phys
    } else {
        0
    }
}

#[cfg(target_os = "macos")]
pub fn total_memory() -> u64 {
    std::process::Command::new("sysctl")
        .args(["-n", "hw.memsize"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn total_memory() -> u64 {
    0
}

static HARDWARE: OnceLock<wwta_core::hardware::Hardware> = OnceLock::new();
/// The CPU score came from the cache or was measured while idle (and cached).
static SCORE_RELIABLE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether `hardware`'s CPU score can be trusted beyond this session: false when it was
/// measured while a transcription competed for the CPU.
pub fn score_reliable() -> bool {
    SCORE_RELIABLE.load(std::sync::atomic::Ordering::Relaxed)
}

/// This computer's hardware for speed estimates. The CPU benchmark (about half a second at
/// full load) runs once per app version and CPU, the first time something needs estimates;
/// the result is kept in `hardware.json`, unless `busy()` (a transcription competing for the
/// CPU) before or after the benchmark: then the score serves this session only and the next
/// launch measures again.
pub fn hardware(
    data_dir: &std::path::Path,
    busy: impl Fn() -> bool,
) -> wwta_core::hardware::Hardware {
    use wwta_core::hardware::{self, Hardware};
    HARDWARE
        .get_or_init(|| {
            let threads = wwta_core::asr::effective_threads(0) as u32;
            let cpu_name = hardware::cpu_name();
            let key = hardware_key(cpu_name.as_deref(), threads);
            let path = data_dir.join("hardware.json");
            let cached: Option<f32> = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .filter(|v| v["key"].as_str() == Some(key.as_str()))
                .and_then(|v| v["cpuScore"].as_f64())
                .map(|s| s as f32);
            if cached.is_some() {
                SCORE_RELIABLE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let cpu_score = cached.unwrap_or_else(|| {
                let busy_before = busy();
                // Best of three short runs, so a moment of other load (the UI starting, a
                // decode) doesn't get cached as this computer's speed.
                let s = (0..3)
                    .map(|_| {
                        hardware::cpu_benchmark(
                            threads as usize,
                            std::time::Duration::from_millis(170),
                        )
                    })
                    .fold(0f32, f32::max);
                if !busy_before && !busy() {
                    SCORE_RELIABLE.store(true, std::sync::atomic::Ordering::Relaxed);
                    let _ = std::fs::write(
                        &path,
                        serde_json::json!({ "key": key, "cpuScore": s }).to_string(),
                    );
                }
                s
            });
            let whisper_runtime = wwta_core::asr::whisper::runtime_available();
            Hardware {
                cpu_name,
                cpu_threads: std::thread::available_parallelism()
                    .map(|n| n.get() as u32)
                    .unwrap_or(1),
                cpu_score,
                bench_threads: threads,
                ram_bytes: total_memory(),
                gpus: if whisper_runtime && wwta_core::asr::whisper::GPU_BACKEND != "none" {
                    gpu_devices_cached()
                } else {
                    vec![]
                },
                whisper_runtime,
            }
        })
        .clone()
}

/// Transcription setup from the settings, for estimates.
pub fn setup(s: &wwta_core::types::Settings) -> wwta_core::hardware::Setup {
    wwta_core::hardware::Setup {
        use_gpu: s.use_gpu,
        threads: s.threads,
        skip_alignment: !s.precise_word_timings,
    }
}

/// Size of a model's installed main file (what the Whisper loader sizes GPU memory by).
pub fn installed_size(models_root: &std::path::Path, id: &str) -> Option<u64> {
    let file = wwta_core::models::model_file(models_root, id)?;
    std::fs::metadata(file).ok().map(|m| m.len())
}

/// Hardware report for the current settings and installed models.
pub fn report(
    state: &crate::state::AppState,
    hw: &wwta_core::hardware::Hardware,
    s: &wwta_core::types::Settings,
) -> wwta_core::hardware::HardwareReport {
    wwta_core::hardware::report(
        hw,
        setup(s),
        |id| installed_size(&state.paths.models, id),
        |model, key| measured_speed(&state.paths.data, model, key),
    )
}

/// The hardware summary if it was already computed (never starts the benchmark, e.g. during a
/// transcription, where it would compete for the CPU).
pub fn hardware_if_ready() -> Option<wwta_core::hardware::Hardware> {
    HARDWARE.get().cloned()
}

/// Identifies the app version and computer a benchmark or hardware profile belongs to.
pub fn hardware_key(cpu_name: Option<&str>, threads: u32) -> String {
    format!(
        "{}|{}|{threads}",
        env!("CARGO_PKG_VERSION"),
        cpu_name.unwrap_or("")
    )
}

fn speeds_path(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("speeds.json")
}

type Speeds = std::collections::HashMap<String, (f32, u32)>;

fn read_speeds(data_dir: &std::path::Path) -> Speeds {
    std::fs::read(speeds_path(data_dir))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Speed measured on this computer for a model under a `Setup::speed_key` ("gpu", "cpu" or
/// "cpu-4t").
pub fn measured_speed(data_dir: &std::path::Path, model: &str, device: &str) -> Option<f32> {
    read_speeds(data_dir)
        .get(&format!("{model}|{device}"))
        .map(|(s, _)| *s)
}

/// Remember how fast a transcription ran (moving average, recent runs weigh more).
pub fn record_speed(data_dir: &std::path::Path, model: &str, device: &str, speed: f32) {
    if !speed.is_finite() || speed <= 0.0 {
        return;
    }
    let mut all = read_speeds(data_dir);
    let e = all.entry(format!("{model}|{device}")).or_insert((speed, 0));
    e.0 = if e.1 == 0 {
        speed
    } else {
        e.0 * 0.6 + speed * 0.4
    };
    e.1 += 1;
    if let Ok(json) = serde_json::to_vec(&all) {
        let _ = std::fs::write(speeds_path(data_dir), json);
    }
}
