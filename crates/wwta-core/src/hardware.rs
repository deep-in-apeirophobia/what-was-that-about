//! What this computer can run: CPU name and a short CPU benchmark, GPU class, and from those
//! an estimate of how fast each speech model transcribes here.
//!
//! Catalog speeds (`models::Perf`) were measured on reference hardware: CPU speeds on an
//! 8-vCPU AMD EPYC cloud server (DigitalOcean "Premium AMD", 7 threads, benchmark score
//! `REFERENCE_CPU_SCORE`), GPU speeds on an NVIDIA RTX 3070 Laptop GPU (8 GB, Vulkan). CPU
//! estimates scale them by this computer's benchmark score relative to the reference; GPU
//! estimates by a coarse class of the GPU. Once a model has transcribed something here, the
//! measured speed replaces the estimate.

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::models::ModelSpec;
use crate::types::GpuDevice;

/// An estimated speed must reach this many times real time before the app counts on it keeping
/// up with real time (estimates can be off by a third); measured speeds count as they are.
/// Keep in sync with `ESTIMATE_MARGIN` in src/lib/modelRanking.ts.
pub const ESTIMATE_MARGIN: f32 = 1.3;

/// `cpu_benchmark` score of the reference CPU (GFLOP/s, 7 threads; median of nine runs).
pub const REFERENCE_CPU_SCORE: f32 = 150.0;

/// Benchmark the CPU for about `budget` with `threads` threads. Returns GFLOP/s of a
/// single-precision matrix multiply, using AVX2/FMA when the CPU has them (like onnxruntime).
pub fn cpu_benchmark(threads: usize, budget: Duration) -> f32 {
    const N: usize = 96;
    let threads = threads.max(1);
    let deadline = Instant::now() + budget;
    let started = Instant::now();
    let total: u64 = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..threads)
            .map(|t| {
                scope.spawn(move || {
                    let a: Vec<f32> = (0..N * N).map(|i| ((i + t) % 7) as f32 * 0.1).collect();
                    let b: Vec<f32> = (0..N * N).map(|i| ((i * 3) % 5) as f32 * 0.2).collect();
                    let mut c = vec![0f32; N * N];
                    let mut iters = 0u64;
                    while Instant::now() < deadline {
                        for _ in 0..4 {
                            matmul(&a, &b, &mut c, N);
                        }
                        iters += 4;
                    }
                    std::hint::black_box(&c);
                    iters
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap_or(0)).sum()
    });
    let secs = started.elapsed().as_secs_f64().max(1e-3);
    (2.0 * (N * N * N) as f64 * total as f64 / secs / 1e9) as f32
}

fn matmul(a: &[f32], b: &[f32], c: &mut [f32], n: usize) {
    #[cfg(target_arch = "x86_64")]
    {
        if std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
        {
            // SAFETY: the CPU supports the features the function is compiled for.
            unsafe { matmul_avx2(a, b, c, n) };
            return;
        }
    }
    matmul_generic(a, b, c, n)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn matmul_avx2(a: &[f32], b: &[f32], c: &mut [f32], n: usize) {
    // fused multiply-add is a hardware instruction here
    kernel::<true>(a, b, c, n)
}

fn matmul_generic(a: &[f32], b: &[f32], c: &mut [f32], n: usize) {
    // without FMA, `mul_add` would be a slow software call: plain multiply and add instead
    kernel::<false>(a, b, c, n)
}

#[inline(always)]
fn kernel<const FMA: bool>(a: &[f32], b: &[f32], c: &mut [f32], n: usize) {
    for i in 0..n {
        let row = &mut c[i * n..(i + 1) * n];
        for k in 0..n {
            let x = a[i * n + k];
            let brow = &b[k * n..(k + 1) * n];
            for (r, y) in row.iter_mut().zip(brow) {
                *r = if FMA { x.mul_add(*y, *r) } else { *r + x * *y };
            }
        }
    }
}

/// Marketing name of the CPU, when the platform tells us.
pub fn cpu_name() -> Option<String> {
    let name = cpu_name_raw()?;
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    (!name.is_empty()).then_some(name)
}

#[cfg(target_arch = "x86_64")]
fn cpu_name_raw() -> Option<String> {
    use std::arch::x86_64::__cpuid;
    let max = __cpuid(0x8000_0000).eax;
    if max < 0x8000_0004 {
        return None;
    }
    let mut bytes = Vec::with_capacity(48);
    for leaf in 0x8000_0002u32..=0x8000_0004 {
        let r = __cpuid(leaf);
        for v in [r.eax, r.ebx, r.ecx, r.edx] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
    }
    let s = String::from_utf8_lossy(&bytes);
    Some(s.trim_matches(char::from(0)).trim().to_string())
}

#[cfg(not(target_arch = "x86_64"))]
fn cpu_name_raw() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("sysctl")
            .args(["-n", "machdep.cpu.brand_string"])
            .output()
            .ok()?;
        return String::from_utf8(out.stdout).ok();
    }
    #[cfg(target_os = "linux")]
    {
        let info = std::fs::read_to_string("/proc/cpuinfo").ok()?;
        return info
            .lines()
            .find(|l| l.starts_with("model name") || l.starts_with("Model"))
            .and_then(|l| l.split(':').nth(1))
            .map(|s| s.trim().to_string());
    }
    #[allow(unreachable_code)]
    None
}

/// Rough speed of a GPU relative to the reference RTX 3070 Laptop GPU when running whisper.cpp
/// (Vulkan/Metal), from its name, then its class and memory.
pub fn gpu_factor(gpu: &GpuDevice) -> f32 {
    // "Intel(R) Iris(R) Xe Graphics" on Windows: compare without the trademark marks
    let n = gpu
        .name
        .to_lowercase()
        .replace("(r)", "")
        .replace("(tm)", "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let discrete = gpu.description.contains("discrete");
    let gb = gpu.memory_bytes.unwrap_or(0) as f32 / 1e9;
    let num = |prefix: &str| -> Option<u32> {
        let i = n.find(prefix)? + prefix.len();
        let digits: String = n[i..]
            .trim_start()
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect();
        digits.parse().ok()
    };
    if n.contains("apple") || n.starts_with("m1") || n.contains(" m1") || n.contains(" m2") {
        let base = if n.contains("ultra") {
            1.6
        } else if n.contains("max") {
            1.1
        } else if n.contains("pro") {
            0.7
        } else {
            0.4
        };
        let gen = ["m5", "m4", "m3", "m2"]
            .iter()
            .position(|g| n.contains(g))
            .map(|p| 1.6 - p as f32 * 0.15)
            .unwrap_or(1.0);
        return base * gen;
    }
    if let Some(model) = num("rtx") {
        let gen = match model / 1000 {
            2 => 0.6,
            3 => 1.0,
            4 => 1.4,
            5.. => 1.8,
            _ => 0.8,
        };
        let tier = match model % 100 {
            0..=50 => 0.45,
            51..=60 => 0.75,
            61..=70 => 1.0,
            71..=80 => 1.35,
            _ => 1.7,
        };
        let form = if n.contains("laptop") || n.contains("mobile") || n.contains("max-q") {
            1.0
        } else {
            1.25
        };
        return gen * tier * form;
    }
    if n.contains("gtx") {
        return if num("gtx").is_some_and(|m| m >= 1600) {
            0.35
        } else {
            0.25
        };
    }
    if let Some(model) = num("rx") {
        let gen = match model / 1000 {
            9 => 1.4,
            7 => 1.1,
            6 => 0.8,
            5 => 0.5,
            _ => 0.3,
        };
        return gen * if (model % 1000) >= 700 { 1.2 } else { 0.8 };
    }
    if n.contains("arc") && discrete {
        return 0.6;
    }
    if !discrete {
        // integrated: recent AMD (680M/780M/890M) and Intel Arc/Xe are usable, older ones barely
        return if ["780m", "880m", "890m", "8060s", "arc"]
            .iter()
            .any(|k| n.contains(k))
        {
            0.3
        } else if ["680m", "760m", "iris xe", "xe graphics"]
            .iter()
            .any(|k| n.contains(k))
        {
            0.18
        } else {
            0.08
        };
    }
    // unknown discrete GPU: guess from memory
    (0.25 + gb / 16.0).clamp(0.25, 1.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Fit {
    /// At least 3× faster than real time.
    Fast,
    /// Faster than real time.
    Good,
    /// Slower than real time.
    Slow,
    /// Needs more memory than this computer (or its GPU) has.
    TooBig,
    /// Can't run on this computer (e.g. no GPU runtime for a Whisper model).
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub model_id: String,
    /// Multiples of real time (2.0 = an hour of audio in 30 minutes). 0 when unavailable.
    pub speed: f32,
    /// "gpu" | "cpu"
    pub device: String,
    /// True when measured on this computer, false when estimated.
    pub measured: bool,
    pub fit: Fit,
    /// Why the fit is what it is, for the UI (e.g. "Needs 3 GB of GPU memory").
    pub note: Option<String>,
}

/// The parts of the computer that matter for estimates.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Hardware {
    pub cpu_name: Option<String>,
    pub cpu_threads: u32,
    /// `cpu_benchmark` with `bench_threads` threads (what automatic threading uses).
    pub cpu_score: f32,
    #[serde(default)]
    pub bench_threads: u32,
    pub ram_bytes: u64,
    /// GPUs whisper.cpp can use, the one it picks first.
    pub gpus: Vec<GpuDevice>,
    /// whisper.cpp can run here (on Windows it needs the Vulkan loader even on the CPU).
    pub whisper_runtime: bool,
}

impl Hardware {
    pub fn cpu_factor(&self) -> f32 {
        if self.cpu_score > 0.0 {
            (self.cpu_score / REFERENCE_CPU_SCORE).clamp(0.05, 8.0)
        } else {
            // no benchmark: assume speed scales with threads
            (self.cpu_threads.max(1) as f32 / 16.0).clamp(0.1, 4.0)
        }
    }
}

const GB: f64 = 1e9;

/// Whether a GPU with `vram` bytes (0: unknown) can hold a model needing `need` bytes, with
/// headroom for the driver and the desktop. Shared by the estimates and the Whisper loader,
/// so a model the estimate says runs on the CPU really does.
pub fn vram_suffices(need: u64, vram: u64) -> bool {
    vram == 0 || vram >= need + (need / 4).max(300_000_000)
}

/// Estimate how fast `spec` transcribes on `hw`. `use_gpu` is the user's GPU setting;
/// `measured` returns a speed measured here before on a device ("gpu" or "cpu").
/// How transcription is set up (from the settings).
#[derive(Debug, Clone, Copy, Default)]
pub struct Setup {
    pub use_gpu: bool,
    /// CPU threads (0: automatic, which the benchmark measures).
    pub threads: u32,
    /// "Precise word timings" is off: Whisper models skip DTW alignment (and can use flash
    /// attention), so they run at a different speed.
    pub skip_alignment: bool,
}

impl Setup {
    /// Key measured speeds of `spec` are stored under: the device, plus the thread count when
    /// it isn't automatic (a speed measured with 2 threads says little about 15), plus "-nodtw"
    /// for a Whisper model with word alignment turned off.
    pub fn speed_key(&self, spec: &ModelSpec, device: &str) -> String {
        let mut key = match (device, self.threads) {
            ("cpu", t) if t > 0 => format!("cpu-{t}t"),
            (d, _) => d.to_string(),
        };
        if self.skip_alignment && spec.kind.is_whisper() && !spec.alignment_heads.is_empty() {
            key.push_str("-nodtw");
        }
        key
    }
}

/// Estimate how fast `spec` transcribes on `hw` with `setup`. `installed_bytes` is the size of
/// the installed model file, if any (an F16 conversion needs more GPU memory than the catalog
/// figure); `measured` returns a speed measured here before under a `Setup::speed_key`.
pub fn estimate(
    spec: &ModelSpec,
    hw: &Hardware,
    setup: Setup,
    installed_bytes: Option<u64>,
    measured: impl Fn(&str) -> Option<f32>,
) -> Estimate {
    let use_gpu = setup.use_gpu;
    let perf = &spec.perf;
    // the same rule as the Whisper loader: weights plus buffers take ~1.5× the file
    // the Whisper loader's rule for an installed file; the catalog figure before install
    // (before install, a ready-made Whisper file's catalog size: the same rule)
    let gpu_need = installed_bytes
        .or_else(|| {
            (spec.kind == crate::models::ModelKind::WhisperGgml).then(|| spec.files[0].size)
        })
        .map(|b| b * 3 / 2)
        .unwrap_or(perf.mem_bytes);
    // fewer threads than the benchmark used: proportionally slower (more: no faster)
    let cpu_speed = perf.cpu_speed
        * hw.cpu_factor()
        * match (setup.threads, hw.bench_threads) {
            (t, b) if t > 0 && b > t => t as f32 / b as f32,
            _ => 1.0,
        };
    let gpu = (use_gpu && perf.gpu_speed.is_some())
        .then(|| hw.gpus.first())
        .flatten();
    let mut note = None;
    if spec.engine == crate::types::EngineKind::Whisper && !hw.whisper_runtime {
        return Estimate {
            model_id: spec.id.into(),
            speed: 0.0,
            device: "cpu".into(),
            measured: false,
            fit: Fit::Unavailable,
            note: Some("Needs a graphics driver with Vulkan support".into()),
        };
    }
    let (device, mut speed) = match gpu {
        Some(g) => {
            let vram = g.memory_bytes.unwrap_or(0);
            if !vram_suffices(gpu_need, vram) {
                note = Some(format!(
                    "Needs about {:.1} GB of GPU memory; runs on the CPU instead",
                    gpu_need as f64 / GB
                ));
                ("cpu", cpu_speed)
            } else {
                ("gpu", perf.gpu_speed.unwrap_or(0.0) * gpu_factor(g))
            }
        }
        None => ("cpu", cpu_speed),
    };
    let measured = measured(&setup.speed_key(spec, device));
    let is_measured = measured.is_some();
    if let Some(m) = measured {
        speed = m;
    }
    let ram_needed = perf.mem_bytes + 1_000_000_000;
    // a model that has already run here evidently fits
    let fit = if device == "cpu" && !is_measured && hw.ram_bytes > 0 && hw.ram_bytes < ram_needed {
        note = Some(format!(
            "Needs about {:.0} GB of memory",
            (ram_needed as f64 / GB).ceil()
        ));
        Fit::TooBig
    } else if speed >= 3.0 {
        Fit::Fast
    } else if speed >= 1.0 {
        Fit::Good
    } else {
        Fit::Slow
    };
    Estimate {
        model_id: spec.id.into(),
        // full precision: selection compares it with thresholds; the UI rounds for display
        speed,
        device: device.into(),
        measured: is_measured,
        fit,
        note,
    }
}

/// Hardware summary with an estimate for every catalog model.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareReport {
    pub hardware: Hardware,
    pub estimates: Vec<Estimate>,
    /// The computer catalog speeds were measured on.
    pub reference: String,
}

pub const REFERENCE_MACHINE: &str =
    "an 8-vCPU AMD EPYC cloud server (CPU models) and an NVIDIA RTX 3070 Laptop GPU (GPU models)";

/// `installed` gives a model's installed file size; `measured` a speed by model id and
/// `Setup::speed_key`.
pub fn report(
    hw: &Hardware,
    setup: Setup,
    installed: impl Fn(&str) -> Option<u64>,
    measured: impl Fn(&str, &str) -> Option<f32>,
) -> HardwareReport {
    HardwareReport {
        hardware: hw.clone(),
        estimates: crate::models::catalog()
            .iter()
            .map(|m| estimate(m, hw, setup, installed(m.id), |key| measured(m.id, key)))
            .collect(),
        reference: REFERENCE_MACHINE.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gpu(name: &str, discrete: bool, gb: u64) -> GpuDevice {
        GpuDevice {
            name: name.into(),
            description: format!(
                "vulkan · {}",
                if discrete { "discrete" } else { "integrated" }
            ),
            memory_bytes: Some(gb * 1_000_000_000),
        }
    }

    #[test]
    fn benchmark_runs_quickly() {
        let t = Instant::now();
        let s = cpu_benchmark(2, Duration::from_millis(50));
        assert!(s > 0.0, "{s}");
        assert!(t.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn reference_gpu_is_about_one() {
        let f = gpu_factor(&gpu("NVIDIA GeForce RTX 3070 Laptop GPU", true, 8));
        assert!((0.8..1.25).contains(&f), "{f}");
        assert!(gpu_factor(&gpu("NVIDIA GeForce RTX 4090", true, 24)) > 2.0);
        assert!(gpu_factor(&gpu("AMD Radeon(TM) Graphics", false, 2)) < 0.15);
        assert!(gpu_factor(&gpu("Intel(R) UHD Graphics 620", false, 2)) < 0.15);
        let xe = gpu_factor(&gpu("Intel(R) Iris(R) Xe Graphics", false, 8));
        assert!((0.15..0.25).contains(&xe), "{xe}");
        // Mesa's name on Linux
        let xe = gpu_factor(&gpu("Intel(R) Xe Graphics (TGL GT2)", false, 8));
        assert!((0.15..0.25).contains(&xe), "{xe}");
        assert!(gpu_factor(&gpu("Apple M3 Max", false, 48)) > 1.0);
    }

    fn reference() -> Hardware {
        Hardware {
            cpu_name: Some("AMD Ryzen 7 5800H with Radeon Graphics".into()),
            cpu_threads: 16,
            cpu_score: REFERENCE_CPU_SCORE,
            bench_threads: 15,
            ram_bytes: 16_000_000_000,
            gpus: vec![gpu("NVIDIA GeForce RTX 3070 Laptop GPU", true, 8)],
            whisper_runtime: true,
        }
    }

    #[test]
    fn estimates_follow_hardware() {
        let taraneh = crate::models::spec("taraneh-wlarge").unwrap();
        let hw = reference();
        let e = estimate(
            &taraneh,
            &hw,
            Setup {
                use_gpu: true,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |_| None,
        );
        assert_eq!(e.device, "gpu");
        assert_eq!(e.fit, Fit::Fast);
        // GPU turned off: the CPU is slower than real time for a large Whisper model
        let e = estimate(
            &taraneh,
            &hw,
            Setup {
                use_gpu: false,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |_| None,
        );
        assert_eq!((e.device.as_str(), e.fit), ("cpu", Fit::Slow));
        // a measurement replaces the estimate
        let e = estimate(
            &taraneh,
            &hw,
            Setup {
                use_gpu: false,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |d| (d == "cpu").then_some(1.4),
        );
        assert!(e.measured && e.speed == 1.4 && e.fit == Fit::Good);
        // too little GPU memory falls back to the CPU
        let small = Hardware {
            gpus: vec![gpu("NVIDIA GeForce GTX 1050", true, 2)],
            ..reference()
        };
        let e = estimate(
            &taraneh,
            &small,
            Setup {
                use_gpu: true,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |_| None,
        );
        assert_eq!(e.device, "cpu");
        assert!(e.note.is_some());
        // no whisper runtime (Windows without Vulkan)
        let none = Hardware {
            whisper_runtime: false,
            gpus: vec![],
            ..reference()
        };
        assert_eq!(
            estimate(
                &taraneh,
                &none,
                Setup {
                    use_gpu: true,
                    threads: 0,
                    skip_alignment: false
                },
                None,
                |_| None
            )
            .fit,
            Fit::Unavailable
        );
        // little RAM
        let tiny = Hardware {
            ram_bytes: 1_000_000_000,
            ..none.clone()
        };
        let shenava = crate::models::spec("shenava-koochik").unwrap();
        // ...unless it has already run here
        assert_eq!(
            estimate(
                &shenava,
                &tiny,
                Setup {
                    use_gpu: true,
                    threads: 0,
                    skip_alignment: false
                },
                None,
                |_| Some(20.0)
            )
            .fit,
            Fit::Fast
        );
        assert_eq!(
            estimate(
                &shenava,
                &tiny,
                Setup {
                    use_gpu: true,
                    threads: 0,
                    skip_alignment: false
                },
                None,
                |_| None
            )
            .fit,
            Fit::TooBig
        );
        // half as fast a CPU, half the speed
        let slow_cpu = Hardware {
            cpu_score: REFERENCE_CPU_SCORE / 2.0,
            ..reference()
        };
        let a = estimate(
            &shenava,
            &reference(),
            Setup {
                use_gpu: true,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |_| None,
        )
        .speed;
        let b = estimate(
            &shenava,
            &slow_cpu,
            Setup {
                use_gpu: true,
                threads: 0,
                skip_alignment: false,
            },
            None,
            |_| None,
        )
        .speed;
        assert!((a / b - 2.0).abs() < 0.1, "{a} {b}");
        // not rounded: 0.96× must not pass for real time
        let e = estimate(&shenava, &reference(), Setup::default(), None, |_| {
            Some(0.96)
        });
        assert_eq!((e.speed, e.fit), (0.96, Fit::Slow));
        // a third of the threads the benchmark used: a third of the speed; measured speeds are
        // kept per thread count
        let few = Setup {
            use_gpu: false,
            threads: 5,
            skip_alignment: false,
        };
        let c = estimate(&shenava, &reference(), few, None, |_| None).speed;
        assert!((a / c - 3.0).abs() < 0.2, "{a} {c}");
        assert_eq!(few.speed_key(&shenava, "cpu"), "cpu-5t");
        // word alignment off: Whisper models (with alignment heads) measure separately
        let fast = Setup {
            skip_alignment: true,
            ..few
        };
        assert_eq!(fast.speed_key(&taraneh, "cpu"), "cpu-5t-nodtw");
        assert_eq!(fast.speed_key(&shenava, "cpu"), "cpu-5t");
        let m = estimate(&shenava, &reference(), few, None, |k| {
            (k == "cpu-5t").then_some(4.0)
        });
        assert!(m.measured && m.speed == 4.0);
        // an F16 Taraneh (3.1 GB) doesn't fit a 4 GB GPU even though the catalog's Q8 does
        let gpu4 = Hardware {
            gpus: vec![gpu("NVIDIA GeForce RTX 3050", true, 4)],
            ..reference()
        };
        let on = Setup {
            use_gpu: true,
            threads: 0,
            skip_alignment: false,
        };
        assert_eq!(
            estimate(&taraneh, &gpu4, on, Some(1_660_000_000), |_| None).device,
            "gpu"
        );
        assert_eq!(
            estimate(&taraneh, &gpu4, on, Some(3_100_000_000), |_| None).device,
            "cpu"
        );
    }

    #[test]
    fn cpu_name_is_readable() {
        if let Some(n) = cpu_name() {
            assert!(!n.contains('\0') && !n.starts_with(' '));
        }
    }
}
