//! Whether a model fits the GPU: the memory it needs (its weights, the cache its context takes and
//! the buffers around them) against the GPU's own memory, or the share of system memory a Mac's
//! GPU may use. A model the server has loaded says how much sits in GPU memory itself, so its lamp
//! reads the server's numbers rather than the estimate.

use serde::Serialize;

use super::{GpuSummary, Model, Shape};
use crate::host::gpu::GpuHost;

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;
/// The context the estimate assumes when the server hasn't loaded the model: what Ollama and
/// Model Runner give a model unless told otherwise, or the model's own limit when that's smaller.
pub const DEFAULT_CONTEXT: u64 = 4096;
/// Below this much GPU memory, offloading part of a model doesn't help.
const USEFUL_GPU: u64 = GIB;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum FitLamp {
    /// Its size isn't known.
    #[default]
    Unknown,
    /// All of it fits in GPU memory.
    Fits,
    /// Some layers run on the CPU.
    Partly,
    /// No GPU it can use: it runs on the CPU.
    Cpu,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Fit {
    pub lamp: FitLamp,
    /// About how much memory it needs: its weights, the context's cache and buffers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub need_bytes: Option<u64>,
    /// The context, in tokens, the estimate assumes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// The share of it in GPU memory, from 0 to 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_gpu: Option<f64>,
    /// The numbers are the server's own, for a model it has loaded.
    pub measured: bool,
}

/// The GPU memory a model may use on this computer.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct GpuBudget {
    pub name: Option<String>,
    pub bytes: u64,
    /// Shared with the system (Apple silicon), so only part of it is the GPU's to use.
    pub shared: bool,
}

impl GpuBudget {
    pub fn summary(&self) -> Option<GpuSummary> {
        let name = self.name.clone()?;
        (self.bytes > 0).then_some(GpuSummary { name, memory_bytes: self.bytes, shared: self.shared })
    }
}

/// The GPU with the most memory of its own. A Mac's GPU shares system memory, of which macOS lets
/// it wire about three quarters. Other integrated GPUs aren't counted: Ollama and Model Runner
/// run on the CPU beside them.
pub fn budget(host: &GpuHost) -> GpuBudget {
    if let Some(best) = host.gpus.iter().filter(|g| !g.integrated).filter_map(|g| g.memory_bytes.map(|m| (g, m))).max_by_key(|(_, m)| *m) {
        return GpuBudget { name: Some(best.0.name.clone()), bytes: best.1, shared: false };
    }
    if cfg!(target_os = "macos")
        && let Some(gpu) = host.gpus.iter().find(|g| g.integrated && g.shared_bytes.is_some())
    {
        return GpuBudget { name: Some(gpu.name.clone()), bytes: gpu.shared_bytes.unwrap_or_default() / 4 * 3, shared: true };
    }
    GpuBudget::default()
}

/// The memory a model needs with `context` tokens: its weights, the key and value cache (two
/// values per layer per token, 16 bits each, for the heads that hold them) and buffers of about a
/// twentieth of the weights. Without its layer shapes, the cache is taken as a tenth of the weights.
pub fn need(size: u64, shape: Option<&Shape>, context: u64) -> u64 {
    let cache = match shape {
        Some(s) if s.heads > 0 && s.layers > 0 => 2 * s.layers * context * (s.embedding / s.heads * s.kv_heads.max(1)) * 2,
        _ => size / 10,
    };
    size + cache + (size / 20).max(16 * MIB)
}

pub fn estimate(model: &Model, gpu: &GpuBudget) -> Fit {
    if let Some(loaded) = &model.loaded
        && let (Some(bytes), Some(on)) = (loaded.bytes.filter(|b| *b > 0), loaded.gpu_bytes)
    {
        let share = (on as f64 / bytes as f64).clamp(0.0, 1.0);
        let lamp = if share >= 0.98 {
            FitLamp::Fits
        } else if on > 0 {
            FitLamp::Partly
        } else {
            FitLamp::Cpu
        };
        return Fit { lamp, need_bytes: Some(bytes), context: loaded.context, on_gpu: Some(share), measured: true };
    }
    let Some(size) = model.size_bytes.filter(|s| *s > 0) else { return Fit::default() };
    let context = model.loaded.as_ref().and_then(|l| l.context).unwrap_or_else(|| model.context_length.map_or(DEFAULT_CONTEXT, |c| c.min(DEFAULT_CONTEXT)));
    let need = need(size, model.shape.as_ref(), context);
    let (lamp, share) = if gpu.bytes == 0 {
        (FitLamp::Cpu, 0.0)
    } else if need <= gpu.bytes {
        (FitLamp::Fits, 1.0)
    } else if gpu.bytes >= USEFUL_GPU {
        (FitLamp::Partly, gpu.bytes as f64 / need as f64)
    } else {
        (FitLamp::Cpu, 0.0)
    };
    Fit { lamp, need_bytes: Some(need), context: Some(context), on_gpu: Some(share), measured: false }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        host::gpu::{Gpu, Vendor},
        models::Loaded,
    };

    fn gpu(name: &str, memory: Option<u64>, shared: Option<u64>, integrated: bool) -> Gpu {
        Gpu {
            id: name.into(),
            vendor: Vendor::Nvidia,
            name: name.into(),
            memory_bytes: memory,
            shared_bytes: shared,
            driver: None,
            integrated,
            index: None,
            uuid: None,
        }
    }

    fn model(size: u64, context: Option<u64>) -> Model {
        Model { id: "m".into(), size_bytes: Some(size), context_length: context, ..Default::default() }
    }

    #[test]
    fn the_estimate_matches_what_ollama_loaded() {
        // smollm:135m, 91.7 MB, with its shapes from /api/show: Ollama 0.40.26 loaded it in 154.8 MB.
        let shape = Shape { layers: 30, embedding: 576, heads: 9, kv_heads: 3 };
        let estimated = need(91_739_413, Some(&shape), 2048) as f64;
        assert!((estimated / 154_769_816.0 - 1.0).abs() < 0.05, "{estimated} against 154,769,816");
    }

    #[test]
    fn the_biggest_gpu_of_its_own_counts_and_integrated_ones_dont() {
        let host = GpuHost {
            gpus: vec![
                gpu("AMD Radeon 860M", Some(512 * MIB), Some(16 * GIB), true),
                gpu("RTX 4070", Some(12 * GIB), None, false),
                gpu("RTX 3060", Some(8 * GIB), None, false),
            ],
            ..Default::default()
        };
        assert_eq!(budget(&host), GpuBudget { name: Some("RTX 4070".into()), bytes: 12 * GIB, shared: false });
        let integrated = GpuHost { gpus: vec![gpu("Intel Arc", None, Some(16 * GIB), true)], ..Default::default() };
        assert_eq!(budget(&integrated).bytes, if cfg!(target_os = "macos") { 12 * GIB } else { 0 });
    }

    #[test]
    fn lamps_read_fits_partly_and_cpu() {
        let rtx = GpuBudget { name: Some("RTX 4070".into()), bytes: 12 * GIB, shared: false };
        let small = estimate(&model(2 * GIB, Some(131_072)), &rtx);
        assert_eq!((small.lamp, small.context, small.on_gpu), (FitLamp::Fits, Some(DEFAULT_CONTEXT), Some(1.0)));
        let big = estimate(&model(20 * GIB, None), &rtx);
        assert_eq!(big.lamp, FitLamp::Partly);
        assert!(big.on_gpu.is_some_and(|s| s > 0.4 && s < 0.6), "{:?}", big.on_gpu);
        assert_eq!(estimate(&model(2 * GIB, None), &GpuBudget::default()).lamp, FitLamp::Cpu);
        assert_eq!(estimate(&Model::default(), &rtx), Fit::default(), "an unknown size says so");
        let tiny = GpuBudget { name: Some("old".into()), bytes: 512 * MIB, shared: false };
        assert_eq!(estimate(&model(2 * GIB, None), &tiny).lamp, FitLamp::Cpu, "half a gigabyte doesn't help");
    }

    #[test]
    fn a_loaded_model_reads_the_servers_numbers() {
        let mut m = model(2 * GIB, None);
        m.loaded = Some(Loaded { bytes: Some(154_769_816), gpu_bytes: Some(0), context: Some(2048), until: None });
        let fit = estimate(&m, &GpuBudget { name: Some("RTX".into()), bytes: 12 * GIB, shared: false });
        assert_eq!(
            (fit.lamp, fit.measured, fit.need_bytes, fit.on_gpu),
            (FitLamp::Cpu, true, Some(154_769_816), Some(0.0)),
            "Ollama in a container without a GPU"
        );
        m.loaded = Some(Loaded { bytes: Some(4 * GIB), gpu_bytes: Some(3 * GIB), context: Some(4096), until: None });
        assert_eq!(estimate(&m, &GpuBudget::default()).lamp, FitLamp::Partly);
        m.loaded = Some(Loaded { bytes: Some(4 * GIB), gpu_bytes: Some(4 * GIB), context: Some(4096), until: None });
        assert_eq!(estimate(&m, &GpuBudget::default()).lamp, FitLamp::Fits);
    }
}
