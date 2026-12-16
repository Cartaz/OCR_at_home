//! Fast 9-slice / 3-slice analytical Dark Neumorphism surface (`CssNeuSurface`),
//! pixel-faithful to `suite_ui::css_neu_surface` while decoupling cached border/corner
//! textures from surface width/height and replacing tiled solid centres with fast paths.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use iced::advanced::image as adv_image;
use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Quad};
use iced::advanced::widget::{Operation, Tree};
use iced::advanced::{Clipboard, Shell, Widget};
use iced::{
    Background, Border, Color, Element, Event, Length, Padding, Rectangle, Shadow, Size, Vector,
    mouse,
};
use suite_ui::{CssNeuPreset, ThemeTokens};

#[derive(Debug, Clone, Copy)]
struct ShadowLayer {
    ox: f32,
    oy: f32,
    blur: f32,
    spread: f32,
    rgba: [f32; 4],
}

const DARK78: [f32; 4] = [0.0, 0.0, 0.0, 0.78];
const DARK72: [f32; 4] = [0.0, 0.0, 0.0, 0.72];
const DARK70: [f32; 4] = [0.0, 0.0, 0.0, 0.70];
const DARK65: [f32; 4] = [0.0, 0.0, 0.0, 0.65];
const LIGHT16: [f32; 4] = [75.0 / 255.0, 75.0 / 255.0, 75.0 / 255.0, 0.16];
const LIGHT15: [f32; 4] = [75.0 / 255.0, 75.0 / 255.0, 75.0 / 255.0, 0.15];
const LIGHT13: [f32; 4] = [75.0 / 255.0, 75.0 / 255.0, 75.0 / 255.0, 0.13];
const LIGHT12: [f32; 4] = [75.0 / 255.0, 75.0 / 255.0, 75.0 / 255.0, 0.12];
const LIGHT11: [f32; 4] = [75.0 / 255.0, 75.0 / 255.0, 75.0 / 255.0, 0.11];
const ACCENT_BORDER: [f32; 4] = [1.0, 102.0 / 255.0, 0.0, 0.88];
const ACCENT_GLOW: [f32; 4] = [1.0, 102.0 / 255.0, 0.0, 0.36];
const ACCENT_GLOW_SOFT: [f32; 4] = [1.0, 102.0 / 255.0, 0.0, 0.16];
const PROGRESS_GLOW_COLOR: [f32; 4] = [1.0, 102.0 / 255.0, 0.0, 0.25];
const TOPBAR_DARK: [f32; 4] = [0.0, 0.0, 0.0, 0.45];

const SURFACE_KEY: [u8; 4] = [20, 20, 20, 255];

/// Power-of-two strip lengths (`1..=256`, total 511 px per edge direction).
/// Every edge span is tiled with exact `scale = 1.0`, zero overlap, and zero resize cache churn.
const STRIP_LENS: [u32; 9] = [1, 2, 4, 8, 16, 32, 64, 128, 256];

const MAX_SLICE9_ENTRIES: usize = 32;
const MAX_SLICE3_H_ENTRIES: usize = 64;
const MAX_SLICE3_V_ENTRIES: usize = 32;
const MAX_SMALL_ENTRIES: usize = 64;

fn preset_layers(preset: CssNeuPreset) -> (&'static [ShadowLayer], &'static [ShadowLayer]) {
    const RAISED_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 10.0,
            oy: 10.0,
            blur: 24.0,
            spread: 0.0,
            rgba: DARK78,
        },
        ShadowLayer {
            ox: -8.0,
            oy: -8.0,
            blur: 20.0,
            spread: 0.0,
            rgba: LIGHT16,
        },
    ];
    const RAISED_SOFT_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 6.0,
            oy: 6.0,
            blur: 14.0,
            spread: 0.0,
            rgba: DARK65,
        },
        ShadowLayer {
            ox: -5.0,
            oy: -5.0,
            blur: 12.0,
            spread: 0.0,
            rgba: LIGHT13,
        },
    ];
    const RAISED_HOVER_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 8.0,
            oy: 8.0,
            blur: 17.0,
            spread: 0.0,
            rgba: DARK70,
        },
        ShadowLayer {
            ox: -6.0,
            oy: -6.0,
            blur: 14.0,
            spread: 0.0,
            rgba: LIGHT15,
        },
    ];
    const INSET_SMALL_INSET: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 3.0,
            oy: 3.0,
            blur: 7.0,
            spread: 0.0,
            rgba: DARK72,
        },
        ShadowLayer {
            ox: -3.0,
            oy: -3.0,
            blur: 6.0,
            spread: 0.0,
            rgba: LIGHT11,
        },
    ];
    const INSET_INSET: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 6.0,
            oy: 6.0,
            blur: 12.0,
            spread: 0.0,
            rgba: DARK72,
        },
        ShadowLayer {
            ox: -5.0,
            oy: -5.0,
            blur: 10.0,
            spread: 0.0,
            rgba: LIGHT12,
        },
    ];
    const ACTIVE_INSET_GLOW_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 8.0,
            spread: 0.0,
            rgba: ACCENT_GLOW,
        },
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 18.0,
            spread: 0.0,
            rgba: ACCENT_GLOW_SOFT,
        },
    ];
    const NOTICE_OUTER: &[ShadowLayer] = &[ShadowLayer {
        ox: 0.0,
        oy: 0.0,
        blur: 12.0,
        spread: 0.0,
        rgba: ACCENT_GLOW_SOFT,
    }];
    const PRIMARY_FOCUS_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 12.0,
            spread: 0.0,
            rgba: ACCENT_GLOW_SOFT,
        },
        ShadowLayer {
            ox: 6.0,
            oy: 6.0,
            blur: 14.0,
            spread: 0.0,
            rgba: DARK65,
        },
        ShadowLayer {
            ox: -5.0,
            oy: -5.0,
            blur: 12.0,
            spread: 0.0,
            rgba: LIGHT13,
        },
    ];
    const FOCUS_RING_OUTER: &[ShadowLayer] = &[ShadowLayer {
        ox: 0.0,
        oy: 0.0,
        blur: 10.0,
        spread: 0.0,
        rgba: ACCENT_GLOW_SOFT,
    }];
    const KNOB_CHECKED_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 8.0,
            spread: 0.0,
            rgba: ACCENT_GLOW,
        },
        ShadowLayer {
            ox: 6.0,
            oy: 6.0,
            blur: 14.0,
            spread: 0.0,
            rgba: DARK65,
        },
        ShadowLayer {
            ox: -5.0,
            oy: -5.0,
            blur: 12.0,
            spread: 0.0,
            rgba: LIGHT13,
        },
    ];
    const DOT_ACTIVE_OUTER: &[ShadowLayer] = &[
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 8.0,
            spread: 0.0,
            rgba: ACCENT_GLOW,
        },
        ShadowLayer {
            ox: 0.0,
            oy: 0.0,
            blur: 16.0,
            spread: 0.0,
            rgba: ACCENT_GLOW_SOFT,
        },
    ];
    const PROGRESS_GLOW_OUTER: &[ShadowLayer] = &[ShadowLayer {
        ox: 0.0,
        oy: 0.0,
        blur: 8.0,
        spread: 0.0,
        rgba: PROGRESS_GLOW_COLOR,
    }];
    const TOPBAR_OUTER: &[ShadowLayer] = &[ShadowLayer {
        ox: 0.0,
        oy: 10.0,
        blur: 24.0,
        spread: 0.0,
        rgba: TOPBAR_DARK,
    }];

    match preset {
        CssNeuPreset::Flat => (&[], &[]),
        CssNeuPreset::Raised => (RAISED_OUTER, &[]),
        CssNeuPreset::RaisedSoft => (RAISED_SOFT_OUTER, &[]),
        CssNeuPreset::RaisedHover => (RAISED_HOVER_OUTER, &[]),
        CssNeuPreset::InsetSmall => (&[], INSET_SMALL_INSET),
        CssNeuPreset::Inset => (&[], INSET_INSET),
        CssNeuPreset::ActiveInsetGlow => (ACTIVE_INSET_GLOW_OUTER, INSET_SMALL_INSET),
        CssNeuPreset::NoticeShadow => (NOTICE_OUTER, INSET_SMALL_INSET),
        CssNeuPreset::PrimaryFocus => (PRIMARY_FOCUS_OUTER, &[]),
        CssNeuPreset::FocusRing => (FOCUS_RING_OUTER, &[]),
        CssNeuPreset::KnobChecked => (KNOB_CHECKED_OUTER, &[]),
        CssNeuPreset::DotActive => (DOT_ACTIVE_OUTER, &[]),
        CssNeuPreset::ProgressGlow => (PROGRESS_GLOW_OUTER, &[]),
        CssNeuPreset::TopBarShadow => (TOPBAR_OUTER, &[]),
    }
}

fn preset_accent_ring(preset: CssNeuPreset) -> bool {
    matches!(
        preset,
        CssNeuPreset::ActiveInsetGlow
            | CssNeuPreset::NoticeShadow
            | CssNeuPreset::PrimaryFocus
            | CssNeuPreset::FocusRing
    )
}

#[derive(Debug, Clone, Copy)]
struct SideExtents {
    pad_l: u32,
    pad_t: u32,
    pad_r: u32,
    pad_b: u32,
    reach_l: u32,
    reach_t: u32,
    reach_r: u32,
    reach_b: u32,
}

impl SideExtents {
    /// Tight asymmetric extents beyond which shadow alpha is strictly `< 0.001` (`0u8`).
    fn for_preset(preset: CssNeuPreset) -> Self {
        let (outer, inset) = preset_layers(preset);
        let tail = |blur: f32, alpha: f32| -> f32 {
            if blur < 0.5 {
                return 1.0;
            }
            // Solve `alpha * 0.5 * erfc(d / (sigma * sqrt(2))) <= 0.001`, sigma = blur * 0.5.
            let mult = if alpha <= 0.165 {
                1.25
            } else if alpha <= 0.37 {
                1.40
            } else {
                1.50
            };
            blur * mult + 1.0
        };

        let (mut pl, mut pt, mut pr, mut pb) = (1.0f32, 1.0f32, 1.0f32, 1.0f32);
        for s in outer {
            let t = tail(s.blur, s.rgba[3]) + s.spread.max(0.0);
            pl = pl.max((-s.ox + t).max(1.0));
            pr = pr.max((s.ox + t).max(1.0));
            pt = pt.max((-s.oy + t).max(1.0));
            pb = pb.max((s.oy + t).max(1.0));
        }

        let (mut rl, mut rt, mut rr, mut rb) = (2.0f32, 2.0f32, 2.0f32, 2.0f32);
        // Raised panels sit below sibling panels (`spacing >= 22px`, `padding >= 17px`): extending
        // the top opaque border strip inside the panel's padding cleanly occludes the upper
        // sibling's drop shadow in `layer.images` order without spawning extra renderer layers.
        if matches!(preset, CssNeuPreset::Raised) {
            rt = rt.max(17.0);
        }
        for s in inset {
            let t = tail(s.blur, s.rgba[3]) + s.spread.max(0.0);
            rl = rl.max((s.ox + t).max(2.0));
            rr = rr.max((-s.ox + t).max(2.0));
            rt = rt.max((s.oy + t).max(2.0));
            rb = rb.max((-s.oy + t).max(2.0));
        }

        Self {
            pad_l: pl.ceil() as u32,
            pad_t: pt.ceil() as u32,
            pad_r: pr.ceil() as u32,
            pad_b: pb.ceil() as u32,
            reach_l: rl.ceil() as u32,
            reach_t: rt.ceil() as u32,
            reach_r: rr.ceil() as u32,
            reach_b: rb.ceil() as u32,
        }
    }

    #[inline]
    fn corners(&self, r_ceil: u32) -> (u32, u32, u32, u32) {
        (
            self.pad_l + r_ceil + self.reach_l,
            self.pad_t + r_ceil + self.reach_t,
            self.pad_r + r_ceil + self.reach_r,
            self.pad_b + r_ceil + self.reach_b,
        )
    }

    #[inline]
    fn edges(&self) -> (u32, u32, u32, u32) {
        (
            self.pad_l + self.reach_l,
            self.pad_t + self.reach_t,
            self.pad_r + self.reach_r,
            self.pad_b + self.reach_b,
        )
    }
}

#[inline]
fn sd_round_rect(px: f32, py: f32, bx: f32, by: f32, r: f32) -> f32 {
    let r = r.min(bx).min(by);
    let qx = px.abs() - bx + r;
    let qy = py.abs() - by + r;
    qx.max(qy).min(0.0) + qx.max(0.0).hypot(qy.max(0.0)) - r
}

/// Abramowitz & Stegun 7.1.27 (`|error| < 5e-4`), identical to `suite_ui::css_neu`.
#[inline]
fn erf_approx(x: f32) -> f32 {
    let s = if x < 0.0 { -1.0 } else { 1.0 };
    let a = x.abs();
    let t = 1.0 + a * (0.278_393 + a * (0.230_389 + a * (0.000_972 + a * 0.078_108)));
    let t2 = t * t;
    s * (1.0 - 1.0 / (t2 * t2))
}

#[inline]
fn blurred_coverage(sd: f32, blur: f32) -> f32 {
    if blur < 0.5 {
        return (0.5 - sd).clamp(0.0, 1.0);
    }
    let sigma = blur * 0.5;
    0.5 * (1.0 - erf_approx(sd / (sigma * std::f32::consts::SQRT_2)))
}

#[inline]
fn over_premul(top: [f32; 4], bottom: [f32; 4]) -> [f32; 4] {
    let inv = 1.0 - top[3];
    [
        top[0] + bottom[0] * inv,
        top[1] + bottom[1] * inv,
        top[2] + bottom[2] * inv,
        top[3] + bottom[3] * inv,
    ]
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8
}

#[derive(Clone, Copy)]
struct EvalCtx {
    cx: f32,
    cy: f32,
    bx: f32,
    by: f32,
    r: f32,
    surface_rgba: [f32; 4],
    outer_layers: &'static [ShadowLayer],
    inset_layers: &'static [ShadowLayer],
}

/// Evaluate analytical straight-RGBA pixel at `(px, py)` relative to the surface center.
#[inline]
fn eval_pixel(px: f32, py: f32, ctx: &EvalCtx) -> [u8; 4] {
    let body_sd = sd_round_rect(px, py, ctx.bx, ctx.by, ctx.r);
    let body_cov = (0.5 - body_sd).clamp(0.0, 1.0);

    let mut shadows = [0.0f32; 4];
    if body_cov < 1.0 && !ctx.outer_layers.is_empty() {
        for s in ctx.outer_layers.iter().rev() {
            let hx = (ctx.bx + s.spread).max(0.0);
            let hy = (ctx.by + s.spread).max(0.0);
            let sd = sd_round_rect(px - s.ox, py - s.oy, hx, hy, (ctx.r + s.spread).max(0.0));
            let a = s.rgba[3] * blurred_coverage(sd, s.blur);
            let layer = [s.rgba[0] * a, s.rgba[1] * a, s.rgba[2] * a, a];
            shadows = over_premul(layer, shadows);
        }
        let clip = 1.0 - body_cov;
        shadows[0] *= clip;
        shadows[1] *= clip;
        shadows[2] *= clip;
        shadows[3] *= clip;
    }

    let body = if body_cov > 0.0 {
        let mut rgb = [
            ctx.surface_rgba[0],
            ctx.surface_rgba[1],
            ctx.surface_rgba[2],
        ];
        for s in ctx.inset_layers.iter().rev() {
            let hx = (ctx.bx - s.spread).max(0.0);
            let hy = (ctx.by - s.spread).max(0.0);
            let sd = sd_round_rect(px - s.ox, py - s.oy, hx, hy, (ctx.r - s.spread).max(0.0));
            let a = s.rgba[3] * (1.0 - blurred_coverage(sd, s.blur));
            rgb[0] += (s.rgba[0] - rgb[0]) * a;
            rgb[1] += (s.rgba[1] - rgb[1]) * a;
            rgb[2] += (s.rgba[2] - rgb[2]) * a;
        }
        let alpha = ctx.surface_rgba[3] * body_cov;
        [rgb[0] * alpha, rgb[1] * alpha, rgb[2] * alpha, alpha]
    } else {
        [0.0; 4]
    };

    let out = over_premul(body, shadows);
    if out[3] <= 0.001 {
        return [0; 4];
    }
    let inv_a = 1.0 / out[3];
    [
        to_u8(out[0] * inv_a),
        to_u8(out[1] * inv_a),
        to_u8(out[2] * inv_a),
        to_u8(out[3]),
    ]
}

fn rasterize_rect(x0: u32, y0: u32, w: u32, h: u32, ctx: &EvalCtx) -> adv_image::Handle {
    let mut rgba = vec![0u8; w as usize * h as usize * 4];
    for row in 0..h {
        let py = (y0 + row) as f32 + 0.5 - ctx.cy;
        let row_base = row as usize * w as usize * 4;
        for col in 0..w {
            let px = (x0 + col) as f32 + 0.5 - ctx.cx;
            let p = eval_pixel(px, py, ctx);
            let idx = row_base + col as usize * 4;
            rgba[idx..idx + 4].copy_from_slice(&p);
        }
    }
    adv_image::Handle::from_rgba(w, h, rgba)
}

/// Build power-of-two horizontal strips `(len x height)` by replicating a single `1 x height` column.
fn build_h_strips(column: &[[u8; 4]]) -> [adv_image::Handle; 9] {
    let h = column.len() as u32;
    std::array::from_fn(|i| {
        let w = STRIP_LENS[i];
        let mut rgba = vec![0u8; w as usize * h as usize * 4];
        for (row, &px) in column.iter().enumerate() {
            let row_slice = &mut rgba[row * w as usize * 4..(row + 1) * w as usize * 4];
            for chunk in row_slice.as_chunks_mut::<4>().0 {
                *chunk = px;
            }
        }
        adv_image::Handle::from_rgba(w, h, rgba)
    })
}

/// Build power-of-two vertical strips `(width x len)` by replicating a single `width x 1` row.
fn build_v_strips(row: &[[u8; 4]]) -> [adv_image::Handle; 9] {
    let w = row.len() as u32;
    let mut row_bytes = Vec::with_capacity(w as usize * 4);
    for &px in row {
        row_bytes.extend_from_slice(&px);
    }
    std::array::from_fn(|i| {
        let h = STRIP_LENS[i];
        let mut rgba = vec![0u8; w as usize * h as usize * 4];
        for r in 0..h as usize {
            rgba[r * row_bytes.len()..(r + 1) * row_bytes.len()].copy_from_slice(&row_bytes);
        }
        adv_image::Handle::from_rgba(w, h, rgba)
    })
}

struct LruCache<K, V> {
    map: HashMap<K, (u64, Rc<V>)>,
    tick: u64,
    max_entries: usize,
}

impl<K: Copy + Eq + Hash, V> LruCache<K, V> {
    fn new(max_entries: usize) -> Self {
        Self {
            map: HashMap::with_capacity(max_entries),
            tick: 0,
            max_entries,
        }
    }

    fn get_or_build(&mut self, key: K, build: impl FnOnce() -> V) -> Rc<V> {
        self.tick = self.tick.wrapping_add(1);
        if let Some((used, val)) = self.map.get_mut(&key) {
            *used = self.tick;
            return val.clone();
        }
        if self.map.len() >= self.max_entries
            && let Some(oldest) = self
                .map
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| *k)
        {
            self.map.remove(&oldest);
        }
        let val = Rc::new(build());
        self.map.insert(key, (self.tick, val.clone()));
        val
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Slice9Key {
    preset: CssNeuPreset,
    radius_tenths: u16,
    color_key: [u8; 4],
}

struct Slice9Assets {
    ext: SideExtents,
    c_l: u32,
    c_t: u32,
    c_r: u32,
    c_b: u32,
    e_l: u32,
    e_t: u32,
    e_r: u32,
    e_b: u32,
    tl: adv_image::Handle,
    tr: adv_image::Handle,
    bl: adv_image::Handle,
    br: adv_image::Handle,
    top_strips: [adv_image::Handle; 9],
    bot_strips: [adv_image::Handle; 9],
    left_strips: [adv_image::Handle; 9],
    right_strips: [adv_image::Handle; 9],
}

impl Slice9Assets {
    fn build(key: Slice9Key) -> Self {
        let ext = SideExtents::for_preset(key.preset);
        let r = key.radius_tenths as f32 / 10.0;
        let r_ceil = r.ceil() as u32;
        let (c_l, c_t, c_r, c_b) = ext.corners(r_ceil);
        let (e_l, e_t, e_r, e_b) = ext.edges();
        let (outer, inset) = preset_layers(key.preset);
        let surface_rgba = key.color_key.map(|c| c as f32 / 255.0);

        // Reference box large enough that opposing corners and edges are completely decoupled.
        let ref_full_w = c_l + c_r + 16;
        let ref_full_h = c_t + c_b + 16;
        let ref_w = ref_full_w - ext.pad_l - ext.pad_r;
        let ref_h = ref_full_h - ext.pad_t - ext.pad_b;
        let bx = ref_w as f32 * 0.5;
        let by = ref_h as f32 * 0.5;
        let cx = ext.pad_l as f32 + bx;
        let cy = ext.pad_t as f32 + by;
        let ctx = EvalCtx {
            cx,
            cy,
            bx,
            by,
            r,
            surface_rgba,
            outer_layers: outer,
            inset_layers: inset,
        };

        let tl = rasterize_rect(0, 0, c_l, c_t, &ctx);
        let tr = rasterize_rect(ref_full_w - c_r, 0, c_r, c_t, &ctx);
        let bl = rasterize_rect(0, ref_full_h - c_b, c_l, c_b, &ctx);
        let br = rasterize_rect(ref_full_w - c_r, ref_full_h - c_b, c_r, c_b, &ctx);

        let top_col: Vec<[u8; 4]> = (0..e_t)
            .map(|row| eval_pixel(0.0, row as f32 + 0.5 - cy, &ctx))
            .collect();
        let bot_col: Vec<[u8; 4]> = (0..e_b)
            .map(|row| eval_pixel(0.0, (ref_full_h - e_b + row) as f32 + 0.5 - cy, &ctx))
            .collect();
        let left_row: Vec<[u8; 4]> = (0..e_l)
            .map(|col| eval_pixel(col as f32 + 0.5 - cx, 0.0, &ctx))
            .collect();
        let right_row: Vec<[u8; 4]> = (0..e_r)
            .map(|col| eval_pixel((ref_full_w - e_r + col) as f32 + 0.5 - cx, 0.0, &ctx))
            .collect();

        Self {
            ext,
            c_l,
            c_t,
            c_r,
            c_b,
            e_l,
            e_t,
            e_r,
            e_b,
            tl,
            tr,
            bl,
            br,
            top_strips: build_h_strips(&top_col),
            bot_strips: build_h_strips(&bot_col),
            left_strips: build_v_strips(&left_row),
            right_strips: build_v_strips(&right_row),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Slice3HKey {
    preset: CssNeuPreset,
    radius_tenths: u16,
    color_key: [u8; 4],
    h_px: u32,
}

enum Slice3HMid {
    Full(Box<[adv_image::Handle; 9]>),
    Split {
        e_t: u32,
        e_b: u32,
        top: Box<[adv_image::Handle; 9]>,
        bot: Box<[adv_image::Handle; 9]>,
    },
}

struct Slice3HAssets {
    c_l: u32,
    c_r: u32,
    full_h: u32,
    left: adv_image::Handle,
    right: adv_image::Handle,
    mid: Slice3HMid,
}

impl Slice3HAssets {
    fn build(key: Slice3HKey) -> Self {
        let ext = SideExtents::for_preset(key.preset);
        let r = (key.radius_tenths as f32 / 10.0).min(key.h_px as f32 * 0.5);
        let r_ceil = r.ceil() as u32;
        let (c_l, _, c_r, _) = ext.corners(r_ceil);
        let (_, e_t, _, e_b) = ext.edges();
        let (outer, inset) = preset_layers(key.preset);
        let surface_rgba = key.color_key.map(|c| c as f32 / 255.0);

        let full_h = key.h_px + ext.pad_t + ext.pad_b;
        let ref_full_w = c_l + c_r + 16;
        let ref_w = ref_full_w - ext.pad_l - ext.pad_r;
        let bx = ref_w as f32 * 0.5;
        let by = key.h_px as f32 * 0.5;
        let cx = ext.pad_l as f32 + bx;
        let cy = ext.pad_t as f32 + by;
        let ctx = EvalCtx {
            cx,
            cy,
            bx,
            by,
            r,
            surface_rgba,
            outer_layers: outer,
            inset_layers: inset,
        };

        let left = rasterize_rect(0, 0, c_l, full_h, &ctx);
        let right = rasterize_rect(ref_full_w - c_r, 0, c_r, full_h, &ctx);

        let can_omit_center = outer.is_empty() && key.color_key == SURFACE_KEY;
        let mid = if can_omit_center && full_h > e_t + e_b {
            let top_col: Vec<[u8; 4]> = (0..e_t)
                .map(|row| eval_pixel(0.0, row as f32 + 0.5 - cy, &ctx))
                .collect();
            let bot_col: Vec<[u8; 4]> = (0..e_b)
                .map(|row| eval_pixel(0.0, (full_h - e_b + row) as f32 + 0.5 - cy, &ctx))
                .collect();
            Slice3HMid::Split {
                e_t,
                e_b,
                top: Box::new(build_h_strips(&top_col)),
                bot: Box::new(build_h_strips(&bot_col)),
            }
        } else {
            let col: Vec<[u8; 4]> = (0..full_h)
                .map(|row| eval_pixel(0.0, row as f32 + 0.5 - cy, &ctx))
                .collect();
            Slice3HMid::Full(Box::new(build_h_strips(&col)))
        };

        Self {
            c_l,
            c_r,
            full_h,
            left,
            right,
            mid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Slice3VKey {
    preset: CssNeuPreset,
    radius_tenths: u16,
    color_key: [u8; 4],
    w_px: u32,
}

struct Slice3VAssets {
    c_t: u32,
    c_b: u32,
    full_w: u32,
    top: adv_image::Handle,
    bot: adv_image::Handle,
    mid: [adv_image::Handle; 9],
}

impl Slice3VAssets {
    fn build(key: Slice3VKey) -> Self {
        let ext = SideExtents::for_preset(key.preset);
        let r = (key.radius_tenths as f32 / 10.0).min(key.w_px as f32 * 0.5);
        let r_ceil = r.ceil() as u32;
        let (_, c_t, _, c_b) = ext.corners(r_ceil);
        let (outer, inset) = preset_layers(key.preset);
        let surface_rgba = key.color_key.map(|c| c as f32 / 255.0);

        let full_w = key.w_px + ext.pad_l + ext.pad_r;
        let ref_full_h = c_t + c_b + 16;
        let ref_h = ref_full_h - ext.pad_t - ext.pad_b;
        let bx = key.w_px as f32 * 0.5;
        let by = ref_h as f32 * 0.5;
        let cx = ext.pad_l as f32 + bx;
        let cy = ext.pad_t as f32 + by;
        let ctx = EvalCtx {
            cx,
            cy,
            bx,
            by,
            r,
            surface_rgba,
            outer_layers: outer,
            inset_layers: inset,
        };

        let top = rasterize_rect(0, 0, full_w, c_t, &ctx);
        let bot = rasterize_rect(0, ref_full_h - c_b, full_w, c_b, &ctx);
        let row: Vec<[u8; 4]> = (0..full_w)
            .map(|col| eval_pixel(col as f32 + 0.5 - cx, 0.0, &ctx))
            .collect();

        Self {
            c_t,
            c_b,
            full_w,
            top,
            bot,
            mid: build_v_strips(&row),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SmallKey {
    preset: CssNeuPreset,
    radius_tenths: u16,
    color_key: [u8; 4],
    w_px: u32,
    h_px: u32,
}

struct SmallAsset {
    full_w: u32,
    full_h: u32,
    handle: adv_image::Handle,
}

impl SmallAsset {
    fn build(key: SmallKey) -> Self {
        let ext = SideExtents::for_preset(key.preset);
        let r = (key.radius_tenths as f32 / 10.0)
            .min(key.w_px as f32 * 0.5)
            .min(key.h_px as f32 * 0.5);
        let (outer, inset) = preset_layers(key.preset);
        let surface_rgba = key.color_key.map(|c| c as f32 / 255.0);
        let full_w = key.w_px + ext.pad_l + ext.pad_r;
        let full_h = key.h_px + ext.pad_t + ext.pad_b;
        let bx = key.w_px as f32 * 0.5;
        let by = key.h_px as f32 * 0.5;
        let ctx = EvalCtx {
            cx: ext.pad_l as f32 + bx,
            cy: ext.pad_t as f32 + by,
            bx,
            by,
            r,
            surface_rgba,
            outer_layers: outer,
            inset_layers: inset,
        };
        let handle = rasterize_rect(0, 0, full_w, full_h, &ctx);
        Self {
            full_w,
            full_h,
            handle,
        }
    }
}

thread_local! {
    static SLICE9_CACHE: RefCell<LruCache<Slice9Key, Slice9Assets>> =
        RefCell::new(LruCache::new(MAX_SLICE9_ENTRIES));
    static SLICE3_H_CACHE: RefCell<LruCache<Slice3HKey, Slice3HAssets>> =
        RefCell::new(LruCache::new(MAX_SLICE3_H_ENTRIES));
    static SLICE3_V_CACHE: RefCell<LruCache<Slice3VKey, Slice3VAssets>> =
        RefCell::new(LruCache::new(MAX_SLICE3_V_ENTRIES));
    static SMALL_CACHE: RefCell<LruCache<SmallKey, SmallAsset>> =
        RefCell::new(LruCache::new(MAX_SMALL_ENTRIES));
}

#[derive(Clone, Copy)]
struct DrawTarget<'a> {
    opacity: f32,
    viewport: &'a Rectangle,
}

#[inline]
fn draw_piece(
    renderer: &mut iced::Renderer,
    handle: &adv_image::Handle,
    x: f32,
    y: f32,
    w: u32,
    h: u32,
    target: DrawTarget<'_>,
) {
    use iced::advanced::image::Renderer as _;

    // tiny-skia's integer draw_pixmap path truncates negative coords by 1px when scale == 1.0.
    // Apply the microscopic transform workaround ONLY to pieces starting before the viewport.
    let scale = if x < target.viewport.x || y < target.viewport.y {
        0.99999
    } else {
        1.0
    };
    let bounds = Rectangle {
        x,
        y,
        width: w as f32 * scale,
        height: h as f32 * scale,
    };
    if !bounds.intersects(target.viewport) {
        return;
    }
    renderer.draw_image(
        adv_image::Image {
            handle: handle.clone(),
            filter_method: adv_image::FilterMethod::Nearest,
            rotation: iced::Radians(0.0),
            border_radius: 0.0.into(),
            opacity: target.opacity,
            snap: false,
        },
        bounds,
        *target.viewport,
    );
}

#[inline]
fn draw_h_span(
    renderer: &mut iced::Renderer,
    strips: &[adv_image::Handle; 9],
    mut x: f32,
    y: f32,
    mut rem: u32,
    h: u32,
    target: DrawTarget<'_>,
) {
    if rem == 0
        || y + h as f32 <= target.viewport.y
        || y >= target.viewport.y + target.viewport.height
    {
        return;
    }
    for i in (0..STRIP_LENS.len()).rev() {
        let len = STRIP_LENS[i];
        while rem >= len {
            draw_piece(renderer, &strips[i], x, y, len, h, target);
            x += len as f32;
            rem -= len;
        }
    }
}

#[inline]
fn draw_v_span(
    renderer: &mut iced::Renderer,
    strips: &[adv_image::Handle; 9],
    x: f32,
    mut y: f32,
    w: u32,
    mut rem: u32,
    target: DrawTarget<'_>,
) {
    if rem == 0
        || x + w as f32 <= target.viewport.x
        || x >= target.viewport.x + target.viewport.width
    {
        return;
    }
    for i in (0..STRIP_LENS.len()).rev() {
        let len = STRIP_LENS[i];
        while rem >= len {
            draw_piece(renderer, &strips[i], x, y, w, len, target);
            y += len as f32;
            rem -= len;
        }
    }
}

#[inline]
fn fill_solid_rect(renderer: &mut iced::Renderer, rect: Rectangle, color: Color) {
    use iced::advanced::Renderer as _;

    if rect.width <= 0.0 || rect.height <= 0.0 {
        return;
    }
    renderer.fill_quad(
        Quad {
            bounds: rect,
            border: Border::default(),
            shadow: Shadow::default(),
            snap: false,
        },
        Background::Color(color),
    );
}

/// Container widget rendering pixel-faithful Dark Neumorphism surfaces.
pub struct CssNeuSurface<'a, Message> {
    content: Element<'a, Message>,
    preset: CssNeuPreset,
    radius: f32,
    surface_color: Color,
    padding: Padding,
    width: Length,
    height: Length,
    opacity: f32,
}

impl<'a, Message> CssNeuSurface<'a, Message> {
    pub fn new(content: impl Into<Element<'a, Message>>, preset: CssNeuPreset) -> Self {
        Self {
            content: content.into(),
            preset,
            radius: ThemeTokens::CONTROL_RADIUS,
            surface_color: ThemeTokens::SURFACE,
            padding: Padding::ZERO,
            width: Length::Shrink,
            height: Length::Shrink,
            opacity: 1.0,
        }
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.surface_color = color;
        self
    }

    pub fn padding(mut self, padding: impl Into<Padding>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn width(mut self, width: impl Into<Length>) -> Self {
        self.width = width.into();
        self
    }

    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = height.into();
        self
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    fn draw_accent_ring(&self, renderer: &mut iced::Renderer, bounds: Rectangle, eff_radius: f32) {
        use iced::advanced::Renderer as _;

        if !preset_accent_ring(self.preset) {
            return;
        }
        let ring = Rectangle {
            x: bounds.x - 1.0,
            y: bounds.y - 1.0,
            width: bounds.width + 2.0,
            height: bounds.height + 2.0,
        };
        renderer.fill_quad(
            Quad {
                bounds: ring,
                border: Border {
                    color: Color::from_rgba(
                        ACCENT_BORDER[0],
                        ACCENT_BORDER[1],
                        ACCENT_BORDER[2],
                        ACCENT_BORDER[3] * self.opacity,
                    ),
                    width: 1.0,
                    radius: (eff_radius + 1.0).into(),
                },
                shadow: Shadow::default(),
                snap: false,
            },
            Background::Color(Color::TRANSPARENT),
        );
    }

    fn draw_slice9_body(
        &self,
        renderer: &mut iced::Renderer,
        assets: &Slice9Assets,
        bounds: Rectangle,
        size_px: (u32, u32),
        color_key: [u8; 4],
        target: DrawTarget<'_>,
    ) {
        let (w_px, h_px) = size_px;
        let ext = assets.ext;
        let full_w = w_px + ext.pad_l + ext.pad_r;
        let full_h = h_px + ext.pad_t + ext.pad_b;
        let x0 = bounds.x.round() - ext.pad_l as f32;
        let y0 = bounds.y.round() - ext.pad_t as f32;

        // Solid centre: window background is already `ThemeTokens::SURFACE` (`#141414`), so
        // full-opacity `#141414` surfaces need zero centre quads or images.
        let omit_center = color_key == SURFACE_KEY && (self.opacity - 1.0).abs() < f32::EPSILON;

        if !omit_center {
            let mut fill_color = self.surface_color;
            fill_color.a *= self.opacity;
            let mid_w = full_w - assets.c_l - assets.c_r;
            let inner_h = full_h.saturating_sub(assets.e_t + assets.e_b);
            fill_solid_rect(
                renderer,
                Rectangle {
                    x: x0 + assets.c_l as f32,
                    y: y0 + assets.e_t as f32,
                    width: mid_w as f32,
                    height: inner_h as f32,
                },
                fill_color,
            );
            let side_h = full_h - assets.c_t - assets.c_b;
            if assets.c_l > assets.e_l {
                fill_solid_rect(
                    renderer,
                    Rectangle {
                        x: x0 + assets.e_l as f32,
                        y: y0 + assets.c_t as f32,
                        width: (assets.c_l - assets.e_l) as f32,
                        height: side_h as f32,
                    },
                    fill_color,
                );
            }
            if assets.c_r > assets.e_r {
                fill_solid_rect(
                    renderer,
                    Rectangle {
                        x: x0 + (full_w - assets.c_r) as f32,
                        y: y0 + assets.c_t as f32,
                        width: (assets.c_r - assets.e_r) as f32,
                        height: side_h as f32,
                    },
                    fill_color,
                );
            }
        }

        // 4 fixed corners.
        draw_piece(renderer, &assets.tl, x0, y0, assets.c_l, assets.c_t, target);
        draw_piece(
            renderer,
            &assets.tr,
            x0 + (full_w - assets.c_r) as f32,
            y0,
            assets.c_r,
            assets.c_t,
            target,
        );
        draw_piece(
            renderer,
            &assets.bl,
            x0,
            y0 + (full_h - assets.c_b) as f32,
            assets.c_l,
            assets.c_b,
            target,
        );
        draw_piece(
            renderer,
            &assets.br,
            x0 + (full_w - assets.c_r) as f32,
            y0 + (full_h - assets.c_b) as f32,
            assets.c_r,
            assets.c_b,
            target,
        );

        // 4 straight edge spans using exact power-of-two strips.
        let h_span = full_w - assets.c_l - assets.c_r;
        let v_span = full_h - assets.c_t - assets.c_b;
        draw_h_span(
            renderer,
            &assets.top_strips,
            x0 + assets.c_l as f32,
            y0,
            h_span,
            assets.e_t,
            target,
        );
        draw_h_span(
            renderer,
            &assets.bot_strips,
            x0 + assets.c_l as f32,
            y0 + (full_h - assets.e_b) as f32,
            h_span,
            assets.e_b,
            target,
        );
        draw_v_span(
            renderer,
            &assets.left_strips,
            x0,
            y0 + assets.c_t as f32,
            assets.e_l,
            v_span,
            target,
        );
        draw_v_span(
            renderer,
            &assets.right_strips,
            x0 + (full_w - assets.e_r) as f32,
            y0 + assets.c_t as f32,
            assets.e_r,
            v_span,
            target,
        );
    }
}

pub fn css_neu_surface<'a, Message>(
    content: impl Into<Element<'a, Message>>,
    preset: CssNeuPreset,
) -> CssNeuSurface<'a, Message> {
    CssNeuSurface::new(content, preset)
}

impl<'a, Message> Widget<Message, iced::Theme, iced::Renderer> for CssNeuSurface<'a, Message> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        Size::new(self.width, self.height)
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        layout::padded(limits, self.width, self.height, self.padding, |inner| {
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, inner)
        })
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content.as_widget_mut().operate(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            operation,
        );
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout.children().next().unwrap(),
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;

        let bounds = layout.bounds();
        let w_px = bounds.width.round().max(1.0) as u32;
        let h_px = bounds.height.round().max(1.0) as u32;

        if self.preset == CssNeuPreset::Flat {
            let mut bg = self.surface_color;
            bg.a *= self.opacity;
            renderer.fill_quad(
                Quad {
                    bounds,
                    border: Border {
                        color: Color::TRANSPARENT,
                        width: 0.0,
                        radius: self.radius.into(),
                    },
                    shadow: Shadow::default(),
                    snap: false,
                },
                Background::Color(bg),
            );
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout.children().next().unwrap(),
                cursor,
                viewport,
            );
            return;
        }

        let color_key = [
            to_u8(self.surface_color.r),
            to_u8(self.surface_color.g),
            to_u8(self.surface_color.b),
            to_u8(self.surface_color.a),
        ];
        let eff_radius = self.radius.min(bounds.width * 0.5).min(bounds.height * 0.5);
        let radius_tenths = (eff_radius * 10.0).round() as u16;
        let r_ceil = (radius_tenths as f32 / 10.0).ceil() as u32;
        let ext = SideExtents::for_preset(self.preset);
        let (c_l, c_t, c_r, c_b) = ext.corners(r_ceil);
        let full_w = w_px + ext.pad_l + ext.pad_r;
        let full_h = h_px + ext.pad_t + ext.pad_b;

        let outer_rect = Rectangle {
            x: bounds.x.round() - ext.pad_l as f32,
            y: bounds.y.round() - ext.pad_t as f32,
            width: full_w as f32,
            height: full_h as f32,
        };
        if !outer_rect.intersects(viewport) {
            // Still let children draw in case any child overflows, though normally bounded.
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout.children().next().unwrap(),
                cursor,
                viewport,
            );
            return;
        }

        let split_x = full_w > c_l + c_r;
        let split_y = full_h > c_t + c_b;
        let target = DrawTarget {
            opacity: self.opacity,
            viewport,
        };

        if split_x && split_y {
            let key = Slice9Key {
                preset: self.preset,
                radius_tenths,
                color_key,
            };
            let assets = SLICE9_CACHE.with(|c| {
                c.borrow_mut()
                    .get_or_build(key, || Slice9Assets::build(key))
            });
            self.draw_slice9_body(renderer, &assets, bounds, (w_px, h_px), color_key, target);
        } else if split_x {
            let key = Slice3HKey {
                preset: self.preset,
                radius_tenths,
                color_key,
                h_px,
            };
            let assets = SLICE3_H_CACHE.with(|c| {
                c.borrow_mut()
                    .get_or_build(key, || Slice3HAssets::build(key))
            });
            let x0 = outer_rect.x;
            let y0 = outer_rect.y;
            let h_span = full_w - assets.c_l - assets.c_r;
            draw_piece(
                renderer,
                &assets.left,
                x0,
                y0,
                assets.c_l,
                assets.full_h,
                target,
            );
            draw_piece(
                renderer,
                &assets.right,
                x0 + (full_w - assets.c_r) as f32,
                y0,
                assets.c_r,
                assets.full_h,
                target,
            );
            match &assets.mid {
                Slice3HMid::Full(strips) => {
                    draw_h_span(
                        renderer,
                        strips,
                        x0 + assets.c_l as f32,
                        y0,
                        h_span,
                        assets.full_h,
                        target,
                    );
                }
                Slice3HMid::Split { e_t, e_b, top, bot } => {
                    if (self.opacity - 1.0).abs() >= f32::EPSILON {
                        let mut fill_color = self.surface_color;
                        fill_color.a *= self.opacity;
                        fill_solid_rect(
                            renderer,
                            Rectangle {
                                x: x0 + assets.c_l as f32,
                                y: y0 + *e_t as f32,
                                width: h_span as f32,
                                height: (assets.full_h - *e_t - *e_b) as f32,
                            },
                            fill_color,
                        );
                    }
                    draw_h_span(
                        renderer,
                        top,
                        x0 + assets.c_l as f32,
                        y0,
                        h_span,
                        *e_t,
                        target,
                    );
                    draw_h_span(
                        renderer,
                        bot,
                        x0 + assets.c_l as f32,
                        y0 + (assets.full_h - *e_b) as f32,
                        h_span,
                        *e_b,
                        target,
                    );
                }
            }
        } else if split_y {
            let key = Slice3VKey {
                preset: self.preset,
                radius_tenths,
                color_key,
                w_px,
            };
            let assets = SLICE3_V_CACHE.with(|c| {
                c.borrow_mut()
                    .get_or_build(key, || Slice3VAssets::build(key))
            });
            let x0 = outer_rect.x;
            let y0 = outer_rect.y;
            let v_span = full_h - assets.c_t - assets.c_b;
            draw_piece(
                renderer,
                &assets.top,
                x0,
                y0,
                assets.full_w,
                assets.c_t,
                target,
            );
            draw_piece(
                renderer,
                &assets.bot,
                x0,
                y0 + (full_h - assets.c_b) as f32,
                assets.full_w,
                assets.c_b,
                target,
            );
            draw_v_span(
                renderer,
                &assets.mid,
                x0,
                y0 + assets.c_t as f32,
                assets.full_w,
                v_span,
                target,
            );
        } else {
            let key = SmallKey {
                preset: self.preset,
                radius_tenths,
                color_key,
                w_px,
                h_px,
            };
            let asset =
                SMALL_CACHE.with(|c| c.borrow_mut().get_or_build(key, || SmallAsset::build(key)));
            draw_piece(
                renderer,
                &asset.handle,
                outer_rect.x,
                outer_rect.y,
                asset.full_w,
                asset.full_h,
                target,
            );
        }

        self.draw_accent_ring(renderer, bounds, eff_radius);
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout.children().next().unwrap(),
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<iced::advanced::overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a, Message: 'a> From<CssNeuSurface<'a, Message>> for Element<'a, Message> {
    fn from(surface: CssNeuSurface<'a, Message>) -> Self {
        Self::new(surface)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asymmetric_extents_preserve_all_visible_shadow_pixels() {
        let surface_rgba = SURFACE_KEY.map(|c| c as f32 / 255.0);
        for preset in [
            CssNeuPreset::Raised,
            CssNeuPreset::RaisedSoft,
            CssNeuPreset::InsetSmall,
            CssNeuPreset::Inset,
            CssNeuPreset::ActiveInsetGlow,
            CssNeuPreset::NoticeShadow,
            CssNeuPreset::KnobChecked,
            CssNeuPreset::DotActive,
            CssNeuPreset::ProgressGlow,
            CssNeuPreset::TopBarShadow,
        ] {
            let ext = SideExtents::for_preset(preset);
            let (outer, inset) = preset_layers(preset);
            let (w, h, r) = (300u32, 180u32, 16.0f32);
            let bx = w as f32 * 0.5;
            let by = h as f32 * 0.5;
            let ctx = EvalCtx {
                cx: 0.0,
                cy: 0.0,
                bx,
                by,
                r,
                surface_rgba,
                outer_layers: outer,
                inset_layers: inset,
            };
            // Verify pixels just outside our asymmetric pad have near-zero alpha (<= 1/255).
            for (px, py) in [
                (-bx - ext.pad_l as f32 - 0.5, 0.0),
                (bx + ext.pad_r as f32 + 0.5, 0.0),
                (0.0, -by - ext.pad_t as f32 - 0.5),
                (0.0, by + ext.pad_b as f32 + 0.5),
            ] {
                let p = eval_pixel(px, py, &ctx);
                assert!(
                    p[3] <= 1,
                    "preset {preset:?} had alpha={} outside pad at ({px},{py})",
                    p[3]
                );
            }
            // Verify pixels strictly inside reach match pure surface color (<= 1/255).
            for (px, py) in [
                (-bx + ext.reach_l as f32 + 0.5, 0.0),
                (bx - ext.reach_r as f32 - 0.5, 0.0),
                (0.0, -by + ext.reach_t as f32 + 0.5),
                (0.0, by - ext.reach_b as f32 - 0.5),
            ] {
                let p = eval_pixel(px, py, &ctx);
                for ch in 0..4 {
                    let diff = p[ch].abs_diff(SURFACE_KEY[ch]);
                    assert!(
                        diff <= 1,
                        "preset {preset:?} channel {ch} diff={diff} inside reach at ({px},{py})"
                    );
                }
            }
        }
    }

    #[test]
    fn slice9_corners_and_edges_cover_without_overlap() {
        for (preset, w, h, r) in [
            (CssNeuPreset::Raised, 940u32, 420u32, 22.0f32),
            (CssNeuPreset::InsetSmall, 900, 320, 16.0),
            (CssNeuPreset::NoticeShadow, 920, 96, 16.0),
        ] {
            let ext = SideExtents::for_preset(preset);
            let (c_l, c_t, c_r, c_b) = ext.corners(r.ceil() as u32);
            let (e_l, e_t, e_r, e_b) = ext.edges();
            let full_w = w + ext.pad_l + ext.pad_r;
            let full_h = h + ext.pad_t + ext.pad_b;
            assert!(full_w > c_l + c_r && full_h > c_t + c_b);

            let rects = vec![
                (0, 0, c_l, c_t),
                (full_w - c_r, 0, c_r, c_t),
                (0, full_h - c_b, c_l, c_b),
                (full_w - c_r, full_h - c_b, c_r, c_b),
                (c_l, 0, full_w - c_l - c_r, e_t),
                (c_l, full_h - e_b, full_w - c_l - c_r, e_b),
                (0, c_t, e_l, full_h - c_t - c_b),
                (full_w - e_r, c_t, e_r, full_h - c_t - c_b),
                // Centre quads
                (c_l, e_t, full_w - c_l - c_r, full_h - e_t - e_b),
                (e_l, c_t, c_l - e_l, full_h - c_t - c_b),
                (full_w - c_r, c_t, c_r - e_r, full_h - c_t - c_b),
            ];
            // Check exact total area equals full_w * full_h and no pair overlaps.
            let total_area: u64 = rects
                .iter()
                .map(|&(_, _, rw, rh)| rw as u64 * rh as u64)
                .sum();
            assert_eq!(total_area, full_w as u64 * full_h as u64);
            for i in 0..rects.len() {
                let (ax, ay, aw, ah) = rects[i];
                for &(bx, by, bw, bh) in &rects[i + 1..] {
                    let overlap_x = ax < bx + bw && bx < ax + aw;
                    let overlap_y = ay < by + bh && by < ay + ah;
                    assert!(
                        !(overlap_x && overlap_y),
                        "overlap between {:?} and {:?}",
                        rects[i],
                        (bx, by, bw, bh)
                    );
                }
            }
        }
    }
}
