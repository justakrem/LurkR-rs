//! Asynchronous image loading and egui texture cache.
//!
//! Thumbnails, category art, avatars, badges, and emotes are fetched by a few
//! background threads and turned into egui textures on the UI thread. Nothing
//! here blocks a frame.

use crossbeam_channel::{Receiver, Sender, unbounded};
use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

const WORKERS: usize = 3;
/// Upper bound on photographic textures kept alive (previews, box art,
/// avatars). Oldest photos are evicted first; the working set of one route is
/// well under this, so eviction only recycles memory left behind by earlier
/// categories and directories.
const MAX_PHOTO_TEXTURES: usize = 140;
const MAX_FAILED: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageKind {
    Thumbnail,
    Category,
    Avatar,
    Badge,
    Emote,
}

impl ImageKind {
    fn max_size(self) -> [u32; 2] {
        match self {
            // Thumbnails serve the hero spotlight (800×450) and the 480×270
            // up-next / grid slots; smaller sources are never upscaled.
            Self::Thumbnail => [800, 450],
            // Twitch box art is a 3:4 portrait.
            Self::Category => [285, 380],
            Self::Avatar => [144, 144],
            Self::Badge => [40, 40],
            Self::Emote => [112, 112],
        }
    }

    fn texture_options(self) -> TextureOptions {
        // Photography (stream previews, box art, avatars) stays smooth; pixel
        // art (badges, emotes) keeps hard nearest-neighbour edges.
        match self {
            Self::Thumbnail | Self::Category | Self::Avatar => TextureOptions::LINEAR,
            Self::Badge | Self::Emote => TextureOptions::NEAREST,
        }
    }

    fn is_chat(self) -> bool {
        matches!(self, Self::Badge | Self::Emote)
    }
}

struct Job {
    url: String,
    kind: ImageKind,
}

pub struct ImageCache {
    jobs: Sender<Job>,
    results: Receiver<(String, ImageKind, Result<ColorImage, String>)>,
    textures: HashMap<String, TextureHandle>,
    kinds: HashMap<String, ImageKind>,
    pending: HashMap<String, ImageKind>,
    failed: HashMap<String, Instant>,
    /// Insertion order of photographic textures for oldest-first eviction.
    photo_order: VecDeque<String>,
    photos: usize,
    chat_assets: bool,
}

impl ImageCache {
    pub fn new(client: reqwest::blocking::Client) -> Self {
        let (job_tx, job_rx) = unbounded::<Job>();
        let (result_tx, result_rx) = unbounded::<(String, ImageKind, Result<ColorImage, String>)>();

        for index in 0..WORKERS {
            let jobs = job_rx.clone();
            let results = result_tx.clone();
            let client = client.clone();
            std::thread::Builder::new()
                .name(format!("twitchy-image-{index}"))
                .spawn(move || {
                    while let Ok(job) = jobs.recv() {
                        let decoded = fetch(&client, &job.url, job.kind);
                        let _ = results.send((job.url, job.kind, decoded));
                    }
                })
                .ok();
        }

        Self {
            jobs: job_tx,
            results: result_rx,
            textures: HashMap::new(),
            kinds: HashMap::new(),
            pending: HashMap::new(),
            failed: HashMap::new(),
            photo_order: VecDeque::new(),
            photos: 0,
            chat_assets: true,
        }
    }

    /// Queues a URL once. Failures are retried after a minute.
    pub fn request(&mut self, url: &str, kind: ImageKind) {
        let url = url.trim();
        if url.is_empty() || !(url.starts_with("https://") || url.starts_with("http://")) {
            return;
        }
        if self.textures.contains_key(url) || self.pending.contains_key(url) {
            return;
        }
        if !self.chat_assets && kind.is_chat() {
            return;
        }
        if let Some(failed) = self.failed.get(url)
            && failed.elapsed() < Duration::from_secs(60)
        {
            return;
        }
        self.pending.insert(url.to_owned(), kind);
        let _ = self.jobs.send(Job {
            url: url.to_owned(),
            kind,
        });
    }

    /// Creates textures for any images that finished downloading. A newly
    /// loaded texture wakes the UI once so placeholders are replaced promptly.
    pub fn poll(&mut self, ctx: &egui::Context) {
        let mut loaded_any = false;
        while let Ok((url, kind, result)) = self.results.try_recv() {
            self.pending.remove(&url);
            if !self.chat_assets && kind.is_chat() {
                // Chat was switched off while this download was in flight.
                continue;
            }
            match result {
                Ok(image) => {
                    let texture = ctx.load_texture(
                        format!("twitchy-image:{url}"),
                        image,
                        kind.texture_options(),
                    );
                    if self.textures.contains_key(&url) {
                        // Duplicate response (should be rare): replace only.
                        self.textures.insert(url.clone(), texture);
                        if !kind.is_chat() {
                            self.kinds.insert(url, kind);
                        }
                        loaded_any = true;
                        continue;
                    }
                    self.kinds.insert(url.clone(), kind);
                    self.textures.insert(url.clone(), texture);
                    if kind.is_chat() {
                        // Chat assets live outside the photo budget.
                    } else {
                        self.photos += 1;
                        self.photo_order.push_back(url);
                        while self.photos > MAX_PHOTO_TEXTURES {
                            let Some(oldest) = self.photo_order.pop_front() else {
                                break;
                            };
                            let is_chat = self
                                .kinds
                                .get(&oldest)
                                .is_some_and(|kind| kind.is_chat());
                            if is_chat {
                                continue;
                            }
                            if self.textures.remove(&oldest).is_some() {
                                self.photos = self.photos.saturating_sub(1);
                            }
                            self.kinds.remove(&oldest);
                        }
                    }
                    loaded_any = true;
                }
                Err(_) => {
                    if self.failed.len() >= MAX_FAILED {
                        self.failed.clear();
                    }
                    self.failed.insert(url, Instant::now());
                    loaded_any = true;
                }
            }
        }
        if loaded_any {
            ctx.request_repaint();
        }
    }

    pub fn texture(&self, url: &str) -> Option<&TextureHandle> {
        self.textures.get(url.trim())
    }

    /// Drops every badge and emote texture. Used when chat is switched off so
    /// its glyph cache stops occupying GPU/CPU memory. In-flight loads are
    /// discarded by `poll` because `chat_assets` is false.
    pub fn set_chat_assets(&mut self, enabled: bool) {
        self.chat_assets = enabled;
        if enabled {
            return;
        }
        self.textures
            .retain(|url, _| !self.kinds.get(url).is_some_and(|kind| kind.is_chat()));
        self.kinds.retain(|_, kind| !kind.is_chat());
        self.pending.retain(|_, kind| !kind.is_chat());
        self.failed.retain(|url, _| {
            !(url.contains("badge") || url.contains("emote") || url.contains("7tv") || url.contains("bttv") || url.contains("frankerfacez"))
        });
    }
}

fn fetch(
    client: &reqwest::blocking::Client,
    url: &str,
    kind: ImageKind,
) -> Result<ColorImage, String> {
    let response = client
        .get(url)
        .timeout(Duration::from_secs(12))
        .header("Accept", "image/avif,image/webp,image/png,image/jpeg,image/gif")
        .send()
        .map_err(|e| format!("{url}: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("{url}: HTTP {}", response.status()));
    }
    let bytes = response
        .bytes()
        .map_err(|e| format!("{url}: {e}"))?;
    let image = image::load_from_memory(&bytes).map_err(|e| format!("{url}: {e}"))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err(format!("{url}: empty image"));
    }

    let [max_w, max_h] = kind.max_size();
    let scale = (max_w as f64 / width as f64)
        .min(max_h as f64 / height as f64)
        .min(1.0);
    let target_w = ((width as f64 * scale).round() as u32).max(1);
    let target_h = ((height as f64 * scale).round() as u32).max(1);
    let resized;
    let (pixels, out_w, out_h) = if target_w == width && target_h == height {
        (rgba.as_raw(), width, height)
    } else {
        // Triangle filtering is used once at decode time (off the UI thread)
        // so downscaled box art and avatars stay clean instead of aliasing.
        resized = image::imageops::resize(
            &rgba,
            target_w,
            target_h,
            image::imageops::FilterType::Triangle,
        );
        (resized.as_raw(), target_w, target_h)
    };

    let color_pixels: Vec<Color32> = pixels
        .chunks_exact(4)
        .map(|p| Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]))
        .collect();
    Ok(ColorImage::new(
        [out_w as usize, out_h as usize],
        color_pixels,
    ))
}
