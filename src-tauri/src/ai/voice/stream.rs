//! Live dictation with the on-device model. sherpa-onnx's C API library, downloaded with the
//! runner, is loaded into Quayside, so the model loads once (seconds, not per phrase) and decodes
//! speech while it's spoken: the question field fills in as you talk. The model stays loaded for a
//! few minutes after dictation ends, so the next one starts straight away.

use std::{
    collections::HashMap,
    ffi::{CStr, CString, c_char, c_void},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

use libloading::Library;
use tokio_util::sync::CancellationToken;

use super::VoiceEvent;
use crate::{
    engine::error::{EngineError, EngineResult},
    locks::LockExt,
};

const RATE: i32 = 16_000;
/// The longest one dictation runs, a little past the window's own two-minute stop.
const MAX_LISTEN: Duration = Duration::from_secs(130);
/// How long the model stays loaded after the last dictation.
const KEEP_LOADED: Duration = Duration::from_secs(10 * 60);
/// Silence fed after the last audio, so the streaming model finishes the last word.
const TAIL: usize = RATE as usize * 4 / 5;

#[cfg(windows)]
const C_API: &str = "sherpa-onnx-c-api.dll";
#[cfg(target_os = "macos")]
const C_API: &str = "libsherpa-onnx-c-api.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
const C_API: &str = "libsherpa-onnx-c-api.so";

// The structs below mirror `sherpa-onnx/c-api/c-api.h` at the pinned release (`SHERPA_VERSION`),
// field for field. Changing the release means checking them against its header.

type Str = *const c_char;

#[repr(C)]
struct Transducer {
    encoder: Str,
    decoder: Str,
    joiner: Str,
}

#[repr(C)]
struct TwoFiles {
    encoder: Str,
    decoder: Str,
}

#[repr(C)]
struct OneFile {
    model: Str,
}

#[repr(C)]
struct ModelConfig {
    transducer: Transducer,
    paraformer: TwoFiles,
    zipformer2_ctc: OneFile,
    tokens: Str,
    num_threads: i32,
    provider: Str,
    debug: i32,
    model_type: Str,
    modeling_unit: Str,
    bpe_vocab: Str,
    tokens_buf: Str,
    tokens_buf_size: i32,
    nemo_ctc: OneFile,
    t_one_ctc: OneFile,
    kaldi: OneFile,
}

#[repr(C)]
struct CtcFstDecoder {
    graph: Str,
    max_active: i32,
}

#[repr(C)]
struct HomophoneReplacer {
    dict_dir: Str,
    lexicon: Str,
    rule_fsts: Str,
}

#[repr(C)]
struct RecognizerConfig {
    sample_rate: i32,
    feature_dim: i32,
    model: ModelConfig,
    decoding_method: Str,
    max_active_paths: i32,
    enable_endpoint: i32,
    rule1_min_trailing_silence: f32,
    rule2_min_trailing_silence: f32,
    rule3_min_utterance_length: f32,
    hotwords_file: Str,
    hotwords_score: f32,
    ctc_fst_decoder: CtcFstDecoder,
    rule_fsts: Str,
    rule_fars: Str,
    blank_penalty: f32,
    hotwords_buf: Str,
    hotwords_buf_size: i32,
    hr: HomophoneReplacer,
}

/// The start of `SherpaOnnxOnlineRecognizerResult`; only its text is read.
#[repr(C)]
struct RecognizerResult {
    text: Str,
}

type Handle = *const c_void;

/// The C API's functions, valid while `_libs` stays loaded.
struct Api {
    create_recognizer: unsafe extern "C" fn(*const RecognizerConfig) -> Handle,
    destroy_recognizer: unsafe extern "C" fn(Handle),
    create_stream: unsafe extern "C" fn(Handle) -> Handle,
    destroy_stream: unsafe extern "C" fn(Handle),
    accept: unsafe extern "C" fn(Handle, i32, *const f32, i32),
    is_ready: unsafe extern "C" fn(Handle, Handle) -> i32,
    decode: unsafe extern "C" fn(Handle, Handle),
    result: unsafe extern "C" fn(Handle, Handle) -> *const RecognizerResult,
    destroy_result: unsafe extern "C" fn(*const RecognizerResult),
    is_endpoint: unsafe extern "C" fn(Handle, Handle) -> i32,
    reset: unsafe extern "C" fn(Handle, Handle),
    input_finished: unsafe extern "C" fn(Handle),
    _libs: Vec<Library>,
}

fn load_err(e: impl std::fmt::Display) -> EngineError {
    EngineError::Command { message: "Quayside couldn't load the speech model.".into(), detail: Some(e.to_string()) }
}

/// Opens a library so the libraries it needs are found next to it.
fn open(path: &Path) -> Result<Library, libloading::Error> {
    #[cfg(windows)]
    {
        use libloading::os::windows::{LOAD_WITH_ALTERED_SEARCH_PATH, Library as WinLibrary};
        // SAFETY: a sherpa-onnx or ONNX Runtime library Quayside downloaded and checked against a pinned SHA-256; loading runs only their initializers.
        unsafe { WinLibrary::load_with_flags(path, LOAD_WITH_ALTERED_SEARCH_PATH) }.map(Into::into)
    }
    #[cfg(unix)]
    {
        use libloading::os::unix::{Library as UnixLibrary, RTLD_GLOBAL, RTLD_NOW};
        // SAFETY: as above; RTLD_GLOBAL lets the C API find the ONNX Runtime loaded just before it.
        unsafe { UnixLibrary::open(Some(path), RTLD_NOW | RTLD_GLOBAL) }.map(Into::into)
    }
}

impl Api {
    fn load(lib_dir: &Path) -> EngineResult<Self> {
        let mut libs = Vec::new();
        // ONNX Runtime first, from the same folder, so the C API uses this copy and not another on the system.
        let runtime = std::fs::read_dir(lib_dir).into_iter().flatten().flatten().map(|e| e.path()).find(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| (n.starts_with("onnxruntime.") || n.starts_with("libonnxruntime.")) && !n.ends_with(".lib"))
        });
        if let Some(runtime) = runtime {
            libs.push(open(&runtime).map_err(load_err)?);
        }
        let lib = open(&lib_dir.join(C_API)).map_err(load_err)?;
        macro_rules! sym {
            ($name:literal) => {
                // SAFETY: the type matches the function's declaration in the pinned c-api.h.
                *unsafe { lib.get(concat!($name, "\0").as_bytes()) }.map_err(load_err)?
            };
        }
        let api = Self {
            create_recognizer: sym!("SherpaOnnxCreateOnlineRecognizer"),
            destroy_recognizer: sym!("SherpaOnnxDestroyOnlineRecognizer"),
            create_stream: sym!("SherpaOnnxCreateOnlineStream"),
            destroy_stream: sym!("SherpaOnnxDestroyOnlineStream"),
            accept: sym!("SherpaOnnxOnlineStreamAcceptWaveform"),
            is_ready: sym!("SherpaOnnxIsOnlineStreamReady"),
            decode: sym!("SherpaOnnxDecodeOnlineStream"),
            result: sym!("SherpaOnnxGetOnlineStreamResult"),
            destroy_result: sym!("SherpaOnnxDestroyOnlineRecognizerResult"),
            is_endpoint: sym!("SherpaOnnxOnlineStreamIsEndpoint"),
            reset: sym!("SherpaOnnxOnlineStreamReset"),
            input_finished: sym!("SherpaOnnxOnlineStreamInputFinished"),
            _libs: Vec::new(),
        };
        libs.push(lib);
        Ok(Self { _libs: libs, ..api })
    }
}

/// The loaded model.
struct Recognizer {
    api: Api,
    ptr: Handle,
}

// SAFETY: the recognizer is read-only once created; sherpa-onnx decodes separate streams on any thread.
unsafe impl Send for Recognizer {}
// SAFETY: as above.
unsafe impl Sync for Recognizer {}

impl Drop for Recognizer {
    fn drop(&mut self) {
        // SAFETY: created by SherpaOnnxCreateOnlineRecognizer and destroyed once, after every stream (each holds an Arc).
        unsafe { (self.api.destroy_recognizer)(self.ptr) }
    }
}

fn c_path(path: &Path) -> EngineResult<CString> {
    CString::new(path.to_string_lossy().as_bytes()).map_err(|_| EngineError::InvalidInput("The speech model's folder has an unusable name.".into()))
}

impl Recognizer {
    fn load(dir: &Path) -> EngineResult<Self> {
        let api = Api::load(&dir.join("lib"))?;
        let model = dir.join("model");
        let (tokens, encoder, decoder, joiner) = (
            c_path(&model.join("tokens.txt"))?,
            c_path(&model.join("encoder.int8.onnx"))?,
            c_path(&model.join("decoder.int8.onnx"))?,
            c_path(&model.join("joiner.int8.onnx"))?,
        );
        let (provider, method) = (c"cpu", c"greedy_search");
        // SAFETY: the C API asks for a zeroed config with the wanted fields filled in; null pointers and zeros mean defaults.
        let mut config: RecognizerConfig = unsafe { std::mem::zeroed() };
        config.sample_rate = RATE;
        config.feature_dim = 80;
        config.model.transducer = Transducer { encoder: encoder.as_ptr(), decoder: decoder.as_ptr(), joiner: joiner.as_ptr() };
        config.model.tokens = tokens.as_ptr();
        config.model.num_threads = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(1, 4)) as i32;
        config.model.provider = provider.as_ptr();
        config.decoding_method = method.as_ptr();
        config.max_active_paths = 4;
        config.enable_endpoint = 1;
        config.rule1_min_trailing_silence = 2.4;
        config.rule2_min_trailing_silence = 1.2;
        config.rule3_min_utterance_length = 20.0;
        // SAFETY: `config` and the strings it points to outlive the call, which copies what it needs.
        let ptr = unsafe { (api.create_recognizer)(&raw const config) };
        if ptr.is_null() {
            return Err(load_err("sherpa-onnx couldn't read the model files. Remove the speech model on the AI page and download it again."));
        }
        Ok(Self { api, ptr })
    }
}

/// One dictation's audio stream.
struct Stream {
    recognizer: Arc<Recognizer>,
    ptr: Handle,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: created by SherpaOnnxCreateOnlineStream for this recognizer and destroyed once.
        unsafe { (self.recognizer.api.destroy_stream)(self.ptr) }
    }
}

/// Collapses the recognizer's spacing, as the model sometimes doubles spaces.
fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Stream {
    fn new(recognizer: Arc<Recognizer>) -> EngineResult<Self> {
        // SAFETY: a live recognizer.
        let ptr = unsafe { (recognizer.api.create_stream)(recognizer.ptr) };
        if ptr.is_null() {
            return Err(load_err("sherpa-onnx couldn't start a stream."));
        }
        Ok(Self { recognizer, ptr })
    }

    fn accept(&self, samples: &[f32]) {
        let api = &self.recognizer.api;
        for chunk in samples.chunks(i32::MAX as usize) {
            // SAFETY: a live stream; the samples are read during the call only.
            unsafe { (api.accept)(self.ptr, RATE, chunk.as_ptr(), chunk.len() as i32) };
        }
        // SAFETY: a live recognizer and its stream, used from this thread only.
        while unsafe { (api.is_ready)(self.recognizer.ptr, self.ptr) } != 0 {
            // SAFETY: as above.
            unsafe { (api.decode)(self.recognizer.ptr, self.ptr) };
        }
    }

    fn text(&self) -> String {
        let api = &self.recognizer.api;
        // SAFETY: a live recognizer and its stream; the result is freed below, after its text is copied.
        let result = unsafe { (api.result)(self.recognizer.ptr, self.ptr) };
        if result.is_null() {
            return String::new();
        }
        // SAFETY: a non-null result, whose text is null or a NUL-terminated string it owns.
        let raw = unsafe { (*result).text };
        // SAFETY: as above.
        let text = if raw.is_null() { String::new() } else { tidy(&unsafe { CStr::from_ptr(raw) }.to_string_lossy()) };
        // SAFETY: returned by SherpaOnnxGetOnlineStreamResult and freed once.
        unsafe { (api.destroy_result)(result) };
        text
    }

    /// Feeds audio and reports what changed: the guess so far, or a finished phrase at a pause.
    fn feed(&self, samples: &[f32], shown: &mut String, emit: &dyn Fn(VoiceEvent)) {
        self.accept(samples);
        let text = self.text();
        // SAFETY: a live recognizer and its stream.
        if unsafe { (self.recognizer.api.is_endpoint)(self.recognizer.ptr, self.ptr) } != 0 {
            if !text.is_empty() {
                emit(VoiceEvent::Final { text });
            }
            // SAFETY: as above.
            unsafe { (self.recognizer.api.reset)(self.recognizer.ptr, self.ptr) };
            shown.clear();
        } else if text != *shown {
            emit(VoiceEvent::Partial { text: text.clone() });
            *shown = text;
        }
    }

    /// Ends the audio and reports the last phrase.
    fn finish(&self, emit: &dyn Fn(VoiceEvent)) {
        self.accept(&[0.0; TAIL]);
        // SAFETY: a live stream.
        unsafe { (self.recognizer.api.input_finished)(self.ptr) };
        self.accept(&[]);
        let text = self.text();
        if !text.is_empty() {
            emit(VoiceEvent::Final { text });
        }
    }
}

struct Loaded {
    dir: PathBuf,
    recognizer: Arc<Recognizer>,
    last_used: Instant,
}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);
/// Audio waiting for each running dictation, by job id.
static SESSIONS: Mutex<Option<HashMap<String, mpsc::Sender<Vec<f32>>>>> = Mutex::new(None);

/// The loaded model for `dir`, loading it if needed (seconds; call off the async runtime).
fn recognizer(dir: &Path) -> EngineResult<Arc<Recognizer>> {
    let mut loaded = LOADED.lock_safe();
    if let Some(l) = loaded.as_mut().filter(|l| l.dir == dir) {
        l.last_used = Instant::now();
        return Ok(l.recognizer.clone());
    }
    *loaded = None;
    let recognizer = Arc::new(Recognizer::load(dir)?);
    *loaded = Some(Loaded { dir: dir.to_path_buf(), recognizer: recognizer.clone(), last_used: Instant::now() });
    Ok(recognizer)
}

/// Unloads the model when nothing has used it for `KEEP_LOADED`.
fn unload_if_idle() {
    let mut loaded = LOADED.lock_safe();
    if loaded.as_ref().is_some_and(|l| Arc::strong_count(&l.recognizer) == 1 && l.last_used.elapsed() >= KEEP_LOADED) {
        *loaded = None;
    }
}

/// Unloads the model now, before its files are removed.
pub fn unload() {
    *LOADED.lock_safe() = None;
}

/// Opens a dictation's audio queue; `feed` adds to it until `close`.
pub fn open_session(id: &str) -> mpsc::Receiver<Vec<f32>> {
    let (tx, rx) = mpsc::channel();
    SESSIONS.lock_safe().get_or_insert_with(HashMap::new).insert(id.to_string(), tx);
    rx
}

pub fn close_session(id: &str) {
    if let Some(sessions) = SESSIONS.lock_safe().as_mut() {
        sessions.remove(id);
    }
}

/// Queues 16-bit little-endian PCM for a running dictation. Audio for one that ended is dropped.
pub fn feed(id: &str, pcm: &[u8]) {
    let samples = pcm.as_chunks::<2>().0.iter().map(|b| f32::from(i16::from_le_bytes(*b)) / 32_768.0).collect();
    if let Some(tx) = SESSIONS.lock_safe().as_ref().and_then(|s| s.get(id)) {
        let _ = tx.send(samples);
    }
}

/// Runs one dictation until `token` is cancelled: loads the model, then decodes the queued audio
/// as it arrives. Blocking; run it off the async runtime.
pub fn run(dir: &Path, audio: &mpsc::Receiver<Vec<f32>>, token: &CancellationToken, emit: &dyn Fn(VoiceEvent)) -> EngineResult<()> {
    let recognizer = recognizer(dir)?;
    emit(VoiceEvent::Ready);
    let stream = Stream::new(recognizer)?;
    let started = Instant::now();
    let mut shown = String::new();
    while !token.is_cancelled() && started.elapsed() < MAX_LISTEN {
        match audio.recv_timeout(Duration::from_millis(100)) {
            Ok(samples) => stream.feed(&samples, &mut shown, emit),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    // The window sends its last audio before it stops the job.
    while let Ok(samples) = audio.try_recv() {
        stream.feed(&samples, &mut shown, emit);
    }
    stream.finish(emit);
    drop(stream);
    if let Some(l) = LOADED.lock_safe().as_mut() {
        l.last_used = Instant::now();
    }
    tauri::async_runtime::spawn(async {
        tokio::time::sleep(KEEP_LOADED).await;
        unload_if_idle();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_for_a_dictation_that_ended_is_dropped() {
        let rx = open_session("a");
        feed("a", &[0x00, 0x40, 0x00, 0xc0, 0x7f]);
        close_session("a");
        feed("a", &[0x00, 0x40]);
        assert_eq!(rx.try_recv().ok(), Some(vec![0.5, -0.5]));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn tidies_the_recognizers_spacing() {
        assert_eq!(tidy(" Why is it  down?  It says busy "), "Why is it down? It says busy");
    }

    /// Streams speech through the installed model: `cargo test --lib -- --ignored voice::stream --nocapture`
    /// with `QUAYSIDE_VOICE_DIR` set to the model's folder and `QUAYSIDE_VOICE_WAV` to a 16 kHz mono WAV.
    #[test]
    #[ignore = "needs the downloaded speech model"]
    fn streams_text_while_speech_arrives() {
        let dir = PathBuf::from(std::env::var("QUAYSIDE_VOICE_DIR").unwrap());
        let wav = std::fs::read(std::env::var("QUAYSIDE_VOICE_WAV").unwrap()).unwrap();
        let rx = open_session("live");
        let events = Mutex::new(Vec::new());
        let token = CancellationToken::new();
        std::thread::scope(|s| {
            s.spawn(|| {
                for chunk in wav[44..].chunks(8192) {
                    feed("live", chunk);
                    std::thread::sleep(Duration::from_millis(50));
                }
                std::thread::sleep(Duration::from_millis(500));
                token.cancel();
            });
            let started = Instant::now();
            run(&dir, &rx, &token, &|e| {
                println!("{:>6} ms {e:?}", started.elapsed().as_millis());
                events.lock_safe().push(e);
            })
            .unwrap();
        });
        close_session("live");
        let events = events.into_inner().unwrap();
        assert!(events.iter().any(|e| matches!(e, VoiceEvent::Partial { .. })), "{events:?}");
        let said: Vec<_> = events.iter().filter_map(|e| if let VoiceEvent::Final { text } = e { Some(text.as_str()) } else { None }).collect();
        assert!(said.join(" ").to_lowercase().contains("volume"), "{said:?}");
    }
}
