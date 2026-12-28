//! 3D models in Word, Excel and PowerPoint files.
//!
//! The editors show pictures, so a model stands in the document as a picture
//! drawn from it here, without a graphics card ([`draw`]). What each picture
//! was drawn from is remembered while the program runs, so the model can be
//! turned and drawn again; files hold the model itself beside its picture,
//! as Office's do ([`parts`]). Nothing a model names is read, except files
//! right beside it: its colours and pictures.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use craft_mesh::{Image, Limits, Scene, fbx, gltf, obj, ply, stl, threemf};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::tools::{self, Ask, Kind, Tool};
use crate::{OfficeError, Result};

mod draw;
pub(crate) mod parts;
#[cfg(test)]
pub(crate) mod tests;

/// The tab for a model that is picked.
pub(crate) const TAB: &str = "3D Model";
/// Puts a model in.
pub(crate) const INSERT: &str = "insert.model3d";
/// Shows a model from one of the [`VIEWS`].
const VIEW: &str = "model3d.view";
/// Turns a model to angles.
const ROTATE: &str = "model3d.rotate";

/// The endings of the files a model can be read from.
pub const KINDS: [&str; 7] = ["glb", "gltf", "obj", "stl", "ply", "fbx", "3mf"];
/// The largest file that is read.
const MOST: u64 = 200 * 1024 * 1024;

/// The sides a model can be shown from, each with its turn about the x and
/// the y axis, in degrees. Left and right are the viewer's.
const VIEWS: [(&str, f64, f64); 11] = [
    ("Front", 0.0, 0.0),
    ("Back", 0.0, 180.0),
    ("Left", 0.0, 90.0),
    ("Right", 0.0, -90.0),
    ("Top", 90.0, 0.0),
    ("Bottom", -90.0, 0.0),
    ("Above", 30.0, 0.0),
    ("Above Left", 30.0, 45.0),
    ("Above Right", 30.0, -45.0),
    ("Above Back Left", 30.0, 135.0),
    ("Above Back Right", 30.0, -135.0),
];
/// How far one press turns a model, in degrees.
const STEP: f64 = 15.0;
/// Turns a model a little further, about the x and the y axis.
const TURNS: [(&str, &str, f64, f64); 4] = [
    ("model3d.left", "Turn Model Left", 0.0, -STEP),
    ("model3d.right", "Turn Model Right", 0.0, STEP),
    ("model3d.up", "Turn Model Up", -STEP, 0.0),
    ("model3d.down", "Turn Model Down", STEP, 0.0),
];

/// What a file from Office says of a model, as it was written there.
#[derive(Debug)]
struct Kept {
    names: String,
    camera: String,
    turn: String,
    window: bool,
    rest: String,
}

/// What a picture was drawn from.
#[derive(Clone)]
pub(crate) struct Model {
    /// The model, as a GLB file.
    glb: Arc<Vec<u8>>,
    /// Its turn about the x, y and z axis, in degrees, in that order.
    turn: [f64; 3],
    /// How much of the camera's square view the picture takes, across and
    /// down.
    seen: [f64; 2],
    kept: Option<Arc<Kept>>,
}

/// A picture of a model, and its size when the camera's view is one wide.
pub(crate) struct Shown {
    /// The PNG file.
    pub(crate) png: Vec<u8>,
    /// Across.
    pub(crate) wide: f64,
    /// Down.
    pub(crate) high: f64,
}

fn limits() -> Limits {
    Limits {
        max_vertices: 6_000_000,
        max_triangles: 6_000_000,
        max_meshes: 20_000,
        max_parts: 20_000,
        max_materials: 2_000,
        max_nodes: 50_000,
        max_data_bytes: 2 * MOST as usize,
        ..Limits::default()
    }
}

/// Models by the size and the sum of their pictures: the size alone tells
/// most pictures apart, without reading them.
type Known = HashMap<usize, HashMap<[u8; 32], Model>>;

/// The models of the pictures seen while the program runs.
fn known() -> std::sync::MutexGuard<'static, Known> {
    static KNOWN: OnceLock<Mutex<Known>> = OnceLock::new();
    let known = KNOWN.get_or_init(Mutex::default);
    known.lock().unwrap_or_else(|e| e.into_inner())
}

fn none_known() -> bool {
    known().is_empty()
}

fn remember(png: &[u8], model: Model) {
    let same_size = &mut known();
    let same_size = same_size.entry(png.len()).or_default();
    same_size.insert(Sha256::digest(png).into(), model);
}

/// The model a picture was drawn from.
fn of_picture(png: &[u8]) -> Option<Model> {
    if !known().contains_key(&png.len()) {
        return None;
    }
    let sum: [u8; 32] = Sha256::digest(png).into();
    known().get(&png.len())?.get(&sum).cloned()
}

fn unreadable(e: craft_mesh::Error) -> OfficeError {
    OfficeError(format!("The 3D model cannot be read: {e}"))
}

fn ready(glb: &[u8]) -> Result<draw::Ready> {
    let limits = limits();
    let scene = gltf::read(glb, &limits, &mut craft_mesh::no_external).map_err(unreadable)?;
    draw::Ready::of(&scene, &limits)
}

/// Turns about the x axis, then the y axis, then the z axis.
fn turned(by: [f64; 3]) -> draw::Turn {
    let [(sx, cx), (sy, cy), (sz, cz)] = by.map(|d| d.to_radians().sin_cos());
    [
        [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
        [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
        [-sy, cy * sx, cy * cx],
    ]
}

/// The angles of [`turned`] that give a turn.
fn angles(m: &draw::Turn) -> [f64; 3] {
    let y = (-m[2][0]).clamp(-1.0, 1.0).asin();
    let (x, z) = if y.cos() > 1e-6 {
        (m[2][1].atan2(m[2][2]), m[1][0].atan2(m[0][0]))
    } else {
        // Seen from the end of an axis, two of them turn alike.
        ((-m[1][2]).atan2(m[1][1]), 0.0)
    };
    // Whole parts of a degree, as files keep them.
    [x, y, z].map(|r| (r.to_degrees() * 1000.0).round() / 1000.0 + 0.0)
}

/// Draws a model and remembers what its picture was drawn from.
fn show(glb: Arc<Vec<u8>>, turn: [f64; 3]) -> Result<Shown> {
    let shot = ready(&glb)?.shoot(&turned(turn))?;
    // Two models can look alike from one side: each picture names its own.
    let mut mark = Sha256::new();
    mark.update(&*glb);
    turn.iter().for_each(|a| mark.update(a.to_le_bytes()));
    let mark: String = (mark.finalize().iter())
        .map(|b| format!("{b:02x}"))
        .collect();
    let png = marked(shot.png, &mark);
    let model = Model {
        glb,
        turn,
        seen: [shot.wide, shot.high],
        kept: None,
    };
    remember(&png, model);
    Ok(Shown {
        png,
        wide: shot.wide,
        high: shot.high,
    })
}

/// A PNG file with some words in it that are not seen.
fn marked(mut png: Vec<u8>, words: &str) -> Vec<u8> {
    let part = [b"tEXtModel\0", words.as_bytes()].concat();
    let mut sum = flate2::Crc::new();
    sum.update(&part);
    let mut chunk = ((part.len() - 4) as u32).to_be_bytes().to_vec();
    chunk.extend(part);
    chunk.extend(sum.sum().to_be_bytes());
    // Its last part, the end, is always twelve bytes.
    let end = png.len().saturating_sub(12);
    png.splice(end..end, chunk);
    png
}

/// A file right beside a model that it names: never one elsewhere.
fn beside(folder: &Path, name: &str) -> Option<Vec<u8>> {
    let name = gltf::uri_decode(name);
    let name = name.rsplit(['/', '\\']).next()?;
    if name.is_empty() || name == "." || name == ".." || name.contains(':') {
        return None;
    }
    let file = folder.join(name);
    let about = std::fs::metadata(&file).ok()?;
    if !about.is_file() || about.len() > MOST {
        return None;
    }
    std::fs::read(file).ok()
}

/// Leaves out pictures a GLB file cannot hold, and those that are missing.
fn tidy(scene: &mut Scene, folder: &Path) {
    let mut good = Vec::new();
    for image in &mut scene.images {
        if image.data.is_none() {
            image.data = image.uri.as_deref().and_then(|u| beside(folder, u));
        }
        let data = image.data.as_deref().unwrap_or_default();
        let kind = if data.starts_with(b"\x89PNG") {
            "image/png"
        } else if data.starts_with(&[0xFF, 0xD8]) {
            "image/jpeg"
        } else {
            good.push(false);
            continue;
        };
        image.mime_type = Some(kind.into());
        image.uri = None;
        good.push(true);
    }
    let kept: Vec<usize> = (good.iter())
        .scan(0, |n, g| {
            *n += usize::from(*g);
            Some(*n)
        })
        .collect();
    let settle = |slot: &mut Option<craft_mesh::TextureRef>| {
        *slot = slot
            .filter(|t| good.get(t.image) == Some(&true))
            .map(|t| craft_mesh::TextureRef {
                image: kept[t.image] - 1,
                ..t
            });
    };
    for m in &mut scene.materials {
        let glows = m.emissive_texture.is_some();
        for slot in [
            &mut m.base_color_texture,
            &mut m.metallic_roughness_texture,
            &mut m.normal_texture,
            &mut m.occlusion_texture,
            &mut m.emissive_texture,
            &mut m.clearcoat_texture,
            &mut m.clearcoat_roughness_texture,
            &mut m.sheen_color_texture,
            &mut m.sheen_roughness_texture,
        ] {
            settle(slot);
        }
        // Without its picture it would glow all over.
        if glows && m.emissive_texture.is_none() {
            m.emissive = [0.0; 3];
        }
    }
    scene.texture_variants.clear();
    let mut each = good.iter();
    scene.images.retain(|_: &Image| each.next() == Some(&true));
}

/// Reads a model from a file, as a GLB file.
fn load(path: &Path) -> Result<Vec<u8>> {
    let fail = |e: std::io::Error| OfficeError(format!("{}: {e}", path.display()));
    if std::fs::metadata(path).map_err(fail)?.len() > MOST {
        return Err(OfficeError("The 3D model is too large.".into()));
    }
    let data = std::fs::read(path).map_err(fail)?;
    let folder = path.parent().unwrap_or(Path::new("")).to_path_buf();
    let mut ask = |name: &str| beside(&folder, name);
    let limits = limits();
    let ending = path.extension().unwrap_or_default().to_string_lossy();
    // Whether its z axis points up, as in programs that make parts.
    let (scene, tall) = match ending.to_lowercase().as_str() {
        _ if gltf::is_glb(&data) => {
            let scene = gltf::read(&data, &limits, &mut ask).map_err(unreadable)?;
            if scene.external.is_empty() {
                return Ok(data);
            }
            (Ok(scene), false)
        }
        "gltf" => (gltf::read(&data, &limits, &mut ask), false),
        "obj" => (obj::read(&data, &limits, &mut ask), false),
        "fbx" => (fbx::read(&data, &limits, &mut ask), false),
        "ply" => (ply::read(&data, &limits), true),
        "stl" => (stl::read(&data, &limits), true),
        "3mf" => (threemf::read(&data, &limits), true),
        _ => {
            return Err(OfficeError(format!(
                "This is not a 3D model that can be read. Give one of: {}",
                KINDS.join(", ")
            )));
        }
    };
    let mut scene = scene.map_err(unreadable)?;
    tidy(&mut scene, &folder);
    if tall {
        let stand = |m: &craft_mesh::Mat4| {
            #[rustfmt::skip]
            let up = [
                1.0, 0.0, 0.0, 0.0,
                0.0, 0.0, -1.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 0.0, 1.0,
            ];
            craft_mesh::mat_mul(&up, m)
        };
        for root in scene.roots.clone() {
            if let Some(node) = scene.nodes.get_mut(root) {
                node.transform = stand(&node.transform);
                node.trs = None;
            }
        }
    }
    if ending.to_lowercase() != "gltf" {
        // These files do not say which side of a surface is its outside.
        scene
            .materials
            .iter_mut()
            .for_each(|m| m.double_sided = true);
    }
    gltf::write_glb(&scene, &limits).map_err(unreadable)
}

pub(crate) fn is_tool(id: &str) -> bool {
    id == INSERT || id.starts_with("model3d.")
}

/// The tools for models, which every editor has.
pub(crate) fn tools() -> Vec<Tool> {
    let ask = |key: &str, label: &str, kind, hint: &str, needed| Ask {
        key: key.into(),
        label: label.into(),
        kind,
        hint: hint.into(),
        needed,
    };
    let words = |of: &[&str]| Kind::Choice(of.iter().map(|w| w.to_string()).collect());
    let views = words(&VIEWS.map(|v| v.0));
    let tool = |id, label, tab: &str, group: &str, asks| Tool {
        id,
        label,
        tab: tab.into(),
        group: group.into(),
        asks,
    };
    let angle = |key, label| ask(key, label, Kind::Number, "-180 to 180", false);
    let mut all = vec![
        tool(
            INSERT,
            "3D Model",
            "Insert",
            "Illustrations",
            vec![
                ask("path", "File", Kind::File, "", true),
                ask("view", "View", views.clone(), "", false),
            ],
        ),
        tool(
            VIEW,
            "3D Model Views",
            TAB,
            "3D Model Views",
            vec![ask("view", "View", views, "", true)],
        ),
        tool(
            ROTATE,
            "3D Model Angles",
            TAB,
            "Rotate",
            vec![
                angle("x", "X Rotation"),
                angle("y", "Y Rotation"),
                angle("z", "Z Rotation"),
            ],
        ),
    ];
    let turns = TURNS.map(|(id, label, ..)| tool(id, label, TAB, "Rotate", Vec::new()));
    all.extend(turns);
    all
}

/// Why a tool for models cannot be used on the picked picture.
pub(crate) fn tool_off(id: &str, picked: Option<&[u8]>) -> Option<String> {
    let there = id == INSERT || picked.is_some_and(|p| of_picture(p).is_some());
    (!there).then(|| "Select a 3D model first.".into())
}

fn view(name: &str) -> [f64; 3] {
    let of = VIEWS.iter().find(|v| v.0 == name);
    of.map_or([0.0; 3], |v| {
        // As the angles say it: about the y axis first, then towards the
        // viewer.
        angles(&after(turned([v.1, 0.0, 0.0]), turned([0.0, v.2, 0.0])))
    })
}

/// One turn after another.
fn after(second: draw::Turn, first: draw::Turn) -> draw::Turn {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| (0..3).map(|k| second[r][k] * first[k][c]).sum())
    })
}

/// The picture of a new model, for [`INSERT`].
pub(crate) fn insert(tool: &Tool, given: &[(String, String)]) -> Result<Shown> {
    let told = tools::params(tool, given)?;
    let path = told["path"].as_str().unwrap_or_default();
    let glb = Arc::new(load(Path::new(path))?);
    show(glb, view(told["view"].as_str().unwrap_or_default()))
}

/// The picture of a model that a tool turned, and how large it is now
/// beside the picture it takes the place of, across and down.
pub(crate) fn turn(
    tool: &Tool,
    given: &[(String, String)],
    picked: Option<&[u8]>,
) -> Result<Shown> {
    let none = || OfficeError("Select a 3D model first.".into());
    let model = picked.and_then(of_picture).ok_or_else(none)?;
    let told = tools::params(tool, given)?;
    let step = TURNS.iter().find(|t| t.0 == tool.id);
    let to = match tool.id {
        _ if let Some((_, _, x, y)) = step => {
            angles(&after(turned([*x, *y, 0.0]), turned(model.turn)))
        }
        VIEW => view(told["view"].as_str().unwrap_or_default()),
        _ => {
            if told.as_object().is_none_or(serde_json::Map::is_empty) {
                return Err(OfficeError(format!("{}: give x, y or z", tool.id)));
            }
            let of = |key: &str, now: f64| match told.get(key).and_then(Value::as_f64) {
                Some(v) => (v + 180.0).rem_euclid(360.0) - 180.0,
                None => now,
            };
            let [x, y, z] = model.turn;
            [of("x", x), of("y", y), of("z", z)]
        }
    };
    let mut made = show(model.glb.clone(), to)?;
    made.wide /= model.seen[0];
    made.high /= model.seen[1];
    Ok(made)
}

/// Whether a picture is one of a model.
pub(crate) fn is_model(picture: &[u8]) -> bool {
    of_picture(picture).is_some()
}

/// What a new model is called: as its file.
pub(crate) fn name(given: &[(String, String)]) -> String {
    let path = given.iter().find(|(k, _)| k == "path");
    let stem = path.and_then(|(_, p)| Path::new(p).file_stem());
    stem.map_or(String::new(), |s| s.to_string_lossy().into_owned())
}

/// The angles of the model a picture is of, for people to read.
pub(crate) fn told(picture: &[u8]) -> Option<String> {
    let [x, y, z] = of_picture(picture)?.turn;
    Some(format!("X {x}°, Y {y}°, Z {z}°"))
}
