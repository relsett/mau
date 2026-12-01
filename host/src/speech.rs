//! Dictation turned into text on the computer (`Request::Transcribe`): whisper.cpp inside the
//! host, on the GPU (Metal) on a Mac and on the CPU on Linux, with Whisper large-v3 turbo,
//! which `models` downloads on first use. One take at a time, in the order they came; the
//! model stays loaded for `IDLE` after the last one. A take lives only in memory and is never
//! written down, nor is what was heard: neither reaches the log (whisper.cpp's own included).

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::{Context, Result, bail, ensure};
use mau_core::proto::Heard;
use tokio::time::Instant;

/// The model, a variant of `models`: Whisper large-v3 turbo, 8-bit (874 MB). On an M5 Pro it
/// reads a 30 s take in about a second with Metal, as fast as the 16-bit one (1.6 GB) and
/// with the same words; the 5-bit one saves 300 MB and makes more mistakes in Russian.
pub const MODEL: &str = "ggml-large-v3-turbo-q8_0";
/// How long the model stays in memory (about 1 GB) after the last take.
pub const IDLE: Duration = Duration::from_secs(10 * 60);
/// 16 kHz: Whisper's rate, and the only one a take may have.
const RATE: usize = 16_000;

/// A speech model in memory.
pub trait Model: Send {
    /// What `take` (16 kHz samples) says, in the language `choose` picks from `languages` (Whisper
    /// codes, most preferred first; unknown ones are ignored). Gives up when `stop` is set.
    fn transcribe(&mut self, take: &[f32], languages: &[String], stop: &AtomicBool) -> Result<Heard>;
}

type Load = dyn Fn(&Path) -> Result<Box<dyn Model>> + Send + Sync;

/// The computer's speech model: loaded for the first take, let go when idle.
pub struct Speech {
    load: Box<Load>,
    idle: Duration,
    /// The model while it is loaded. Its lock is the queue: one take at a time, in turn.
    loaded: Arc<tokio::sync::Mutex<Option<Box<dyn Model>>>>,
    /// When the last take was done.
    used: Mutex<Instant>,
}

impl Default for Speech {
    fn default() -> Self {
        Speech::new(Box::new(whisper::load), IDLE)
    }
}

impl Speech {
    pub fn new(load: Box<Load>, idle: Duration) -> Self {
        Speech { load, idle, loaded: Default::default(), used: Mutex::new(Instant::now()) }
    }

    /// Reads `take` with the model at `model`, after the takes before it; loads the model when
    /// it is not in memory. Gives up when `stop` is set, also while it waits its turn.
    pub async fn transcribe(self: &Arc<Self>, model: PathBuf, take: Vec<f32>, languages: Vec<String>, stop: Arc<AtomicBool>) -> Result<Heard> {
        let mut slot = tokio::select! {
            slot = self.loaded.clone().lock_owned() => slot,
            _ = stopped(&stop) => bail!("cancelled"),
        };
        let me = self.clone();
        let (heard, fresh) = tokio::task::spawn_blocking(move || {
            let fresh = slot.is_none();
            if fresh {
                *slot = Some((me.load)(&model).context("speech model")?);
            }
            let heard = slot.as_mut().map(|m| m.transcribe(&take, &languages, &stop)).context("no model")?;
            *me.used.lock().unwrap() = Instant::now();
            anyhow::Ok((heard, fresh))
        })
        .await??;
        if fresh {
            self.unload_when_idle();
        }
        heard
    }

    /// Lets the model go once no take came for `idle`.
    fn unload_when_idle(self: &Arc<Self>) {
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                let since = me.used.lock().unwrap().elapsed();
                tokio::time::sleep(me.idle.saturating_sub(since).max(Duration::from_secs(1))).await;
                // Busy with a take: it counts as use, and is not looked at again before `idle`.
                let Ok(mut slot) = me.loaded.try_lock() else {
                    tokio::time::sleep(me.idle).await;
                    continue;
                };
                if me.used.lock().unwrap().elapsed() < me.idle {
                    continue;
                }
                let model = slot.take();
                drop(slot);
                // Freeing a gigabyte (and Metal's buffers) is not for the async threads.
                let _ = tokio::task::spawn_blocking(move || drop(model)).await;
                eprintln!("speech: model unloaded after {} idle minutes", me.idle.as_secs() / 60);
                return;
            }
        });
    }

    #[cfg(test)]
    fn is_loaded(&self) -> bool {
        self.loaded.try_lock().map(|m| m.is_some()).unwrap_or(true)
    }
}

/// Resolves once `stop` is set.
async fn stopped(stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The samples of a WAV the phone recorded: 16 kHz, mono, 16-bit PCM, as -1…1. Its chunks are
/// walked, so a header longer than 44 bytes (iOS adds a `FLLR`) is fine.
pub fn samples(wav: &[u8]) -> Result<Vec<f32>> {
    ensure!(wav.len() >= 12 && &wav[..4] == b"RIFF" && &wav[8..12] == b"WAVE", "not a WAV");
    let le16 = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
    let le32 = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    let mut at = 12;
    let mut format = None;
    while at + 8 <= wav.len() {
        let (id, len) = (&wav[at..at + 4], le32(&wav[at + 4..at + 8]) as usize);
        let body = &wav[at + 8..wav.len().min(at + 8 + len)];
        match id {
            b"fmt " => {
                ensure!(body.len() >= 16, "a WAV with a short format");
                format = Some((le16(body), le16(&body[2..]), le32(&body[4..]), le16(&body[14..])));
            }
            b"data" => {
                // 1 = PCM, and 0xFFFE (extensible) carries PCM here too.
                let Some((tag, channels, rate, bits)) = format else { bail!("a WAV without its format") };
                ensure!(
                    (tag == 1 || tag == 0xFFFE) && channels == 1 && rate as usize == RATE && bits == 16,
                    "not 16 kHz mono 16-bit audio"
                );
                // A recording cut short may claim more than it has: take what is there.
                return Ok(body.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s) as f32 / 32768.0).collect());
            }
            _ => {}
        }
        at += 8 + len + (len & 1);
    }
    bail!("a WAV without audio")
}

/// The language a take is read in, from Whisper's odds for each language id (`None`: the take is
/// too short to guess, `choose` keeps the phone's). With several phone languages, the likeliest of
/// those only (a take in Russian with an accent is not read as Ukrainian; on a tie, the more
/// preferred one). With one, that one unless another clearly wins: a phone set to one language is
/// often spoken to in another, but a weak guess (silence, a word, an accent) stays with the phone's,
/// whose made-up phrases on silence the host knows. With none, the likeliest of all.
fn choose(known: &[(&str, i32)], odds: Option<&[f32]>) -> Option<i32> {
    let Some(odds) = odds else { return known.first().map(|(_, id)| *id) };
    let odds_of = |id: i32| odds.get(id as usize).copied().unwrap_or(0.0);
    let best = (0..odds.len() as i32).max_by(|a, b| odds_of(*a).total_cmp(&odds_of(*b)));
    match known {
        [] => best,
        [(_, mine)] => match best {
            Some(other) if other != *mine && odds_of(other) >= CLEARLY && odds_of(*mine) < CLEARLY / 3.0 => Some(other),
            _ => Some(*mine),
        },
        // `max_by` keeps the last of equals: reversed, that is the more preferred.
        several => several.iter().rev().max_by(|a, b| odds_of(a.1).total_cmp(&odds_of(b.1))).map(|(_, id)| *id),
    }
}

/// How sure Whisper must be of another language than the phone's only one to read the take in it.
const CLEARLY: f32 = 0.6;
/// Takes shorter than this are read in the phone's language without a guess (a word or two says
/// too little, and the guess costs an encoder pass).
const GUESS_AFTER: usize = 3 * RATE;

/// A language code as Whisper's look: two or three small letters (whisper.cpp is not asked about
/// anything else, which could make it panic).
fn plausible(code: &str) -> bool {
    (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_lowercase())
}

/// How many threads whisper.cpp gets: the cores there are, up to 8 (more do not help it).
fn threads() -> usize {
    std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8)
}

/// The encoder's window, in frames of 20 ms: the take and a margin, never under 512 (shorter
/// makes the model repeat itself) nor over Whisper's 1500 (30 s; a longer take is read 30 s
/// at a time with all of it). The whole window for a short take is several times slower.
fn audio_ctx(samples: usize) -> i32 {
    let frames = (samples * 50).div_ceil(RATE) + 64;
    frames.clamp(512, 1500) as i32
}

/// whisper.cpp skips a take under a second: silence after it makes room.
fn padded(take: &[f32]) -> std::borrow::Cow<'_, [f32]> {
    let minimum = 2 * RATE;
    if take.len() >= minimum {
        return take.into();
    }
    let mut longer = take.to_vec();
    longer.resize(minimum, 0.0);
    longer.into()
}

/// Whisper invents these on silence or noise; they are never what was said. The same list as
/// the apps' (`Voice.swift`, Android's `Speech` in `Voice.kt`): the computer's text arrives clean.
const HALLUCINATIONS: &[&str] = &[
    "продолжение следует",
    "субтитры сделал dimatorzok",
    "субтитры создавал dimatorzok",
    "спасибо за просмотр",
    "редактор субтитров а синецкая корректор а егорова",
    "thank you for watching",
    "thanks for watching",
    "you",
    "sigh",
    "music",
    "музыка",
];

/// `text` trimmed, or "" when it is only something Whisper makes up on silence.
fn clean(text: &str) -> String {
    let trimmed = text.trim();
    let letters: String = trimmed.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect();
    let key = letters.split_whitespace().collect::<Vec<_>>().join(" ");
    if HALLUCINATIONS.contains(&key.as_str()) { String::new() } else { trimmed.to_string() }
}

/// Why this computer cannot run the model, if it cannot. whisper.cpp is built for the vector
/// instructions of the last decade (host/ggml.cmake); without them it would crash, so they are
/// looked for first. Every Apple-silicon Mac has them.
pub fn unsupported() -> Option<&'static str> {
    #[cfg(target_arch = "x86_64")]
    {
        let all = std::arch::is_x86_feature_detected!("avx")
            && std::arch::is_x86_feature_detected!("avx2")
            && std::arch::is_x86_feature_detected!("fma")
            && std::arch::is_x86_feature_detected!("f16c")
            && std::arch::is_x86_feature_detected!("bmi2")
            && std::arch::is_x86_feature_detected!("sse4.2");
        if !all {
            return Some("this computer's processor is too old for speech (it needs AVX2)");
        }
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        if !(std::arch::is_aarch64_feature_detected!("dotprod") && std::arch::is_aarch64_feature_detected!("fp16")) {
            return Some("this computer's processor is too old for speech (it needs ARMv8.2 with dot product)");
        }
    }
    None
}

/// whisper.cpp through whisper-rs.
mod whisper {
    use super::*;
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    pub fn load(path: &Path) -> Result<Box<dyn Model>> {
        load_on(path, true)
    }

    /// `gpu`: false keeps it on the CPU, as on Linux (to measure that on a Mac).
    pub fn load_on(path: &Path, gpu: bool) -> Result<Box<dyn Model>> {
        if let Some(why) = unsupported() {
            bail!("{why}");
        }
        // whisper.cpp's and ggml's log lines go nowhere: they could name the language heard.
        whisper_rs::install_logging_hooks();
        let mut params = WhisperContextParameters::default();
        // The GPU where there is one (Metal, on the Mac); flash attention is faster on both.
        params.flash_attn(true);
        if !gpu {
            params.use_gpu(false);
        }
        let ctx = WhisperContext::new_with_params(path, params).map_err(|e| anyhow::anyhow!("cannot load {}: {e}", path.display()))?;
        Ok(Box::new(Whisper { ctx }))
    }

    struct Whisper {
        ctx: WhisperContext,
    }

    /// whisper.cpp asks this now and then while it works: true stops it.
    unsafe extern "C" fn should_stop(stop: *mut std::ffi::c_void) -> bool {
        // SAFETY: the pointer is the `AtomicBool` `transcribe` borrows for the whole run.
        unsafe { (*(stop as *const AtomicBool)).load(Ordering::Relaxed) }
    }

    /// How much of a take its language is guessed from.
    const GUESS_FROM: usize = 10 * RATE;

    /// Makes the state's next language guess look at `window` frames rather than whisper.cpp's
    /// 30 s: it guesses with the window of the state's last run, so a run of 100 ms (which
    /// sets the window and stops before the encoder) goes first.
    fn window_for_guess(state: &mut whisper_rs::WhisperState, window: i32) -> Result<()> {
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_audio_ctx(window);
        params.set_language(Some("en"));
        params.set_duration_ms(100);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        state.full(params, &[0.0; RATE / 2])?;
        Ok(())
    }

    impl Model for Whisper {
        fn transcribe(&mut self, take: &[f32], languages: &[String], stop: &AtomicBool) -> Result<Heard> {
            let threads = threads();
            let take = padded(take);
            let mut state = self.ctx.create_state()?;
            let window = audio_ctx(take.len());
            let known: Vec<(&str, i32)> = languages.iter().filter(|l| plausible(l)).filter_map(|l| Some((l.as_str(), whisper_rs::get_lang_id(l)?))).collect();
            // Whisper's guess from the take's first 10 s: whisper.cpp guesses over a window of
            // 30 s, which on a CPU took 6 of the 7.6 s a 10 s take needs. A short take from a
            // phone with languages skips it.
            let odds = if known.is_empty() || take.len() >= GUESS_AFTER {
                window_for_guess(&mut state, audio_ctx(take.len().min(GUESS_FROM)))?;
                state.pcm_to_mel(&take, threads)?;
                Some(state.lang_detect(0, threads)?.1)
            } else {
                None
            };
            let language = choose(&known, odds.as_deref()).and_then(whisper_rs::get_lang_str);
            let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            params.set_n_threads(threads as i32);
            params.set_audio_ctx(window);
            params.set_language(Some(language.unwrap_or("auto")));
            params.set_translate(false);
            // Over 30 s it is read a window at a time, and only timestamps tell where the next
            // one starts: without them the words at the seams were lost.
            params.set_no_timestamps(take.len() <= 30 * RATE);
            params.set_print_special(false);
            params.set_print_progress(false);
            params.set_print_realtime(false);
            params.set_print_timestamps(false);
            // SAFETY: `stop` outlives `full` below, the only call that uses the pointer.
            unsafe {
                params.set_abort_callback(Some(should_stop));
                params.set_abort_callback_user_data(stop as *const AtomicBool as *mut std::ffi::c_void);
            }
            let r = state.full(params, &take);
            if stop.load(Ordering::Relaxed) {
                bail!("cancelled");
            }
            r?;
            let mut text = String::new();
            for segment in state.as_iter() {
                text.push_str(&segment.to_str_lossy()?);
            }
            let language = whisper_rs::get_lang_str(state.full_lang_id_from_state()).map(str::to_string);
            Ok(Heard { text: clean(&text), language })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::AtomicUsize;

    #[test]
    fn one_phone_language_still_hears_another() {
        // Made-up ids for the test (Whisper's own differ): 0 en, 1 ru, 2 uk.
        let mine = [("en", 0)];
        assert_eq!(choose(&mine, Some(&[0.1, 0.8, 0.1])), Some(1), "clearly another: read in it");
        assert_eq!(choose(&mine, Some(&[0.15, 0.5, 0.35])), Some(0), "a weak guess stays with the phone's");
        assert_eq!(choose(&mine, Some(&[0.25, 0.7, 0.05])), Some(0), "the phone's still likely: kept");
        assert_eq!(choose(&mine, None), Some(0), "too short to guess");
        assert_eq!(choose(&[], Some(&[0.1, 0.8, 0.1])), Some(1), "no phone language: the likeliest");
        assert_eq!(choose(&[], None), None);
        assert_eq!(choose(&[("en", 0), ("uk", 2)], Some(&[0.1, 0.8, 0.1])), Some(0), "several: only among them, the first on a tie");
        assert_eq!(choose(&[("en", 0), ("uk", 2)], Some(&[0.2, 0.5, 0.3])), Some(2));
    }


    /// A WAV as the phones write it: a 44-byte header, or with a chunk before the audio.
    fn wav(samples: &[i16], rate: u32, channels: u16, extra: bool) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut out = b"RIFF\0\0\0\0WAVE".to_vec();
        out.extend(b"fmt \x10\0\0\0");
        out.extend(1u16.to_le_bytes());
        out.extend(channels.to_le_bytes());
        out.extend(rate.to_le_bytes());
        out.extend((rate * 2 * channels as u32).to_le_bytes());
        out.extend((2 * channels).to_le_bytes());
        out.extend(16u16.to_le_bytes());
        if extra {
            out.extend(b"FLLR\x03\0\0\0abc\0");
        }
        out.extend(b"data");
        out.extend((data.len() as u32).to_le_bytes());
        out.extend(data);
        out
    }

    #[test]
    fn a_take_from_either_phone() {
        assert_eq!(samples(&wav(&[0, 16384, -32768], 16_000, 1, false)).unwrap(), [0.0, 0.5, -1.0]);
        assert_eq!(samples(&wav(&[16384], 16_000, 1, true)).unwrap(), [0.5]);
        // Cut short: what is there.
        let mut short = wav(&[1, 2, 3], 16_000, 1, false);
        short.truncate(short.len() - 1);
        assert_eq!(samples(&short).unwrap().len(), 2);
    }

    #[test]
    fn takes_whisper_cannot_read() {
        for (bytes, why) in [
            (wav(&[0; 4], 44_100, 1, false), "not 16 kHz"),
            (wav(&[0; 4], 16_000, 2, false), "not 16 kHz"),
            (b"RIFF\0\0\0\0WAVEdata\0\0\0\0".to_vec(), "without its format"),
            (b"RIFF\0\0\0\0WAVE".to_vec(), "without audio"),
            (b"ID3 an mp3".to_vec(), "not a WAV"),
        ] {
            let e = samples(&bytes).unwrap_err();
            assert!(e.to_string().contains(why), "{e}");
        }
    }

    #[test]
    fn the_window_fits_the_take() {
        assert_eq!(audio_ctx(16_000), 512);
        assert_eq!(audio_ctx(10 * 16_000), 564);
        assert_eq!(audio_ctx(29 * 16_000), 1500);
        assert_eq!(audio_ctx(600 * 16_000), 1500);
        assert_eq!(padded(&[0.5; 10]).len(), 32_000);
        assert_eq!(padded(&[0.5; 40_000]).len(), 40_000);
    }

    #[test]
    fn only_codes_reach_whisper() {
        assert!(plausible("en") && plausible("haw"));
        for bad in ["", "e", "EN", "e\0n", "english", "zh-Hans"] {
            assert!(!plausible(bad), "{bad:?}");
        }
    }

    #[test]
    fn what_whisper_makes_up_is_dropped() {
        assert_eq!(clean("  Продолжение следует...  "), "");
        assert_eq!(clean("Thank you for watching!"), "");
        assert_eq!(clean(" You "), "");
        assert_eq!(clean(" Thank you, see you tomorrow. "), "Thank you, see you tomorrow.");
        assert_eq!(clean(""), "");
    }

    /// Hears what it is told to, after `wait`; counts the loads and the takes running at once.
    struct Fake {
        running: Arc<AtomicUsize>,
        most: Arc<AtomicUsize>,
        wait: Duration,
    }
    impl Model for Fake {
        fn transcribe(&mut self, take: &[f32], languages: &[String], stop: &AtomicBool) -> Result<Heard> {
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.most.fetch_max(now, Ordering::SeqCst);
            let until = std::time::Instant::now() + self.wait;
            while std::time::Instant::now() < until && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.running.fetch_sub(1, Ordering::SeqCst);
            ensure!(!stop.load(Ordering::Relaxed), "cancelled");
            Ok(Heard { text: format!("{} samples", take.len()), language: languages.first().cloned() })
        }
    }

    fn fake(wait: Duration, idle: Duration) -> (Arc<Speech>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let (loads, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let running = Arc::new(AtomicUsize::new(0));
        let (l, m) = (loads.clone(), most.clone());
        let speech = Speech::new(
            Box::new(move |_| {
                l.fetch_add(1, Ordering::SeqCst);
                Ok(Box::new(Fake { running: running.clone(), most: m.clone(), wait }) as Box<dyn Model>)
            }),
            idle,
        );
        (Arc::new(speech), loads, most)
    }

    fn go() -> Arc<AtomicBool> {
        Arc::new(AtomicBool::new(false))
    }

    #[tokio::test]
    async fn one_take_at_a_time_with_one_load() {
        let (speech, loads, most) = fake(Duration::from_millis(50), IDLE);
        let takes = (0..4).map(|n| {
            let s = speech.clone();
            async move { s.transcribe("m".into(), vec![0.0; n], vec!["ru".into()], go()).await }
        });
        let heard = futures_join(takes.collect()).await;
        for (n, h) in heard.into_iter().enumerate() {
            assert_eq!(h.unwrap(), Heard { text: format!("{n} samples"), language: Some("ru".into()) });
        }
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        assert_eq!(most.load(Ordering::SeqCst), 1);
    }

    async fn futures_join<T: Send + 'static>(futs: Vec<impl std::future::Future<Output = T> + Send + 'static>) -> Vec<T> {
        let handles: Vec<_> = futs.into_iter().map(tokio::spawn).collect();
        let mut out = Vec::new();
        for h in handles {
            out.push(h.await.unwrap());
        }
        out
    }

    #[tokio::test]
    async fn a_take_cancelled_while_it_waits_its_turn() {
        let (speech, _, _) = fake(Duration::from_millis(300), IDLE);
        let first = tokio::spawn({
            let s = speech.clone();
            async move { s.transcribe("m".into(), vec![], vec![], go()).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        let stop = go();
        let second = tokio::spawn({
            let (s, stop) = (speech.clone(), stop.clone());
            async move { s.transcribe("m".into(), vec![], vec![], stop).await }
        });
        stop.store(true, Ordering::Relaxed);
        let started = std::time::Instant::now();
        assert!(second.await.unwrap().is_err());
        assert!(started.elapsed() < Duration::from_millis(250), "it did not wait for the first");
        assert!(first.await.unwrap().is_ok());
        // And one cancelled while it runs stops.
        let stop = go();
        let third = tokio::spawn({
            let (s, stop) = (speech.clone(), stop.clone());
            async move { s.transcribe("m".into(), vec![], vec![], stop).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        stop.store(true, Ordering::Relaxed);
        assert!(third.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn the_model_goes_when_idle_and_comes_back() {
        let idle = Duration::from_millis(1500);
        let (speech, loads, _) = fake(Duration::ZERO, idle);
        speech.transcribe("m".into(), vec![], vec![], go()).await.unwrap();
        assert!(speech.is_loaded());
        tokio::time::sleep(Duration::from_millis(700)).await;
        // Used again before it went: it stays a full `idle` from now.
        speech.transcribe("m".into(), vec![], vec![], go()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(speech.is_loaded());
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert!(!speech.is_loaded());
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        speech.transcribe("m".into(), vec![], vec![], go()).await.unwrap();
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn a_model_that_does_not_load_is_tried_again() {
        let tries = Arc::new(AtomicUsize::new(0));
        let t = tries.clone();
        let speech = Arc::new(Speech::new(
            Box::new(move |_| {
                t.fetch_add(1, Ordering::SeqCst);
                bail!("no such file")
            }),
            IDLE,
        ));
        for _ in 0..2 {
            let e = speech.transcribe("m".into(), vec![], vec![], go()).await.unwrap_err();
            assert!(format!("{e:#}").contains("no such file"), "{e:#}");
        }
        assert_eq!(tries.load(Ordering::SeqCst), 2);
        assert!(!speech.is_loaded());
    }

    /// The real model on clips with their words next to them (`<name>.wav` and `<name>.txt`):
    /// MAU_WHISPER_MODEL=<ggml file> MAU_WHISPER_CLIPS=<folder> cargo test -p mau-host --release
    /// speech::tests::real -- --ignored --nocapture (MAU_WHISPER_CPU=1: without the GPU; MAU_WHISPER_LANGUAGES: the phone's, "ru,en" if not set). Prints how long the load and each take
    /// took and the share of words it got wrong; fails on a take it got mostly wrong.
    #[test]
    #[ignore]
    fn real_model_on_clips() {
        let model = PathBuf::from(std::env::var("MAU_WHISPER_MODEL").expect("MAU_WHISPER_MODEL"));
        let clips = PathBuf::from(std::env::var("MAU_WHISPER_CLIPS").expect("MAU_WHISPER_CLIPS"));
        let started = std::time::Instant::now();
        let cpu = std::env::var("MAU_WHISPER_CPU").is_ok_and(|v| !v.is_empty());
        let languages: Vec<String> = std::env::var("MAU_WHISPER_LANGUAGES").unwrap_or("ru,en".into()).split(',').map(String::from).collect();
        let mut m = whisper::load_on(&model, !cpu).unwrap();
        println!("{} ({}, {} threads): loaded in {} ms", model.display(), if cpu || !cfg!(target_os = "macos") { "CPU" } else { "Metal" }, threads(), started.elapsed().as_millis());
        let mut names: Vec<_> = std::fs::read_dir(&clips).unwrap().filter_map(|e| e.ok()?.path().file_stem()?.to_str().map(String::from)).collect();
        names.sort();
        names.dedup();
        for name in names {
            let (wav, txt) = (clips.join(format!("{name}.wav")), clips.join(format!("{name}.txt")));
            let (Ok(wav), Ok(said)) = (std::fs::read(wav), std::fs::read_to_string(txt)) else { continue };
            let take = samples(&wav).unwrap();
            for run in ["cold", "warm"] {
                let started = std::time::Instant::now();
                let heard = m.transcribe(&take, &languages, &AtomicBool::new(false)).unwrap();
                let ms = started.elapsed().as_millis();
                let wer = word_error_rate(&said, &heard.text);
                println!("{name} {run}: {ms} ms for {:.1} s, {:?}, WER {:.0}%: {}", take.len() as f32 / 16_000.0, heard.language, wer * 100.0, heard.text);
                assert!(wer < 0.5, "{name}: {}", heard.text);
            }
        }
    }

    /// Words wrong (substituted, left out or added) per word said, case and punctuation aside.
    fn word_error_rate(said: &str, heard: &str) -> f64 {
        let words = |s: &str| -> Vec<String> {
            s.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect::<String>().split_whitespace().map(String::from).collect()
        };
        let (a, b) = (words(said), words(heard));
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.iter().enumerate() {
            let mut prev = row[0];
            row[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let next = (prev + usize::from(x != y)).min(row[j] + 1).min(row[j + 1] + 1);
                prev = row[j + 1];
                row[j + 1] = next;
            }
        }
        row[b.len()] as f64 / a.len().max(1) as f64
    }

    #[test]
    fn words_wrong() {
        assert_eq!(word_error_rate("Open the diff.", "open the diff"), 0.0);
        assert_eq!(word_error_rate("open the diff", "open a diff"), 1.0 / 3.0);
        assert_eq!(word_error_rate("open the diff", "open diff now"), 2.0 / 3.0);
    }
}
