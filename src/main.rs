mod synth;

use minifb::{Key, Window, WindowOptions};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

const WIDTH: usize = 640;
const HEIGHT: usize = 400;
const TOTAL_DURATION: f32 = 40.0;
const EFFECT_DURATION: f32 = 5.0;
const FADE_TIME: f32 = 0.4;

// ---------------------------------------------------------------------------
// Color helpers
// ---------------------------------------------------------------------------

fn rgb(r: u8, g: u8, b: u8) -> u32 {
    ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> u32 {
    let h = h.fract().abs();
    let i = (h * 6.0) as u32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    rgb((r * 255.0) as u8, (g * 255.0) as u8, (b * 255.0) as u8)
}

fn fire_palette(val: u8) -> u32 {
    let v = val as f32 / 255.0;
    if v < 0.2 {
        let t = v / 0.2;
        rgb((t * 100.0) as u8, 0, 0)
    } else if v < 0.5 {
        let t = (v - 0.2) / 0.3;
        rgb((100.0 + t * 155.0) as u8, (t * 80.0) as u8, 0)
    } else if v < 0.8 {
        let t = (v - 0.5) / 0.3;
        rgb(255, (80.0 + t * 150.0) as u8, (t * 100.0) as u8)
    } else {
        let t = (v - 0.8) / 0.2;
        rgb(255, (230.0 + t * 25.0) as u8, (100.0 + t * 155.0) as u8)
    }
}

// ---------------------------------------------------------------------------
// Bitmap font helpers (8×8 glyphs, MSB = leftmost pixel)
// ---------------------------------------------------------------------------

fn glyph(c: char) -> [u8; 8] {
    match c {
        'C' => [0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C, 0x00],
        'O' => [0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x00],
        'P' => [0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60, 0x00],
        'I' => [0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C, 0x00],
        'L' => [0x60, 0x60, 0x60, 0x60, 0x60, 0x66, 0x7E, 0x00],
        'T' => [0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18, 0x00],
        _ =>   [0x00; 8],
    }
}

/// Draw a glyph into a texture buffer using additive blending.
fn draw_glyph(
    tex: &mut [u32],
    tex_w: usize,
    tex_h: usize,
    gx: i32,
    gy: i32,
    scale: i32,
    bits: [u8; 8],
    color: u32,
) {
    for row in 0..8i32 {
        for col in 0..8i32 {
            if bits[row as usize] & (1u8 << (7 - col as u8)) != 0 {
                for dy in 0..scale {
                    for dx in 0..scale {
                        let px = gx + col * scale + dx;
                        let py = gy + row * scale + dy;
                        if px >= 0 && px < tex_w as i32 && py >= 0 && py < tex_h as i32 {
                            let idx = py as usize * tex_w + px as usize;
                            let e = tex[idx];
                            let r = ((e >> 16 & 0xFF) + (color >> 16 & 0xFF)).min(255);
                            let g = ((e >> 8 & 0xFF) + (color >> 8 & 0xFF)).min(255);
                            let b = ((e & 0xFF) + (color & 0xFF)).min(255);
                            tex[idx] = (r << 16) | (g << 8) | b;
                        }
                    }
                }
            }
        }
    }
}

fn apply_fade(buf: &mut [u32], fade: f32) {
    if fade >= 1.0 {
        return;
    }
    for p in buf.iter_mut() {
        let r = ((*p >> 16 & 0xFF) as f32 * fade) as u32;
        let g = ((*p >> 8 & 0xFF) as f32 * fade) as u32;
        let b = ((*p & 0xFF) as f32 * fade) as u32;
        *p = (r << 16) | (g << 8) | b;
    }
}

fn compute_fade(local_t: f32) -> f32 {
    let fade_in = (local_t / FADE_TIME).min(1.0);
    let fade_out = ((EFFECT_DURATION - local_t) / FADE_TIME).min(1.0);
    fade_in.min(fade_out)
}

// ---------------------------------------------------------------------------
// Minimal LCG — deterministic, no external deps
// ---------------------------------------------------------------------------

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Lcg(seed)
    }
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0
    }
    fn next_f32(&mut self) -> f32 {
        (self.next() >> 11) as f32 / (1u64 << 53) as f32
    }
}

// ---------------------------------------------------------------------------
// Demo state
// ---------------------------------------------------------------------------

struct Demo {
    fire_buf: Vec<u8>,
    rng: Lcg,
}

impl Demo {
    fn new() -> Self {
        let mut demo = Demo {
            fire_buf: vec![0u8; WIDTH * HEIGHT],
            rng: Lcg::new(0xDEAD_BEEF_1234_5678),
        };
        for x in 0..WIDTH {
            demo.fire_buf[(HEIGHT - 1) * WIDTH + x] = 255;
        }
        for _ in 0..80 {
            demo.step_fire();
        }
        demo
    }

    // -----------------------------------------------------------------------
    // Effect 4 state update: classic cellular-automaton fire
    // -----------------------------------------------------------------------

    fn step_fire(&mut self) {
        // Re-seed bottom row
        for x in 0..WIDTH {
            let r = self.rng.next();
            self.fire_buf[(HEIGHT - 1) * WIDTH + x] = if r % 4 != 0 {
                255
            } else {
                (180 + (r >> 4) % 75) as u8
            };
        }
        // Propagate upward (top-down so we read unmodified values from below)
        for y in 0..HEIGHT - 1 {
            for x in 0..WIDTH {
                let xl = if x > 0 { x - 1 } else { WIDTH - 1 };
                let xr = if x < WIDTH - 1 { x + 1 } else { 0 };
                let b0 = self.fire_buf[(y + 1) * WIDTH + xl] as u32;
                let b1 = self.fire_buf[(y + 1) * WIDTH + x] as u32;
                let b2 = self.fire_buf[(y + 1) * WIDTH + xr] as u32;
                let avg = (b0 + b1 * 2 + b2) / 4;
                let cooling = (self.rng.next() % 3) as u32;
                self.fire_buf[y * WIDTH + x] = avg.saturating_sub(cooling) as u8;
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 1 — Starfield (3-D perspective)
    // -----------------------------------------------------------------------

    fn render_starfield(&self, buf: &mut Vec<u32>, t: f32) {
        buf.fill(0x00_00_08);
        const N: usize = 500;
        let mut rng = Lcg::new(0xCAFE_BABE_0123_4567);
        for _ in 0..N {
            let bx = rng.next_f32() * 2.0 - 1.0;
            let by = rng.next_f32() * 2.0 - 1.0;
            let base_z = rng.next_f32();
            let z = 1.0 - ((base_z + t * 0.35) % 1.0);
            if z < 0.02 {
                continue;
            }
            let sx = (bx / z * 300.0 + WIDTH as f32 / 2.0) as i32;
            let sy = (by / z * 300.0 + HEIGHT as f32 / 2.0) as i32;
            if sx >= 0 && sx < WIDTH as i32 && sy >= 0 && sy < HEIGHT as i32 {
                let br = ((1.0 - z) * 255.0).min(255.0) as u8;
                let color = rgb(br, br, br.saturating_add((z * 40.0) as u8));
                let idx = sy as usize * WIDTH + sx as usize;
                buf[idx] = color;
                // Sparkle cross on bright stars
                if br > 210 {
                    let dim = rgb(br / 4, br / 4, br / 4);
                    if sx > 0 {
                        buf[idx - 1] = dim;
                    }
                    if sx < WIDTH as i32 - 1 {
                        buf[idx + 1] = dim;
                    }
                    if sy > 0 {
                        buf[idx - WIDTH] = dim;
                    }
                    if sy < HEIGHT as i32 - 1 {
                        buf[idx + WIDTH] = dim;
                    }
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 2 — Plasma (layered sine waves → HSV colour cycling)
    // -----------------------------------------------------------------------

    fn render_plasma(&self, buf: &mut Vec<u32>, t: f32) {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let fx = x as f32 / WIDTH as f32 * 2.0 * PI;
                let fy = y as f32 / HEIGHT as f32 * 2.0 * PI;
                let cx = x as f32 / WIDTH as f32 - 0.5;
                let cy = y as f32 / HEIGHT as f32 - 0.5;
                let v = (fx + t).sin()
                    + (fy + t * 0.9).sin()
                    + (0.7 * (fx + fy) + t * 0.5).sin()
                    + ((cx * cx + cy * cy).sqrt() * 6.0 + t * 1.5).sin();
                let h = v * 0.125 + 0.5 + t * 0.1;
                buf[y * WIDTH + x] = hsv_to_rgb(h, 1.0, 1.0);
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 3 — Psychedelic tunnel
    // -----------------------------------------------------------------------

    fn render_tunnel(&self, buf: &mut Vec<u32>, t: f32) {
        let ox = (t * 0.8).sin() * 0.2;
        let oy = (t * 0.6).cos() * 0.15;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let fx = (x as f32 / WIDTH as f32 - 0.5 + ox) * 2.0;
                let fy = (y as f32 / HEIGHT as f32 - 0.5 + oy)
                    * (HEIGHT as f32 / WIDTH as f32)
                    * 2.0;
                let r = (fx * fx + fy * fy).sqrt().max(1e-6);
                let angle = fy.atan2(fx);
                let tu = (angle / PI * 0.5 + 0.5 + t * 0.07).fract();
                let tv = (0.25 / r + t * 0.5).fract();
                let checker = (tu * 16.0).floor() as i32 + (tv * 16.0).floor() as i32;
                let fog = (0.15 / r).min(1.0);
                let hue = (angle / (2.0 * PI) + 0.5 + t * 0.05).fract();
                buf[y * WIDTH + x] = if checker % 2 == 0 {
                    hsv_to_rgb(hue, 0.9, fog)
                } else {
                    hsv_to_rgb((hue + 0.5).fract(), 0.5, fog * 0.2)
                };
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 4 — Doom-style fire
    // -----------------------------------------------------------------------

    fn render_fire(&self, buf: &mut Vec<u32>) {
        for (i, &v) in self.fire_buf.iter().enumerate() {
            buf[i] = fire_palette(v);
        }
    }

    // -----------------------------------------------------------------------
    // Effect 5 — Rotozoom (two counter-rotating checkerboard layers)
    // -----------------------------------------------------------------------

    fn render_rotozoom(&self, buf: &mut Vec<u32>, t: f32) {
        let cx = WIDTH as f32 / 2.0;
        let cy = HEIGHT as f32 / 2.0;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;

                let a1 = t * 1.5;
                let z1 = 1.5 + (t * 0.7).sin() * 0.5;
                let tx1 = (dx * a1.cos() - dy * a1.sin()) / z1 / 32.0;
                let ty1 = (dx * a1.sin() + dy * a1.cos()) / z1 / 32.0;

                let a2 = -t * 0.4;
                let z2 = 2.0 + (t * 1.1).cos() * 0.7;
                let tx2 = (dx * a2.cos() - dy * a2.sin()) / z2 / 32.0;
                let ty2 = (dx * a2.sin() + dy * a2.cos()) / z2 / 32.0;

                let c1 = (tx1.floor() as i32 + ty1.floor() as i32) % 2 == 0;
                let c2 = (tx2.floor() as i32 + ty2.floor() as i32) % 2 == 0;

                let h = (t * 0.2).fract();
                buf[y * WIDTH + x] = match (c1, c2) {
                    (true, true) => hsv_to_rgb(h, 1.0, 1.0),
                    (true, false) => hsv_to_rgb((h + 0.33).fract(), 1.0, 0.8),
                    (false, true) => hsv_to_rgb((h + 0.66).fract(), 1.0, 0.6),
                    (false, false) => 0x000000,
                };
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 6 — Amiga copper bars
    // -----------------------------------------------------------------------

    fn render_copper_bars(&self, buf: &mut Vec<u32>, t: f32) {
        // Dark scanline background
        for y in 0..HEIGHT {
            let scan = if y % 2 == 0 { 0x06_00_06u32 } else { 0u32 };
            for x in 0..WIDTH {
                buf[y * WIDTH + x] = scan;
            }
        }
        const N: usize = 7;
        const BAR_H: usize = 45;
        for i in 0..N {
            let phase = i as f32 * PI * 2.0 / N as f32;
            let y0 = ((t * 2.0 + phase).sin() * 0.42 + 0.5) * HEIGHT as f32;
            let y0 = y0 as usize;
            let hue = i as f32 / N as f32 + t * 0.1;
            for dy in 0..BAR_H {
                let y = y0 + dy;
                if y >= HEIGHT {
                    continue;
                }
                let rel = dy as f32 / BAR_H as f32;
                let brightness = 1.0 - (rel * 2.0 - 1.0) * (rel * 2.0 - 1.0);
                for x in 0..WIDTH {
                    let h = (hue
                        + x as f32 / WIDTH as f32 * 0.08
                        + (t * 4.0 + x as f32 * 0.01).sin() * 0.02)
                        .fract();
                    let c = hsv_to_rgb(h, 1.0, brightness);
                    // Additive blend
                    let e = buf[y * WIDTH + x];
                    let r = ((e >> 16 & 0xFF) + (c >> 16 & 0xFF)).min(255);
                    let g = ((e >> 8 & 0xFF) + (c >> 8 & 0xFF)).min(255);
                    let b = ((e & 0xFF) + (c & 0xFF)).min(255);
                    buf[y * WIDTH + x] = (r << 16) | (g << 8) | b;
                }
            }
        }
    }

    // -----------------------------------------------------------------------
    // Effect 7 — Oscilloscope soundwave
    // -----------------------------------------------------------------------

    fn render_soundwave(&self, buf: &mut Vec<u32>, t: f32) {
        // Dark background with subtle grid lines
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                buf[y * WIDTH + x] = if x % 80 == 0 || y % 50 == 0 {
                    0x0A_00_12
                } else {
                    0x00_00_08
                };
            }
        }

        const WAVES: usize = 7;
        let spacing = HEIGHT as f32 / (WAVES + 1) as f32;

        for w in 0..WAVES {
            let y_center = spacing * (w + 1) as f32;
            let hue = (w as f32 / WAVES as f32 + t * 0.12).fract();
            // Amplitude breathes gently over time
            let amp = 22.0 + 14.0 * (t * 0.7 + w as f32 * 0.5).sin().abs();
            let freq1 = 1.5 + w as f32 * 0.45;
            let freq2 = freq1 * 2.0 + 0.3;
            let freq3 = freq1 * 3.1 + 0.7;
            let speed = 1.8 + w as f32 * 0.55;

            let mut prev_py: Option<i32> = None;
            for x in 0..WIDTH {
                let fx = x as f32 / WIDTH as f32;
                let wave = amp * (fx * freq1 * 2.0 * PI - t * speed).sin()
                    + amp * 0.4 * (fx * freq2 * 2.0 * PI - t * speed * 1.5).sin()
                    + amp * 0.2 * (fx * freq3 * 2.0 * PI + t * speed * 0.7).sin();
                let py = (y_center + wave) as i32;

                // Fill vertical gap from previous pixel (anti-aliased line)
                let y_from = prev_py.unwrap_or(py);
                let (y_lo, y_hi) = if y_from <= py { (y_from, py) } else { (py, y_from) };
                for fy in y_lo..=y_hi {
                    if fy >= 0 && fy < HEIGHT as i32 {
                        let c = hsv_to_rgb(hue, 1.0, 0.95);
                        let idx = fy as usize * WIDTH + x;
                        let e = buf[idx];
                        let r = ((e >> 16 & 0xFF) + (c >> 16 & 0xFF)).min(255);
                        let g = ((e >> 8 & 0xFF) + (c >> 8 & 0xFF)).min(255);
                        let b = ((e & 0xFF) + (c & 0xFF)).min(255);
                        buf[idx] = (r << 16) | (g << 8) | b;
                    }
                }

                // Soft glow halo around the line centre
                for dy in -4i32..=4i32 {
                    let gy = py + dy;
                    if gy >= 0 && gy < HEIGHT as i32 {
                        let glow = 1.0 / (1.0 + (dy * dy) as f32 * 0.9);
                        let c = hsv_to_rgb(hue, 0.7, glow * 0.55);
                        let idx = gy as usize * WIDTH + x;
                        let e = buf[idx];
                        let r = ((e >> 16 & 0xFF) + (c >> 16 & 0xFF)).min(255);
                        let g = ((e >> 8 & 0xFF) + (c >> 8 & 0xFF)).min(255);
                        let b = ((e & 0xFF) + (c & 0xFF)).min(255);
                        buf[idx] = (r << 16) | (g << 8) | b;
                    }
                }

                prev_py = Some(py);
            }
        }
    }

    // -----------------------------------------------------------------------

    // -----------------------------------------------------------------------

    // -----------------------------------------------------------------------
    // Effect 8 — Finish screen: "COPILOT" zooms / rotates / translates
    // -----------------------------------------------------------------------

    fn render_finish(&self, buf: &mut Vec<u32>, t: f32) {
        // Background: deep space with a purple radial glow
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let dx = x as f32 - WIDTH as f32 / 2.0;
                let dy = y as f32 - HEIGHT as f32 / 2.0;
                let r = (dx * dx + dy * dy).sqrt() / (WIDTH as f32 * 0.65);
                let g = (1.0 - r * r).max(0.0) * 0.18;
                buf[y * WIDTH + x] = rgb((g * 25.0) as u8, (g * 8.0) as u8, (g * 70.0) as u8);
            }
        }

        // Sparse twinkling stars
        let mut rng = Lcg::new(0xF00D_CAFE_1111_2222);
        for _ in 0..300 {
            let sx = (rng.next() % WIDTH as u64) as usize;
            let sy = (rng.next() % HEIGHT as u64) as usize;
            let br = (rng.next() % 180 + 60) as u8;
            let phase = rng.next_f32() * 10.0;
            let twinkle = ((t * 3.0 + phase).sin() * 0.4 + 0.6).max(0.0);
            let b = (br as f32 * twinkle) as u8;
            buf[sy * WIDTH + sx] = rgb(b / 2, b / 2, b);
        }

        // --- Build text texture ---
        const TEX_W: usize = 500;
        const TEX_H: usize = 80;
        const SCALE: i32 = 6;
        const CHAR_STEP: i32 = (8 + 1) * SCALE; // 54 px between char origins

        let text = "COPILOT";
        let text_w = text.len() as i32 * CHAR_STEP - SCALE;
        let base_x = (TEX_W as i32 - text_w) / 2;
        let base_y = (TEX_H as i32 - 8 * SCALE) / 2;

        let mut tex = vec![0u32; TEX_W * TEX_H];

        for (i, c) in text.chars().enumerate() {
            let bits = glyph(c);
            let gx = base_x + i as i32 * CHAR_STEP;
            // Each letter bobs independently
            let wave_y = (t * 2.8 + i as f32 * 0.65).sin() * 7.0;
            let gy = base_y + wave_y as i32;
            let hue = (i as f32 / text.len() as f32 + t * 0.22).fract();

            // Outer glow (dim, wide offsets)
            let glow2 = hsv_to_rgb(hue, 0.5, 0.22);
            for &(ox, oy) in &[(-2i32, 0i32), (2, 0), (0, -2), (0, 2), (-2, -2), (2, -2), (-2, 2), (2, 2)] {
                draw_glyph(&mut tex, TEX_W, TEX_H, gx + ox, gy + oy, SCALE, bits, glow2);
            }
            // Inner glow (brighter, tight)
            let glow1 = hsv_to_rgb(hue, 0.6, 0.5);
            for &(ox, oy) in &[(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                draw_glyph(&mut tex, TEX_W, TEX_H, gx + ox, gy + oy, SCALE, bits, glow1);
            }
            // Core — full brightness
            let core = hsv_to_rgb(hue, 0.7, 1.0);
            draw_glyph(&mut tex, TEX_W, TEX_H, gx, gy, SCALE, bits, core);
        }

        // --- Inverse-transform blit: zoom + rotate + translate ---
        // Zoom grows quickly from near-zero then gently pulses
        let zoom = 0.6 + (1.0 - (-t * 2.0).exp()) * 1.1 + (t * 2.3).sin() * 0.18;
        let angle = t * 0.55;
        let tx_off = (t * 1.1).sin() * 95.0;
        let ty_off = (t * 0.65).cos() * 50.0;

        let cx_out = WIDTH as f32 / 2.0 + tx_off;
        let cy_out = HEIGHT as f32 / 2.0 + ty_off;
        let cx_tex = TEX_W as f32 / 2.0;
        let cy_tex = TEX_H as f32 / 2.0;
        let cos_a = angle.cos();
        let sin_a = angle.sin();

        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let dx = x as f32 - cx_out;
                let dy = y as f32 - cy_out;
                // Inverse rotation then inverse scale
                let tdx = (dx * cos_a + dy * sin_a) / zoom;
                let tdy = (-dx * sin_a + dy * cos_a) / zoom;
                let tx_c = (tdx + cx_tex) as i32;
                let ty_c = (tdy + cy_tex) as i32;
                if tx_c >= 0 && tx_c < TEX_W as i32 && ty_c >= 0 && ty_c < TEX_H as i32 {
                    let c = tex[ty_c as usize * TEX_W + tx_c as usize];
                    if c != 0 {
                        // Additive blend onto background
                        let e = buf[y * WIDTH + x];
                        let r = ((e >> 16 & 0xFF) + (c >> 16 & 0xFF)).min(255);
                        let g = ((e >> 8 & 0xFF) + (c >> 8 & 0xFF)).min(255);
                        let b = ((e & 0xFF) + (c & 0xFF)).min(255);
                        buf[y * WIDTH + x] = (r << 16) | (g << 8) | b;
                    }
                }
            }
        }
    }

    fn render(&mut self, buf: &mut Vec<u32>, t: f32) {
        if t >= TOTAL_DURATION {
            buf.fill(0);
            return;
        }
        let effect = (t / EFFECT_DURATION) as usize;
        let local_t = t % EFFECT_DURATION;

        match effect {
            0 => self.render_starfield(buf, t),
            1 => self.render_plasma(buf, t),
            2 => self.render_tunnel(buf, t),
            3 => {
                self.step_fire();
                self.render_fire(buf);
            }
            4 => self.render_rotozoom(buf, t),
            5 => self.render_copper_bars(buf, t),
            6 => self.render_soundwave(buf, t),
            7 => self.render_finish(buf, local_t),
            _ => buf.fill(0),
        }

        apply_fade(buf, compute_fade(local_t));
    }
}

// ---------------------------------------------------------------------------
// WAV export (used in --render mode)
// ---------------------------------------------------------------------------

fn write_wav(path: &str) {
    use std::io::Write;
    const SAMPLE_RATE: u32 = 44100;
    const CHANNELS:    u16 = 2;
    const BITS:        u16 = 16;

    let total_samples = (TOTAL_DURATION * SAMPLE_RATE as f32) as usize;
    let data_size  = (total_samples * CHANNELS as usize * (BITS as usize / 8)) as u32;
    let riff_size  = 36 + data_size; // total file size - 8

    let mut f = std::fs::File::create(path).expect("Cannot create audio.wav");

    // ---- RIFF / fmt / data headers ----------------------------------------
    f.write_all(b"RIFF").unwrap();
    f.write_all(&riff_size.to_le_bytes()).unwrap();
    f.write_all(b"WAVE").unwrap();

    f.write_all(b"fmt ").unwrap();
    f.write_all(&16u32.to_le_bytes()).unwrap();          // fmt chunk size
    f.write_all(&1u16.to_le_bytes()).unwrap();           // PCM
    f.write_all(&CHANNELS.to_le_bytes()).unwrap();
    f.write_all(&SAMPLE_RATE.to_le_bytes()).unwrap();
    let byte_rate   = SAMPLE_RATE * CHANNELS as u32 * BITS as u32 / 8;
    let block_align = CHANNELS * BITS / 8;
    f.write_all(&byte_rate.to_le_bytes()).unwrap();
    f.write_all(&block_align.to_le_bytes()).unwrap();
    f.write_all(&BITS.to_le_bytes()).unwrap();

    f.write_all(b"data").unwrap();
    f.write_all(&data_size.to_le_bytes()).unwrap();

    // ---- Sample synthesis -------------------------------------------------
    let mut mixer = synth::Mixer::new();
    let sr = SAMPLE_RATE as f32;
    let report_every = SAMPLE_RATE as usize; // log once per second
    for i in 0..total_samples {
        let t = i as f32 / sr;
        let s  = mixer.next_sample(t, sr);
        let s16 = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        f.write_all(&s16.to_le_bytes()).unwrap(); // L
        f.write_all(&s16.to_le_bytes()).unwrap(); // R
        if i % report_every == 0 {
            eprint!("\rGenerating audio {:.0}s / {:.0}s …  ", t, TOTAL_DURATION);
        }
    }
    eprintln!("\rAudio written → {}                    ", path);
}

// ---------------------------------------------------------------------------
// Audio — cpal + Mixer
// ---------------------------------------------------------------------------

/// Starts the audio output stream.  Returns the stream (must be kept alive)
/// and an `Arc<AtomicU64>` that the caller should update each frame with the
/// current playback time encoded as `(seconds * 1_000_000) as u64`.
fn start_audio() -> Option<(cpal::Stream, Arc<AtomicU64>)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host   = cpal::default_host();
    let device = host.default_output_device()?;
    let config = device.default_output_config().ok()?;
    let sample_rate = config.sample_rate().0 as f32;

    let shared_t: Arc<AtomicU64> = Arc::new(AtomicU64::new(0));
    let shared_t_audio = Arc::clone(&shared_t);

    let mut mixer = synth::Mixer::new();
    // Track sample count so the audio callback can compute its own time
    // precisely (avoids reading the AtomicU64 on every sample).
    let mut sample_count: u64 = 0;

    let stream = match config.sample_format() {
        cpal::SampleFormat::F32 => {
            device.build_output_stream(
                &config.into(),
                move |data: &mut [f32], _| {
                    for frame in data.chunks_mut(2) {
                        let t = sample_count as f32 / sample_rate;
                        let s = mixer.next_sample(t, sample_rate);
                        sample_count += 1;
                        // Stereo: write same sample to both channels
                        for ch in frame.iter_mut() { *ch = s; }
                    }
                    // Update shared time so video thread can read it
                    let t_us = (sample_count as f64 / sample_rate as f64 * 1_000_000.0) as u64;
                    shared_t_audio.store(t_us, Ordering::Relaxed);
                },
                |err| eprintln!("Audio stream error: {}", err),
                None,
            ).ok()?
        }
        cpal::SampleFormat::I16 => {
            device.build_output_stream(
                &config.into(),
                move |data: &mut [i16], _| {
                    for frame in data.chunks_mut(2) {
                        let t = sample_count as f32 / sample_rate;
                        let s = mixer.next_sample(t, sample_rate);
                        sample_count += 1;
                        let s16 = (s * i16::MAX as f32) as i16;
                        for ch in frame.iter_mut() { *ch = s16; }
                    }
                    let t_us = (sample_count as f64 / sample_rate as f64 * 1_000_000.0) as u64;
                    shared_t_audio.store(t_us, Ordering::Relaxed);
                },
                |err| eprintln!("Audio stream error: {}", err),
                None,
            ).ok()?
        }
        _ => return None,
    };

    stream.play().ok()?;
    Some((stream, shared_t))
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

fn main() {
    let effect_names = [
        "Starfield",
        "Plasma",
        "Tunnel",
        "Fire",
        "Rotozoom",
        "Copper Bars",
        "Soundwave",
        "Copilot",
    ];

    // --render : headless mode — write raw BGR0 frames to stdout for ffmpeg
    let headless = std::env::args().any(|a| a == "--render");

    if headless {
        use std::io::Write;
        const FPS: f32 = 30.0;
        let total_frames = (TOTAL_DURATION * FPS) as usize;

        // Step 1: synthesise and write audio.wav
        write_wav("audio.wav");

        // Step 2: stream raw BGR0 video frames to stdout for ffmpeg
        let mut demo = Demo::new();
        let mut buf  = vec![0u32; WIDTH * HEIGHT];
        let stdout   = std::io::stdout();
        let mut out  = stdout.lock();
        let mut raw  = vec![0u8; WIDTH * HEIGHT * 4];
        for frame in 0..total_frames {
            let t = frame as f32 / FPS;
            demo.render(&mut buf, t);
            for (i, &p) in buf.iter().enumerate() {
                raw[i * 4]     = (p & 0xFF) as u8;
                raw[i * 4 + 1] = ((p >> 8) & 0xFF) as u8;
                raw[i * 4 + 2] = ((p >> 16) & 0xFF) as u8;
                raw[i * 4 + 3] = 0;
            }
            out.write_all(&raw).unwrap();
            if frame % 30 == 0 {
                eprint!("\rRendering frame {}/{} ({:.0}%)  ", frame, total_frames, frame as f32 / total_frames as f32 * 100.0);
            }
        }
        eprintln!("\rDone! {} frames written.              ", total_frames);
        eprintln!("Mux with:  ffmpeg -y -f rawvideo -pixel_format bgr0 -video_size {}x{} -framerate {} -i pipe: -i audio.wav -c:v libx264 -crf 18 -c:a aac -pix_fmt yuv420p demo_final.mp4", WIDTH, HEIGHT, FPS as u32);
        return;
    }

    let mut window = Window::new(
        "90s Demoscene — ESC to exit",
        WIDTH,
        HEIGHT,
        WindowOptions::default(),
    )
    .expect("Failed to create window");

    window.set_target_fps(60);

    // Start audio (best-effort — continue without it if unavailable)
    let _audio = start_audio();

    let start = Instant::now();
    let mut buf = vec![0u32; WIDTH * HEIGHT];
    let mut demo = Demo::new();

    while window.is_open() && !window.is_key_down(Key::Escape) {
        let t = start.elapsed().as_secs_f32();
        if t >= TOTAL_DURATION {
            break;
        }
        let effect = (t / EFFECT_DURATION) as usize;
        let name = effect_names.get(effect).copied().unwrap_or("Fin");
        window.set_title(&format!(
            "90s Demoscene — {} [{:.1}s / {:.0}s] — ESC to exit",
            name, t, TOTAL_DURATION
        ));

        demo.render(&mut buf, t);
        window.update_with_buffer(&buf, WIDTH, HEIGHT).unwrap();
    }
}
