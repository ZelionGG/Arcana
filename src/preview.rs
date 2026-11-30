use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use gstreamer_video::VideoFrameExt;
use slint::{Image, Rgb8Pixel, SharedPixelBuffer};

use crate::MainWindow;

// GStreamer can hand a GL texture to Slint, but that texture has to be created
// in the renderer's context. Playbin's context is a different one, so frames
// are read back into an RGB image. That is the memory fallback.

struct Variant {
    height: u32,
    bandwidth_kbps: u32,
}

struct Running {
    pipeline: gst::Element,
    stop: Arc<AtomicBool>,
    ended: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    buffering: Arc<AtomicBool>,
    scrubbing: Arc<AtomicBool>,
    variants: Vec<Variant>,
    choice: i32,
    speed: Arc<AtomicU32>,
    switch_gen: Arc<AtomicU64>,
}

pub(crate) struct PreviewPlayer {
    running: Mutex<Option<Running>>,
    generation: Arc<AtomicU64>,
}

impl PreviewPlayer {
    pub(crate) fn new() -> Self {
        Self {
            running: Mutex::new(None),
            generation: Arc::new(AtomicU64::new(0)),
        }
    }

    pub(crate) fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let running = self.running.lock().expect("preview").take();
        if let Some(running) = running {
            running.stop.store(true, Ordering::SeqCst);
            let _ = running.pipeline.set_state(gst::State::Null);
        }
    }

    pub(crate) fn toggle_pause(&self) -> Option<bool> {
        let replay = {
            let guard = self.running.lock().expect("preview");
            let Some(running) = guard.as_ref() else {
                return None;
            };
            if running.buffering.load(Ordering::SeqCst) {
                return None;
            }
            if running.ended.load(Ordering::SeqCst) {
                running.ended.store(false, Ordering::SeqCst);
                running.paused.store(false, Ordering::SeqCst);
                Some(running.pipeline.clone())
            } else {
                let paused = !running.paused.load(Ordering::SeqCst);
                running.paused.store(paused, Ordering::SeqCst);
                let state = if paused {
                    gst::State::Paused
                } else {
                    gst::State::Playing
                };
                let _ = running.pipeline.set_state(state);
                return Some(paused);
            }
        };
        let pipeline = replay?;
        let _ = pipeline.seek_simple(
            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
            gst::ClockTime::ZERO,
        );
        let _ = pipeline.set_state(gst::State::Playing);
        Some(false)
    }

    pub(crate) fn seek(&self, fraction: f64) {
        let pipeline = {
            let guard = self.running.lock().expect("preview");
            let Some(running) = guard.as_ref() else {
                return;
            };
            running.scrubbing.store(true, Ordering::SeqCst);
            running.pipeline.clone()
        };
        let Some(duration) = pipeline.query_duration::<gst::ClockTime>() else {
            return;
        };
        if duration.nseconds() == 0 {
            return;
        }
        let resume = {
            let guard = self.running.lock().expect("preview");
            let Some(running) = guard.as_ref() else {
                return;
            };
            let was_ended = running.ended.swap(false, Ordering::SeqCst);
            was_ended && !running.paused.load(Ordering::SeqCst)
        };
        let target = (duration.nseconds() as f64 * fraction.clamp(0.0, 1.0)) as u64;
        let _ = pipeline.seek_simple(
            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
            gst::ClockTime::from_nseconds(target),
        );
        if resume {
            let _ = pipeline.set_state(gst::State::Playing);
        }
    }

    pub(crate) fn finish_scrub(&self) {
        let guard = self.running.lock().expect("preview");
        if let Some(running) = guard.as_ref() {
            running.scrubbing.store(false, Ordering::SeqCst);
        }
    }

    pub(crate) fn set_muted(&self, muted: bool) {
        let guard = self.running.lock().expect("preview");
        let Some(running) = guard.as_ref() else {
            return;
        };
        running.pipeline.set_property("mute", muted);
    }

    pub(crate) fn set_volume(&self, volume: f64) {
        let guard = self.running.lock().expect("preview");
        let Some(running) = guard.as_ref() else {
            return;
        };
        running
            .pipeline
            .set_property("volume", volume.clamp(0.0, 1.0));
    }

    pub(crate) fn quality_menu(&self) -> Option<(Vec<String>, String)> {
        let guard = self.running.lock().expect("preview");
        let running = guard.as_ref()?;
        if running.variants.is_empty() {
            return None;
        }
        let mut heights: Vec<u32> = running
            .variants
            .iter()
            .map(|variant| variant.height)
            .collect();
        heights.sort_unstable_by(|a, b| b.cmp(a));
        heights.dedup();
        let labels = std::iter::once("Auto".to_string())
            .chain(heights.into_iter().map(|height| height.to_string()))
            .collect();
        Some((labels, quality_label(&running.variants, running.choice)))
    }

    pub(crate) fn select_quality(&self, label: &str) -> Option<String> {
        let choice = if label == "Auto" {
            0
        } else {
            label.parse().unwrap_or(-1)
        };
        let mut guard = self.running.lock().expect("preview");
        let running = guard.as_mut()?;
        running.choice = choice;
        let picked = pick_variant(&running.variants, choice);
        let kbps = picked
            .map(|variant| variant.bandwidth_kbps.max(1))
            .unwrap_or(0);
        running.speed.store(kbps, Ordering::SeqCst);
        running.switch_gen.fetch_add(1, Ordering::SeqCst);
        // The bus thread only updates the demuxer's bitrate bounds. A flush
        // seek freezes the picture while the audio clock keeps running.
        Some(quality_label(&running.variants, choice))
    }

    pub(crate) fn start(
        &self,
        ui: slint::Weak<MainWindow>,
        uri: &str,
        poster: &Path,
        volume: f64,
        muted: bool,
        quality: i32,
    ) -> bool {
        self.stop();
        if gst::init().is_err() || uri.is_empty() {
            return false;
        }
        let Ok(playbin) = gst::ElementFactory::make("playbin3")
            .build()
            .or_else(|_| gst::ElementFactory::make("playbin").build())
        else {
            return false;
        };
        let variants = playlist_variants(uri);
        let picked = pick_variant(&variants, quality);
        let kbps = picked
            .map(|variant| variant.bandwidth_kbps.max(1))
            .unwrap_or(0);
        let speed = Arc::new(AtomicU32::new(kbps));
        let switch_gen = Arc::new(AtomicU64::new(0));
        let demux = Arc::new(Mutex::new(None));
        if !variants.is_empty() {
            let speed_cb = speed.clone();
            let demux_cb = demux.clone();
            let _ = playbin.connect("element-setup", false, move |args| {
                let Ok(element) = args.get(1)?.get::<gst::Element>() else {
                    return None;
                };
                let Some(factory) = element.factory() else {
                    return None;
                };
                // The older hlsdemux has no bitrate bounds and stalls the
                // picture on a live switch. Only the v2 demuxers can change
                // rung between fragments.
                if !factory.name().contains("demux2") {
                    return None;
                }
                apply_element(&element, speed_cb.load(Ordering::SeqCst));
                *demux_cb.lock().expect("preview") = Some(element);
                None
            });
        }
        let caps = gst::Caps::builder("video/x-raw")
            .field("format", "RGB")
            .build();
        let appsink = gst_app::AppSink::builder()
            .caps(&caps)
            .max_buffers(2)
            .drop(false)
            .sync(true)
            .build();
        let generation = self.generation.clone();
        let token = generation.load(Ordering::SeqCst);
        let ui_frames = ui.clone();
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    if generation.load(Ordering::SeqCst) != token {
                        return Ok(gst::FlowSuccess::Ok);
                    }
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let Some(buffer) = sample.buffer() else {
                        return Err(gst::FlowError::Error);
                    };
                    let Some(caps) = sample.caps() else {
                        return Err(gst::FlowError::Error);
                    };
                    let info =
                        gst_video::VideoInfo::from_caps(caps).map_err(|_| gst::FlowError::Error)?;
                    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
                        .map_err(|_| gst::FlowError::Error)?;
                    let Some(pixels) = rgb_pixels(&frame) else {
                        return Ok(gst::FlowSuccess::Ok);
                    };
                    let ui = ui_frames.clone();
                    let generation = generation.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if generation.load(Ordering::SeqCst) != token {
                            return;
                        }
                        if let Some(ui) = ui.upgrade() {
                            if ui.get_preview_video() {
                                ui.set_preview_shot(Image::from_rgb8(pixels));
                            }
                        }
                    });
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        playbin.set_property("video-sink", &appsink);
        playbin.set_property("uri", uri);
        playbin.set_property("volume", volume.clamp(0.0, 1.0));
        playbin.set_property("mute", muted);
        if playbin.set_state(gst::State::Playing).is_err() {
            let _ = playbin.set_state(gst::State::Null);
            return false;
        }

        let stop = Arc::new(AtomicBool::new(false));
        let ended = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let bus_pipeline = playbin.clone();
        let bus_stop = stop.clone();
        let bus_ended = ended.clone();
        let buffering = Arc::new(AtomicBool::new(true));
        let bus_buffering = buffering.clone();
        let scrubbing = Arc::new(AtomicBool::new(false));
        let bus_scrubbing = scrubbing.clone();
        let bus_paused = paused.clone();
        let bus_switch = switch_gen.clone();
        let bus_speed = speed.clone();
        let bus_demux = demux.clone();
        let generation = self.generation.clone();
        let fail_token = token;
        let poster = poster.to_path_buf();
        let bus_thread = std::thread::Builder::new()
            .name("preview-bus".into())
            .spawn(move || {
                let Some(bus) = bus_pipeline.bus() else {
                    return;
                };
                let mut percent = 0;
                let mut saw_buffering = false;
                let mut last_push = Instant::now() - Duration::from_secs(1);
                let mut applied = 0u64;
                while !bus_stop.load(Ordering::SeqCst) {
                    let msg = bus.timed_pop(gst::ClockTime::from_mseconds(200));
                    if let Some(msg) = msg {
                        match msg.view() {
                            gst::MessageView::Buffering(buffering) => {
                                percent = buffering.percent().clamp(0, 100);
                                saw_buffering = true;
                                let filling = percent < 100;
                                bus_buffering.store(filling, Ordering::SeqCst);
                                if !bus_ended.load(Ordering::SeqCst)
                                    && !bus_paused.load(Ordering::SeqCst)
                                {
                                    let state = if filling {
                                        gst::State::Paused
                                    } else {
                                        gst::State::Playing
                                    };
                                    let _ = bus_pipeline.set_state(state);
                                }
                            }
                            gst::MessageView::Eos(_) => {
                                bus_ended.store(true, Ordering::SeqCst);
                                let _ = bus_pipeline.set_state(gst::State::Paused);
                            }
                            gst::MessageView::Error(_) => {
                                bus_stop.store(true, Ordering::SeqCst);
                                let _ = bus_pipeline.set_state(gst::State::Null);
                                let poster = poster.clone();
                                let ui = ui.clone();
                                let generation = generation.clone();
                                let _ = slint::invoke_from_event_loop(move || {
                                    if generation.load(Ordering::SeqCst) != fail_token {
                                        return;
                                    }
                                    if let Some(ui) = ui.upgrade() {
                                        if let Ok(image) = Image::load_from_path(&poster) {
                                            ui.set_preview_shot(image);
                                        }
                                        ui.set_preview_video(false);
                                    }
                                });
                                break;
                            }
                            _ => {}
                        }
                    }
                    let gen = bus_switch.load(Ordering::SeqCst);
                    if gen != applied {
                        let kbps = bus_speed.load(Ordering::SeqCst);
                        let current = bus_demux.lock().expect("preview").clone();
                        if let Some(current) = current {
                            apply_element(&current, kbps);
                            applied = gen;
                        }
                    }
                    if last_push.elapsed() < Duration::from_millis(200) {
                        continue;
                    }
                    last_push = Instant::now();
                    let (progress, has_duration, moving, clock) = transport(&bus_pipeline);
                    if !saw_buffering && moving {
                        bus_buffering.store(false, Ordering::SeqCst);
                    }
                    let label = format!("{percent}%");
                    let ui = ui.clone();
                    let generation = generation.clone();
                    let paused_flag = bus_paused.clone();
                    let filling_flag = bus_buffering.clone();
                    let ended_flag = bus_ended.clone();
                    let scrub_flag = bus_scrubbing.clone();
                    let _ = slint::invoke_from_event_loop(move || {
                        if generation.load(Ordering::SeqCst) != fail_token {
                            return;
                        }
                        let Some(ui) = ui.upgrade() else {
                            return;
                        };
                        if !ui.get_preview_video() {
                            return;
                        }
                        ui.set_preview_paused(paused_flag.load(Ordering::SeqCst));
                        ui.set_preview_buffering(filling_flag.load(Ordering::SeqCst));
                        ui.set_preview_ended(ended_flag.load(Ordering::SeqCst));
                        ui.set_preview_buffer_label(label.into());
                        ui.set_preview_has_duration(has_duration);
                        ui.set_preview_time(clock.into());
                        if !scrub_flag.load(Ordering::SeqCst) {
                            ui.set_preview_progress(progress);
                        }
                    });
                }
            })
            .ok();
        if bus_thread.is_none() {
            let _ = playbin.set_state(gst::State::Null);
            return false;
        }
        *self.running.lock().expect("preview") = Some(Running {
            pipeline: playbin,
            stop,
            ended,
            paused,
            buffering,
            scrubbing,
            variants,
            choice: quality,
            speed,
            switch_gen,
        });
        true
    }
}

fn transport(pipeline: &gst::Element) -> (f32, bool, bool, String) {
    let duration = pipeline.query_duration::<gst::ClockTime>();
    let position = pipeline.query_position::<gst::ClockTime>();
    let has_duration = duration.is_some_and(|dur| dur.nseconds() > 0);
    let progress = match (position, duration) {
        (Some(pos), Some(dur)) if dur.nseconds() > 0 => {
            (pos.nseconds() as f64 / dur.nseconds() as f64).clamp(0.0, 1.0) as f32
        }
        _ => 0.0,
    };
    let moving = position.is_some_and(|pos| pos.nseconds() > 0);
    let clock = format!(
        "{} / {}",
        format_clock(position.map(|time| time.seconds()).unwrap_or(0)),
        format_clock(duration.map(|time| time.seconds()).unwrap_or(0))
    );
    (progress, has_duration, moving, clock)
}

fn format_clock(total_seconds: u64) -> String {
    let hours = total_seconds / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

fn playlist_variants(url: &str) -> Vec<Variant> {
    if !url.contains(".m3u8") {
        return Vec::new();
    }
    let Ok(response) = ureq::get(url)
        .timeout(Duration::from_secs(4))
        .set("User-Agent", "arcana")
        .call()
    else {
        return Vec::new();
    };
    let Ok(text) = response.into_string() else {
        return Vec::new();
    };
    variants_from_playlist(&text)
}

fn variants_from_playlist(text: &str) -> Vec<Variant> {
    let mut pending: Option<(u32, u32)> = None;
    let mut variants = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let bandwidth = playlist_attr(rest, "BANDWIDTH")
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let height = playlist_attr(rest, "RESOLUTION")
                .and_then(|value| value.split('x').nth(1))
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            pending = Some((bandwidth, height));
        } else if !line.is_empty() && !line.starts_with('#') {
            let Some((bandwidth, height)) = pending.take() else {
                continue;
            };
            if height == 0 {
                continue;
            }
            let kbps = if bandwidth >= 1000 {
                bandwidth / 1000
            } else {
                fallback_kbps(height)
            };
            if variants.iter().any(|seen: &Variant| seen.height == height) {
                continue;
            }
            variants.push(Variant {
                height,
                bandwidth_kbps: kbps.max(1),
            });
        }
    }
    variants.sort_by(|a, b| b.height.cmp(&a.height));
    variants
}

fn playlist_attr<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split(',').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name.trim() == key).then(|| value.trim().trim_matches('"'))
    })
}

fn fallback_kbps(height: u32) -> u32 {
    match height {
        1080.. => 8000,
        720.. => 4000,
        480.. => 2000,
        _ => 1000,
    }
}

fn pick_variant(variants: &[Variant], choice: i32) -> Option<&Variant> {
    if variants.is_empty() || choice == 0 {
        return None;
    }
    if choice < 0 {
        return variants.iter().max_by_key(|variant| variant.height);
    }
    variants
        .iter()
        .find(|variant| variant.height as i32 == choice)
        .or_else(|| {
            variants
                .iter()
                .filter(|variant| (variant.height as i32) <= choice)
                .max_by_key(|variant| variant.height)
        })
        .or_else(|| variants.iter().min_by_key(|variant| variant.height))
}

fn quality_label(variants: &[Variant], choice: i32) -> String {
    match pick_variant(variants, choice) {
        Some(variant) => variant.height.to_string(),
        None => "Auto".to_string(),
    }
}

fn apply_element(element: &gst::Element, kbps: u32) {
    let Some(factory) = element.factory() else {
        return;
    };
    if !factory.name().contains("demux2") {
        return;
    }
    // A few seconds of lookahead, not the 30s default, so the next fragment
    // can be the new rung without draining a long buffer first.
    const WATERMARK: u64 = 4_000_000_000;
    if element.find_property("high-watermark-time").is_some() {
        element.set_property("high-watermark-time", WATERMARK);
    }
    if element.find_property("max-buffering-time").is_some() {
        element.set_property("max-buffering-time", WATERMARK);
    }
    let (min_bits, max_bits, start_bits) = if kbps == 0 {
        (0, 0, 0)
    } else {
        let bits = kbps.saturating_mul(1000);
        (bits * 8 / 10, bits.saturating_mul(12) / 10, bits)
    };
    if element.find_property("min-bitrate").is_some() {
        element.set_property("min-bitrate", min_bits);
    }
    if element.find_property("max-bitrate").is_some() {
        element.set_property("max-bitrate", max_bits);
    }
    if element.find_property("start-bitrate").is_some() {
        element.set_property("start-bitrate", start_bits);
    }
}

fn rgb_pixels(
    frame: &gst_video::VideoFrameRef<&gst::BufferRef>,
) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    let width = frame.width() as usize;
    let height = frame.height() as usize;
    if width == 0 || height == 0 {
        return None;
    }
    let stride = frame.plane_stride().first().copied()? as usize;
    let src = frame.plane_data(0).ok()?;
    let row_bytes = width.checked_mul(3)?;
    if stride < row_bytes || src.len() < stride.saturating_mul(height.saturating_sub(1)) + row_bytes
    {
        return None;
    }
    let mut pixels = SharedPixelBuffer::new(width as u32, height as u32);
    let dest = pixels.make_mut_bytes();
    for y in 0..height {
        let from = y * stride;
        let to = y * row_bytes;
        dest[to..to + row_bytes].copy_from_slice(&src[from..from + row_bytes]);
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use super::{pick_variant, variants_from_playlist};

    #[test]
    fn playlist_keeps_each_height_and_best_is_the_top_rung() {
        let text = "\
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=5800000,RESOLUTION=1920x1080
high.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2600000,RESOLUTION=1280x720
mid.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1400000,RESOLUTION=854x480
low.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360
tiny.m3u8
";
        let variants = variants_from_playlist(text);
        assert_eq!(
            variants
                .iter()
                .map(|variant| (variant.height, variant.bandwidth_kbps))
                .collect::<Vec<_>>(),
            vec![(1080, 5800), (720, 2600), (480, 1400), (360, 1000)]
        );
        assert_eq!(pick_variant(&variants, -1).unwrap().height, 1080);
        assert_eq!(pick_variant(&variants, 720).unwrap().height, 720);
        assert_eq!(pick_variant(&variants, 900).unwrap().height, 720);
        assert!(pick_variant(&variants, 0).is_none());
    }
}
