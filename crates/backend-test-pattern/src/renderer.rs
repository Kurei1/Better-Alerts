use alert_backend_abi::OverlaySpec;
use std::f32::consts::TAU;

pub const DEFAULT_ALERT_DURATION_SECS: f32 = 4.5;
pub const AUDIO_SAMPLE_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u32 = 2;

/// Software animated premultiplied-RGBA alert renderer + chime audio synthesizer.
pub struct TestPatternRenderer {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub playing: bool,
    pub loop_playback: bool,
    pub elapsed_secs: f32,
    pub duration_secs: f32,
    pub volume: f32,
    pub overlay: OverlaySpec,
    pub accent_rgb: [u8; 3],
    audio_sample_cursor: u64,
    total_audio_samples: u64,
}

impl TestPatternRenderer {
    pub fn new(width: u32, height: u32) -> Self {
        let len = (width as usize) * (height as usize) * 4;
        Self {
            width,
            height,
            rgba: vec![0; len],
            playing: false,
            loop_playback: false,
            elapsed_secs: 0.0,
            duration_secs: DEFAULT_ALERT_DURATION_SECS,
            volume: 0.85,
            overlay: OverlaySpec::default(),
            accent_rgb: [0x00, 0xFF, 0xAA],
            audio_sample_cursor: 0,
            total_audio_samples: (AUDIO_SAMPLE_RATE as f32 * 1.4) as u64,
        }
    }

    pub fn start(&mut self, overlay: OverlaySpec, loop_playback: bool) {
        self.accent_rgb = parse_hex_color(
            overlay
                .accent_color
                .as_deref()
                .unwrap_or("#00FFAA"),
        );
        self.overlay = overlay;
        self.playing = true;
        self.loop_playback = loop_playback;
        self.elapsed_secs = 0.0;
        self.audio_sample_cursor = 0;
        self.render_frame();
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.elapsed_secs = 0.0;
        self.rgba.fill(0);
    }

    pub fn tick(&mut self, delta_ns: u64) -> bool {
        if !self.playing {
            return false;
        }
        let dt = (delta_ns as f32) / 1_000_000_000.0;
        self.elapsed_secs += dt.clamp(0.0, 0.25);

        if self.elapsed_secs >= self.duration_secs {
            if self.loop_playback {
                self.elapsed_secs %= self.duration_secs;
                self.audio_sample_cursor = 0;
            } else {
                self.stop();
                return true;
            }
        }

        self.render_frame();
        true
    }

    /// Generates stereo float32 chime samples into `out` and returns frames written.
    pub fn pull_audio(&mut self, out: &mut [f32], max_frames: u32) -> u32 {
        if !self.playing || self.audio_sample_cursor >= self.total_audio_samples {
            return 0;
        }

        let remaining = self.total_audio_samples - self.audio_sample_cursor;
        let frames = (max_frames as u64).min(remaining) as usize;
        let available_frames = out.len() / 2;
        let frames = frames.min(available_frames);
        if frames == 0 {
            return 0;
        }

        // Major 9th ascending chime notes: C5, E5, G5, D6
        let notes = [523.25_f32, 659.25, 783.99, 1174.66];
        let sr = AUDIO_SAMPLE_RATE as f32;
        let vol = self.volume.clamp(0.0, 1.0) * 0.28;

        for i in 0..frames {
            let idx = self.audio_sample_cursor + i as u64;
            let t = idx as f32 / sr;
            let mut sample = 0.0_f32;
            for (n_idx, &freq) in notes.iter().enumerate() {
                let onset = n_idx as f32 * 0.09;
                if t >= onset {
                    let local_t = t - onset;
                    let env = (local_t * 40.0).min(1.0) * (-local_t * 4.5).exp();
                    sample += (TAU * freq * local_t).sin() * env * 0.45;
                    sample += (TAU * (freq * 2.0) * local_t).sin() * env * 0.12;
                }
            }
            let out_s = (sample * vol).clamp(-0.95, 0.95);
            out[i * 2] = out_s;
            out[i * 2 + 1] = out_s;
        }

        self.audio_sample_cursor += frames as u64;
        frames as u32
    }

    fn render_frame(&mut self) {
        self.rgba.fill(0);

        let w = self.width as i32;
        let h = self.height as i32;
        if w < 16 || h < 16 {
            return;
        }

        // Smooth fade-in (0.3s) and fade-out (0.45s)
        let fade_in = (self.elapsed_secs / 0.30).clamp(0.0, 1.0);
        let fade_out = if self.loop_playback {
            1.0
        } else {
            ((self.duration_secs - self.elapsed_secs) / 0.45).clamp(0.0, 1.0)
        };
        let master_alpha = fade_in * fade_out;

        // Card geometry centered in lower-middle or center of frame
        let card_w = ((w as f32) * 0.72).clamp(240.0, 880.0) as i32;
        let card_h = ((h as f32) * 0.34).clamp(110.0, 260.0) as i32;
        let card_x = (w - card_w) / 2;
        let card_y = (h - card_h) / 2;
        let radius = 22.0_f32;

        let [ar, ag, ab] = self.accent_rgb;
        let pulse = 0.5 + 0.5 * (self.elapsed_secs * 5.0).sin();

        // Draw animated pulse ring behind the card
        let ring_expand = (self.elapsed_secs * 1.4).fract();
        let ring_alpha = (1.0 - ring_expand) * 0.35 * master_alpha;
        if ring_alpha > 0.01 {
            let pad = (ring_expand * 44.0) as i32;
            self.draw_rounded_rect_border(
                card_x - pad,
                card_y - pad,
                card_w + pad * 2,
                card_h + pad * 2,
                radius + pad as f32 * 0.4,
                3.0,
                ar,
                ag,
                ab,
                ring_alpha,
            );
        }

        // Draw dark translucent backdrop card (alpha ~0.86)
        self.fill_rounded_rect(
            card_x,
            card_y,
            card_w,
            card_h,
            radius,
            18,
            22,
            34,
            0.86 * master_alpha,
        );

        // Draw glowing accent border
        let border_alpha = (0.65 + 0.35 * pulse) * master_alpha;
        self.draw_rounded_rect_border(
            card_x,
            card_y,
            card_w,
            card_h,
            radius,
            3.5,
            ar,
            ag,
            ab,
            border_alpha,
        );

        // Draw animated progress bar at bottom of card
        let progress = (self.elapsed_secs / self.duration_secs).clamp(0.0, 1.0);
        let bar_margin = 24;
        let bar_w = ((card_w - bar_margin * 2) as f32 * (1.0 - progress)) as i32;
        let bar_y = card_y + card_h - 18;
        if bar_w > 2 {
            self.fill_rounded_rect(
                card_x + bar_margin,
                bar_y,
                bar_w,
                6,
                3.0,
                ar,
                ag,
                ab,
                0.9 * master_alpha,
            );
        }

        // Draw text lines using built-in 5x7 crisp bitmap font
        let title = self
            .overlay
            .title
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("NATIVE ALERT ENGINE")
            .to_string();
        let username = self
            .overlay
            .username
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("StreamTester")
            .to_string();
        let message = self
            .overlay
            .effective_message()
            .filter(|s| !s.is_empty())
            .unwrap_or("60/120 FPS D3D11 Zero-Copy Active!")
            .to_string();

        let scale_title = if card_h >= 180 { 3 } else { 2 };
        let scale_user = if card_h >= 180 { 4 } else { 3 };
        let scale_msg = 2;

        self.draw_centered_text(
            &title,
            w / 2,
            card_y + 22,
            scale_title,
            ar,
            ag,
            ab,
            master_alpha,
        );
        self.draw_centered_text(
            &username,
            w / 2,
            card_y + card_h / 2 - (7 * scale_user) / 2,
            scale_user,
            255,
            255,
            255,
            master_alpha,
        );
        self.draw_centered_text(
            &message,
            w / 2,
            card_y + card_h - 46,
            scale_msg,
            210,
            220,
            235,
            0.92 * master_alpha,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn fill_rounded_rect(
        &mut self,
        x0: i32,
        y0: i32,
        rw: i32,
        rh: i32,
        radius: f32,
        r: u8,
        g: u8,
        b: u8,
        alpha: f32,
    ) {
        if rw <= 0 || rh <= 0 || alpha <= 0.0 {
            return;
        }
        let x_start = x0.max(0);
        let y_start = y0.max(0);
        let x_end = (x0 + rw).min(self.width as i32);
        let y_end = (y0 + rh).min(self.height as i32);

        let cx = x0 as f32 + rw as f32 * 0.5;
        let cy = y0 as f32 + rh as f32 * 0.5;
        let hx = rw as f32 * 0.5 - radius;
        let hy = rh as f32 * 0.5 - radius;

        for y in y_start..y_end {
            for x in x_start..x_end {
                let dx = ((x as f32 + 0.5) - cx).abs() - hx;
                let dy = ((y as f32 + 0.5) - cy).abs() - hy;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x as u32, y as u32, r, g, b, alpha * cov);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_rounded_rect_border(
        &mut self,
        x0: i32,
        y0: i32,
        rw: i32,
        rh: i32,
        radius: f32,
        thickness: f32,
        r: u8,
        g: u8,
        b: u8,
        alpha: f32,
    ) {
        if rw <= 0 || rh <= 0 || alpha <= 0.0 {
            return;
        }
        let pad = thickness.ceil() as i32 + 2;
        let x_start = (x0 - pad).max(0);
        let y_start = (y0 - pad).max(0);
        let x_end = (x0 + rw + pad).min(self.width as i32);
        let y_end = (y0 + rh + pad).min(self.height as i32);

        let cx = x0 as f32 + rw as f32 * 0.5;
        let cy = y0 as f32 + rh as f32 * 0.5;
        let hx = rw as f32 * 0.5 - radius;
        let hy = rh as f32 * 0.5 - radius;

        for y in y_start..y_end {
            for x in x_start..x_end {
                let dx = ((x as f32 + 0.5) - cx).abs() - hx;
                let dy = ((y as f32 + 0.5) - cy).abs() - hy;
                let dist = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let border_dist = dist.abs() - thickness * 0.5;
                let cov = (0.5 - border_dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_pixel(x as u32, y as u32, r, g, b, alpha * cov);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_centered_text(
        &mut self,
        text: &str,
        center_x: i32,
        y0: i32,
        scale: i32,
        r: u8,
        g: u8,
        b: u8,
        alpha: f32,
    ) {
        if text.is_empty() || scale <= 0 || alpha <= 0.0 {
            return;
        }
        let chars: Vec<char> = text.chars().take(48).collect();
        let char_advance = 6 * scale;
        let total_w = (chars.len() as i32) * char_advance - scale;
        let start_x = center_x - total_w / 2;

        for (idx, ch) in chars.into_iter().enumerate() {
            let glyph = glyph_5x7(ch);
            let gx = start_x + (idx as i32) * char_advance;
            for (row, &bits) in glyph.iter().enumerate() {
                for col in 0..5 {
                    if (bits >> (4 - col)) & 1 == 1 {
                        for sy in 0..scale {
                            for sx in 0..scale {
                                let px = gx + col * scale + sx;
                                let py = y0 + (row as i32) * scale + sy;
                                if px >= 0
                                    && py >= 0
                                    && (px as u32) < self.width
                                    && (py as u32) < self.height
                                {
                                    self.blend_pixel(px as u32, py as u32, r, g, b, alpha);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Porter-Duff Source-Over in premultiplied RGBA space.
    #[inline]
    fn blend_pixel(&mut self, x: u32, y: u32, r: u8, g: u8, b: u8, src_a: f32) {
        let sa = src_a.clamp(0.0, 1.0);
        if sa <= 0.0 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let inv = 1.0 - sa;
        let sr = (r as f32) * sa;
        let sg = (g as f32) * sa;
        let sb = (b as f32) * sa;

        let dr = self.rgba[idx] as f32;
        let dg = self.rgba[idx + 1] as f32;
        let db = self.rgba[idx + 2] as f32;
        let da = self.rgba[idx + 3] as f32;

        self.rgba[idx] = (sr + dr * inv).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 1] = (sg + dg * inv).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 2] = (sb + db * inv).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 3] = (sa * 255.0 + da * inv).round().clamp(0.0, 255.0) as u8;
    }
}

pub fn parse_hex_color(hex: &str) -> [u8; 3] {
    let s = hex.trim().trim_start_matches('#');
    if s.len() >= 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [0x00, 0xFF, 0xAA]
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x1E],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x08],
        ':' => [0x00, 0x04, 0x00, 0x00, 0x04, 0x00, 0x00],
        '-' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        '/' => [0x01, 0x02, 0x02, 0x04, 0x08, 0x08, 0x10],
        '_' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x1F],
        '$' => [0x04, 0x0F, 0x14, 0x0E, 0x05, 0x1E, 0x04],
        '#' => [0x0A, 0x0A, 0x1F, 0x0A, 0x1F, 0x0A, 0x0A],
        ' ' => [0x00; 7],
        _ => [0x00, 0x0E, 0x0A, 0x0A, 0x0E, 0x00, 0x00],
    }
}
