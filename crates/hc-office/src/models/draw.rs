//! Draws a 3D model as a picture, dot by dot and without a graphics card.
//!
//! The model is moved to the middle, made to fit a box of one, turned, and
//! looked at from far enough to see all of it from any side: the camera that
//! Office gives a new model. So turning never changes how large it looks.

use craft_mesh::{AlphaMode, Limits, Material, Scene, TextureRef, Wrap, transform_point};

use crate::{OfficeError, Result};

/// How wide the camera sees, in degrees.
pub(super) const FIELD: f64 = 45.0;
/// The longer side of a picture, in dots.
const FINE: f64 = 1000.0;
/// Dots drawn for each dot of the picture along a side, for smooth edges.
const OVER: usize = 2;
/// The longer side of a picture on a surface: larger ones are made smaller.
const SKIN: u32 = 1024;

type Vec3 = [f64; 3];
/// Turns a point: three rows.
pub(super) type Turn = [Vec3; 3];

pub(super) fn apply(m: &Turn, p: Vec3) -> Vec3 {
    m.map(|r| r[0] * p[0] + r[1] * p[1] + r[2] * p[2])
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn unit(a: Vec3) -> Vec3 {
    let long = dot(a, a).sqrt();
    if long > 0.0 {
        a.map(|v| v / long)
    } else {
        [0.0, 0.0, 1.0]
    }
}

/// A corner of a triangle, in the box of one.
#[derive(Clone, Copy)]
struct Corner {
    at: Vec3,
    /// Which way the surface looks.
    out: Vec3,
    uv: [f32; 2],
    color: [f32; 4],
}

struct Triangle {
    corners: [Corner; 3],
    look: usize,
}

/// A picture on a surface, its colours as light and not as in a file.
struct Skin {
    wide: usize,
    high: usize,
    dots: Vec<[f32; 4]>,
    of: TextureRef,
}

fn wrapped(v: f32, wrap: Wrap) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    match wrap {
        Wrap::Repeat => v.rem_euclid(1.0),
        Wrap::Clamp => v.clamp(0.0, 1.0),
        Wrap::Mirror => {
            let v = v.rem_euclid(2.0);
            if v > 1.0 { 2.0 - v } else { v }
        }
    }
}

impl Skin {
    fn at(&self, uv: [f32; 2]) -> [f32; 4] {
        let uv = self.of.transform.map_or(uv, |t| t.apply(uv));
        let place = |v: f32, wrap: Wrap, side: usize| {
            let v = wrapped(v, wrap) * side as f32 - 0.5;
            let low = v.floor();
            let near = |i: f32| match wrap {
                Wrap::Repeat => i.rem_euclid(side as f32) as usize % side,
                _ => (i.max(0.0) as usize).min(side - 1),
            };
            (near(low), near(low + 1.0), v - low)
        };
        let (x0, x1, fx) = place(uv[0], self.of.wrap[0], self.wide);
        let (y0, y1, fy) = place(uv[1], self.of.wrap[1], self.high);
        let dot = |x: usize, y: usize| self.dots[y * self.wide + x];
        let (a, b, c, d) = (dot(x0, y0), dot(x1, y0), dot(x0, y1), dot(x1, y1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let low = c[i] + (d[i] - c[i]) * fx;
            top + (low - top) * fy
        })
    }
}

/// How a surface looks.
struct Look {
    color: [f32; 4],
    glow: [f32; 3],
    /// How much it mirrors the lights, and how sharply.
    shine: f32,
    sharp: f32,
    metal: f32,
    unlit: bool,
    both_sides: bool,
    alpha: AlphaMode,
    skin: Option<Skin>,
    glowing: Option<Skin>,
}

/// The model, ready to be drawn from any side.
pub(super) struct Ready {
    triangles: Vec<Triangle>,
    looks: Vec<Look>,
    /// Its middle, and how many of its units make one, as in the file.
    pub(super) middle: Vec3,
    pub(super) longest: f64,
    /// From the middle to its farthest point, in the box of one.
    reach: f64,
}

/// A picture of the model.
pub(super) struct Shot {
    pub(super) png: Vec<u8>,
    /// How much of the camera's square view the picture takes.
    pub(super) wide: f64,
    pub(super) high: f64,
}

fn skin(scene: &Scene, of: Option<TextureRef>) -> Option<Skin> {
    let of = of?;
    let data = scene.images.get(of.image)?.data.as_deref()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16_384);
    limits.max_image_height = Some(16_384);
    reader.limits(limits);
    let mut picture = reader.decode().ok()?;
    if picture.width().max(picture.height()) > SKIN {
        picture = picture.thumbnail(SKIN, SKIN);
    }
    let picture = picture.into_rgba8();
    let light: [f32; 256] = std::array::from_fn(|i| craft_mesh::srgb_to_linear(i as f32 / 255.0));
    let dots = picture.pixels().map(|p| {
        let [r, g, b, a] = p.0;
        [
            light[r as usize],
            light[g as usize],
            light[b as usize],
            f32::from(a) / 255.0,
        ]
    });
    Some(Skin {
        wide: picture.width() as usize,
        high: picture.height() as usize,
        dots: dots.collect(),
        of,
    })
}

fn look(scene: &Scene, m: &Material) -> Look {
    let rough = m.roughness.clamp(0.0, 1.0);
    Look {
        color: m.base_color,
        glow: m.emissive,
        shine: (1.0 - rough) * (0.25 + 0.5 * m.metallic.clamp(0.0, 1.0)),
        sharp: 4.0 + 120.0 * (1.0 - rough).powi(2),
        metal: m.metallic.clamp(0.0, 1.0),
        unlit: m.unlit,
        both_sides: m.double_sided,
        alpha: m.alpha_mode,
        skin: skin(scene, m.base_color_texture),
        glowing: skin(scene, m.emissive_texture),
    }
}

impl Ready {
    pub(super) fn of(scene: &Scene, limits: &Limits) -> Result<Self> {
        let bad = |e: craft_mesh::Error| OfficeError(format!("The 3D model cannot be read: {e}"));
        let mut looks: Vec<Look> = scene.materials.iter().map(|m| look(scene, m)).collect();
        looks.push(Look {
            both_sides: true,
            ..look(scene, &Material::plain("", [0.6, 0.6, 0.6, 1.0]))
        });
        let plain = looks.len() - 1;
        let mut triangles = Vec::new();
        let meshes: Vec<_> = scene.meshes.iter().map(|m| m.unified()).collect();
        for (which, place) in scene.instances(limits).map_err(bad)? {
            let (Some(mesh), Some(parts)) = (meshes.get(which), scene.meshes.get(which)) else {
                continue;
            };
            let mirrored = craft_mesh::is_mirror(&place);
            for (part, from) in mesh.parts.iter().zip(&parts.parts) {
                let look = from.material.filter(|m| *m < plain).unwrap_or(plain);
                // The same mesh may be there many times.
                if triangles.len() + part.len() > limits.max_triangles {
                    return Err(OfficeError("The 3D model is too large.".into()));
                }
                for t in part {
                    let t = if mirrored { [t[0], t[2], t[1]] } else { *t };
                    let at = t.map(|i| transform_point(&place, mesh.positions[i as usize]));
                    if at.iter().flatten().any(|v| !v.is_finite()) {
                        continue;
                    }
                    let flat = cross(sub(at[1], at[0]), sub(at[2], at[0]));
                    if dot(flat, flat) == 0.0 {
                        continue;
                    }
                    let corners = std::array::from_fn(|k| {
                        let i = t[k] as usize;
                        let own = mesh.normals.get(i).copied();
                        let own = own.map(|n| craft_mesh::transform_normal(&place, n));
                        let own = own.filter(|n| dot(*n, *n).is_normal());
                        Corner {
                            at: at[k],
                            out: unit(own.unwrap_or(flat)),
                            uv: mesh.uvs.get(i).copied().unwrap_or_default(),
                            color: mesh.colors.get(i).copied().unwrap_or([1.0; 4]),
                        }
                    });
                    triangles.push(Triangle { corners, look });
                }
            }
        }
        let points = || {
            triangles
                .iter()
                .flat_map(|t| t.corners.iter().map(|c| c.at))
        };
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for p in points() {
            for i in 0..3 {
                low[i] = low[i].min(p[i]);
                high[i] = high[i].max(p[i]);
            }
        }
        let size = sub(high, low);
        let longest = size[0].max(size[1]).max(size[2]);
        if triangles.is_empty() || !longest.is_normal() {
            return Err(OfficeError(
                "There is nothing to see in the 3D model.".into(),
            ));
        }
        let middle: Vec3 = std::array::from_fn(|i| low[i] + size[i] / 2.0);
        let mut reach: f64 = 0.0;
        for t in &mut triangles {
            for c in &mut t.corners {
                c.at = sub(c.at, middle).map(|v| v / longest);
                reach = reach.max(dot(c.at, c.at));
            }
        }
        Ok(Self {
            triangles,
            looks,
            middle,
            longest,
            reach: reach.sqrt(),
        })
    }

    /// How far the camera stands from the middle, in the box of one.
    pub(super) fn far(&self) -> f64 {
        self.reach / (FIELD / 2.0).to_radians().sin() * 1.02
    }

    /// Draws the model, turned.
    pub(super) fn shoot(&self, turn: &Turn) -> Result<Shot> {
        let far = self.far();
        let zoom = 1.0 / (FIELD / 2.0).to_radians().tan();
        let seen: Vec<[Vec3; 3]> = (self.triangles.iter())
            .map(|t| t.corners.each_ref().map(|c| apply(turn, c.at)))
            .collect();
        // Where a point falls, from -1 to 1 across the camera's view.
        let fall = |p: Vec3| [zoom * p[0] / (far - p[2]), zoom * p[1] / (far - p[2])];
        let (mut wide, mut high) = (0.0f64, 0.0f64);
        for p in seen.iter().flatten() {
            let [x, y] = fall(*p);
            wide = wide.max(x.abs());
            high = high.max(y.abs());
        }
        // A sheet seen from its edge is still something to pick.
        let long = wide.max(high);
        (wide, high) = (wide.max(long / 100.0), high.max(long / 100.0));
        let dots = FINE / long;
        let (w, h) = ((wide * dots).ceil(), (high * dots).ceil());
        (wide, high) = (w / dots, h / dots);
        let (w, h) = (w as usize, h as usize);
        let mut paper = Paper::new(w * OVER, h * OVER);
        let half = [paper.wide as f64 / 2.0, paper.high as f64 / 2.0];
        let scale = dots * OVER as f64 / 2.0;
        let mut later = Vec::new();
        for (i, (t, at)) in self.triangles.iter().zip(&seen).enumerate() {
            let look = &self.looks[t.look];
            let flat = cross(sub(at[1], at[0]), sub(at[2], at[0]));
            // The eye is in front, not infinitely far.
            let away = dot(flat, sub([0.0, 0.0, far], at[0])) <= 0.0;
            if away && !look.both_sides {
                continue;
            }
            if matches!(look.alpha, AlphaMode::Blend) {
                later.push((at.iter().map(|p| p[2]).sum::<f64>(), i, away));
                continue;
            }
            self.fill(&mut paper, i, at, turn, away, &fall, half, scale);
        }
        // What shows things behind it goes on last, the nearest at the end.
        later.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, i, away) in later {
            self.fill(&mut paper, i, &seen[i], turn, away, &fall, half, scale);
        }
        Ok(Shot {
            png: paper.png(w, h)?,
            wide,
            high,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn fill(
        &self,
        paper: &mut Paper,
        which: usize,
        at: &[Vec3; 3],
        turn: &Turn,
        away: bool,
        fall: &dyn Fn(Vec3) -> [f64; 2],
        half: [f64; 2],
        scale: f64,
    ) {
        let t = &self.triangles[which];
        let look = &self.looks[t.look];
        let far = self.far();
        let on = at.map(|p| {
            let [x, y] = fall(p);
            [half[0] + x * scale, half[1] - y * scale]
        });
        let area = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let whole = area(on[0], on[1], on[2]);
        if !whole.is_normal() {
            return;
        }
        // One over how far each corner is, which changes evenly on paper.
        let near = at.map(|p| 1.0 / (far - p[2]));
        let outs = t.corners.each_ref().map(|c| {
            let n = apply(turn, c.out);
            if away { n.map(|v| -v) } else { n }
        });
        let range = |i: usize, most: usize| {
            let low = on[0][i].min(on[1][i]).min(on[2][i]);
            let high = on[0][i].max(on[1][i]).max(on[2][i]);
            (low - 0.5).ceil().max(0.0) as usize
                ..((high - 0.5).floor() + 1.0).clamp(0.0, most as f64) as usize
        };
        let across = range(0, paper.wide);
        let blend = matches!(look.alpha, AlphaMode::Blend);
        for y in range(1, paper.high) {
            for x in across.clone() {
                let p = [x as f64 + 0.5, y as f64 + 0.5];
                let share = [
                    area(on[1], on[2], p) / whole,
                    area(on[2], on[0], p) / whole,
                    area(on[0], on[1], p) / whole,
                ];
                if share.iter().any(|s| *s < 0.0) {
                    continue;
                }
                let depth: f64 = (0..3).map(|i| share[i] * near[i]).sum();
                let spot = y * paper.wide + x;
                if depth as f32 <= paper.depth[spot] {
                    continue;
                }
                let part: [f64; 3] = std::array::from_fn(|i| share[i] * near[i] / depth);
                let mix = |of: &dyn Fn(&Corner) -> f32| -> f32 {
                    let of = t.corners.each_ref().map(of);
                    (0..3).map(|i| part[i] as f32 * of[i]).sum()
                };
                let mut color: [f32; 4] =
                    std::array::from_fn(|i| look.color[i] * mix(&|c| c.color[i]));
                if let Some(skin) = &look.skin {
                    let uv = [mix(&|c| c.uv[0]), mix(&|c| c.uv[1])];
                    let dot = skin.at(uv);
                    for i in 0..4 {
                        color[i] *= dot[i];
                    }
                }
                let alpha = match look.alpha {
                    AlphaMode::Opaque => 1.0,
                    AlphaMode::Mask(least) if color[3] < least => continue,
                    AlphaMode::Mask(_) => 1.0,
                    AlphaMode::Blend => color[3].clamp(0.0, 1.0),
                };
                let mut glow = look.glow;
                if let Some(skin) = &look.glowing {
                    let dot = skin.at([mix(&|c| c.uv[0]), mix(&|c| c.uv[1])]);
                    for i in 0..3 {
                        glow[i] *= dot[i];
                    }
                }
                let lit = if look.unlit {
                    [color[0], color[1], color[2]]
                } else {
                    let to = |from: &[Vec3; 3]| -> Vec3 {
                        std::array::from_fn(|k| (0..3).map(|i| part[i] * from[i][k]).sum())
                    };
                    let eye = unit(sub([0.0, 0.0, far], to(at)));
                    lit(look, color, glow, unit(to(&outs)), eye)
                };
                let under = &mut paper.dots[spot];
                for i in 0..3 {
                    under[i] = lit[i] * alpha + under[i] * (1.0 - alpha);
                }
                under[3] = alpha + under[3] * (1.0 - alpha);
                if !blend {
                    paper.depth[spot] = depth as f32;
                }
            }
        }
    }
}

/// The lights: from where, and how strong. The first is above on the left.
const LIGHTS: [(Vec3, f32); 3] = [
    ([-0.45, 0.65, 0.61], 0.62),
    ([0.80, 0.15, 0.58], 0.28),
    ([0.0, -0.80, 0.60], 0.08),
];

fn lit(look: &Look, color: [f32; 4], glow: [f32; 3], out: Vec3, eye: Vec3) -> [f32; 3] {
    // Some light comes from all around, more of it from above.
    let mut soft = 0.30 + 0.10 * out[1] as f32;
    let mut shine = 0.0;
    for (from, strong) in LIGHTS {
        let from = unit(from);
        soft += strong * dot(out, from).max(0.0) as f32;
        let between = unit(std::array::from_fn(|i| from[i] + eye[i]));
        shine += strong * (dot(out, between).max(0.0) as f32).powf(look.sharp);
    }
    // A metal has the colour in what it mirrors, too.
    std::array::from_fn(|i| {
        let mirrored = 1.0 + (color[i] - 1.0) * look.metal;
        color[i] * soft + mirrored * shine * look.shine + glow[i]
    })
}

/// What is drawn on: light with the share of the dot it covers, and one over
/// how far the nearest thing is.
struct Paper {
    wide: usize,
    high: usize,
    dots: Vec<[f32; 4]>,
    depth: Vec<f32>,
}

impl Paper {
    fn new(wide: usize, high: usize) -> Self {
        Self {
            wide,
            high,
            dots: vec![[0.0; 4]; wide * high],
            depth: vec![0.0; wide * high],
        }
    }

    fn png(&self, w: usize, h: usize) -> Result<Vec<u8>> {
        let made = image::RgbaImage::from_fn(w as u32, h as u32, |x, y| {
            let mut sum = [0.0f32; 4];
            for dy in 0..OVER {
                let row = (y as usize * OVER + dy) * self.wide + x as usize * OVER;
                for dot in &self.dots[row..row + OVER] {
                    // What is brighter than white is white at each edge.
                    for i in 0..3 {
                        sum[i] += dot[i].min(dot[3]);
                    }
                    sum[3] += dot[3];
                }
            }
            let part = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u8;
            let color = |v: f32| {
                let v = if sum[3] > 0.0 { v / sum[3] } else { 0.0 };
                part(craft_mesh::linear_to_srgb(v.clamp(0.0, 1.0)))
            };
            let cover = part(sum[3] / (OVER * OVER) as f32);
            image::Rgba([color(sum[0]), color(sum[1]), color(sum[2]), cover])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        made.write_to(&mut png, image::ImageFormat::Png)
            .map_err(|e| OfficeError(e.to_string()))?;
        Ok(png.into_inner())
    }
}
