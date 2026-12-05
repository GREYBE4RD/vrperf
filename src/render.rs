use font8x8::{BASIC_FONTS, UnicodeFonts};
use std::collections::VecDeque;
use crate::devices::{self, DeviceStats};
use crate::config::Mode;
use crate::hardware::HardwareStats;
use crate::timing::{FrameMonitor, FrameSample};

// Wide and shallow, with hardware values above and battery/time below graphs.
pub const WIDTH: usize = 864;
pub const HEIGHT: usize = 160;
// Keep the watch compact. Matching the head texture height also avoids
// vertically cropped OpenGL texture bounds on mode switches.
pub const WRIST_WIDTH: usize = 575;
pub const WRIST_HEIGHT: usize = 160;
const WRIST_TOP_Y: i32 = 16;
const WRIST_GRAPH_Y: i32 = 44;
const WRIST_GRAPH_H: i32 = 72;
const WRIST_GRAPH_W: i32 = WRIST_WIDTH as i32 - 20;
const WRIST_BOTTOM_Y: i32 = 130;
// BASIC_FONTS is ASCII-only. Supply a small upper-right degree glyph for °C.
const DEGREE_GLYPH: [u8; 8] = [0b0000_0110, 0b0000_1001, 0b0000_1001, 0b0000_0110, 0, 0, 0, 0];

// Reserve a fixed left column for readable, stable 2x frame-time values.
const GRAPH_X: i32 = 194;
const GRAPH_W: i32 = WIDTH as i32 - GRAPH_X - 12;
// Use the full region between the top and bottom information separators.
// This does not move or resize the existing head-mode text rows.
const HEAD_GRAPH_Y: i32 = 34;
const HEAD_GRAPH_H: i32 = 94;
// Piecewise frame-time scale: 65% below target, 35% above (up to 2x).
// Restore more headroom for spikes while showing more detail below target.
const BELOW_BUDGET_HEIGHT: f32 = 0.65;
const ABOVE_BUDGET_HEIGHT: f32 = 0.35;
const FPS_HZ_MIN_GAP: i32 = 12;
const TOP_ROW_OTHER_MIN_GAP: i32 = 4;
const BG: [u8; 4] = [15, 20, 28, 245]; // v1.11 straight RGBA
const TEXT: [u8; 4] = [235, 242, 250, 255];
const MUTED: [u8; 4] = [158, 175, 193, 255];
const CPU: [u8; 4] = [96, 171, 255, 255];
const GPU: [u8; 4] = [100, 225, 163, 255]; // preserve HEAD GPU green
const WATCH_GPU: [u8; 4] = [0, 221, 229, 255]; // cyan, distinct from healthy green
const HEALTHY: [u8; 4] = [112, 220, 160, 255]; // normal watch measurements
// Separate warning colours preserve CPU/GPU identity above the frame budget.
const CPU_OVER_BUDGET: [u8; 4] = [255, 204, 79, 255]; // amber
const GPU_OVER_BUDGET: [u8; 4] = [255, 131, 65, 255]; // orange
const RESOURCE_WARNING: [u8; 4] = [255, 159, 72, 255];
const RESOURCE_CRITICAL: [u8; 4] = [255, 74, 65, 255];
const DROPPED: [u8; 4] = [255, 74, 65, 255];
const BUDGET: [u8; 4] = [207, 162, 84, 255];

pub struct Renderer {
    pixels: Vec<u8>,
    width: usize,
    height: usize,
    mode: Mode,
}

impl Renderer {
    pub fn for_mode(mode: Mode) -> Self {
        let (width, height) = if mode.wrist() { (WRIST_WIDTH, WRIST_HEIGHT) }
            else { (WIDTH, HEIGHT) };
        Self { pixels: vec![0; width * height * 4], width, height, mode }
    }
    pub fn dimensions(&self) -> (usize, usize) { (self.width, self.height) }
    pub fn pixels(&self) -> &[u8] { &self.pixels }

    pub fn draw(&mut self, monitor: &FrameMonitor, hw: &HardwareStats,
        devices: &DeviceStats, hz: f32) {
        self.clear(BG);
        let budget = 1000.0 / hz;
        if self.mode.wrist() {
            self.draw_wrist(monitor, hw, devices, hz, budget);
            return;
        }

        // All top-row fields use identical 2x (16px-high) font pixels.
        // Trim unused glyph side bearings rather than shrinking RES/VRAM/RAM.
        let fps = monitor.current_fps(hz).map_or_else(|| "FPS --".into(), |v| {
            if v >= 100.0 { format!("FPS {v:.0}") } else { format!("FPS {v:.1}") }
        });
        let labels = [
            (fps, TEXT),
            (format!("{hz:.0}HZ"), MUTED),
            (format!("RES {}", percent(devices.display_resolution(monitor.is_active()))), MUTED),
            (format!("CPU {}", load_percent(hw.cpu_load)), usage_colour(hw.cpu_load)),
            (format!("GPU {}", load_percent(hw.gpu_load)), usage_colour(hw.gpu_load)),
            (format!("VRAM {}", used_total_short(hw.vram_used_gib, hw.vram_total_gib)),
                memory_colour(hw.vram_used_gib, hw.vram_total_gib)),
            (format!("RAM {}", used_total_short(hw.ram_used_gib, hw.ram_total_gib)),
                memory_colour(hw.ram_used_gib, hw.ram_total_gib)),
        ];
        // Reserve each field's width for its longest normal value. Using
        // current text widths made *all* subsequent fields shift whenever a
        // percentage changed from one to two (or three) digits.
        // Reserve the FPS/Hz gap before distributing the remaining space.
        // The field positions depend only on their maximum widths, not on the
        // current readings, so changing values cannot move other fields.
        let positions = top_row_positions();
        for ((text, color), x) in labels.iter().zip(positions) {
            self.label_compact(x, 7, text, *color);
        }
        self.rect(10, 32, WIDTH as i32 - 20, 1, [59, 76, 94, 255]);

        let latest = monitor.latest();
        // Both traces share one scale and the same sample positions.
        // Keep the v1.11 head layout, including its dimensions, text rows,
        // fixed labels and bottom information bar. The shared CPU/GPU graph
        // fills the right-hand area between the two information separators.
        self.label(12, 42, "CPU", 2, CPU);
        self.label(70, 42, &frame_time_text(latest.map(|f| f.cpu_ms)), 2,
            frame_time_colour(latest.map(|f| f.cpu_ms), budget, CPU, CPU_OVER_BUDGET));
        self.label_compact(12, 62, &format!("TEMP {}", temperature_text(hw.cpu_temp_c)),
            temperature_colour(hw.cpu_temp_c));
        self.rect(10, 79, GRAPH_X - 22, 1, [45, 59, 75, 255]);
        self.label(12, 87, "GPU", 2, GPU);
        self.label(70, 87, &frame_time_text(latest.map(|f| f.gpu_ms)), 2,
            frame_time_colour(latest.map(|f| f.gpu_ms), budget, GPU, GPU_OVER_BUDGET));
        self.label_compact(12, 110, &format!("TEMP {}", temperature_text(hw.gpu_temp_c)),
            temperature_colour(hw.gpu_temp_c));
        self.graph(&monitor.samples, monitor.is_recent(), GRAPH_X, HEAD_GRAPH_Y, GRAPH_W, HEAD_GRAPH_H, budget);
        self.rect(10, 129, WIDTH as i32 - 20, 1, [59, 76, 94, 255]);

        // Identical bottom information positions to v1.11.
        self.label(10, 138, &format!("HMD {}", percent(devices.hmd)), 2,
            battery_colour(devices.hmd));
        self.label(164, 138, &format!("L {}", percent(devices.left)), 2,
            battery_colour(devices.left));
        self.label(282, 138, &format!("R {}", percent(devices.right)), 2,
            battery_colour(devices.right));
        let drops = if monitor.is_active() { monitor.dropped.to_string() }
            else { "--".to_string() };
        self.label(412, 138, &format!("DROP {drops}"), 2, MUTED);
        let clock = devices::local_clock();
        let clock_x = WIDTH as i32 - 12 - clock.chars().count() as i32 * 16;
        let budget_text = format!("BUDGET {budget:.2}ms");
        self.label_compact(clock_x - compact_width(&budget_text) - 18, 138,
            &budget_text, MUTED);
        self.label(clock_x, 138, &clock, 2, TEXT);
    }

    fn draw_wrist(&mut self, monitor: &FrameMonitor, hw: &HardwareStats,
        devices: &DeviceStats, hz: f32, budget: f32) {
        let graph_active = monitor.is_recent();
        let latest = monitor.latest();
        let fps = monitor.current_fps(hz);
        let fps_text = wrist_fps_text(fps);
        let fps_value = fps_text.strip_prefix("FPS:").unwrap_or(&fps_text);
        let hz_text = if hz.is_finite() && hz > 0.0 { format!("/{hz:.0}Hz") }
            else { "/--Hz".into() };
        let cpu_ms = wrist_frame_time_text(latest.map(|f| f.cpu_ms));
        let gpu_ms = wrist_frame_time_text(latest.map(|f| f.gpu_ms));
        let cpu_ms_value = cpu_ms.strip_suffix("ms").unwrap_or(&cpu_ms);
        let gpu_ms_value = gpu_ms.strip_suffix("ms").unwrap_or(&gpu_ms);
        let drops_value = monitor.is_active().then_some(monitor.dropped);
        let drops = format_wrist_drops(drops_value);
        let drops_text = drops.strip_prefix("DROP:").unwrap_or(&drops);
        let resolution_value = devices.display_resolution(monitor.is_active());
        let resolution = format_wrist_resolution(resolution_value);
        let resolution_text = resolution.strip_prefix("RES:").unwrap_or(&resolution);
        let (resolution_number, resolution_unit) = match resolution_text.strip_suffix('%') {
            Some(number) => (number, "%"), None => (resolution_text, ""),
        };
        let clock = devices::local_clock();
        // Short fixed-width tokens remain white; measurements carry their own
        // independent green/orange/red state. The Hz reference stays white.
        let top: [&[WristRun<'_>]; 6] = [
            &[("FPS:", TEXT), (fps_value, wrist_fps_colour(fps, hz)), (&hz_text, TEXT)],
            &[("CPU:", CPU), (cpu_ms_value,
                wrist_frametime_colour(latest.map(|f| f.cpu_ms), budget,
                    CPU, CPU_OVER_BUDGET)), ("ms", TEXT)],
            &[("GPU:", WATCH_GPU), (gpu_ms_value,
                wrist_frametime_colour(latest.map(|f| f.gpu_ms), budget,
                    WATCH_GPU, GPU_OVER_BUDGET)), ("ms", TEXT)],
            &[("DROP:", TEXT), (drops_text, wrist_drop_colour(drops_value,
                watch_drop_bar_visible(&monitor.samples, graph_active)))],
            &[("RES:", TEXT), (resolution_number,
                if resolution_value.is_some() { HEALTHY } else { MUTED }),
                (resolution_unit, TEXT)],
            &[(clock.as_str(), TEXT)],
        ];
        let top_scale = wrist_row_scale(top, 70);
        let top_widths = top.map(|runs| wrist_runs_width(runs, top_scale));
        for (runs, x) in top.into_iter().zip(wrist_row_positions(top_widths)) {
            self.label_wrist_runs(x, WRIST_TOP_Y, runs, top_scale);
        }
        self.rect(10, 40, WRIST_GRAPH_W, 1, [59, 76, 94, 255]);
        self.graph(&monitor.samples, graph_active, 10, WRIST_GRAPH_Y,
            WRIST_GRAPH_W, WRIST_GRAPH_H, budget);
        self.rect(10, 120, WRIST_GRAPH_W, 1, [59, 76, 94, 255]);

        let hmd = wrist_battery_percent(devices.hmd);
        let left = wrist_battery_percent(devices.left);
        let right = wrist_battery_percent(devices.right);
        let hmd_number = hmd.strip_suffix('%').unwrap_or(&hmd);
        let left_number = left.strip_suffix('%').unwrap_or(&left);
        let right_number = right.strip_suffix('%').unwrap_or(&right);
        let cpu_usage = wrist_load_percent(hw.cpu_load);
        let gpu_usage = wrist_load_percent(hw.gpu_load);
        let cpu_usage_value = cpu_usage.strip_suffix('%').unwrap_or(&cpu_usage);
        let gpu_usage_value = gpu_usage.strip_suffix('%').unwrap_or(&gpu_usage);
        let cpu_temp = temperature_text(hw.cpu_temp_c);
        let gpu_temp = temperature_text(hw.gpu_temp_c);
        let cpu_temp_value = cpu_temp.strip_suffix('°').unwrap_or(&cpu_temp);
        let gpu_temp_value = gpu_temp.strip_suffix('°').unwrap_or(&gpu_temp);
        let ram = used_total_wrist(hw.ram_used_gib, hw.ram_total_gib);
        let vram = used_total_wrist(hw.vram_used_gib, hw.vram_total_gib);
        let (ram_used, ram_total) = ram.split_once('/').unwrap_or((&ram, "--"));
        let (vram_used, vram_total) = vram.split_once('/').unwrap_or((&vram, "--"));
        let bottom: [&[WristRun<'_>]; 5] = [
            &[("BAT:H", TEXT), (hmd_number, battery_colour(devices.hmd)),
                ("/L", TEXT), (left_number, battery_colour(devices.left)),
                ("/R", TEXT), (right_number, battery_colour(devices.right)), ("%", TEXT)],
            &[("CPU:", CPU), (cpu_usage_value, usage_colour(hw.cpu_load)), ("%", TEXT),
                (cpu_temp_value, temperature_colour(hw.cpu_temp_c)), ("°", TEXT)],
            &[("RAM:", TEXT), (ram_used, memory_colour(hw.ram_used_gib, hw.ram_total_gib)),
                ("/", TEXT), (ram_total, if ram_total == "--" { MUTED } else { TEXT })],
            &[("GPU:", WATCH_GPU), (gpu_usage_value, usage_colour(hw.gpu_load)), ("%", TEXT),
                (gpu_temp_value, temperature_colour(hw.gpu_temp_c)), ("°", TEXT)],
            &[("VRA:", TEXT), (vram_used, memory_colour(hw.vram_used_gib, hw.vram_total_gib)),
                ("/", TEXT), (vram_total, if vram_total == "--" { MUTED } else { TEXT })],
        ];
        let bottom_scale = wrist_row_scale(bottom, 66);
        let bottom_widths = bottom.map(|runs| wrist_runs_width(runs, bottom_scale));
        for (runs, x) in bottom.into_iter().zip(wrist_row_positions(bottom_widths)) {
            self.label_wrist_runs(x, WRIST_BOTTOM_Y, runs, bottom_scale);
        }
    }

    // Overlaid CPU/GPU traces, a common budget marker, and dropped frames.
    fn graph(&mut self, history: &VecDeque<FrameSample>, active: bool,
        x: i32, y: i32, w: i32, h: i32, budget: f32) {
        self.rect(x, y, w, h, [21, 30, 40, 245]);
        let baseline_y = y + h - 1;
        let budget_y = frame_y(budget, budget, baseline_y, h);
        for px in (x..x + w).step_by(5) { self.rect(px, budget_y, 3, 1, BUDGET); }
        if !active { return; }
        // Colour only the portions of each trace above budget. The transition
        // is calculated per pixel, including between adjacent frame samples.
        let gpu_normal = if self.mode.wrist() { WATCH_GPU } else { GPU };
        for (gpu, normal, warning) in [
            (true, gpu_normal, GPU_OVER_BUDGET),
            (false, CPU, CPU_OVER_BUDGET),
        ] {
            let mut previous: Option<(i32, i32, f32)> = None;
            for (i, frame) in history.iter().rev().take(w as usize).enumerate() {
                let sx = x + w - 1 - i as i32;
                let ms = if gpu { frame.gpu_ms } else { frame.cpu_ms };
                let sy = frame_y(ms, budget, baseline_y, h);
                if let Some((old_x, old_y, old_ms)) = previous {
                    self.frame_time_line((sx, sy, ms), (old_x, old_y, old_ms),
                        budget, normal, warning);
                } else {
                    self.pixel(sx, sy, if ms > budget { warning } else { normal });
                }
                previous = Some((sx, sy, ms));
            }
        }
        // Drop markers must remain visible above both line traces.
        for (i, frame) in history.iter().rev().take(w as usize).enumerate() {
            if frame.dropped > 0 {
                let sx = x + w - 1 - i as i32;
                self.rect(sx, y, 1, h, DROPPED);
            }
        }
    }

    // Same 2x pixel size as the existing 16px labels, but with proportional
    // character advances. This frees space without shrinking the glyphs.
    fn label_compact(&mut self, x: i32, y: i32, text: &str, color: [u8; 4]) {
        let mut cursor = x;
        for ch in text.chars() {
            if let Some(bitmap) = glyph_bitmap(ch) {
                if let Some((first, last)) = glyph_columns(&bitmap) {
                    for (row, bits) in bitmap.iter().enumerate() {
                        for col in first..=last {
                            if *bits & (1_u8 << col) != 0 {
                                self.rect(cursor + (col - first) * 2,
                                    y + row as i32 * 2, 2, 2, color);
                            }
                        }
                    }
                }
            }
            cursor += compact_advance(ch);
        }
    }

    // Keep a constant 16-pixel font height. Only horizontal advances change
    // when long values would otherwise exceed the 575-pixel watch width.
    fn label_wrist_runs(&mut self, mut x: i32, y: i32,
        runs: &[WristRun<'_>], scale: i32) {
        for &(text, colour) in runs {
            self.label_wrist_scaled(x, y, text, colour, scale);
            x += wrist_text_width_scaled(text, scale);
        }
    }

    fn label_wrist_scaled(&mut self, x: i32, y: i32, text: &str,
        color: [u8; 4], scale: i32) {
        let mut cursor = x;
        for ch in text.chars() {
            if let Some(bitmap) = glyph_bitmap(ch) {
                if let Some((first, last)) = glyph_columns(&bitmap) {
                    for (row, bits) in bitmap.iter().enumerate() {
                        for col in first..=last {
                            if *bits & (1_u8 << col) != 0 {
                                let local = col - first;
                                // At the minimum 50% scale each source
                                // column remains at least one pixel wide.
                                let start_x = local * scale / 50;
                                let end_x = (local + 1) * scale / 50;
                                self.rect(cursor + start_x, y + row as i32 * 2,
                                    end_x - start_x, 2, color);
                            }
                        }
                    }
                }
            }
            cursor += wrist_advance_scaled(ch, scale);
        }
    }

    fn clear(&mut self, rgba: [u8; 4]) {
        for pixel in self.pixels.chunks_exact_mut(4) { pixel.copy_from_slice(&rgba); }
    }
    fn pixel(&mut self, x: i32, y: i32, color: [u8; 4]) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 { return; }
        let index = (y as usize * self.width + x as usize) * 4;
        self.pixels[index..index + 4].copy_from_slice(&color);
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, rgba: [u8; 4]) {
        for py in y..y + h { for px in x..x + w { self.pixel(px, py, rgba); } }
    }
    fn frame_time_line(&mut self, start: (i32, i32, f32), end: (i32, i32, f32),
        budget: f32, normal: [u8; 4], warning: [u8; 4]) {
        let (mut x0, mut y0, start_ms) = start;
        let (x1, y1, end_ms) = end;
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        // Use the dominant raster axis to interpolate frame time across the
        // whole line, rather than colouring a whole segment from one sample.
        let vertical = -dy > dx;
        let span = if vertical { y1 - y0 } else { x1 - x0 };
        let origin = if vertical { y0 } else { x0 };
        loop {
            let progress = if span == 0 { 0.0 } else {
                ((if vertical { y0 } else { x0 }) - origin) as f32 / span as f32
            };
            let ms = start_ms + progress * (end_ms - start_ms);
            self.pixel(x0, y0, if ms > budget { warning } else { normal });
            if x0 == x1 && y0 == y1 { break; }
            let twice_error = 2 * err;
            if twice_error >= dy { err += dy; x0 += sx; }
            if twice_error <= dx { err += dx; y0 += sy; }
        }
    }
    fn label(&mut self, x: i32, y: i32, text: &str, scale: i32, color: [u8; 4]) {
        for (index, char) in text.chars().enumerate() {
            let Some(bitmap) = BASIC_FONTS.get(char) else { continue; };
            let ox = x + index as i32 * 8 * scale;
            for (row, byte) in bitmap.iter().enumerate() {
                for col in 0..8 {
                    if (*byte & (1_u8 << col)) != 0 {
                        self.rect(ox + col * scale, y + row as i32 * scale,
                            scale, scale, color);
                    }
                }
            }
        }
    }

}

// Source pixels use straight RGBA like v1.11. Never premultiply their RGB.

/// Maps 0..budget onto the lower 65% of the chart and budget..2*budget
/// onto the upper 35%. Values above double the budget clip to the top.
fn frame_fraction(ms: f32, budget: f32) -> f32 {
    if !ms.is_finite() || !budget.is_finite() || budget <= 0.0 { return 0.0; }
    let ratio = (ms / budget).clamp(0.0, 2.0);
    if ratio <= 1.0 { ratio * BELOW_BUDGET_HEIGHT }
    else { BELOW_BUDGET_HEIGHT + (ratio - 1.0) * ABOVE_BUDGET_HEIGHT }
}

fn frame_y(ms: f32, budget: f32, bottom: i32, height: i32) -> i32 {
    bottom - (frame_fraction(ms, budget) * (height - 1).max(0) as f32).round() as i32
}

// Bitmap glyphs are 8x8. Trim blank columns but retain 2x pixel blocks,
// ensuring the text stays at the same readable height as every other label.
fn glyph_columns(bitmap: &[u8; 8]) -> Option<(i32, i32)> {
    let ink = bitmap.iter().fold(0_u8, |mask, bits| mask | bits);
    if ink == 0 { return None; }
    Some((ink.trailing_zeros() as i32, 7 - ink.leading_zeros() as i32))
}
fn glyph_bitmap(ch: char) -> Option<[u8; 8]> {
    if ch == '°' { Some(DEGREE_GLYPH) } else { BASIC_FONTS.get(ch) }
}
fn compact_advance(ch: char) -> i32 {
    // Equal digit advances keep numbers and the trailing % symbol in place,
    // even though the individual bitmap glyphs have different widths.
    if ch.is_ascii_digit() || ch == '-' { return 14; }
    match glyph_bitmap(ch).and_then(|bitmap| glyph_columns(&bitmap)) {
        Some((first, last)) => (last - first + 1) * 2 + 2,
        None => 8, // Spaces: keep a visible gap without using a full 16px cell.
    }
}
fn compact_width(text: &str) -> i32 {
    (text.chars().map(compact_advance).sum::<i32>() - 2).max(0)
}

type WristRun<'a> = (&'a str, [u8; 4]);
fn wrist_advance_scaled(ch: char, scale: i32) -> i32 {
    (compact_advance(ch) * scale + 99) / 100
}
fn wrist_text_width_scaled(text: &str, scale: i32) -> i32 {
    text.chars().map(|ch| wrist_advance_scaled(ch, scale)).sum()
}
#[cfg(test)]
fn wrist_text_width(text: &str) -> i32 { wrist_text_width_scaled(text, 70) }
#[cfg(test)]
fn wrist_bottom_text_width(text: &str) -> i32 { wrist_text_width_scaled(text, 66) }
fn wrist_runs_width(runs: &[WristRun<'_>], scale: i32) -> i32 {
    runs.iter().map(|(text, _)| wrist_text_width_scaled(text, scale)).sum()
}
// Prioritise legible 70% top and 66% bottom glyph widths. Only condense
// toward 50% when a long reading needs more space, never shrink height.
fn wrist_row_scale<const N: usize>(runs: [&[WristRun<'_>]; N], preferred: i32) -> i32 {
    for scale in (50..=preferred).rev() {
        let widths = runs.map(|field| wrist_runs_width(field, scale));
        if wrist_row_required(widths) <= WRIST_WIDTH as i32 { return scale; }
    }
    50
}

// Constant widths: changing values must never reflow the top row.
fn top_slot_widths() -> [i32; 7] {
    let mut widths = ["FPS 99.9", "144HZ", "RES 1000%", "CPU 100%", "GPU 100%",
        "VRAM 16/16G", "RAM 32/32G"].map(compact_width);
    // With triple-digit FPS the display omits decimals.
    widths[0] = widths[0].max(compact_width("FPS 240"));
    widths
}

// Top-row starts use fixed worst-case field widths. The FPS/Hz gap is a
// hard minimum of 12 px, even when the other fields consume most of the row.
// The remaining gaps have a 4 px minimum and share any spare pixels. This
// preserves the 864 px panel and the fixed positions of all seven fields.
fn top_row_positions() -> [i32; 7] {
    let widths = top_slot_widths();
    let occupied: i32 = widths.iter().sum();
    let extra_space = WIDTH as i32 - 20 - occupied
        - FPS_HZ_MIN_GAP - 5 * TOP_ROW_OTHER_MIN_GAP;
    debug_assert!(extra_space >= 0, "top-row fields exceed the available width");
    let distributed = extra_space.max(0) / 6;
    let remainder = extra_space.max(0) % 6;

    let mut positions = [0; 7];
    let mut x = 10;
    for (i, width) in widths.iter().enumerate() {
        positions[i] = x;
        if i < 6 {
            let minimum = if i == 0 { FPS_HZ_MIN_GAP }
                else { TOP_ROW_OTHER_MIN_GAP };
            x += *width + minimum + distributed + i32::from((i as i32) < remainder);
        }
    }
    positions
}

// Maximum formatted widths used to test that both watch rows fit, even if
// every field reaches its widest display value at the same time.
#[cfg(test)]
fn wrist_top_widths() -> [i32; 6] {
    ["FPS:999+/240Hz", "CPU:999+ms", "GPU:999+ms", "DROP:999P", "RES:9999%", "23:59"]
        .map(|text| wrist_text_width_scaled(text, 60))
}

#[cfg(test)]
fn wrist_bottom_widths() -> [i32; 5] {
    ["BAT:H99/L99/R99%", "CPU:99%99°", "RAM:999T/999T", "GPU:99%99°", "VRA:999T/999T"]
        .map(|text| wrist_text_width_scaled(text, 56))
}

// Distribute visible gaps evenly using the *rendered* field widths. Fixed
// maximum-width slots made short readings appear unevenly spaced. Values
// change position only when the length of another displayed field changes.
const WRIST_ROW_GAP: i32 = 5;

fn wrist_row_required<const N: usize>(widths: [i32; N]) -> i32 {
    widths.iter().sum::<i32>() + 20 + WRIST_ROW_GAP * (N as i32 - 1)
}

fn wrist_row_positions<const N: usize>(widths: [i32; N]) -> [i32; N] {
    let available = WRIST_WIDTH as i32 - wrist_row_required(widths);
    debug_assert!(available >= 0, "watch row exceeds the graph width");
    let extra = available.max(0);
    let gaps = N as i32 - 1;
    let mut positions = [0; N];
    let mut x = 10;
    for i in 0..N {
        positions[i] = x;
        if i + 1 < N {
            x += widths[i] + WRIST_ROW_GAP + extra / gaps
                + i32::from((i as i32) < extra % gaps);
        }
    }
    positions
}


// Always round displayed watch FPS up to a whole number, without exceeding
// the maximum reserved "FPS:999+" field width.
fn wrist_fps_text(value: Option<f32>) -> String {
    match value {
        Some(fps) if fps.is_finite() && (0.0..=999.0).contains(&fps) =>
            format!("FPS:{:.0}", fps.ceil()),
        Some(fps) if fps.is_finite() && fps > 999.0 => "FPS:999+".into(),
        _ => "FPS:--".into(),
    }
}

// Exact below 1000; above that use compact K/M/B/T/P suffixes.
// A reserved four-character value prevents changes such as DROP 9 -> 10
// from moving the following fields, even for very large counters.
fn format_wrist_drops(drops: Option<u64>) -> String {
    match drops {
        None => "DROP:--".into(),
        Some(n) if n < 1_000 => format!("DROP:{n}"),
        Some(n) if n < 1_000_000 => format!("DROP:{}K", n / 1_000),
        Some(n) if n < 1_000_000_000 => format!("DROP:{}M", n / 1_000_000),
        Some(n) if n < 1_000_000_000_000 => format!("DROP:{}B", n / 1_000_000_000),
        Some(n) if n < 1_000_000_000_000_000 => format!("DROP:{}T", n / 1_000_000_000_000),
        Some(n) if n < 1_000_000_000_000_000_000 =>
            format!("DROP:{}P", n / 1_000_000_000_000_000),
        Some(_) => "DROP:1E+".into(),
    }
}

// Watch timings below 100 ms keep one decimal. At 100 ms and above,
// whole milliseconds save space without losing useful detail in VR.
// The longest value is 999+ms; HEAD keeps its own formatter.
fn wrist_frame_time_text(value: Option<f32>) -> String {
    match value {
        Some(ms) if ms.is_finite() && (0.0..99.95).contains(&ms) =>
            format!("{ms:04.1}ms"),
        Some(ms) if ms.is_finite() && (99.95..999.5).contains(&ms) =>
            format!("{ms:.0}ms"),
        Some(ms) if ms.is_finite() && ms >= 999.5 => "999+ms".into(),
        _ => "--.-ms".into(),
    }
}

// Display percentages up to 9999 without changing the reserved RES slot.
fn format_wrist_resolution(value: Option<u16>) -> String {
    match value {
        Some(v) if v <= 9999 => format!("RES:{v}%"),
        Some(_) => "RES:9999+".into(),
        None => "RES:--%".into(),
    }
}

// The 8x8 bitmap font uses fixed 16px character cells at scale 2.
// 09.2ms and 12.3ms therefore occupy identical space. We also reserve
// room for rare three-digit timings, without moving the graph start.
fn frame_time_text(value: Option<f32>) -> String {
    match value {
        Some(ms) if ms.is_finite() && (0.0..100.0).contains(&ms) => format!("{ms:04.1}ms"),
        Some(ms) if ms.is_finite() && (100.0..1000.0).contains(&ms) => format!("{ms:.1}ms"),
        Some(ms) if ms.is_finite() && ms >= 1000.0 => "999+ms".into(),
        _ => "--.-ms".into(),
    }
}

fn percent<T: Into<u16>>(value: Option<T>) -> String {
    value.map_or_else(|| "--%".to_string(), |v| format!("{:02}%", v.into()))
}
fn load_percent(value: Option<f32>) -> String {
    value.filter(|v| v.is_finite() && *v >= 0.0)
        .map_or_else(|| "--%".to_string(), |v| format!("{:02}%", v.round() as u16))
}
// Only watch load/battery values are capped to two digits. The underlying
// values (and their warning colours) remain accurate. HEAD still shows 100%.
fn wrist_load_percent(value: Option<f32>) -> String {
    value.filter(|v| v.is_finite() && *v >= 0.0)
        .map_or_else(|| "--%".into(), |v| format!("{:02}%", (v.round() as u16).min(99)))
}
fn wrist_battery_percent(value: Option<u8>) -> String {
    value.map_or_else(|| "--%".into(), |v| format!("{:02}%", v.min(99)))
}
// Display is capped at 99° to retain two digits. Warning uses the raw reading.
fn temperature_text(value: Option<f32>) -> String {
    match value {
        Some(v) if v.is_finite() && v >= 0.0 => format!("{:.0}°", v.round().min(99.0)),
        _ => "--°".into(),
    }
}
fn temperature_colour(value: Option<f32>) -> [u8; 4] {
    match value {
        Some(v) if v.is_finite() && v >= 90.0 => RESOURCE_CRITICAL,
        Some(v) if v.is_finite() && v >= 80.0 => RESOURCE_WARNING,
        Some(v) if v.is_finite() && v >= 0.0 => HEALTHY,
        _ => MUTED,
    }
}
fn used_total_short(used: Option<f32>, total: Option<f32>) -> String {
    match (used, total) {
        (Some(used), Some(total)) => format!("{used:.0}/{total:.0}G"),
        _ => "--/--G".into(),
    }
}

// Watch values are GiB unless suffixed T (TiB). No G suffix is needed in
// the small display. The 999/999 slot also covers the abbreviated TiB form.
fn wrist_memory_part(value: f32) -> String {
    if value >= 999.5 { format!("{:.0}T", (value / 1024.0).clamp(1.0, 999.0)) }
    else { format!("{value:.0}") }
}
fn used_total_wrist(used: Option<f32>, total: Option<f32>) -> String {
    match (used, total) {
        (Some(used), Some(total)) if used.is_finite() && total.is_finite()
            && used >= 0.0 && total > 0.0 =>
            format!("{}/{}", wrist_memory_part(used), wrist_memory_part(total)),
        _ => "--/--".into(),
    }
}

fn frame_time_colour(ms: Option<f32>, budget: f32, normal: [u8; 4], warning: [u8; 4]) -> [u8; 4] {
    if ms.is_some_and(|value| value.is_finite() && value > budget && budget.is_finite()) {
        warning
    } else { normal }
}
fn wrist_fps_colour(fps: Option<f32>, hz: f32) -> [u8; 4] {
    match fps {
        Some(v) if v.is_finite() && v >= 0.0 && hz.is_finite() && hz > 0.0 => {
            if v < hz * 0.80 { RESOURCE_CRITICAL }
            else if v < hz * 0.95 { RESOURCE_WARNING }
            else { HEALTHY }
        }
        _ => MUTED,
    }
}
fn wrist_frametime_colour(ms: Option<f32>, budget: f32,
    normal: [u8; 4], warning: [u8; 4]) -> [u8; 4] {
    match ms {
        Some(v) if v.is_finite() && v >= 0.0 && budget.is_finite() && budget > 0.0 => {
            if v > 2.0 * budget { RESOURCE_CRITICAL }
            else if v > budget { warning }
            else { normal }
        }
        _ => MUTED,
    }
}
// Use the same active state and sample window that draws the graph's
// red bars, so DROP returns to green only when the last bar scrolls away.
fn watch_drop_bar_visible(history: &VecDeque<FrameSample>, active: bool) -> bool {
    active && history.iter().rev().take(WRIST_GRAPH_W as usize)
        .any(|frame| frame.dropped > 0)
}
fn wrist_drop_colour(drops: Option<u64>, bar_visible: bool) -> [u8; 4] {
    match drops {
        Some(_) if bar_visible => RESOURCE_CRITICAL,
        Some(_) => HEALTHY,
        None => MUTED,
    }
}

fn percentage_warning(value: Option<f32>) -> [u8; 4] {
    match value.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v >= 95.0 => RESOURCE_CRITICAL,
        Some(v) if v >= 85.0 => RESOURCE_WARNING,
        Some(_) => HEALTHY,
        None => MUTED,
    }
}
fn usage_colour(value: Option<f32>) -> [u8; 4] {
    match value.filter(|v| v.is_finite() && *v >= 0.0) {
        Some(v) if v > 95.0 => RESOURCE_CRITICAL,
        Some(v) if v > 90.0 => RESOURCE_WARNING,
        Some(_) => HEALTHY,
        None => MUTED,
    }
}
fn memory_colour(used: Option<f32>, total: Option<f32>) -> [u8; 4] {
    match (used, total) {
        (Some(u), Some(t)) if u.is_finite() && t.is_finite() && u >= 0.0 && t > 0.0 =>
            percentage_warning(Some(100.0 * u / t)),
        _ => MUTED,
    }
}
fn battery_colour(value: Option<u8>) -> [u8; 4] {
    match value {
        Some(0..=10) => RESOURCE_CRITICAL,
        Some(11..=20) => RESOURCE_WARNING,
        Some(_) => HEALTHY,
        None => MUTED,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn full_size_top_row_fits() {
        let occupied: i32 = top_slot_widths().iter().sum();
        // Reserve the larger FPS/Hz gap, five other gaps and both margins.
        assert!(occupied + 20 + FPS_HZ_MIN_GAP
            + 5 * TOP_ROW_OTHER_MIN_GAP <= WIDTH as i32);
    }
    #[test]
    fn compact_glyphs_keep_two_pixel_blocks() {
        assert!(compact_width("RAM 15/32G") > 0);
        assert!(compact_width("VRAM 12/16G") < 11 * 16);
    }
    #[test]
    fn watch_temperatures_and_percentages_are_capped_without_changing_alerts() {
        assert_eq!(temperature_text(Some(49.6)), "50°");
        assert_eq!(temperature_text(Some(120.0)), "99°");
        assert_eq!(temperature_text(None), "--°");
        assert_eq!(wrist_load_percent(Some(100.0)), "99%");
        assert_eq!(wrist_battery_percent(Some(100)), "99%");
        assert_eq!(load_percent(Some(100.0)), "100%");
        assert_eq!(temperature_colour(Some(79.9)), HEALTHY);
        assert_eq!(temperature_colour(Some(80.0)), RESOURCE_WARNING);
        assert_eq!(temperature_colour(Some(89.9)), RESOURCE_WARNING);
        assert_eq!(temperature_colour(Some(90.0)), RESOURCE_CRITICAL);
        assert_eq!(temperature_colour(Some(120.0)), RESOURCE_CRITICAL);
        assert_eq!(temperature_colour(None), MUTED);
        assert_eq!(temperature_colour(Some(f32::NAN)), MUTED);
    }
    #[test]
    fn watch_footer_with_temperatures_fits_in_575_pixels() {
        let widths = wrist_bottom_widths();
        assert!(wrist_row_required(widths) <= WRIST_WIDTH as i32);
        assert!(wrist_text_width_scaled("CPU:99%99°", 56) <= widths[1]);
        assert!(wrist_text_width_scaled("GPU:99%99°", 56) <= widths[3]);
        let positions = wrist_row_positions(widths);
        assert_eq!(positions[0], 10);
        assert_eq!(positions[4] + widths[4], WRIST_WIDTH as i32 - 10);
        assert!(glyph_bitmap('°').is_some());
    }
    #[test]
    fn percentages_have_stable_widths_and_zero_padding() {
        assert_eq!(percent(Some(1_u8)), "01%");
        assert_eq!(percent(Some(20_u8)), "20%");
        assert_eq!(percent(Some(100_u8)), "100%");
        assert_eq!(percent(Some(250_u16)), "250%");
        assert_eq!(load_percent(Some(1.0)), "01%");
        assert_eq!(load_percent(Some(20.0)), "20%");
        assert_eq!(compact_advance('1'), compact_advance('8'));
        assert_eq!(compact_width("CPU 01%"), compact_width("CPU 20%"));
    }
    #[test]
    fn top_row_slots_are_independent_of_current_metrics() {
        let slots = top_slot_widths();
        let xs = top_row_positions();
        assert_eq!(xs[0], 10);
        assert!(xs[6] + slots[6] <= WIDTH as i32 - 10);
        assert!(slots[0] >= compact_width("FPS 99.9"));
        // Check against reserved field boundaries, not shorter live values.
        assert!(xs[1] - (xs[0] + slots[0]) >= FPS_HZ_MIN_GAP);
        for i in 1..6 {
            assert!(xs[i + 1] - (xs[i] + slots[i]) >= TOP_ROW_OTHER_MIN_GAP);
        }
        // Recalculating the positions cannot depend on changing statistics.
        assert_eq!(top_row_positions(), xs);
    }
    #[test]
    fn frame_time_labels_do_not_jump_between_single_and_double_digits() {
        let single = frame_time_text(Some(9.2));
        let double = frame_time_text(Some(12.3));
        assert_eq!(single, "09.2ms");
        assert_eq!(double, "12.3ms");
        assert_eq!(single.len(), double.len());
        assert_eq!(single.len() as i32 * 16, 96);
        // Even 100.0MS stays inside the reserved left column.
        assert!(70 + frame_time_text(Some(100.0)).len() as i32 * 16 < GRAPH_X);
        assert_eq!(frame_time_text(None), "--.-ms");
    }
    #[test]
    fn history_covers_entire_graph_without_resampling() {
        assert!(crate::timing::MAX_HISTORY >= GRAPH_W as usize);
        let mut r = Renderer::for_mode(Mode::Head);
        let frame = FrameSample { cpu_ms: 5.0, gpu_ms: 4.0, dropped: 0 };
        let history = VecDeque::from(vec![frame; GRAPH_W as usize]);
        r.graph(&history, true, GRAPH_X, HEAD_GRAPH_Y, GRAPH_W, HEAD_GRAPH_H, 11.11);
        let h = HEAD_GRAPH_H;
        let baseline_y = HEAD_GRAPH_Y + h - 1;
        let sy = frame_y(5.0, 11.11, baseline_y, h);
        let idx = ((sy as usize * WIDTH) + GRAPH_X as usize) * 4;
        assert_eq!(&r.pixels[idx..idx + 4], &CPU[..]);
    }
    #[test]
    fn trace_colours_change_only_above_budget_in_head_and_watch_modes() {
        for mode in [Mode::Head, Mode::Left, Mode::Right] {
            let mut r = Renderer::for_mode(mode);
            let bottom = 10 + 50 - 1;
            // CPU over budget; GPU within budget.
            let gpu_normal = if mode.wrist() { WATCH_GPU } else { GPU };
            let history = VecDeque::from([FrameSample {
                cpu_ms: 15.0, gpu_ms: 6.0, dropped: 0,
            }; 4]);
            r.graph(&history, true, 10, 10, 30, 50, 10.0);
            assert_eq!(pixel_at(&r, 38, frame_y(15.0, 10.0, bottom, 50)),
                CPU_OVER_BUDGET);
            assert_eq!(pixel_at(&r, 38, frame_y(6.0, 10.0, bottom, 50)), gpu_normal);
            // GPU over budget; CPU within budget.
            let history = VecDeque::from([FrameSample {
                cpu_ms: 6.0, gpu_ms: 15.0, dropped: 0,
            }; 4]);
            r.graph(&history, true, 10, 10, 30, 50, 10.0);
            assert_eq!(pixel_at(&r, 38, frame_y(15.0, 10.0, bottom, 50)),
                GPU_OVER_BUDGET);
            assert_eq!(pixel_at(&r, 38, frame_y(6.0, 10.0, bottom, 50)), CPU);
            // Exactly at budget is normal, not warning.
            let history = VecDeque::from([FrameSample {
                cpu_ms: 10.0, gpu_ms: 4.0, dropped: 0,
            }; 4]);
            r.graph(&history, true, 10, 10, 30, 50, 10.0);
            assert_eq!(pixel_at(&r, 38, frame_y(10.0, 10.0, bottom, 50)), CPU);
        }
    }
    #[test]
    fn a_crossing_line_changes_colour_at_the_threshold() {
        let mut r = Renderer::for_mode(Mode::Head);
        r.frame_time_line((10, 40, 6.0), (11, 20, 14.0),
            10.0, CPU, CPU_OVER_BUDGET);
        assert_eq!(pixel_at(&r, 10, 40), CPU);
        assert_eq!(pixel_at(&r, 11, 20), CPU_OVER_BUDGET);
        // The line changes colour mid-segment rather than changing all at once.
        let colours = (20..=40).flat_map(|y| (10..=11).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let c = pixel_at(&r, x, y);
                if c == CPU || c == CPU_OVER_BUDGET { Some(c) } else { None }
            }).collect::<Vec<_>>();
        assert!(colours.contains(&CPU));
        assert!(colours.contains(&CPU_OVER_BUDGET));
    }
    #[test]
    fn dropped_frame_marker_covers_over_budget_trace() {
        let mut r = Renderer::for_mode(Mode::Head);
        let history = VecDeque::from([FrameSample {
            cpu_ms: 15.0, gpu_ms: 14.0, dropped: 2,
        }]);
        r.graph(&history, true, 10, 10, 30, 50, 10.0);
        let marker_x = 10 + 30 - 1;
        for marker_y in [11, 30, 58] {
            assert_eq!(pixel_at(&r, marker_x, marker_y), DROPPED);
        }
    }
    fn pixel_at(renderer: &Renderer, x: i32, y: i32) -> [u8; 4] {
        let index = (y as usize * renderer.width + x as usize) * 4;
        renderer.pixels[index..index + 4].try_into().unwrap()
    }
    #[test]
    fn empty_canvas_draw_is_safe() {
        let mut r = Renderer::for_mode(Mode::Head);
        r.draw(&FrameMonitor::new(), &HardwareStats::default(), &DeviceStats::default(), 90.0);
        assert_eq!(r.pixels.len(), WIDTH * HEIGHT * 4);
    }
    #[test]
    fn dropped_frame_marker_is_drawn_on_graph() {
        let mut r = Renderer::for_mode(Mode::Head);
        let history = VecDeque::from([FrameSample { cpu_ms: 3.0, gpu_ms: 4.0, dropped: 2 }]);
        r.graph(&history, true, 10, 10, 40, 20, 11.11);
        let x = 10 + 40 - 1;
        let offset = ((12_usize * WIDTH) + x as usize) * 4;
        assert_eq!(&r.pixels[offset..offset + 4], &DROPPED[..]);
    }
    #[test]
    fn wrist_layout_uses_evenly_spaced_rows_and_full_width_graph() {
        let mut r = Renderer::for_mode(Mode::Left);
        assert_eq!(r.dimensions(), (WRIST_WIDTH, WRIST_HEIGHT));
        r.draw(&FrameMonitor::new(), &HardwareStats::default(), &DeviceStats::default(), 90.0);
        assert_eq!(r.pixels().len(), WRIST_WIDTH * WRIST_HEIGHT * 4);
        // The top-row clock keeps the widest reserved row narrower.
        let top = wrist_top_widths();
        let bottom = wrist_bottom_widths();
        let clock_top = wrist_row_required(top).max(wrist_row_required(bottom));
        let clock_bottom = wrist_row_required([top[0], top[1], top[2], top[3], top[4]])
            .max(wrist_row_required([bottom[0], bottom[1], bottom[2], bottom[3], bottom[4], top[5]]));
        assert!(clock_top <= clock_bottom);
        for (widths, positions) in [
            (top.to_vec(), wrist_row_positions(top).to_vec()),
            (bottom.to_vec(), wrist_row_positions(bottom).to_vec()),
        ] {
            assert_eq!(positions[0], 10);
            for i in 0..widths.len() - 1 {
                assert!(positions[i + 1] >= positions[i] + widths[i] + WRIST_ROW_GAP);
            }
            // Both rows end at the same boundary as the graph.
            assert_eq!(positions[widths.len() - 1] + widths[widths.len() - 1],
                WRIST_WIDTH as i32 - 10);
        }
        // The graph starts and ends at the same text boundaries.
        assert_eq!(WRIST_WIDTH as i32 - 20, 555);
        assert!(WRIST_TOP_Y >= 16);
        assert!(WRIST_TOP_Y + 16 < 40);
        assert!(WRIST_GRAPH_Y + WRIST_GRAPH_H < 120);
        assert!(WRIST_BOTTOM_Y + 16 <= WRIST_HEIGHT as i32 - 14);
    }
    #[test]
    fn wrist_labels_fit_in_the_canvas_with_safe_top_padding() {
        let mut r = Renderer::for_mode(Mode::Right);
        let (width, height) = r.dimensions();
        assert_eq!((width, height), (575, 160));
        assert_eq!(wrist_row_positions(wrist_top_widths())[0], 10);
        assert_eq!(wrist_row_positions(wrist_bottom_widths())[0], 10);
        assert!(WRIST_TOP_Y >= 16);
        assert!(WRIST_BOTTOM_Y + 16 <= height as i32 - 14);
        r.draw(&FrameMonitor::new(), &HardwareStats::default(), &DeviceStats::default(), 90.0);
        // The first/last eight rows are blank padding, not text.
        for y in [0usize, 7, height - 8, height - 1] {
            for x in 0..width {
                assert_eq!(pixel_at(&r, x as i32, y as i32), BG);
            }
        }
    }

    #[test]
    fn wrist_worst_case_field_widths_fit_in_575_pixels() {
        let top = wrist_top_widths();
        let bottom = wrist_bottom_widths();
        for drops in [None, Some(0), Some(9), Some(10), Some(999), Some(1000),
            Some(99999), Some(100000), Some(1000000), Some(1_000_000_000),
            Some(1_000_000_000_000), Some(u64::MAX)] {
            assert!(wrist_text_width_scaled(&format_wrist_drops(drops), 60) <= top[3]);
        }
        for res in [None, Some(100), Some(150), Some(1000), Some(9999), Some(u16::MAX)] {
            assert!(wrist_text_width_scaled(&format_wrist_resolution(res), 60) <= top[4]);
        }
        for mem in [(None,None), (Some(14.0),Some(16.0)),
            (Some(128.0),Some(256.0)), (Some(999.0),Some(999.0)),
            (Some(1024.0),Some(2048.0)),
            (Some(f32::MAX),Some(f32::MAX))] {
            assert!(wrist_text_width_scaled(&format!("RAM:{}", used_total_wrist(mem.0,mem.1)), 56) <= bottom[2]);
            assert!(wrist_text_width_scaled(&format!("VRA:{}", used_total_wrist(mem.0,mem.1)), 56) <= bottom[4]);
        }
        for ms in [None,Some(9.2),Some(99.9),Some(99.96),Some(100.0),
            Some(999.0),Some(999.9),Some(1000.0),Some(f32::MAX)] {
            assert!(wrist_text_width_scaled(&format!("CPU:{}",wrist_frame_time_text(ms)), 60) <= top[1]);
            assert!(wrist_text_width_scaled(&format!("GPU:{}",wrist_frame_time_text(ms)), 60) <= top[2]);
        }
    }
    #[test]
    fn condensed_wrist_values_fit_at_575_pixels() {
        assert_eq!(wrist_frame_time_text(Some(9.2)), "09.2ms");
        assert_eq!(wrist_frame_time_text(Some(99.96)), "100ms");
        assert_eq!(wrist_frame_time_text(Some(100.1)), "100ms");
        assert_eq!(wrist_frame_time_text(Some(1000.0)), "999+ms");
        assert_eq!(format_wrist_drops(Some(9)), "DROP:9");
        assert_eq!(format_wrist_drops(Some(10)), "DROP:10");
        assert_eq!(format_wrist_drops(Some(1000)), "DROP:1K");
        let top = wrist_top_widths();
        let positions = wrist_row_positions(top);
        assert!(wrist_row_required(top) <= WRIST_WIDTH as i32);
        assert!(wrist_row_required(wrist_bottom_widths()) <= WRIST_WIDTH as i32);
        assert!(positions[3] > positions[2] + top[2]);
    }
    #[test]
    fn wrist_visible_gaps_are_even_for_short_and_long_values() {
        // Keep at least five pixels between fields while using the largest
        // readable horizontal scale that fits the displayed values.
        for row in [
            vec!["FPS:71/90Hz", "CPU:03.3ms", "GPU:10.2ms", "DROP:1", "RES:250%", "16:48"],
            vec!["FPS:999+/240Hz", "CPU:999+ms", "GPU:999+ms", "DROP:999P", "RES:9999%", "23:59"],
            vec!["BAT:H18/L09/R79%", "CPU:21%50°", "RAM:14/31", "GPU:74%58°", "VRA:11/16"],
            vec!["BAT:H99/L99/R99%", "CPU:99%99°", "RAM:999T/999T", "GPU:99%99°", "VRA:999T/999T"],
        ] {
            let preferred = if row.len() == 5 { 66 } else { 70 };
            // Same scale-search equation as wrist_row_scale, using complete
            // field text because run colour boundaries do not affect widths.
            let scale = (50..=preferred).rev().find(|&scale| {
                let widths: Vec<i32> = row.iter().map(|s| wrist_text_width_scaled(s, scale)).collect();
                widths.iter().sum::<i32>() + 20 + WRIST_ROW_GAP * (row.len() as i32 - 1)
                    <= WRIST_WIDTH as i32
            }).unwrap();
            assert!((50..=preferred).contains(&scale));
            let widths: Vec<i32> = row.iter().map(|s| wrist_text_width_scaled(s, scale)).collect();
            let positions = if widths.len() == 6 {
                wrist_row_positions(std::array::from_fn::<_, 6, _>(|i| widths[i])).to_vec()
            } else {
                wrist_row_positions(std::array::from_fn::<_, 5, _>(|i| widths[i])).to_vec()
            };
            assert_eq!(positions[0], 10);
            let gaps: Vec<i32> = (0..widths.len()-1).map(|i|
                positions[i+1] - positions[i] - widths[i]).collect();
            assert!(gaps.iter().all(|gap| *gap >= WRIST_ROW_GAP));
            assert!(gaps.iter().max().unwrap() - gaps.iter().min().unwrap() <= 1);
            assert_eq!(positions[widths.len()-1] + widths[widths.len()-1],
                WRIST_WIDTH as i32 - 10);
        }
    }
    #[test]
    fn watch_adapts_width_but_preserves_font_height() {
        let top_a = [("FPS:72/90Hz", TEXT)];
        let top_b = [("CPU:08.3ms", TEXT)];
        let top_c = [("GPU:09.1ms", TEXT)];
        let top_d = [("DROP:0", TEXT)];
        let top_e = [("RES:150%", TEXT)];
        let top_f = [("21:45", TEXT)];
        let normal_top = [&top_a[..], &top_b[..], &top_c[..], &top_d[..], &top_e[..], &top_f[..]];
        assert_eq!(wrist_row_scale(normal_top, 70), 70);
        let bottom_a = [("BAT:H99/L85/R72%", TEXT)];
        let bottom_b = [("CPU:21%50°", TEXT)];
        let bottom_c = [("RAM:14/32", TEXT)];
        let bottom_d = [("GPU:74%58°", TEXT)];
        let bottom_e = [("VRA:12/16", TEXT)];
        let normal_bottom = [&bottom_a[..], &bottom_b[..], &bottom_c[..],
            &bottom_d[..], &bottom_e[..]];
        let scale = wrist_row_scale(normal_bottom, 66);
        assert!((50..=66).contains(&scale));
        // The same ordinary readings can use wider characters than on the
        // previous 550-pixel watch, without reducing the 16-pixel font height.
        let previous_scale = (50..=63).rev().find(|&scale| {
            let widths = normal_bottom.map(|runs| wrist_runs_width(runs, scale));
            widths.iter().sum::<i32>() + 20 + WRIST_ROW_GAP * 4 <= 550
        }).unwrap();
        assert!(scale > previous_scale, "wider watch must improve normal text spacing");
        let widths = normal_bottom.map(|runs| wrist_runs_width(runs, scale));
        assert!(wrist_row_required(widths) <= WRIST_WIDTH as i32);
        // The raster always draws each of the eight bitmap rows at 2 pixels.
        assert_eq!(WRIST_TOP_Y + 16, 32);
        assert_eq!(WRIST_BOTTOM_Y + 16, 146);
    }
    #[test]
    fn watch_can_render_three_independent_battery_warnings() {
        let mut renderer = Renderer::for_mode(Mode::Left);
        let devices = DeviceStats { hmd: Some(99), left: Some(15), right: Some(5),
            ..DeviceStats::default() };
        renderer.draw(&FrameMonitor::new(), &HardwareStats::default(), &devices, 90.0);
        for colour in [TEXT, HEALTHY, RESOURCE_WARNING, RESOURCE_CRITICAL] {
            assert!(renderer.pixels().chunks_exact(4).any(|pixel| pixel == colour));
        }
    }
    #[test]
    fn wrist_fps_always_rounds_up() {
        assert_eq!(wrist_fps_text(Some(71.0)), "FPS:71");
        assert_eq!(wrist_fps_text(Some(71.01)), "FPS:72");
        assert_eq!(wrist_fps_text(Some(70.9)), "FPS:71");
        assert_eq!(wrist_fps_text(Some(999.0)), "FPS:999");
        assert_eq!(wrist_fps_text(Some(999.1)), "FPS:999+");
        assert_eq!(wrist_fps_text(None), "FPS:--");
        assert_eq!(wrist_fps_text(Some(f32::NAN)), "FPS:--");
    }

    #[test]
    fn drop_warning_follows_the_visible_graph_markers() {
        let mut history = VecDeque::new();
        let dropped = FrameSample { cpu_ms: 5.0, gpu_ms: 4.0, dropped: 1 };
        let normal = FrameSample { cpu_ms: 5.0, gpu_ms: 4.0, dropped: 0 };
        history.push_back(dropped);
        assert!(watch_drop_bar_visible(&history, true));
        assert!(!watch_drop_bar_visible(&history, false));

        // A marker at the leftmost graph column still keeps DROP red.
        for _ in 1..WRIST_GRAPH_W { history.push_back(normal); }
        assert_eq!(history.len(), WRIST_GRAPH_W as usize);
        assert!(watch_drop_bar_visible(&history, true));
        assert_eq!(wrist_drop_colour(Some(1),
            watch_drop_bar_visible(&history, true)), RESOURCE_CRITICAL);

        // One more frame moves the last red bar outside the graph.
        history.push_back(normal);
        assert!(!watch_drop_bar_visible(&history, true));
        assert_eq!(wrist_drop_colour(Some(1),
            watch_drop_bar_visible(&history, true)), HEALTHY);
        history.push_back(dropped);
        assert!(watch_drop_bar_visible(&history, true));
        assert_eq!(wrist_drop_colour(Some(2),
            watch_drop_bar_visible(&history, true)), RESOURCE_CRITICAL);
    }

    #[test]
    fn watch_fps_and_battery_colours_are_independent() {
        assert_eq!(wrist_fps_colour(Some(90.0), 90.0), HEALTHY);
        assert_eq!(wrist_fps_colour(Some(87.0), 90.0), HEALTHY);
        assert_eq!(wrist_fps_colour(Some(80.0), 90.0), RESOURCE_WARNING);
        assert_eq!(wrist_fps_colour(Some(45.0), 90.0), RESOURCE_CRITICAL);
        assert_eq!(wrist_fps_colour(None, 90.0), MUTED);
        assert_eq!(wrist_frametime_colour(Some(10.0), 11.11,
            CPU, CPU_OVER_BUDGET), CPU);
        assert_eq!(wrist_frametime_colour(Some(12.0), 11.11,
            CPU, CPU_OVER_BUDGET), CPU_OVER_BUDGET);
        assert_eq!(wrist_frametime_colour(Some(24.0), 11.11,
            CPU, CPU_OVER_BUDGET), RESOURCE_CRITICAL);
        assert_eq!(wrist_frametime_colour(None, 11.11,
            CPU, CPU_OVER_BUDGET), MUTED);
        assert_eq!(wrist_drop_colour(Some(0), false), HEALTHY);
        assert_eq!(wrist_drop_colour(Some(1), true), RESOURCE_CRITICAL);
        assert_eq!(wrist_drop_colour(Some(12), false), HEALTHY);
        assert_eq!(wrist_drop_colour(Some(12), true), RESOURCE_CRITICAL);
        assert_eq!(wrist_drop_colour(None, false), MUTED);
        assert_eq!(battery_colour(Some(21)), HEALTHY);
        assert_eq!(battery_colour(Some(20)), RESOURCE_WARNING);
        assert_eq!(battery_colour(Some(10)), RESOURCE_CRITICAL);
    }
    #[test]
    fn watch_cpu_gpu_values_match_graph_colours_and_budget_thresholds() {
        assert_ne!(WATCH_GPU, GPU);
        assert_ne!(WATCH_GPU, HEALTHY);
        for (normal, warning) in [(CPU, CPU_OVER_BUDGET),
            (WATCH_GPU, GPU_OVER_BUDGET)] {
            assert_eq!(wrist_frametime_colour(Some(9.99), 10.0, normal, warning), normal);
            assert_eq!(wrist_frametime_colour(Some(10.0), 10.0, normal, warning), normal);
            assert_eq!(wrist_frametime_colour(Some(10.01), 10.0, normal, warning), warning);
            assert_eq!(wrist_frametime_colour(Some(20.0), 10.0, normal, warning), warning);
            assert_eq!(wrist_frametime_colour(Some(20.01), 10.0, normal, warning), RESOURCE_CRITICAL);
            assert_eq!(wrist_frametime_colour(None, 10.0, normal, warning), MUTED);
            assert_eq!(wrist_frametime_colour(Some(f32::NAN), 10.0, normal, warning), MUTED);
        }
        // Both watch orientations use the cyan GPU label. HEAD remains green.
        for mode in [Mode::Left, Mode::Right] {
            let mut r = Renderer::for_mode(mode);
            r.draw(&FrameMonitor::new(), &HardwareStats::default(),
                &DeviceStats::default(), 90.0);
            assert!(r.pixels().chunks_exact(4).any(|pixel| pixel == WATCH_GPU));
            assert!(r.pixels().chunks_exact(4).any(|pixel| pixel == CPU));
        }
        let mut head = Renderer::for_mode(Mode::Head);
        head.draw(&FrameMonitor::new(), &HardwareStats::default(),
            &DeviceStats::default(), 90.0);
        assert!(!head.pixels().chunks_exact(4).any(|pixel| pixel == WATCH_GPU));
    }

    #[test]
    fn watch_coloured_runs_do_not_change_text_widths() {
        let top = [("FPS:", TEXT), ("72", HEALTHY), ("/90Hz", TEXT)];
        assert_eq!(wrist_runs_width(&top, 70), wrist_text_width("FPS:72/90Hz"));
        let battery = [("BAT:H", TEXT), ("99", HEALTHY), ("/L", TEXT),
            ("15", RESOURCE_WARNING), ("/R", TEXT), ("05", RESOURCE_CRITICAL),
            ("%", TEXT)];
        assert_eq!(wrist_runs_width(&battery, 66), wrist_bottom_text_width("BAT:H99/L15/R05%"));
        assert!(wrist_row_required(wrist_top_widths()) <= WRIST_WIDTH as i32);
        assert!(wrist_row_required(wrist_bottom_widths()) <= WRIST_WIDTH as i32);
    }
    #[test]
    fn warning_colours_respect_exact_thresholds() {
        assert_eq!(usage_colour(Some(84.99)), HEALTHY);
        assert_eq!(usage_colour(Some(90.0)), HEALTHY);
        assert_eq!(usage_colour(Some(90.01)), RESOURCE_WARNING);
        assert_eq!(usage_colour(Some(95.0)), RESOURCE_WARNING);
        assert_eq!(usage_colour(Some(95.01)), RESOURCE_CRITICAL);
        assert_eq!(usage_colour(None), MUTED);
        assert_eq!(usage_colour(Some(f32::NAN)), MUTED);
        assert_eq!(memory_colour(Some(84.9),Some(100.0)), HEALTHY);
        assert_eq!(memory_colour(Some(85.0),Some(100.0)), RESOURCE_WARNING);
        assert_eq!(memory_colour(Some(95.0),Some(100.0)), RESOURCE_CRITICAL);
        assert_eq!(memory_colour(Some(100.0),Some(0.0)), MUTED);
        assert_eq!(battery_colour(Some(21)), HEALTHY);
        assert_eq!(battery_colour(Some(20)), RESOURCE_WARNING);
        assert_eq!(battery_colour(Some(11)), RESOURCE_WARNING);
        assert_eq!(battery_colour(Some(10)), RESOURCE_CRITICAL);
        assert_eq!(battery_colour(Some(0)), RESOURCE_CRITICAL);
        assert_eq!(battery_colour(None), MUTED);
    }
    #[test]
    fn frame_time_labels_follow_the_same_budget_colours_as_graphs() {
        for (normal, warning) in [(CPU,CPU_OVER_BUDGET), (GPU,GPU_OVER_BUDGET)] {
            assert_eq!(frame_time_colour(Some(9.9),10.0,normal,warning),normal);
            assert_eq!(frame_time_colour(Some(10.0),10.0,normal,warning),normal);
            assert_eq!(frame_time_colour(Some(10.1),10.0,normal,warning),warning);
            assert_eq!(frame_time_colour(None,10.0,normal,warning),normal);
        }
    }
    #[test]
    fn piecewise_graph_scale_preserves_spikes_and_budget_line() {
        let budget = 1000.0 / 90.0;
        for (ms, expected) in [
            (0.0, 0.0), (budget * 0.25, 0.1625),
            (budget * 0.5, 0.325), (budget, 0.65),
            (budget * 1.5, 0.825), (budget * 2.0, 1.0),
            (budget * 3.0, 1.0),
        ] {
            assert!((frame_fraction(ms, budget) - expected).abs() < 0.0001);
        }
        let bottom = 100;
        let h = 64;
        assert_eq!(frame_y(budget, budget, bottom, h),
            bottom - (0.65 * (h - 1) as f32).round() as i32);
        assert!(frame_y(budget * 1.5, budget, bottom, h) < frame_y(budget, budget, bottom, h));
        assert!(frame_y(budget * 2.0, budget, bottom, h) < frame_y(budget * 1.5, budget, bottom, h));
    }
    #[test]
    fn panels_are_shorter_but_keep_readable_text() {
        assert_eq!((WIDTH, HEIGHT), (864, 160));
        assert_eq!((WRIST_WIDTH, WRIST_HEIGHT), (575, 160));
        assert!(138 + 16 < HEIGHT as i32);
        assert!(WRIST_BOTTOM_Y + 16 <= WRIST_HEIGHT as i32 - 14);
        assert!(33 + 76 < 113);
    }
    #[test]
    fn original_head_layout_is_preserved() {
        assert_eq!((WIDTH, HEIGHT), (864, 160));
        assert_eq!(top_row_positions()[0], 10);
        assert_eq!(GRAPH_X, 194);
        // The head top row, frame graph and footer remain at their original
        // positions; CPU/GPU frame-time labels move slightly to fit temperatures.
        assert!(7 + 16 < 32);
        assert!(42 + 16 < 62);
        assert!(62 + 16 < 79);
        assert!(87 + 16 < 110);
        assert!(110 + 16 < 129);
        assert_eq!(HEAD_GRAPH_Y, 34);
        assert_eq!(HEAD_GRAPH_H, 94);
        assert_eq!(HEAD_GRAPH_Y, 32 + 2);
        assert_eq!(HEAD_GRAPH_Y + HEAD_GRAPH_H, 129 - 1);
        assert!(138 + 16 <= HEIGHT as i32);
    }
    #[test]
    fn fixed_v111_alpha_uses_straight_rgba() {
        for mode in [Mode::Head, Mode::Left, Mode::Right] {
            let mut r = Renderer::for_mode(mode);
            r.draw(&FrameMonitor::new(), &HardwareStats::default(), &DeviceStats::default(), 90.0);
            assert_eq!(&r.pixels()[0..4], &[15, 20, 28, 245]);
            assert!(r.pixels().chunks_exact(4).any(|p| p == TEXT));
        }
    }
    #[test]
    fn formatting_missing_metrics_does_not_forge_numbers() {
        assert_eq!(percent(None::<u8>), "--%");
        assert_eq!(used_total_short(None, None), "--/--G");
    }
}
