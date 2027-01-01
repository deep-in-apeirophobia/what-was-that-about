//! Speech model catalog, on-disk layout, downloads (with resume + checksum) and manual import.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::ggml;
use crate::types::{
    EngineKind, ManualFile, ModelInfo, ModelLanguage, ModelProgress, ModelProgressStage,
    ModelStatus,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelKind {
    /// sherpa-onnx NeMo CTC: one .onnx + tokens.txt
    SherpaNemoCtc,
    /// sherpa-onnx transducer (NeMo Parakeet TDT, zipformer): encoder, decoder, joiner + tokens.txt
    SherpaTransducer,
    /// sherpa-onnx FireRedASR (AED): encoder, decoder + tokens.txt
    SherpaFireRed,
    /// sherpa-onnx Qwen3-ASR: conv_frontend, encoder, decoder + tokenizer/ folder
    SherpaQwen3,
    /// sherpa-onnx Cohere Transcribe: encoder (+ external .data weights), decoder + tokens.txt
    SherpaCohere,
    /// Hugging Face Whisper checkpoint converted locally to whisper.cpp GGML
    WhisperHf,
    /// Ready-made whisper.cpp GGML file
    WhisperGgml,
    /// TinyASR: a gzipped .tzf recognizer + gzipped Silero VAD (unpacked when loading)
    TinyAsr,
    /// Speaker embedding ONNX model for sherpa-onnx (speaker detection): one .onnx
    SpeakerEmbedding,
}

impl ModelKind {
    pub fn is_whisper(self) -> bool {
        matches!(self, Self::WhisperHf | Self::WhisperGgml)
    }
}

#[derive(Debug, Clone)]
pub struct FileSpec {
    pub name: &'static str,
    pub url: String,
    pub size: u64,
    pub sha256: Option<&'static str>,
}

/// Accuracy for one language: error rate in percent (WER, or CER for Chinese and Japanese)
/// on `benchmark`. Compare only within a language; benchmarks differ between languages.
#[derive(Debug, Clone, Copy)]
pub struct LangScore {
    pub code: &'static str,
    pub error_rate: f32,
    pub benchmark: &'static str,
}

/// Speed and peak memory, measured on the reference hardware (see `hardware`) with VAD, on
/// 1–5 minute LibriVox clips; memory is the peak RSS of `wwta transcribe` on the CPU.
#[derive(Debug, Clone, Copy)]
pub struct Perf {
    /// Multiples of real time on the reference CPU.
    pub cpu_speed: f32,
    /// Multiples of real time on the reference GPU; None for CPU-only runtimes.
    pub gpu_speed: Option<f32>,
    /// Memory while transcribing (RAM on the CPU, VRAM on the GPU).
    pub mem_bytes: u64,
}

#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub engine: EngineKind,
    pub kind: ModelKind,
    pub description: &'static str,
    pub license: &'static str,
    /// Attribution or terms the user should know about (shown on the model card).
    pub license_note: Option<&'static str>,
    pub recommended_for: &'static str,
    pub homepage: &'static str,
    /// Parameter count for display, e.g. "600M".
    pub params: &'static str,
    /// Languages with a published accuracy, the model's main language first.
    pub languages: &'static [LangScore],
    /// Further languages the model handles, without a comparable published score.
    pub other_languages: &'static [&'static str],
    pub perf: Perf,
    pub files: Vec<FileSpec>,
    /// Approximate size on disk after install (per output format for Whisper).
    pub disk_bytes: u64,
    /// Decoder cross-attention heads for DTW word timings (Whisper only).
    pub alignment_heads: &'static [(i32, i32)],
}

impl ModelSpec {
    pub fn supports(&self, lang: &str) -> bool {
        self.languages.iter().any(|l| l.code == lang) || self.other_languages.contains(&lang)
    }

    pub fn main_language(&self) -> &'static str {
        self.languages
            .first()
            .map(|l| l.code)
            .or(self.other_languages.first().copied())
            .unwrap_or("en")
    }

    pub fn multilingual(&self) -> bool {
        self.languages.len() + self.other_languages.len() > 1
    }

    /// Published error rate for `lang`, if any.
    pub fn score(&self, lang: &str) -> Option<&LangScore> {
        self.languages.iter().find(|l| l.code == lang)
    }

    /// Language to decode a recording in when the user asked for `requested` ("auto" lets
    /// multilingual Whisper models detect it).
    pub fn decode_language<'a>(&self, requested: &'a str) -> &'a str {
        if requested == "auto" && self.kind.is_whisper() && self.multilingual() {
            "auto"
        } else if self.supports(requested) {
            requested
        } else {
            self.main_language()
        }
    }

    /// The file whose name contains `pat` (e.g. "encoder"); for .onnx models the graph, not
    /// its external weights.
    pub fn file_named(&self, pat: &str) -> Option<&'static str> {
        self.files
            .iter()
            .map(|f| f.name)
            .find(|n| n.contains(pat) && !n.ends_with(".data"))
    }
}

/// Languages the app offers in its language picker, main ones first. Names come from the UI.
pub const MAIN_LANGUAGES: &[&str] = &["en", "zh", "ar", "de", "nl", "ja", "fa"];

/// Languages Whisper (large-v3 and turbo) was trained on, in whisper.cpp's order.
pub const WHISPER_LANGUAGES: &[&str] = &[
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it",
    "id", "hi", "fi", "vi", "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur",
    "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk", "te", "fa", "lv", "bn", "sr", "az", "sl", "kn",
    "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw", "gl", "mr", "pa", "si",
    "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln",
    "ha", "ba", "jw", "su", "yue",
];

fn hf(repo: &str, rev: &str, file: &str) -> String {
    format!("https://huggingface.co/{repo}/resolve/{rev}/{file}?download=true")
}

const TARANEH_REPO: &str = "areffarhadi/Taraneh-WLarge";
const TARANEH_REV: &str = "876da71621f711fbd41e63310c166614caef0b31";
const TINYASR_REPO: &str = "TelegramMessenger/TinyASR";
const TINYASR_REV: &str = "0b8ad96c026b90e3d47e20fa2b3d7b0c87a68239";
const SHENAVA_REPO: &str = "Reza2kn/Shenava-Koochik-v1.0-sherpa-onnx";
const SHENAVA_REV: &str = "8ec923790853cc3e516cbca048dfb8a5b10592d5";

// Hugging Face repos and pinned commits (see README → Speech models for sources).
const PARAKEET_V2_REPO: &str = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
const PARAKEET_V2_REV: &str = "84b478d541cdbf0c296a7ab5f1e20a6f8f998114";
const PARAKEET_ULTRA_REPO: &str = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-ultra-int8";
const PARAKEET_ULTRA_REV: &str = "402e1190ce85b9793118ee223db21fb0d12f52db";
const COHERE_REPO: &str = "csukuangfj2/sherpa-onnx-cohere-transcribe-14-lang-int8-2026-04-01";
const COHERE_REV: &str = "156a470cf08eefe706a0004f3c52d9ee567ca7a0";
const QWEN3_REPO: &str = "csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25";
const QWEN3_REV: &str = "68818b2313fe77bd06f6a7c5068ff3ef59d02b8a";
const WHISPER_CPP_REPO: &str = "ggerganov/whisper.cpp";
const WHISPER_CPP_REV: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";
const XASR_REPO: &str =
    "csukuangfj2/sherpa-onnx-x-asr-zipformer-transducer-zh-en-punct-int8-2026-06-03";
const XASR_REV: &str = "ce812cc05d858539a68dd42e86f4fd7a9ce1acf0";
const FIRERED_REPO: &str = "csukuangfj2/sherpa-onnx-fire-red-asr2-zh_en-int8-2026-02-26";
const FIRERED_REV: &str = "374cff185e952c40fcf2f6da972a3b6cf340608d";
const AR_FASTCONFORMER_REPO: &str = "vladadu/stt-ar-fastconformer-sherpa-onnx";
const AR_FASTCONFORMER_REV: &str = "d5c6da24c02108937bb393f907f5d5bf04777381";
const PARAKEET_JA_REPO: &str = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt_ctc-0.6b-ja-35000-int8";
const PARAKEET_JA_REV: &str = "bef18eb066808c90bd0f5df5be685767b0732de8";
const KOTOBA_REPO: &str = "kotoba-tech/kotoba-whisper-v2.0-ggml";
const KOTOBA_REV: &str = "e3a0cf6a62b95911703cfb97d819292e058f12c3";

/// Benchmarks used for ranking; one per language so models compare fairly.
const BENCH_EN: &str = "Open ASR Leaderboard (avg WER)";
const BENCH_DE: &str = "Open ASR Leaderboard, German (CV + FLEURS)";
const BENCH_NL: &str = "Open ASR Leaderboard, Dutch (CV + FLEURS + MLS)";
const BENCH_ZH: &str = "WenetSpeech test_meeting (CER)";
const BENCH_AR: &str = "Open Universal Arabic ASR Leaderboard (avg WER)";
const BENCH_JA: &str = "asr-ja-bench (weighted CER)";

/// Languages of NVIDIA Parakeet TDT 0.6B v3 and its post-trains.
const PARAKEET_EU: &[&str] = &[
    "en", "bg", "hr", "cs", "da", "et", "fi", "fr", "el", "hu", "it", "lv", "lt", "mt", "pl", "pt",
    "ro", "sk", "sl", "es", "sv", "ru", "uk",
];
const QWEN3_OTHER: &[&str] = &[
    "fa", "yue", "fr", "es", "pt", "id", "it", "ko", "ru", "th", "vi", "tr", "hi", "ms", "sv",
    "da", "fi", "pl", "cs", "tl", "el", "hu", "mk", "ro",
];

fn file(repo: &str, rev: &str, name: &'static str, size: u64, sha256: &'static str) -> FileSpec {
    FileSpec {
        name,
        url: hf(repo, rev, name),
        size,
        sha256: Some(sha256),
    }
}

pub fn catalog() -> Vec<ModelSpec> {
    vec![
        ModelSpec {
            id: "parakeet-tdt-0.6b-v2",
            name: "Parakeet TDT 0.6B v2",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaTransducer,
            description: "NVIDIA's English model, among the most accurate open models on the Open ASR \
                Leaderboard. Fast on any modern CPU, with punctuation and capitalization.",
            license: "CC-BY-4.0",
            license_note: Some("By NVIDIA (parakeet-tdt-0.6b-v2), converted to ONNX and quantized to int8 by the sherpa-onnx project. NVIDIA does not endorse this app."),
            recommended_for: "English · CPU · fast",
            homepage: "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2",
            params: "600M",
            languages: &[LangScore { code: "en", error_rate: 6.93, benchmark: BENCH_EN }],
            other_languages: &[],
            perf: Perf { cpu_speed: 10.0, gpu_speed: None, mem_bytes: 2_600_000_000 },
            files: vec![
                file(PARAKEET_V2_REPO, PARAKEET_V2_REV, "encoder.int8.onnx", 652_282_309, "92a10bd9c23936ea0566c29f963bc57c2a5df4261b6a8921c39abea66557ca8b"),
                file(PARAKEET_V2_REPO, PARAKEET_V2_REV, "decoder.int8.onnx", 7_257_753, "4d097bae3bac5c96018d5293ba39f1b657296102b142affda40378f38b020f41"),
                file(PARAKEET_V2_REPO, PARAKEET_V2_REV, "joiner.int8.onnx", 1_739_080, "77a29f3e5ac7d37074e0af465391b80f314015d5b97f0f90c6c7767f1d56f428"),
                file(PARAKEET_V2_REPO, PARAKEET_V2_REV, "tokens.txt", 9_384, "ec182b70dd42113aff6c5372c75cac58c952443eb22322f57bbd7f53977d497d"),
            ],
            disk_bytes: 661_288_526,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "parakeet-tdt-0.6b-ultra",
            name: "Parakeet Ultra (25 European languages)",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaTransducer,
            description: "Moondream's improved version of NVIDIA Parakeet TDT 0.6B v3 for 25 European \
                languages, including German and Dutch. Fast on any modern CPU, with punctuation. The \
                language is detected automatically.",
            license: "CC-BY-4.0",
            license_note: Some("By Moondream (parakeet-ultra), based on NVIDIA parakeet-tdt-0.6b-v3; converted to ONNX and quantized to int8 by the sherpa-onnx project."),
            recommended_for: "German · Dutch · Europe · CPU",
            homepage: "https://huggingface.co/moondream/parakeet-ultra",
            params: "600M",
            languages: &[
                LangScore { code: "de", error_rate: 3.78, benchmark: BENCH_DE },
                LangScore { code: "nl", error_rate: 6.69, benchmark: BENCH_NL },
            ],
            other_languages: PARAKEET_EU,
            perf: Perf { cpu_speed: 10.0, gpu_speed: None, mem_bytes: 2_600_000_000 },
            files: vec![
                file(PARAKEET_ULTRA_REPO, PARAKEET_ULTRA_REV, "encoder.int8.onnx", 652_282_345, "b43072e1b721f18a3df03fcfeb763ff7c4debdf29843598a3aba2f703e2780a3"),
                file(PARAKEET_ULTRA_REPO, PARAKEET_ULTRA_REV, "decoder.int8.onnx", 11_845_274, "1fab98fe6c12aded87d2da66272cc9e148d0a0044ce3850a12fe56302ec4a922"),
                file(PARAKEET_ULTRA_REPO, PARAKEET_ULTRA_REV, "joiner.int8.onnx", 6_355_277, "8a71aaccfdba3d451775507a889afd2257d2e754463fd81095a8c8f290f924c2"),
                file(PARAKEET_ULTRA_REPO, PARAKEET_ULTRA_REV, "tokens.txt", 93_939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
            ],
            disk_bytes: 670_576_835,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "cohere-transcribe",
            name: "Cohere Transcribe",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaCohere,
            description: "Cohere's 2B-parameter model for 14 languages. The most accurate option here \
                for German, Dutch and Arabic, and close to the best for English. Large (2.9 GB) and \
                needs a fast CPU and 4 GB of free memory.",
            license: "Apache-2.0",
            license_note: Some("Cohere Transcribe 03-2026 by Cohere Labs, converted to ONNX and quantized to int8 by the sherpa-onnx project."),
            recommended_for: "Best accuracy · 14 languages · CPU",
            homepage: "https://huggingface.co/CohereLabs/cohere-transcribe-03-2026",
            params: "2B",
            languages: &[
                LangScore { code: "en", error_rate: 6.72, benchmark: BENCH_EN },
                LangScore { code: "de", error_rate: 3.10, benchmark: BENCH_DE },
                LangScore { code: "nl", error_rate: 4.17, benchmark: BENCH_NL },
                LangScore { code: "ar", error_rate: 30.67, benchmark: BENCH_AR },
                LangScore { code: "ja", error_rate: 12.35, benchmark: BENCH_JA },
            ],
            other_languages: &["zh", "fr", "it", "es", "pt", "el", "pl", "ko", "vi"],
            perf: Perf { cpu_speed: 4.0, gpu_speed: None, mem_bytes: 3_500_000_000 },
            files: vec![
                file(COHERE_REPO, COHERE_REV, "encoder.int8.onnx", 3_090_822, "cf704f8cfa90e3f0a76f9ffc05998bdf00ba9ae983192c14a85a3a5eb008b367"),
                file(COHERE_REPO, COHERE_REV, "encoder.int8.onnx.data", 2_731_503_072, "bcf1b7148c8518ae52df1ad2d2fc2b4e89261ea23e6c874eef1d9f55bcbaa4a3"),
                file(COHERE_REPO, COHERE_REV, "decoder.int8.onnx", 153_250_705, "8372ca6c8ff4db8b916ca3592f5c757a715e691b9edec751ba19b29fc854baf9"),
                file(COHERE_REPO, COHERE_REV, "tokens.txt", 207_437, "013ede043ae2480e3a9205cc34550d9686100cc682bacc90f702facdfbb93035"),
            ],
            disk_bytes: 2_888_052_036,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "qwen3-asr-0.6b",
            name: "Qwen3-ASR 0.6B",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaQwen3,
            description: "Alibaba Qwen's speech model for 30 languages and 22 Chinese dialects, \
                including Cantonese. Detects the language by itself. Strong for Chinese and English; \
                weaker for Arabic and Dutch.",
            license: "Apache-2.0",
            license_note: Some("Qwen3-ASR-0.6B by the Qwen team (Alibaba), converted to ONNX and quantized to int8 for sherpa-onnx."),
            recommended_for: "Chinese · dialects · 30 languages",
            homepage: "https://huggingface.co/Qwen/Qwen3-ASR-0.6B",
            params: "0.9B",
            languages: &[
                LangScore { code: "zh", error_rate: 6.88, benchmark: BENCH_ZH },
                LangScore { code: "en", error_rate: 7.07, benchmark: BENCH_EN },
                LangScore { code: "de", error_rate: 6.65, benchmark: BENCH_DE },
                LangScore { code: "nl", error_rate: 13.5, benchmark: BENCH_NL },
                LangScore { code: "ar", error_rate: 42.19, benchmark: BENCH_AR },
                LangScore { code: "ja", error_rate: 9.77, benchmark: BENCH_JA },
            ],
            other_languages: QWEN3_OTHER,
            perf: Perf { cpu_speed: 2.9, gpu_speed: None, mem_bytes: 2_000_000_000 },
            files: vec![
                file(QWEN3_REPO, QWEN3_REV, "conv_frontend.onnx", 44_148_281, "d22dc4423e0940e49884e903d2ea2f7e5567c14fc1aed97e4e26d6b8f208ef9e"),
                file(QWEN3_REPO, QWEN3_REV, "encoder.int8.onnx", 182_491_662, "60748d3e6744a57c9c91e1b17424a6c2990567e8adceb0783940c03ed98fa9d9"),
                file(QWEN3_REPO, QWEN3_REV, "decoder.int8.onnx", 755_914_231, "4f6885be5959ae26af3089d38ee7972c5fafbeeb1cf8d5e76eab6d8b61ca5771"),
                file(QWEN3_REPO, QWEN3_REV, "tokenizer/merges.txt", 1_671_853, "8831e4f1a044471340f7c0a83d7bd71306a5b867e95fd870f74d0c5308a904d5"),
                file(QWEN3_REPO, QWEN3_REV, "tokenizer/tokenizer_config.json", 12_487, "4942d005604266809309cabc9f4e9cb89ce855d59b14681fdc0e1cc62ea26c4c"),
                file(QWEN3_REPO, QWEN3_REV, "tokenizer/vocab.json", 2_776_833, "ca10d7e9fb3ed18575dd1e277a2579c16d108e32f27439684afa0e10b1440910"),
            ],
            disk_bytes: 987_015_347,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "whisper-large-v3-turbo",
            name: "Whisper large-v3 turbo",
            engine: EngineKind::Whisper,
            kind: ModelKind::WhisperGgml,
            description: "OpenAI's fast multilingual Whisper (99 languages). Very fast on a GPU (Vulkan \
                on Windows/Linux, Metal on macOS); slow on a CPU. A good choice for languages without \
                a specialized model.",
            license: "MIT",
            license_note: None,
            recommended_for: "99 languages · GPU",
            homepage: "https://huggingface.co/openai/whisper-large-v3-turbo",
            params: "809M",
            languages: &[
                LangScore { code: "en", error_rate: 8.75, benchmark: BENCH_EN },
                LangScore { code: "de", error_rate: 6.12, benchmark: BENCH_DE },
                LangScore { code: "nl", error_rate: 5.69, benchmark: BENCH_NL },
                LangScore { code: "ar", error_rate: 40.05, benchmark: BENCH_AR },
            ],
            other_languages: WHISPER_LANGUAGES,
            perf: Perf { cpu_speed: 0.5, gpu_speed: Some(8.0), mem_bytes: 1_200_000_000 },
            files: vec![file(WHISPER_CPP_REPO, WHISPER_CPP_REV, "ggml-large-v3-turbo-q8_0.bin", 874_188_075, "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1")],
            disk_bytes: 874_188_075,
            alignment_heads: &[(2, 4), (2, 11), (3, 3), (3, 6), (3, 11), (3, 14)],
        },
        ModelSpec {
            id: "whisper-large-v3",
            name: "Whisper large-v3",
            engine: EngineKind::Whisper,
            kind: ModelKind::WhisperGgml,
            description: "OpenAI's most accurate multilingual Whisper (99 languages). Better than turbo \
                for German, Dutch, Japanese and Arabic dialects, at about a third of the speed. Needs a \
                GPU to be practical.",
            license: "MIT",
            license_note: Some("OpenAI releases Whisper under MIT; the large-v3 card on Hugging Face says Apache-2.0. Both allow commercial use."),
            recommended_for: "99 languages · accuracy · GPU",
            homepage: "https://huggingface.co/openai/whisper-large-v3",
            params: "1.55B",
            languages: &[
                LangScore { code: "en", error_rate: 8.24, benchmark: BENCH_EN },
                LangScore { code: "de", error_rate: 4.00, benchmark: BENCH_DE },
                LangScore { code: "nl", error_rate: 4.43, benchmark: BENCH_NL },
                LangScore { code: "zh", error_rate: 18.5, benchmark: BENCH_ZH },
                LangScore { code: "ar", error_rate: 36.86, benchmark: BENCH_AR },
                LangScore { code: "ja", error_rate: 7.22, benchmark: BENCH_JA },
            ],
            other_languages: WHISPER_LANGUAGES,
            perf: Perf { cpu_speed: 0.4, gpu_speed: Some(5.0), mem_bytes: 1_700_000_000 },
            files: vec![file(WHISPER_CPP_REPO, WHISPER_CPP_REV, "ggml-large-v3-q5_0.bin", 1_081_140_203, "d75795ecff3f83b5faa89d1900604ad8c780abd5739fae406de19f23ecd98ad1")],
            disk_bytes: 1_081_140_203,
            alignment_heads: &[(7, 0), (10, 17), (12, 18), (13, 12), (16, 1), (17, 14), (19, 11), (21, 4), (24, 1), (25, 6)],
        },
        ModelSpec {
            id: "x-asr-zh-en",
            name: "X-ASR Zipformer (Chinese · English)",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaTransducer,
            description: "A small, very fast Mandarin and English model with punctuation. The best \
                Chinese choice for laptops and older computers.",
            license: "Apache-2.0",
            license_note: Some("X-ASR by Gilgamesh-J (github.com/Gilgamesh-J/X-ASR, Apache-2.0), exported to ONNX (int8) by the sherpa-onnx project."),
            recommended_for: "Chinese · CPU · fast",
            homepage: "https://github.com/Gilgamesh-J/X-ASR",
            params: "160M",
            languages: &[LangScore { code: "zh", error_rate: 7.06, benchmark: BENCH_ZH }],
            other_languages: &["en"],
            perf: Perf { cpu_speed: 26.0, gpu_speed: None, mem_bytes: 1_300_000_000 },
            files: vec![
                file(XASR_REPO, XASR_REV, "encoder-epoch-99-avg-1.int8.onnx", 161_744_450, "fe0198b52626f2a1012ebb6d6a7259c5137c4c964f3a524135e353f4687b5d14"),
                file(XASR_REPO, XASR_REV, "decoder-epoch-99-avg-1.onnx", 11_309_084, "a9fe7c320337e6f510809c028a8accf074d45f42aab852e2d29830babc41a3f9"),
                file(XASR_REPO, XASR_REV, "joiner-epoch-99-avg-1.int8.onnx", 2_581_422, "aedb7fa697b2ab43f20499826fff7c997eea7d67db77be97769aeeeb726e63b3"),
                file(XASR_REPO, XASR_REV, "tokens.txt", 58_806, "b818a60878b9aae978cbb8ad594acbd403d76d1af2e31ef4197c84e2dbdba27c"),
            ],
            disk_bytes: 175_693_762,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "fireredasr2-aed",
            name: "FireRedASR2 (Chinese)",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaFireRed,
            description: "Xiaohongshu's FireRedASR2, the most accurate open Mandarin model, also \
                good with Chinese dialects and English. Writes no punctuation.",
            license: "Apache-2.0",
            license_note: Some("FireRedASR2-AED by FireRedTeam, converted to ONNX and quantized to int8 by the sherpa-onnx project."),
            recommended_for: "Chinese · best accuracy · CPU",
            homepage: "https://github.com/FireRedTeam/FireRedASR2S",
            params: "1.1B",
            languages: &[LangScore { code: "zh", error_rate: 4.53, benchmark: BENCH_ZH }],
            other_languages: &["en"],
            perf: Perf { cpu_speed: 2.0, gpu_speed: None, mem_bytes: 1_900_000_000 },
            files: vec![
                file(FIRERED_REPO, FIRERED_REV, "encoder.int8.onnx", 817_286_833, "54048d66b6e8f3c80ea7ce95efe794587b0fd81d7271651d0decd3803852ae82"),
                file(FIRERED_REPO, FIRERED_REV, "decoder.int8.onnx", 417_291_928, "b840ce7196ae4a14d05ae84bbf56082b6b61ccec5610fda907dddbcea37354ff"),
                file(FIRERED_REPO, FIRERED_REV, "tokens.txt", 79_172, "1bc613de2112d257e61a349c3e72d1b1a9cf19c33d3ca954197ad2171e5ea07b"),
            ],
            disk_bytes: 1_234_657_933,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "fastconformer-ar",
            name: "FastConformer Arabic",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaTransducer,
            description: "NVIDIA's small Modern Standard Arabic model with punctuation. Fast on any \
                CPU; much weaker on dialects (try Cohere Transcribe or Whisper large-v3 for those).",
            license: "CC-BY-4.0",
            license_note: Some("By NVIDIA (stt_ar_fastconformer_hybrid_large_pc_v1.0, CC-BY-4.0), converted to ONNX and quantized to int8 by a community export (vladadu/stt-ar-fastconformer-sherpa-onnx) that declares no licence of its own; the weights remain under NVIDIA's CC-BY-4.0. NVIDIA does not endorse this app."),
            recommended_for: "Arabic (MSA) · CPU · fast",
            homepage: "https://huggingface.co/nvidia/stt_ar_fastconformer_hybrid_large_pc_v1.0",
            params: "115M",
            languages: &[],
            other_languages: &["ar"],
            perf: Perf { cpu_speed: 23.0, gpu_speed: None, mem_bytes: 1_000_000_000 },
            files: vec![
                file(AR_FASTCONFORMER_REPO, AR_FASTCONFORMER_REV, "encoder.int8.onnx", 131_113_788, "fc3315c9b0fc17d066bd00cb50f927ae9a2c1375c237c79b0362747131dd5440"),
                file(AR_FASTCONFORMER_REPO, AR_FASTCONFORMER_REV, "decoder.int8.onnx", 3_955_863, "396ec592952edb3cd129cda92c9e71ec5c47b51cb1e6cd9f631accc9a608789f"),
                file(AR_FASTCONFORMER_REPO, AR_FASTCONFORMER_REV, "joiner.int8.onnx", 1_408_183, "0dd981f261e96cd111626a64e558f8978714c3244109674ba4604d4162b7deea"),
                file(AR_FASTCONFORMER_REPO, AR_FASTCONFORMER_REV, "tokens.txt", 12_924, "b5d39b52143723e71d997ed5dd8a68aa5facbd0a7c84a47669f83b0033d33164"),
            ],
            disk_bytes: 136_490_758,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "parakeet-ja",
            name: "Parakeet Japanese",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaNemoCtc,
            description: "NVIDIA's Japanese model (parakeet-tdt_ctc-0.6b-ja), as accurate as Whisper \
                large-v3 for Japanese but fast on a CPU. Writes little punctuation.",
            license: "CC-BY-4.0",
            license_note: Some("By NVIDIA (parakeet-tdt_ctc-0.6b-ja), converted to ONNX and quantized to int8 by the sherpa-onnx project. Trained on ReazonSpeech. NVIDIA does not endorse this app."),
            recommended_for: "Japanese · CPU",
            homepage: "https://huggingface.co/nvidia/parakeet-tdt_ctc-0.6b-ja",
            params: "600M",
            languages: &[LangScore { code: "ja", error_rate: 7.23, benchmark: BENCH_JA }],
            other_languages: &[],
            perf: Perf { cpu_speed: 13.0, gpu_speed: None, mem_bytes: 1_000_000_000 },
            files: vec![
                file(PARAKEET_JA_REPO, PARAKEET_JA_REV, "model.int8.onnx", 655_542_604, "3addd00ef5bd1742078389e540b77394e4a508bdf2f4c9ad1b4a76d93e76598e"),
                file(PARAKEET_JA_REPO, PARAKEET_JA_REV, "tokens.txt", 28_557, "732f64c53909f2620c713f4106b487d92e6f54a6915b3cd3d1dbd32f9f4f392a"),
            ],
            disk_bytes: 655_571_161,
            alignment_heads: &[],
        },
        ModelSpec {
            id: "kotoba-whisper-v2",
            name: "Kotoba-Whisper v2.0 (Japanese)",
            engine: EngineKind::Whisper,
            kind: ModelKind::WhisperGgml,
            description: "Kotoba Technologies' Japanese Whisper, distilled from large-v3: about six \
                times faster with similar accuracy. Best with a GPU. Writes no punctuation.",
            license: "Apache-2.0",
            license_note: Some("kotoba-whisper-v2.0 by Kotoba Technologies, trained on ReazonSpeech."),
            recommended_for: "Japanese · GPU · fast",
            homepage: "https://huggingface.co/kotoba-tech/kotoba-whisper-v2.0",
            params: "756M",
            languages: &[LangScore { code: "ja", error_rate: 8.04, benchmark: BENCH_JA }],
            other_languages: &[],
            perf: Perf { cpu_speed: 0.6, gpu_speed: Some(9.0), mem_bytes: 800_000_000 },
            files: vec![file(KOTOBA_REPO, KOTOBA_REV, "ggml-kotoba-whisper-v2.0-q5_0.bin", 537_819_875, "4a3b92192b5d3578ff854a5876213e2e27af0c2d357492c2d14271e82c303658")],
            disk_bytes: 537_819_875,
            alignment_heads: &[],
        },

        ModelSpec {
            id: "taraneh-wlarge",
            name: "Taraneh-WLarge",
            engine: EngineKind::Whisper,
            kind: ModelKind::WhisperHf,
            description: "Whisper large-v3 fine-tuned on about 1,560 hours of Persian speech \
                (Aref Farhadipour, University of Zurich). Most accurate Persian option. \
                Fast on a GPU (Vulkan on Windows/Linux, Metal on macOS); usable but slow on CPU. \
                Downloaded once (6.2 GB) and converted on this computer to a compact whisper.cpp model.",
            license: "MIT",
            license_note: None,
            recommended_for: "Best accuracy · GPU",
            homepage: "https://huggingface.co/areffarhadi/Taraneh-WLarge",
            params: "1.55B",
            languages: &[LangScore { code: "fa", error_rate: 3.9, benchmark: "FLEURS" }],
            other_languages: &[],
            perf: Perf { cpu_speed: 0.4, gpu_speed: Some(6.0), mem_bytes: 2_400_000_000 },
            files: vec![
                FileSpec { name: "config.json", url: hf(TARANEH_REPO, TARANEH_REV, "config.json"), size: 1399, sha256: None },
                FileSpec { name: "vocab.json", url: hf(TARANEH_REPO, TARANEH_REV, "vocab.json"), size: 1_036_558, sha256: None },
                FileSpec { name: "model.safetensors.index.json", url: hf(TARANEH_REPO, TARANEH_REV, "model.safetensors.index.json"), size: 111_598, sha256: None },
                FileSpec {
                    name: "model-00001-of-00002.safetensors",
                    url: hf(TARANEH_REPO, TARANEH_REV, "model-00001-of-00002.safetensors"),
                    size: 4_993_448_880,
                    sha256: Some("19cf9ebd66d7307ab04fd766bd7bc706830919a109911f2234809563539d9747"),
                },
                FileSpec {
                    name: "model-00002-of-00002.safetensors",
                    url: hf(TARANEH_REPO, TARANEH_REV, "model-00002-of-00002.safetensors"),
                    size: 1_180_663_192,
                    sha256: Some("8416ede7e55692f0bf5adb7357f2d8eaee49e08d150120944ea19aafbb552303"),
                },
            ],
            disk_bytes: 1_660_000_000,
            alignment_heads: &[(23, 3), (26, 7)],
        },
        ModelSpec {
            id: "tinyasr-fa",
            name: "TinyASR Persian",
            engine: EngineKind::TinyAsr,
            kind: ModelKind::TinyAsr,
            description: "Telegram's small Persian model. Very fast on any CPU, with punctuation \
                and half-spaces. The best Persian choice for computers without a capable GPU.",
            license: "Apache-2.0",
            license_note: Some("TinyASR by Telegram (github.com/dkaraush/tinyasr), with the Silero VAD (MIT). Telegram does not endorse this app."),
            recommended_for: "CPU · laptops · fast",
            homepage: "https://huggingface.co/TelegramMessenger/TinyASR",
            params: "60M",
            languages: &[LangScore { code: "fa", error_rate: 5.5, benchmark: "FLEURS" }],
            other_languages: &[],
            perf: Perf { cpu_speed: 20.0, gpu_speed: None, mem_bytes: 400_000_000 },
            files: vec![
                FileSpec {
                    name: "fa.tzf.gz",
                    url: hf(TINYASR_REPO, TINYASR_REV, "models/fa.tzf.gz"),
                    size: 35_815_690,
                    sha256: Some("88dce8f9af55e337f325834222808017fe5764a35e5a8ac52375b4779808e71f"),
                },
                FileSpec {
                    name: "silero_vad.onnx.gz",
                    url: hf(TINYASR_REPO, TINYASR_REV, "models/silero_vad.onnx.gz"),
                    size: 1_936_861,
                    sha256: Some("4f4fd094f7d05a852d037c5c190c91fd2c0b87047f4f788da63ad7322e7fbc13"),
                },
            ],
            disk_bytes: 37_752_551,
            alignment_heads: &[],
        },
        // Replaced by TinyASR (see `REPLACEMENTS`); kept so installs of it work until then.
        ModelSpec {
            id: "shenava-koochik",
            name: "Shenava Koochik v1.0",
            engine: EngineKind::Onnx,
            kind: ModelKind::SherpaNemoCtc,
            description: "114M-parameter Persian FastConformer CTC model (Reza2kn / PersianML). \
                Runs fast on any CPU, including laptops. Replaced by TinyASR Persian, which is \
                more accurate and smaller; removed after the first transcription with it.",
            license: "Apache-2.0",
            license_note: None,
            recommended_for: "CPU · laptops · fast",
            homepage: "https://huggingface.co/Reza2kn/Shenava-Koochik-v1.0",
            params: "114M",
            languages: &[LangScore { code: "fa", error_rate: 10.6, benchmark: "FLEURS" }],
            other_languages: &[],
            perf: Perf { cpu_speed: 30.0, gpu_speed: None, mem_bytes: 620_000_000 },
            files: vec![
                FileSpec {
                    name: "model.onnx",
                    url: hf(SHENAVA_REPO, SHENAVA_REV, "model.onnx"),
                    size: 458_819_249,
                    sha256: Some("6a564b5541920ce1c37bbc91d22e4b3a6838648b9b327eb88997e8db1f90950d"),
                },
                FileSpec { name: "tokens.txt", url: hf(SHENAVA_REPO, SHENAVA_REV, "tokens.txt"), size: 12_236, sha256: None },
            ],
            disk_bytes: 458_831_485,
            alignment_heads: &[],
        },
    ]
}

/// Models replaced by a better one, as (old, new) ids. An install of the old model downloads
/// the new one when the app starts, and is deleted once the new one has transcribed a recording.
pub const REPLACEMENTS: &[(&str, &str)] = &[("shenava-koochik", "tinyasr-fa")];

/// The model that replaces `id`, if any.
pub fn replacement(id: &str) -> Option<&'static str> {
    REPLACEMENTS
        .iter()
        .find(|(old, _)| *old == id)
        .map(|(_, new)| *new)
}

/// New models to download: their old model is installed and they aren't.
pub fn pending_replacements(models_root: &Path) -> Vec<&'static str> {
    let installed = |id: &str| read_manifest(models_root, id).is_some();
    REPLACEMENTS
        .iter()
        .filter(|(old, new)| installed(old) && !installed(new))
        .map(|(_, new)| *new)
        .collect()
}

/// Bytes in the files of `id` on this computer. 0 also for the empty folder a download that
/// never got going leaves.
pub fn disk_used(models_root: &Path, id: &str) -> u64 {
    std::fs::read_dir(ModelPaths::new(models_root, id).dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| f.metadata().ok())
        .filter(|m| m.is_file())
        .map(|m| m.len())
        .sum()
}

/// Models that `id` replaces and that have files here, even if only some (an interrupted
/// download, or a delete that failed halfway).
pub fn replaced_by(models_root: &Path, id: &str) -> Vec<&'static str> {
    REPLACEMENTS
        .iter()
        .filter(|(old, new)| *new == id && disk_used(models_root, old) > 0)
        .map(|(old, _)| *old)
        .collect()
}

/// `id`, or its replacement when only that is installed (a job queued with the old model).
pub fn current_id<'a>(models_root: &Path, id: &'a str) -> &'a str {
    let installed = |id: &str| read_manifest(models_root, id).is_some();
    match replacement(id) {
        Some(new) if !installed(id) && installed(new) => new,
        _ => id,
    }
}

/// Models that handle `language`, most accurate first (published error rate; models without
/// one for this language come last, in catalog order).
pub fn ranked_for(language: &str) -> Vec<ModelSpec> {
    let mut v: Vec<ModelSpec> = catalog()
        .into_iter()
        .filter(|m| language == "auto" || m.supports(language))
        .collect();
    let err = |m: &ModelSpec| m.score(language).map(|l| l.error_rate).unwrap_or(f32::MAX);
    v.sort_by(|a, b| err(a).total_cmp(&err(b)));
    v
}

/// Error rates this close (percentage points) count as equally accurate when picking a model:
/// the faster one wins. Keep in sync with `ACCURACY_TIE` in src/lib/modelRanking.ts.
pub const ACCURACY_TIE: f32 = 0.5;

/// Model to transcribe in `language` with when none is chosen. Mirrors `resolveDefaultModel`
/// and `rankModels` in src/lib/modelRanking.ts exactly, so the UI shows the model that runs.
///
/// Only installed models that handle the language qualify: `preferred` when it is one of them;
/// else, among scored models that keep up with real time, the most accurate or the fastest of
/// those within `ACCURACY_TIE` points of it; then the first that keeps up at all (accuracy
/// order); then the fastest (ties go to the more accurate); without any estimates the most
/// accurate. `speed` gives a usable model's speed and whether it was
/// measured (None: unknown, or the model can't run here); an estimate must reach
/// `hardware::ESTIMATE_MARGIN` to count as real time. None when no installed model handles
/// the language.
pub fn resolve_default(
    preferred: &str,
    language: &str,
    installed: impl Fn(&str) -> bool,
    speed: impl Fn(&str) -> Option<(f32, bool)>,
) -> Option<&'static str> {
    // speech models only: a speaker model id is never a default
    let candidates: Vec<ModelSpec> = ranked_for(language)
        .into_iter()
        .filter(|m| installed(m.id))
        .collect();
    if let Some(m) = candidates.iter().find(|m| m.id == preferred) {
        return Some(m.id);
    }
    let realtime = |m: &&ModelSpec| {
        speed(m.id).is_some_and(|(s, measured)| {
            s >= if measured {
                1.0
            } else {
                crate::hardware::ESTIMATE_MARGIN
            }
        })
    };
    let fastest = || {
        candidates
            .iter()
            .filter_map(|m| speed(m.id).map(|(s, _)| (m, s)))
            // strictly faster replaces, so ties keep the more accurate (earlier) model
            .fold(None::<(&ModelSpec, f32)>, |best, (m, s)| match best {
                Some((_, b)) if s <= b => best,
                _ => Some((m, s)),
            })
            .map(|(m, _)| m)
    };
    // Among scored models that keep up, the most accurate; within ACCURACY_TIE points of it,
    // the fastest (ties to the more accurate).
    let err = |m: &ModelSpec| m.score(language).map(|l| l.error_rate);
    let keep_up: Vec<&ModelSpec> = candidates
        .iter()
        .filter(|m| realtime(m) && err(m).is_some())
        .collect();
    let best = keep_up
        .iter()
        .filter_map(|m| err(m))
        .fold(f32::INFINITY, f32::min);
    let near_best = keep_up
        .iter()
        .filter(|m| err(m).is_some_and(|e| e <= best + ACCURACY_TIE))
        .fold(None::<(&ModelSpec, f32)>, |acc, m| {
            let s = speed(m.id).map(|(s, _)| s).unwrap_or(0.0);
            match acc {
                Some((_, a)) if s <= a => acc,
                _ => Some((m, s)),
            }
        })
        .map(|(m, _)| m);
    near_best
        .or_else(|| candidates.iter().find(realtime))
        .or_else(fastest)
        .or(candidates.first())
        .map(|m| m.id)
}

/// Speaker detection model used unless the settings pick another.
pub const DEFAULT_SPEAKER_MODEL: &str = "speakers-campplus-voxceleb";

const SPEAKER_REPO: &str = "csukuangfj/speaker-embedding-models";
const SPEAKER_REV: &str = "a8055d6daef723a6a4ecf4de233708575bf4994f";

/// Voice embedding models for speaker detection (not speech recognizers, so not in
/// [`catalog`]).
pub fn speaker_catalog() -> Vec<ModelSpec> {
    vec![ModelSpec {
        id: DEFAULT_SPEAKER_MODEL,
        name: "CAM++ speaker embeddings",
        engine: EngineKind::Speakers,
        kind: ModelKind::SpeakerEmbedding,
        description:
            "Tells voices apart so transcripts show who speaks when, and recognizes people \
            you name in other recordings. 3D-Speaker's CAM++ trained on VoxCeleb (many languages; \
            tested on Persian). Runs on the CPU, over 100× faster than real time. 30 MB.",
        license: "Apache-2.0",
        license_note: None,
        recommended_for: "Speaker detection",
        homepage: "https://modelscope.cn/models/iic/speech_campplus_sv_en_voxceleb_16k",
        params: "7M",
        languages: &[],
        other_languages: &[],
        perf: Perf {
            cpu_speed: 100.0,
            gpu_speed: None,
            mem_bytes: 300_000_000,
        },
        files: vec![FileSpec {
            name: "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
            url: hf(
                SPEAKER_REPO,
                SPEAKER_REV,
                "3dspeaker_speech_campplus_sv_en_voxceleb_16k.onnx",
            ),
            size: 29_596_979,
            sha256: Some("98daf9bcf1c8abf3db374fec4c27a5eda7c58705bb3f180d057b085a72a88bb5"),
        }],
        disk_bytes: 29_596_979,
        alignment_heads: &[],
    }]
}

/// Every installable model: speech recognizers and speaker models.
pub fn all_models() -> Vec<ModelSpec> {
    let mut v = catalog();
    v.extend(speaker_catalog());
    v
}

pub fn spec(id: &str) -> Option<ModelSpec> {
    all_models().into_iter().find(|m| m.id == id)
}

/// Clustering and voice matching thresholds of a speaker model, tuned on Persian
/// conversations (see the README).
pub fn speaker_thresholds(_id: &str) -> crate::speakers::Thresholds {
    crate::speakers::Thresholds {
        cluster: 0.55,
        profile: 0.75,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledManifest {
    pub version: u32,
    /// Main model file, relative to the model directory.
    pub model_file: String,
    /// Extra files (relative), e.g. tokens.txt
    #[serde(default)]
    pub extra_files: Vec<String>,
    pub format: String,
    pub installed_at: String,
    /// true when installed from user-provided files
    #[serde(default)]
    pub manual: bool,
}

pub struct ModelPaths {
    pub dir: PathBuf,
}

impl ModelPaths {
    pub fn new(models_root: &Path, id: &str) -> Self {
        Self {
            dir: models_root.join(id),
        }
    }
    pub fn manifest(&self) -> PathBuf {
        self.dir.join("installed.json")
    }
    pub fn source_dir(&self) -> PathBuf {
        self.dir.join("source")
    }
}

pub fn read_manifest(models_root: &Path, id: &str) -> Option<InstalledManifest> {
    let p = ModelPaths::new(models_root, id);
    let m: InstalledManifest = serde_json::from_slice(&std::fs::read(p.manifest()).ok()?).ok()?;
    let ok = p.dir.join(&m.model_file).is_file()
        && m.extra_files.iter().all(|f| p.dir.join(f).is_file());
    ok.then_some(m)
}

pub fn write_manifest(models_root: &Path, id: &str, m: &InstalledManifest) -> Result<()> {
    let p = ModelPaths::new(models_root, id);
    std::fs::create_dir_all(&p.dir)?;
    std::fs::write(p.manifest(), serde_json::to_vec_pretty(m)?)?;
    Ok(())
}

fn manual_instructions(spec: &ModelSpec) -> String {
    match spec.kind {
        ModelKind::WhisperHf => format!(
            "Download `config.json`, `vocab.json`, `model.safetensors.index.json` and both \
             `model-0000X-of-00002.safetensors` files from the links below (or the \
             [model page]({}/tree/main)) into one folder, then click **Import files…** and select \
             all of them. The app converts them for whisper.cpp (needs ~2 GB free space and a few \
             minutes). Alternatively, select a ready-made whisper.cpp `ggml-*.bin` file of this model.",
            spec.homepage
        ),
        ModelKind::WhisperGgml => "Download the file below on any computer, then click \
             **Import files…** and select it. No internet connection is needed for the import."
            .into(),
        _ => {
            let names: Vec<String> = spec.files.iter().map(|f| format!("`{}`", f.name)).collect();
            format!(
                "Download {} from the links below on any computer, then click **Import files…** \
                 and select all of them. No internet connection is needed for the import.",
                match names.len() {
                    1 => names[0].clone(),
                    n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
                }
            )
        }
    }
}

/// Manifest for models installed as-is (everything but converted Whisper checkpoints).
fn plain_manifest(spec: &ModelSpec, manual: bool) -> InstalledManifest {
    InstalledManifest {
        version: 1,
        model_file: spec.files[0].name.into(),
        extra_files: spec.files[1..].iter().map(|f| f.name.to_string()).collect(),
        format: match spec.kind {
            ModelKind::WhisperGgml => "ggml",
            ModelKind::TinyAsr => "tzf",
            _ => "onnx",
        }
        .into(),
        installed_at: crate::types::now_iso(),
        manual,
    }
}

pub fn model_info(
    models_root: &Path,
    spec: &ModelSpec,
    status_override: Option<(ModelStatus, Option<String>)>,
) -> ModelInfo {
    let installed = read_manifest(models_root, spec.id).is_some();
    let (status, error) = match status_override {
        Some(s) => s,
        None if installed => (ModelStatus::Ready, None),
        None => (ModelStatus::NotInstalled, None),
    };
    ModelInfo {
        id: spec.id.into(),
        name: spec.name.into(),
        engine: spec.engine,
        description: spec.description.into(),
        license: spec.license.into(),
        license_note: spec.license_note.map(String::from),
        recommended_for: spec.recommended_for.into(),
        params: spec.params.into(),
        languages: spec
            .languages
            .iter()
            .map(|l| ModelLanguage {
                code: l.code.into(),
                error_rate: Some(l.error_rate),
                benchmark: Some(l.benchmark.into()),
            })
            .chain(
                spec.other_languages
                    .iter()
                    .filter(|c| spec.score(c).is_none())
                    .map(|c| ModelLanguage {
                        code: (*c).into(),
                        error_rate: None,
                        benchmark: None,
                    }),
            )
            .collect(),
        gpu: spec.perf.gpu_speed.is_some(),
        download_bytes: spec.files.iter().map(|f| f.size).sum(),
        disk_bytes: spec.disk_bytes,
        homepage: spec.homepage.into(),
        status,
        error,
        install_dir: ModelPaths::new(models_root, spec.id)
            .dir
            .to_string_lossy()
            .into_owned(),
        manual_files: spec
            .files
            .iter()
            .map(|f| ManualFile {
                name: f.name.into(),
                url: f.url.clone(),
                size_bytes: Some(f.size),
                required: true,
            })
            .collect(),
        manual_instructions: manual_instructions(spec),
    }
}

pub type ProgressFn<'a> = dyn FnMut(ModelProgress) + Send + 'a;

struct Throttle {
    last: Instant,
}
impl Throttle {
    fn new() -> Self {
        Self {
            last: Instant::now() - Duration::from_secs(1),
        }
    }
    fn ready(&mut self) -> bool {
        if self.last.elapsed() >= Duration::from_millis(200) {
            self.last = Instant::now();
            true
        } else {
            false
        }
    }
}

pub fn http_client() -> Result<reqwest::Client> {
    Ok(http_client_builder().build()?)
}

fn http_client_builder() -> reqwest::ClientBuilder {
    crate::ensure_crypto_provider();
    reqwest::Client::builder()
        .user_agent(concat!("what-was-that-about/", env!("CARGO_PKG_VERSION")))
        .redirect(redirect_policy())
        // reqwest would send the previous URL along with a redirect, and links can carry tokens
        // (Moodle's `?token=`) that the next server must not see
        .referer(false)
        .connect_timeout(Duration::from_secs(30))
        .read_timeout(Duration::from_secs(60))
}

/// Follow up to 10 redirects, like reqwest's default, but never closer to this machine than
/// where the request started: a link on the internet may not redirect to this computer or
/// into the local network. Links come from web pages and Moodle course text, and a redirect
/// must not turn them into requests (with cookies) to local services.
fn redirect_policy() -> reqwest::redirect::Policy {
    use crate::page_media::reach;
    reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 10 {
            return attempt.error("too many redirects");
        }
        let start = attempt.previous().first().map(reach);
        match start {
            Some(start) if reach(attempt.url()) < start => {
                attempt.error("refusing to follow a redirect to this computer or the local network")
            }
            _ => attempt.follow(),
        }
    })
}

pub fn sha256_file(path: &Path, cancel: &AtomicBool) -> Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 4 << 20];
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

/// Download one file with resume and retries. `base_done` is added to progress so a
/// multi-file install reports one overall number.
#[allow(clippy::too_many_arguments)]
pub async fn download_file(
    client: &reqwest::Client,
    model_id: &str,
    file: &FileSpec,
    dest: &Path,
    base_done: u64,
    total: u64,
    cancel: &AtomicBool,
    progress: &mut ProgressFn<'_>,
) -> Result<()> {
    if dest.is_file() && std::fs::metadata(dest)?.len() == file.size {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // next to `dest` (file names may include a folder, e.g. "tokenizer/vocab.json")
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let mut throttle = Throttle::new();
    let mut attempt = 0u32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        let have = tokio::fs::metadata(&part)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        if have == file.size {
            break;
        }
        let mut req = client.get(&file.url);
        if have > 0 && have < file.size {
            req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
        }
        let result: Result<()> = async {
            let resp = req.send().await?.error_for_status()?;
            let resumed = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
            let mut out = if resumed {
                tokio::fs::OpenOptions::new()
                    .append(true)
                    .open(&part)
                    .await?
            } else {
                tokio::fs::File::create(&part).await?
            };
            let mut done = if resumed { have } else { 0 };
            let mut stream = resp.bytes_stream();
            while let Some(chunk) = stream.next().await {
                if cancel.load(Ordering::Relaxed) {
                    out.flush().await?;
                    bail!("cancelled");
                }
                let chunk = chunk?;
                out.write_all(&chunk).await?;
                done += chunk.len() as u64;
                if throttle.ready() {
                    progress(ModelProgress {
                        model_id: model_id.into(),
                        stage: ModelProgressStage::Downloading,
                        file: Some(file.name.into()),
                        done_bytes: base_done + done,
                        total_bytes: total,
                        message: None,
                    });
                }
            }
            out.flush().await?;
            if done != file.size {
                bail!("connection closed early ({done} of {} bytes)", file.size);
            }
            Ok(())
        }
        .await;
        match result {
            Ok(()) => break,
            Err(e) if e.to_string() == "cancelled" => return Err(e),
            Err(e) => {
                attempt += 1;
                if attempt > 8 {
                    return Err(e.context(format!("downloading {}", file.name)));
                }
                log::warn!(
                    "download of {} failed (attempt {attempt}): {e:#}; retrying",
                    file.name
                );
                progress(ModelProgress {
                    model_id: model_id.into(),
                    stage: ModelProgressStage::Downloading,
                    file: Some(file.name.into()),
                    done_bytes: base_done + have,
                    total_bytes: total,
                    message: Some(format!("Connection problem, retrying ({attempt}/8)…")),
                });
                tokio::time::sleep(Duration::from_secs((2u64 << attempt.min(4)).min(30))).await;
            }
        }
    }
    if let Some(expected) = file.sha256 {
        progress(ModelProgress {
            model_id: model_id.into(),
            stage: ModelProgressStage::Verifying,
            file: Some(file.name.into()),
            done_bytes: base_done + file.size,
            total_bytes: total,
            message: None,
        });
        let part2 = part.clone();
        let got = tokio::task::block_in_place(|| sha256_file(&part2, cancel))?;
        if got != expected {
            let _ = tokio::fs::remove_file(&part).await;
            bail!(
                "checksum mismatch for {} (the download was corrupted, please retry)",
                file.name
            );
        }
    }
    tokio::fs::rename(&part, dest).await?;
    Ok(())
}

/// Install a model from the internet: download every file, then convert if needed.
pub async fn install(
    models_root: &Path,
    spec: &ModelSpec,
    whisper_out: ggml::OutType,
    keep_source: bool,
    cancel: &AtomicBool,
    progress: &mut ProgressFn<'_>,
) -> Result<()> {
    let paths = ModelPaths::new(models_root, spec.id);
    let client = http_client()?;
    let total: u64 = spec.files.iter().map(|f| f.size).sum();
    let target_dir = match spec.kind {
        ModelKind::WhisperHf => paths.source_dir(),
        _ => paths.dir.clone(),
    };
    let mut done = 0u64;
    for f in &spec.files {
        download_file(
            &client,
            spec.id,
            f,
            &target_dir.join(f.name),
            done,
            total,
            cancel,
            progress,
        )
        .await?;
        done += f.size;
    }
    if spec.kind != ModelKind::WhisperHf {
        write_manifest(models_root, spec.id, &plain_manifest(spec, false))?;
        return Ok(());
    }
    let src = paths.source_dir();
    let sources = ggml::SourceFiles::from_dir(&src)?;
    convert_whisper(
        models_root,
        spec,
        &sources,
        whisper_out,
        false,
        cancel,
        progress,
    )?;
    if !keep_source {
        let _ = std::fs::remove_dir_all(&src);
    }
    Ok(())
}

pub fn convert_whisper(
    models_root: &Path,
    spec: &ModelSpec,
    sources: &ggml::SourceFiles,
    out_type: ggml::OutType,
    manual: bool,
    cancel: &AtomicBool,
    progress: &mut ProgressFn<'_>,
) -> Result<()> {
    let paths = ModelPaths::new(models_root, spec.id);
    std::fs::create_dir_all(&paths.dir)?;
    let out = paths.dir.join(out_type.file_name());
    let mut throttle = Throttle::new();
    let id = spec.id;
    tokio::task::block_in_place(|| {
        ggml::convert(sources, &out, out_type, cancel, &mut |p| {
            if throttle.ready() || p.done_bytes == p.total_bytes {
                progress(ModelProgress {
                    model_id: id.into(),
                    stage: ModelProgressStage::Converting,
                    file: Some(out_type.file_name().into()),
                    done_bytes: p.done_bytes,
                    total_bytes: p.total_bytes,
                    message: None,
                });
            }
        })
    })?;
    write_manifest(
        models_root,
        spec.id,
        &InstalledManifest {
            version: 1,
            model_file: out_type.file_name().into(),
            extra_files: vec![],
            format: match out_type {
                ggml::OutType::F16 => "ggml-f16".into(),
                ggml::OutType::Q8_0 => "ggml-q8_0".into(),
            },
            installed_at: crate::types::now_iso(),
            manual,
        },
    )?;
    // remove other formats to free space
    for other in [ggml::OutType::F16, ggml::OutType::Q8_0] {
        if other != out_type {
            let _ = std::fs::remove_file(paths.dir.join(other.file_name()));
        }
    }
    Ok(())
}

/// "encoder.int8 (1).onnx" -> "encoder.int8.onnx" (how browsers rename a repeated download).
fn without_copy_suffix(name: &str) -> String {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r" ?\(\d+\)(\.[^.]+)?$").unwrap());
    re.replace(name, "$1").into_owned()
}

fn file_name_lower(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Install from files the user downloaded manually (offline-friendly).
pub fn import_files(
    models_root: &Path,
    spec: &ModelSpec,
    paths_in: &[PathBuf],
    whisper_out: ggml::OutType,
    cancel: &AtomicBool,
    progress: &mut ProgressFn<'_>,
) -> Result<()> {
    let paths = ModelPaths::new(models_root, spec.id);
    std::fs::create_dir_all(&paths.dir)?;
    match spec.kind {
        ModelKind::WhisperGgml => {
            let file = &spec.files[0];
            let src = paths_in
                .iter()
                .find(|p| ggml::looks_like_ggml(p))
                .ok_or_else(|| anyhow!("select the model's whisper.cpp file ({})", file.name))?;
            // another model's or a truncated file would get this model's settings and estimates
            let len = std::fs::metadata(src)?.len();
            if len != file.size {
                bail!(
                    "“{}” isn't {} (wrong size); select the file from the link below",
                    file_name_lower(src),
                    file.name
                );
            }
            if let Some(expected) = file.sha256 {
                progress(ModelProgress {
                    model_id: spec.id.into(),
                    stage: ModelProgressStage::Verifying,
                    file: Some(file.name.into()),
                    done_bytes: 0,
                    total_bytes: len,
                    message: Some("Checking file integrity…".into()),
                });
                if sha256_file(src, cancel)? != expected {
                    bail!(
                        "{} is corrupted (checksum mismatch); please download it again",
                        file.name
                    );
                }
            }
            progress(ModelProgress {
                model_id: spec.id.into(),
                stage: ModelProgressStage::Verifying,
                file: Some(file.name.into()),
                done_bytes: 0,
                total_bytes: len,
                message: Some("Copying the model file…".into()),
            });
            copy_into(src, &paths.dir.join(spec.files[0].name))?;
            write_manifest(models_root, spec.id, &plain_manifest(spec, true))?;
            Ok(())
        }
        ModelKind::SherpaNemoCtc
        | ModelKind::SherpaTransducer
        | ModelKind::SherpaFireRed
        | ModelKind::SherpaQwen3
        | ModelKind::SherpaCohere
        | ModelKind::TinyAsr
        | ModelKind::SpeakerEmbedding => {
            let onnx_count = spec
                .files
                .iter()
                .filter(|f| f.name.ends_with(".onnx"))
                .count();
            let mut chosen: Vec<(&FileSpec, &PathBuf)> = Vec::new();
            let mut missing: Vec<&str> = Vec::new();
            for f in &spec.files {
                // files in subfolders (tokenizer/…) are matched by their own name; browsers save a
                // second file of the same name as "encoder.int8 (1).onnx", so that suffix is
                // ignored and the file of the expected size preferred
                let base = f.name.rsplit('/').next().unwrap_or(f.name).to_lowercase();
                let same_name: Vec<&PathBuf> = paths_in
                    .iter()
                    .filter(|p| without_copy_suffix(&file_name_lower(p)) == base)
                    .collect();
                let exact = same_name
                    .iter()
                    .find(|p| std::fs::metadata(p).map(|m| m.len()).ok() == Some(f.size))
                    .or(same_name.first())
                    .copied();
                // a model with a single .onnx accepts it under any name (e.g. a renamed download)
                let any_onnx = || {
                    (onnx_count == 1 && f.name.ends_with(".onnx"))
                        .then(|| {
                            paths_in
                                .iter()
                                .filter(|p| file_name_lower(p).ends_with(".onnx"))
                                .max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0))
                        })
                        .flatten()
                };
                match exact.or_else(any_onnx) {
                    Some(p) => chosen.push((f, p)),
                    None => missing.push(f.name),
                }
            }
            if !missing.is_empty() {
                bail!(
                    "select {} together with the other files",
                    missing.join(", ")
                );
            }
            for (f, p) in &chosen {
                let len = std::fs::metadata(p)?.len();
                if f.sha256.is_some() && len != f.size {
                    bail!(
                        "{} has the wrong size; the download may be incomplete",
                        f.name
                    );
                }
                if let Some(expected) = f.sha256 {
                    progress(ModelProgress {
                        model_id: spec.id.into(),
                        stage: ModelProgressStage::Verifying,
                        file: Some(f.name.into()),
                        done_bytes: 0,
                        total_bytes: len,
                        message: Some("Checking file integrity…".into()),
                    });
                    if sha256_file(p, cancel)? != expected {
                        bail!(
                            "{} is corrupted (checksum mismatch); please download it again",
                            f.name
                        );
                    }
                }
                progress(ModelProgress {
                    model_id: spec.id.into(),
                    stage: ModelProgressStage::Verifying,
                    file: Some(f.name.into()),
                    done_bytes: 0,
                    total_bytes: len,
                    message: Some("Copying model files…".into()),
                });
                let dest = paths.dir.join(f.name);
                if let Some(parent) = dest.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                copy_into(p, &dest)?;
            }
            write_manifest(models_root, spec.id, &plain_manifest(spec, true))?;
            Ok(())
        }
        ModelKind::WhisperHf => {
            if let Some(g) = paths_in.iter().find(|p| ggml::looks_like_ggml(p)) {
                copy_into(g, &paths.dir.join("ggml-model-custom.bin"))?;
                write_manifest(
                    models_root,
                    spec.id,
                    &InstalledManifest {
                        version: 1,
                        model_file: "ggml-model-custom.bin".into(),
                        extra_files: vec![],
                        format: "ggml".into(),
                        installed_at: crate::types::now_iso(),
                        manual: true,
                    },
                )?;
                return Ok(());
            }
            let find = |name: &str| {
                paths_in
                    .iter()
                    .find(|p| file_name_lower(p) == name)
                    .cloned()
            };
            let config = find("config.json")
                .ok_or_else(|| anyhow!("config.json is missing from the selection"))?;
            let vocab = find("vocab.json")
                .ok_or_else(|| anyhow!("vocab.json is missing from the selection"))?;
            let mut shards: Vec<PathBuf> = paths_in
                .iter()
                .filter(|p| file_name_lower(p).ends_with(".safetensors"))
                .cloned()
                .collect();
            if shards.is_empty() {
                bail!("select the .safetensors weight files");
            }
            shards.sort();
            if let Some(index) = find("model.safetensors.index.json") {
                let needed = ggml::SourceFiles::shard_names_from_index(&index)?;
                for n in &needed {
                    if !shards
                        .iter()
                        .any(|s| file_name_lower(s) == n.to_lowercase())
                    {
                        bail!("{n} is missing from the selection");
                    }
                }
            }
            for f in &spec.files {
                if let Some(expected) = f.sha256 {
                    if let Some(p) = shards.iter().find(|s| file_name_lower(s) == f.name) {
                        if std::fs::metadata(p)?.len() != f.size {
                            bail!(
                                "{} has the wrong size; the download may be incomplete",
                                f.name
                            );
                        }
                        progress(ModelProgress {
                            model_id: spec.id.into(),
                            stage: ModelProgressStage::Verifying,
                            file: Some(f.name.into()),
                            done_bytes: 0,
                            total_bytes: f.size,
                            message: Some("Checking file integrity…".into()),
                        });
                        if sha256_file(p, cancel)? != expected {
                            bail!(
                                "{} is corrupted (checksum mismatch); please download it again",
                                f.name
                            );
                        }
                    }
                }
            }
            let sources = ggml::SourceFiles {
                config,
                vocab,
                shards,
            };
            convert_whisper(
                models_root,
                spec,
                &sources,
                whisper_out,
                true,
                cancel,
                progress,
            )
        }
    }
}

fn copy_into(src: &Path, dst: &Path) -> Result<()> {
    if src == dst {
        return Ok(());
    }
    let tmp = dst.with_extension("part");
    std::fs::copy(src, &tmp).with_context(|| format!("copying {}", src.display()))?;
    std::fs::rename(&tmp, dst)?;
    Ok(())
}

pub fn delete(models_root: &Path, id: &str) -> Result<()> {
    let p = ModelPaths::new(models_root, id);
    if p.dir.exists() {
        std::fs::remove_dir_all(&p.dir)?;
    }
    Ok(())
}

/// Absolute path of the installed model's main file.
pub fn model_file(models_root: &Path, id: &str) -> Option<PathBuf> {
    let m = read_manifest(models_root, id)?;
    Some(ModelPaths::new(models_root, id).dir.join(m.model_file))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link's token must not reach the server it redirects to.
    #[tokio::test]
    async fn redirects_do_not_carry_the_previous_link() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let to = format!("{base}/file.mp4");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let answers = [
                format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\n"),
                "HTTP/1.1 200 OK\r\n".to_string(),
            ];
            for head in answers {
                let (mut s, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    s.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                write!(s, "{head}Content-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
                tx.send(String::from_utf8(request).unwrap().to_lowercase())
                    .unwrap();
            }
        });
        let url = format!("{base}/pluginfile.php?token=s3cret");
        let client = http_client_builder().no_proxy().build().unwrap();
        client.get(url).send().await.unwrap();
        let request = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let (first, second) = (request(), request());
        assert!(first.contains("s3cret"));
        assert!(second.starts_with("get /file.mp4"));
        assert!(
            !second.contains("s3cret") && !second.contains("referer"),
            "{second}"
        );
    }

    #[test]
    fn catalog_has_both_models() {
        let c = catalog();
        assert!(c
            .iter()
            .any(|m| m.id == "taraneh-wlarge" && m.engine == EngineKind::Whisper));
        assert!(c
            .iter()
            .any(|m| m.id == "shenava-koochik" && m.engine == EngineKind::Onnx));
        for m in c {
            assert!(m
                .files
                .iter()
                .all(|f| f.url.starts_with("https://huggingface.co/")));
        }
    }

    #[test]
    fn default_model_follows_language() {
        let installed = |id: &str| {
            matches!(
                id,
                "shenava-koochik" | "taraneh-wlarge" | "parakeet-tdt-0.6b-v2"
            )
        };
        let unknown = |_: &str| None;
        // the chosen default wins when it handles the language
        assert_eq!(
            resolve_default("shenava-koochik", "fa", installed, unknown),
            Some("shenava-koochik")
        );
        // without speed estimates: the most accurate installed model for the language
        assert_eq!(
            resolve_default("", "fa", installed, unknown),
            Some("taraneh-wlarge")
        );
        // a default for another language doesn't apply; English uses the English model
        assert_eq!(
            resolve_default("shenava-koochik", "en", installed, unknown),
            Some("parakeet-tdt-0.6b-v2")
        );
        // with estimates: the most accurate model that keeps up with real time
        let cpu_only = |id: &str| Some((if id == "taraneh-wlarge" { 0.4 } else { 30.0 }, false));
        assert_eq!(
            resolve_default("", "fa", installed, cpu_only),
            Some("shenava-koochik")
        );
        // nothing keeps up: the fastest
        let slow = |id: &str| Some((if id == "taraneh-wlarge" { 0.5 } else { 0.8 }, false));
        assert_eq!(
            resolve_default("", "fa", installed, slow),
            Some("shenava-koochik")
        );
        // an estimate needs the margin; a measurement doesn't
        let close = |id: &str| Some((if id == "taraneh-wlarge" { 1.1 } else { 30.0 }, false));
        assert_eq!(
            resolve_default("", "fa", installed, close),
            Some("shenava-koochik")
        );
        let measured = |id: &str| {
            Some((
                if id == "taraneh-wlarge" { 1.1 } else { 30.0 },
                id == "taraneh-wlarge",
            ))
        };
        assert_eq!(
            resolve_default("", "fa", installed, measured),
            Some("taraneh-wlarge")
        );
        // fastest by raw speed, ties to the more accurate (Taraneh ranks first for Persian)
        let tie = |_: &str| Some((0.5, false));
        assert_eq!(
            resolve_default("", "fa", installed, tie),
            Some("taraneh-wlarge")
        );
        let mixed = |id: &str| {
            Some(if id == "taraneh-wlarge" {
                (0.8, true)
            } else {
                (0.9, false)
            })
        };
        assert_eq!(
            resolve_default("", "fa", installed, mixed),
            Some("shenava-koochik")
        );
        // near-equal accuracy: the faster model (Parakeet v2 6.93 vs Cohere 6.72 for English)
        let en = |id: &str| {
            matches!(
                id,
                "parakeet-tdt-0.6b-v2" | "cohere-transcribe" | "whisper-large-v3"
            )
        };
        let speeds = |id: &str| {
            Some(match id {
                "parakeet-tdt-0.6b-v2" => (10.0, false),
                "cohere-transcribe" => (4.0, false),
                _ => (6.0, false),
            })
        };
        assert_eq!(
            resolve_default("", "en", en, speeds),
            Some("parakeet-tdt-0.6b-v2")
        );
        // thresholds are exact: measured 0.96× isn't real time, an estimated 1.26× is under
        // the 1.3× margin
        let under = |id: &str| {
            Some(if id == "taraneh-wlarge" {
                (0.96, true)
            } else {
                (30.0, false)
            })
        };
        assert_eq!(
            resolve_default("", "fa", installed, under),
            Some("shenava-koochik")
        );
        let short = |id: &str| Some((if id == "taraneh-wlarge" { 1.26 } else { 30.0 }, false));
        assert_eq!(
            resolve_default("", "fa", installed, short),
            Some("shenava-koochik")
        );
        // no installed model handles the language: none (never a wrong-language model)
        assert_eq!(resolve_default("", "ja", installed, unknown), None);
        assert_eq!(resolve_default("", "fa", |_| false, unknown), None);
    }

    #[test]
    fn catalog_is_consistent() {
        let mut ids = std::collections::HashSet::new();
        for m in catalog() {
            assert!(ids.insert(m.id), "duplicate id {}", m.id);
            assert!(
                m.languages.len() + m.other_languages.len() > 0,
                "{} has no language",
                m.id
            );
            assert!(!m.files.is_empty());
            assert!(m.perf.cpu_speed > 0.0 && m.perf.mem_bytes > 0);
            assert_eq!(m.perf.gpu_speed.is_some(), m.kind.is_whisper(), "{}", m.id);
            match m.kind {
                ModelKind::SherpaTransducer => {
                    for pat in ["encoder", "decoder", "joiner", "tokens"] {
                        assert!(m.file_named(pat).is_some(), "{} lacks {pat}", m.id);
                    }
                }
                ModelKind::SherpaNemoCtc => {
                    assert!(m.file_named(".onnx").is_some() && m.file_named("tokens").is_some());
                }
                ModelKind::SherpaFireRed | ModelKind::SherpaCohere => {
                    for pat in ["encoder", "decoder", "tokens"] {
                        assert!(m.file_named(pat).is_some(), "{} lacks {pat}", m.id);
                    }
                }
                ModelKind::SherpaQwen3 => {
                    for pat in ["conv_frontend", "encoder", "decoder", "tokenizer/"] {
                        assert!(m.file_named(pat).is_some(), "{} lacks {pat}", m.id);
                    }
                }
                ModelKind::WhisperGgml => assert_eq!(m.files.len(), 1),
                ModelKind::WhisperHf => {}
                ModelKind::TinyAsr => {
                    assert!(m.file_named(".tzf").is_some() && m.file_named("silero_vad").is_some());
                }
                ModelKind::SpeakerEmbedding => panic!("{} is a speaker model", m.id),
            }
            for f in &m.files {
                if f.size > 50_000_000 {
                    assert!(f.sha256.is_some(), "{}: {} needs a checksum", m.id, f.name);
                }
                assert!(
                    f.url.contains("/resolve/") && !f.url.contains("/resolve/main/"),
                    "{}: pin a revision",
                    m.id
                );
            }
            for l in m.languages {
                assert!(m.supports(l.code));
            }
        }
    }

    #[test]
    fn speaker_models_are_separate_from_speech_models() {
        assert!(catalog().iter().all(|m| m.engine != EngineKind::Speakers));
        let s = spec(DEFAULT_SPEAKER_MODEL).unwrap();
        assert_eq!(s.kind, ModelKind::SpeakerEmbedding);
        assert!(s.files.iter().all(|f| f.sha256.is_some()
            && f.url.starts_with("https://huggingface.co/")
            && f.url.contains(SPEAKER_REV)));
        // manual import checks size and checksum, and installs under the release name
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let wrong = src.path().join("model.onnx");
        std::fs::write(&wrong, b"not a model").unwrap();
        let cancel = AtomicBool::new(false);
        let err = import_files(
            root.path(),
            &s,
            &[wrong],
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("wrong size"), "{err}");
        assert!(model_file(root.path(), s.id).is_none());
    }

    #[test]
    fn replacements_follow_what_is_installed() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path();
        let install = |id: &str| {
            let spec = spec(id).unwrap();
            let dir = ModelPaths::new(root, id).dir;
            std::fs::create_dir_all(&dir).unwrap();
            for f in &spec.files {
                std::fs::write(dir.join(f.name), b"x").unwrap();
            }
            write_manifest(root, id, &plain_manifest(&spec, false)).unwrap();
        };
        let (old, new) = ("shenava-koochik", "tinyasr-fa");
        // a new install has nothing to replace, nor does a download that never got going
        assert!(pending_replacements(root).is_empty());
        std::fs::create_dir_all(ModelPaths::new(root, old).dir).unwrap();
        assert!(pending_replacements(root).is_empty());
        assert!(replaced_by(root, new).is_empty());
        install(old);
        assert_eq!(pending_replacements(root), [new]);
        assert_eq!(current_id(root, old), old);
        // both installed: nothing to download, the old one can go
        install(new);
        assert!(pending_replacements(root).is_empty());
        assert_eq!(replaced_by(root, new), [old]);
        assert!(replaced_by(root, "taraneh-wlarge").is_empty());
        assert_eq!(current_id(root, old), old);
        // the better model is used as soon as it's there
        assert_eq!(
            resolve_default(
                "",
                "fa",
                |id| read_manifest(root, id).is_some(),
                |_| Some((20.0, false))
            ),
            Some(new)
        );
        // files left by a delete that failed halfway still count
        std::fs::remove_file(ModelPaths::new(root, old).manifest()).unwrap();
        assert_eq!(replaced_by(root, new), [old]);
        // only the new one left: jobs queued with the old one use it
        delete(root, old).unwrap();
        assert!(replaced_by(root, new).is_empty());
        assert_eq!(current_id(root, old), new);
        for (old, new) in REPLACEMENTS {
            assert!(spec(old).is_some() && spec(new).is_some());
            assert!(replacement(new).is_none(), "{new} is replaced itself");
        }
    }

    #[test]
    fn manual_import_shenava_and_manifest() {
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let onnx = src.path().join("model.onnx");
        let tok = src.path().join("tokens.txt");
        std::fs::write(&onnx, b"fake").unwrap();
        std::fs::write(&tok, b"<blk> 0").unwrap();
        let mut spec = spec("shenava-koochik").unwrap();
        let cancel = AtomicBool::new(false);
        // a file of the wrong size (an interrupted download) is rejected
        let err = import_files(
            root.path(),
            &spec,
            &[onnx.clone(), tok.clone()],
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("wrong size"), "{err}");
        spec.files[0].size = 4;
        spec.files[0].sha256 = None;
        assert!(read_manifest(root.path(), spec.id).is_none());
        import_files(
            root.path(),
            &spec,
            &[onnx, tok],
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        let m = read_manifest(root.path(), spec.id).unwrap();
        assert!(m.manual);
        assert_eq!(
            model_info(root.path(), &spec, None).status,
            ModelStatus::Ready
        );
        delete(root.path(), spec.id).unwrap();
        assert_eq!(
            model_info(root.path(), &spec, None).status,
            ModelStatus::NotInstalled
        );
    }

    #[test]
    fn manual_import_finds_files_in_subfolders() {
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let mut spec = spec("qwen3-asr-0.6b").unwrap();
        let mut paths = Vec::new();
        for f in &mut spec.files {
            let name = f.name.rsplit('/').next().unwrap();
            let p = src.path().join(name);
            std::fs::write(&p, b"x").unwrap();
            f.size = 1;
            f.sha256 = None;
            paths.push(p);
        }
        let cancel = AtomicBool::new(false);
        import_files(
            root.path(),
            &spec,
            &paths,
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap();
        assert!(root
            .path()
            .join(spec.id)
            .join("tokenizer/vocab.json")
            .is_file());
        assert!(read_manifest(root.path(), spec.id).is_some());
    }

    #[test]
    fn whisper_file_import_checks_the_file() {
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let ggml = src.path().join("ggml-large-v3-q5_0.bin");
        // a GGML header, but not the catalog's file (wrong size)
        std::fs::write(&ggml, b"lmgg\x00\x00\x00\x00").unwrap();
        let spec = spec("whisper-large-v3").unwrap();
        let cancel = AtomicBool::new(false);
        let err = import_files(
            root.path(),
            &spec,
            &[ggml],
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("wrong size"), "{err}");
        assert!(model_file(root.path(), spec.id).is_none());
    }

    #[test]
    fn copy_suffix_is_ignored() {
        assert_eq!(
            without_copy_suffix("encoder.int8 (1).onnx"),
            "encoder.int8.onnx"
        );
        assert_eq!(without_copy_suffix("tokens(2).txt"), "tokens.txt");
        assert_eq!(
            without_copy_suffix("encoder.int8.onnx"),
            "encoder.int8.onnx"
        );
        assert_eq!(
            without_copy_suffix("model (final).onnx"),
            "model (final).onnx"
        );
    }

    #[test]
    fn manual_import_rejects_incomplete_whisper() {
        let root = tempfile::tempdir().unwrap();
        let src = tempfile::tempdir().unwrap();
        let cfg = src.path().join("config.json");
        std::fs::write(&cfg, b"{}").unwrap();
        let spec = spec("taraneh-wlarge").unwrap();
        let cancel = AtomicBool::new(false);
        let err = import_files(
            root.path(),
            &spec,
            &[cfg],
            ggml::OutType::Q8_0,
            &cancel,
            &mut |_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("vocab.json"));
    }
}
