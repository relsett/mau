//! Speech models for the phone, fetched by the Mac: the Mac's network reaches Hugging Face
//! when the phone's may not, and the phone then copies the files over our own link (with
//! resume). Files land in `paths::models_dir()`/<variant>/ (~/Library/Application Support/Mau/Models on the Mac).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, bail, ensure};
use mau_core::proto::{ModelFile, ModelInfo};
use tokio::io::{AsyncSeekExt, AsyncWriteExt};

/// WhisperKit's Core ML model for the iPhone.
pub const REPO: &str = "argmaxinc/whisperkit-coreml";
/// The commit of `REPO` the files come from: pinned, so that what `main` becomes does not
/// reach the phones unseen. A new one means new sizes and hashes below (from the tree API,
/// `api/models/<REPO>/tree/<commit>/<variant>?recursive=1`: `lfs.oid` is the SHA-256 of an
/// LFS file; the others are small, hash them yourself) and, if the total changes, the size
/// in `ios/App/Voice.swift` (`LocalWhisper.size`).
const REVISION: &str = "0f63a7800b00dd0226abd051b906c246e1907482";

/// whisper.cpp's ggml models: the host's own Whisper (`speech.rs`), and Android apps that ran
/// it on the phone. Pinned the same way: `api/models/ggerganov/whisper.cpp/tree/<commit>` has
/// each file's size and `lfs.oid`.
const GGML_REPO: &str = "ggerganov/whisper.cpp";
const GGML_REVISION: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

/// A file of a variant with its size and SHA-256 at `REVISION`.
struct Pinned {
    path: &'static str,
    size: u64,
    sha256: &'static str,
}

struct Variant {
    name: &'static str,
    /// The Hugging Face repo and the commit of it the files come from.
    repo: &'static str,
    revision: &'static str,
    /// The folder of the files in the repo ("" for its top).
    dir: &'static str,
    files: &'static [Pinned],
}

/// The only variants the phone may ask for, and their files. A host older than a variant
/// answers "unknown model": the app says to update Mau on the computer.
const VARIANTS: &[Variant] = &[
    Variant {
        name: "openai_whisper-large-v3-v20240930_626MB",
        repo: REPO,
        revision: REVISION,
        dir: "openai_whisper-large-v3-v20240930_626MB",
        files: &[
            Pinned { path: "AudioEncoder.mlmodelc/analytics/coremldata.bin", size: 243, sha256: "56793886ab1adb9ca8a4e335efbe8af6640f40d958ab2d29c3ad2d7d6f712e95" },
            Pinned { path: "AudioEncoder.mlmodelc/coremldata.bin", size: 348, sha256: "ffa9eb76e8e9d9be75a4d527e5249e61d67fd43081c5aa110fd24efa6c8c5ea3" },
            Pinned { path: "AudioEncoder.mlmodelc/metadata.json", size: 1922, sha256: "a87a3375afe79e88e27af30247e234e706b98679dedfd1b021a74f7ee108c669" },
            Pinned { path: "AudioEncoder.mlmodelc/model.mil", size: 934263, sha256: "3cec2580fb07b12a88087f0e1586c6ba2982980eb36499561e1ffca2b0950442" },
            Pinned { path: "AudioEncoder.mlmodelc/weights/weight.bin", size: 421968768, sha256: "e4740fa28ed65907af754af893dfce98473fafb84dd8d718ad346985fe7678c1" },
            Pinned { path: "MelSpectrogram.mlmodelc/analytics/coremldata.bin", size: 243, sha256: "c5be419f8622083ac7046306400643539f0e7577c843448c36defc090d41e7ce" },
            Pinned { path: "MelSpectrogram.mlmodelc/coremldata.bin", size: 329, sha256: "2bfc12cffc2e45e039c7a18f384f09adffb72c182fcd93f9413d405d1a6c1130" },
            Pinned { path: "MelSpectrogram.mlmodelc/metadata.json", size: 1850, sha256: "2bc552e09a6f124d9e6c178dd1a6979e010206acb26308b2224887c9dcbeb35f" },
            Pinned { path: "MelSpectrogram.mlmodelc/model.mil", size: 10143, sha256: "c270b95b5f81d7f7d0b8a3e8f991d4e5812a37cad29349868a35b91f3a6a4463" },
            Pinned { path: "MelSpectrogram.mlmodelc/weights/weight.bin", size: 373376, sha256: "009d9fb8f6b589accfa08cebf1c712ef07c3405229ce3cfb3a57ee033c9d8a49" },
            Pinned { path: "TextDecoder.mlmodelc/analytics/coremldata.bin", size: 243, sha256: "3913b8c9716b284a917cf3744f4d415f2a05e2b910594a14c6cc10092284d3f8" },
            Pinned { path: "TextDecoder.mlmodelc/coremldata.bin", size: 633, sha256: "3faabaf66930e66956d8291d0ff485fb382496e30a91a7185548b9b898ce90a9" },
            Pinned { path: "TextDecoder.mlmodelc/metadata.json", size: 4924, sha256: "994f6030d7b1a8be999940444c3cf5d6a57d40ddd4423cf1d1fc93520aa1b052" },
            Pinned { path: "TextDecoder.mlmodelc/model.mil", size: 217177, sha256: "dbe833be9e64348c95b7fa598d0ae4309a91aedce4e82fa500a714b0e4b5d754" },
            Pinned { path: "TextDecoder.mlmodelc/weights/weight.bin", size: 203199860, sha256: "d69700903d518ada33170ab77faaaf464496fb9ff65752c6d5a6109aa2fb02db" },
            Pinned { path: "config.json", size: 1149, sha256: "f01d83dd891791d6f12421c05d3ed8ebbe70866f10d6c9a7a7e80b558ce5a0f1" },
            Pinned { path: "generation_config.json", size: 2767, sha256: "7fbb053a023be11fbeccd8421811610308143daa93d9617c52aab4a0fa1491c6" },
        ],
    },
    // Whisper large-v3 turbo, 8-bit, for whisper.cpp: on the computer (`speech::MODEL`).
    Variant {
        name: "ggml-large-v3-turbo-q8_0",
        repo: GGML_REPO,
        revision: GGML_REVISION,
        dir: "",
        files: &[Pinned { path: "ggml-large-v3-turbo-q8_0.bin", size: 874_188_075, sha256: "317eb69c11673c9de1e1f0d459b253999804ec71ac4c23c17ecf5fbe24e259a1" }],
    },
];

fn variant(name: &str) -> Result<&'static Variant> {
    VARIANTS.iter().find(|v| v.name == name).with_context(|| format!("unknown model {name}"))
}

#[derive(Default, Clone)]
struct Prep {
    done: u64,
    running: bool,
    /// Every file was checked against its hash since the host started.
    verified: bool,
    error: Option<String>,
    /// Downloads (or checks) started since the host did, and how the last one that failed
    /// did: kept, unlike `error`, for a request that did not get to report it.
    attempt: u64,
    failed: Option<String>,
}

#[derive(Default)]
pub struct Models {
    preps: Mutex<HashMap<String, Prep>>,
}

impl Models {
    fn root() -> PathBuf {
        crate::paths::models_dir()
    }

    /// Where a model file is (or will be) on the Mac. `path` is relative to the variant and
    /// must be one of its files.
    pub fn local(variant: &str, path: &str) -> Result<PathBuf> {
        let v = self::variant(variant)?;
        ensure!(v.files.iter().any(|f| f.path == path), "bad path {path}");
        Ok(Self::root().join(v.name).join(path))
    }

    /// A model file for the phone to copy, once the Mac has checked every file of its variant
    /// (after a restart of the host the check runs first: a few seconds).
    pub async fn checked(self: &Arc<Self>, variant: &str, path: &str) -> Result<PathBuf> {
        let dest = Self::local(variant, path)?;
        let started = std::time::Instant::now();
        loop {
            let info = self.info(variant)?;
            if info.ready {
                return Ok(dest);
            }
            if let Some(e) = info.error {
                bail!("model {variant}: {e}");
            }
            ensure!(started.elapsed() < std::time::Duration::from_secs(120), "model {variant} is not ready");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    }

    /// The model's state; starts the Mac's download (or the check of what it has) when it is
    /// not complete yet. A failed one is reported once; the next call tries again.
    pub fn info(self: &Arc<Self>, variant: &str) -> Result<ModelInfo> {
        let v = self::variant(variant)?;
        let mut preps = self.preps.lock().unwrap();
        let p = preps.entry(variant.to_string()).or_default();
        let complete = p.verified && v.files.iter().all(|f| on_disk(v.name, f.path) == f.size);
        let error = if p.running { None } else { p.error.take() };
        if !complete && !p.running && error.is_none() {
            p.running = true;
            p.verified = false;
            p.done = 0;
            p.attempt += 1;
            let me = self.clone();
            tokio::spawn(async move {
                let r = me.download(v).await;
                let mut preps = me.preps.lock().unwrap();
                let p = preps.entry(v.name.to_string()).or_default();
                p.running = false;
                match r {
                    Ok(()) => {
                        p.verified = true;
                        p.failed = None;
                    }
                    Err(e) => {
                        eprintln!("model {}: {e:#}", v.name);
                        p.error = Some(format!("{e:#}"));
                        p.failed = p.error.clone();
                    }
                }
            });
        }
        let total = v.files.iter().map(|f| f.size).sum();
        Ok(ModelInfo {
            source: source(v),
            ready: complete,
            files: v.files.iter().map(|f| ModelFile { path: f.path.to_string(), size: f.size }).collect(),
            done: if complete { total } else { p.done },
            total,
            error,
        })
    }

    /// Which download (or check) of `variant` this is, and why the last one that failed did.
    pub fn attempt(&self, variant: &str) -> (u64, Option<String>) {
        self.preps.lock().unwrap().get(variant).map(|p| (p.attempt, p.failed.clone())).unwrap_or_default()
    }

    /// Gets the files the Mac does not have yet, and checks the ones it has: a file whose
    /// hash is not the pinned one is fetched again. `done` counts the bytes checked or
    /// fetched so far.
    async fn download(&self, v: &'static Variant) -> Result<()> {
        let http = reqwest::Client::builder().connect_timeout(std::time::Duration::from_secs(20)).build()?;
        let progress = |n: u64| {
            if let Some(p) = self.preps.lock().unwrap().get_mut(v.name) {
                p.done += n;
            }
        };
        for f in v.files {
            let dest = Self::local(v.name, f.path)?;
            if on_disk(v.name, f.path) == f.size {
                if sha256_file(&dest).await? == f.sha256 {
                    progress(f.size);
                    continue;
                }
                eprintln!("model {}: {} is not the pinned file, fetching it again", v.name, f.path);
                std::fs::remove_file(&dest)?;
            }
            let url = format!("https://huggingface.co/{}/resolve/{}/{}", v.repo, v.revision, in_repo(v, f.path));
            fetch(&http, &url, &dest, f, &progress).await?;
        }
        Ok(())
    }
}

/// Downloads one file to `dest`, resuming what is there, and checks its hash. A copy cut
/// short stays for the next try to resume; a complete one with the wrong hash is deleted.
/// `progress` gets the bytes the file has: what is kept of it, then each chunk.
async fn fetch(http: &reqwest::Client, url: &str, dest: &Path, f: &Pinned, progress: &impl Fn(u64)) -> Result<()> {
    let size = |d: &Path| std::fs::metadata(d).map(|m| m.len()).unwrap_or(0);
    if size(dest) > f.size {
        std::fs::remove_file(dest)?;
    }
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let from = size(dest);
    let mut req = http.get(url);
    if from > 0 {
        req = req.header("Range", format!("bytes={from}-"));
    }
    let mut res = req.send().await?.error_for_status().with_context(|| format!("download {}", f.path))?;
    let resumed = res.status().as_u16() == 206;
    let mut out = tokio::fs::OpenOptions::new().create(true).write(true).truncate(!resumed).open(dest).await?;
    if resumed {
        out.seek(std::io::SeekFrom::End(0)).await?;
        progress(from);
    }
    while let Some(chunk) = res.chunk().await? {
        out.write_all(&chunk).await?;
        progress(chunk.len() as u64);
    }
    out.flush().await?;
    drop(out);
    let got = size(dest);
    if got < f.size {
        bail!("{} is incomplete", f.path);
    }
    let hash = if got == f.size { sha256_file(dest).await? } else { String::new() };
    if hash != f.sha256 {
        std::fs::remove_file(dest)?;
        bail!("{} did not match its pinned SHA-256 (size {got} of {}), deleted it: try again", f.path, f.size);
    }
    Ok(())
}

/// The SHA-256 of a file, in lowercase hex.
async fn sha256_file(path: &Path) -> Result<String> {
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || {
        use sha2::Digest;
        use std::io::Read;
        let mut file = std::fs::File::open(&path).with_context(|| format!("open {}", path.display()))?;
        let mut hash = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
    })
    .await?
}

/// Where the Mac gets a variant, for the phone's settings screen.
fn source(v: &Variant) -> String {
    if v.dir.is_empty() { format!("huggingface.co/{}", v.repo) } else { format!("huggingface.co/{}/{}", v.repo, v.dir) }
}

/// A file's path in its repo.
fn in_repo(v: &Variant, path: &str) -> String {
    if v.dir.is_empty() { path.to_string() } else { format!("{}/{path}", v.dir) }
}

fn on_disk(variant: &str, path: &str) -> u64 {
    Models::local(variant, path).ok().and_then(|p| std::fs::metadata(p).ok()).map(|m| m.len()).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncReadExt;

    /// Serves `body` once per connection over plain HTTP, ignoring what is asked.
    async fn serve(body: &'static [u8]) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf).await;
                let head = format!("HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(head.as_bytes()).await;
                let _ = s.write_all(body).await;
            }
        });
        format!("http://{addr}/file")
    }

    fn pinned(body: &[u8]) -> Pinned {
        use sha2::Digest;
        let sha: String = sha2::Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        Pinned { path: "f.bin", size: body.len() as u64, sha256: Box::leak(sha.into_boxed_str()) }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mau-models-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("sub/f.bin")
    }

    #[tokio::test]
    async fn fetch_keeps_a_file_that_matches() {
        let url = serve(b"the real weights").await;
        let dest = temp("good");
        let got = std::sync::atomic::AtomicU64::new(0);
        fetch(&reqwest::Client::new(), &url, &dest, &pinned(b"the real weights"), &|n| {
            got.fetch_add(n, std::sync::atomic::Ordering::Relaxed);
        })
        .await
        .unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"the real weights");
        assert_eq!(got.into_inner(), 16);
    }

    #[tokio::test]
    async fn fetch_deletes_a_file_with_another_hash() {
        let url = serve(b"some evil weight").await;
        let dest = temp("evil");
        let e = fetch(&reqwest::Client::new(), &url, &dest, &pinned(b"the real weights"), &|_| {}).await.unwrap_err();
        assert!(format!("{e:#}").contains("did not match its pinned SHA-256"), "{e:#}");
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn fetch_deletes_a_file_too_long() {
        let url = serve(b"the real weights and more").await;
        let dest = temp("long");
        let e = fetch(&reqwest::Client::new(), &url, &dest, &pinned(b"the real weights"), &|_| {}).await.unwrap_err();
        assert!(format!("{e:#}").contains("did not match"), "{e:#}");
        assert!(!dest.exists());
    }

    #[tokio::test]
    async fn fetch_keeps_a_short_file_to_resume() {
        let url = serve(b"the real").await;
        let dest = temp("short");
        let e = fetch(&reqwest::Client::new(), &url, &dest, &pinned(b"the real weights"), &|_| {}).await.unwrap_err();
        assert!(format!("{e:#}").contains("incomplete"), "{e:#}");
        assert_eq!(std::fs::read(&dest).unwrap(), b"the real");
    }

    #[tokio::test]
    async fn sha256_of_a_file() {
        let dest = temp("hash");
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::write(&dest, b"abc").unwrap();
        assert_eq!(sha256_file(&dest).await.unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[tokio::test]
    async fn an_error_is_reported_once() {
        let v = VARIANTS[0].name;
        let models = Arc::new(Models::default());
        models.preps.lock().unwrap().insert(v.to_string(), Prep { error: Some("did not match".into()), ..Default::default() });
        let first = models.info(v).unwrap();
        assert_eq!(first.error.as_deref(), Some("did not match"));
        let p = models.preps.lock().unwrap()[v].clone();
        assert!(!p.running, "a failure does not start again by itself");
        assert!(p.error.is_none(), "so the next ask tries again");
    }

    /// A failure another request reported first is still known by the next attempt's number.
    #[tokio::test]
    async fn a_failure_outlives_its_report() {
        let v = VARIANTS[0].name;
        let models = Arc::new(Models::default());
        models.preps.lock().unwrap().insert(v.to_string(), Prep { attempt: 1, error: Some("no network".into()), failed: Some("no network".into()), ..Default::default() });
        assert_eq!(models.info(v).unwrap().error.as_deref(), Some("no network"));
        assert_eq!(models.attempt(v), (1, Some("no network".into())));
        assert_eq!(models.attempt("nothing yet"), (0, None));
    }

    #[tokio::test]
    async fn no_file_for_the_phone_before_the_check() {
        let v = VARIANTS[0].name;
        let models = Arc::new(Models::default());
        models.preps.lock().unwrap().insert(v.to_string(), Prep { error: Some("did not match".into()), ..Default::default() });
        let e = models.checked(v, "config.json").await.unwrap_err();
        assert!(format!("{e:#}").contains("did not match"), "{e:#}");
        models.preps.lock().unwrap().insert(v.to_string(), Prep { running: true, ..Default::default() });
        assert!(models.checked(v, "../config.json").await.is_err());
    }

    #[test]
    fn the_pinned_files() {
        // What each phone expects of the whole: `LocalWhisper.size` in ios/App/Voice.swift and
        // `LocalWhisper.SIZE` in android/…/LocalWhisper.kt.
        let totals = [("openai_whisper-large-v3-v20240930_626MB", 626_718_238), ("ggml-large-v3-turbo-q8_0", 874_188_075)];
        assert_eq!(VARIANTS.len(), totals.len());
        for (v, (name, total)) in VARIANTS.iter().zip(totals) {
            assert_eq!(v.name, name);
            assert_eq!(v.revision.len(), 40);
            assert_eq!(v.files.iter().map(|f| f.size).sum::<u64>(), total, "{name}");
            let mut paths: Vec<_> = v.files.iter().map(|f| f.path).collect();
            paths.sort();
            paths.dedup();
            assert_eq!(paths.len(), v.files.len());
            for f in v.files {
                assert!(f.sha256.len() == 64 && f.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{}", f.path);
                assert!(Models::local(v.name, f.path).is_ok());
            }
        }
        let v = VARIANTS[0].name;
        assert!(Models::local(v, "../secret").is_err());
        assert!(Models::local(v, "other.bin").is_err());
        assert!(Models::local("other", "config.json").is_err());
    }

    /// The iPhone's model from its folder of WhisperKit's repo; Android's from the top of
    /// whisper.cpp's, each at its own pinned commit.
    #[test]
    fn where_each_variant_comes_from() {
        let kit = variant("openai_whisper-large-v3-v20240930_626MB").unwrap();
        assert_eq!(source(kit), "huggingface.co/argmaxinc/whisperkit-coreml/openai_whisper-large-v3-v20240930_626MB");
        assert_eq!(in_repo(kit, "config.json"), "openai_whisper-large-v3-v20240930_626MB/config.json");
        let ggml = variant("ggml-large-v3-turbo-q8_0").unwrap();
        assert_eq!(source(ggml), "huggingface.co/ggerganov/whisper.cpp");
        assert_eq!(in_repo(ggml, "ggml-large-v3-turbo-q8_0.bin"), "ggml-large-v3-turbo-q8_0.bin");
        assert_eq!(ggml.revision, GGML_REVISION);
        // Its file lands in a folder of its own, as the iPhone's do.
        let local = Models::local("ggml-large-v3-turbo-q8_0", "ggml-large-v3-turbo-q8_0.bin").unwrap();
        assert!(local.ends_with("ggml-large-v3-turbo-q8_0/ggml-large-v3-turbo-q8_0.bin"), "{}", local.display());
        assert!(Models::local("ggml-large-v3-turbo-q8_0", "config.json").is_err());
    }

    /// What an older host says to a variant it does not know: the app reads "unknown model".
    #[test]
    fn an_unknown_variant_is_refused_by_name() {
        let models = Arc::new(Models::default());
        let e = models.info("ggml-large-v3-turbo-q4_0").unwrap_err();
        assert_eq!(format!("{e:#}"), "unknown model ggml-large-v3-turbo-q4_0");
    }
}
