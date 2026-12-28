use craft_mesh::{Corner, IDENTITY, Material, Mesh, Node, Part, TextureRef};

use super::*;
use crate::book::Book;
use crate::deck::Deck;
use crate::package::Package;
use crate::word::Word;

/// A box from one corner to another, a colour and a side each: red looks to
/// the front, green to the right, blue up; the others are grey.
pub(crate) fn block(size: [f64; 3]) -> Scene {
    let sides: [([usize; 4], usize); 6] = [
        ([4, 5, 7, 6], 0),
        ([1, 3, 7, 5], 1),
        ([2, 6, 7, 3], 2),
        ([0, 2, 3, 1], 3),
        ([0, 4, 6, 2], 3),
        ([0, 1, 5, 4], 3),
    ];
    let at = |i: usize, axis: usize| if i >> axis & 1 == 1 { size[axis] } else { 0.0 };
    let part = |material: usize| {
        let of: Vec<_> = sides.iter().filter(|s| s.1 == material).collect();
        Part {
            material: Some(material),
            face_sizes: vec![4; of.len()],
            corners: (of.iter().flat_map(|s| s.0))
                .map(|i| Corner::at(i as u32))
                .collect(),
            ..Part::default()
        }
    };
    let mesh = Mesh {
        positions: (0..8).map(|i| [at(i, 0), at(i, 1), at(i, 2)]).collect(),
        parts: (0..4).map(part).collect(),
        ..Mesh::default()
    };
    let color = |r, g, b| Material {
        unlit: true,
        ..Material::plain("", [r, g, b, 1.0])
    };
    let looks = [
        color(1.0, 0.0, 0.0),
        color(0.0, 1.0, 0.0),
        color(0.0, 0.0, 1.0),
        color(0.2, 0.2, 0.2),
    ];
    let mut scene = Scene::from_meshes(vec![mesh], looks.to_vec());
    if scene.nodes.is_empty() {
        scene.nodes.push(Node {
            transform: IDENTITY,
            mesh: Some(0),
            ..Node::default()
        });
        scene.roots.push(0);
    }
    scene
}

fn glb(scene: &Scene) -> Arc<Vec<u8>> {
    Arc::new(gltf::write_glb(scene, &limits()).unwrap())
}

/// A folder of its own for the files of a test.
fn folder(name: &str) -> std::path::PathBuf {
    let at = std::env::temp_dir().join(format!("hc-models-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&at).unwrap();
    at
}

fn dots(png: &[u8]) -> image::RgbaImage {
    image::load_from_memory(png).unwrap().into_rgba8()
}

fn middle(png: &[u8]) -> [u8; 4] {
    let p = dots(png);
    p.get_pixel(p.width() / 2, p.height() / 2).0
}

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

#[test]
fn each_view_shows_its_side() {
    let block = glb(&block([1.0, 1.0, 1.0]));
    let seen = |name| middle(&show(block.clone(), view(name)).unwrap().png);
    assert_eq!(seen("Front"), RED);
    assert_eq!(seen("Right"), GREEN);
    assert_eq!(seen("Top"), BLUE);
    for (grey, _, _) in [VIEWS[1], VIEWS[2], VIEWS[5]] {
        let [r, g, b, a] = seen(grey);
        assert!(r == g && g == b && a == 255 && r > 0, "{grey}");
    }
    // From above and the right, all three are there, and the top is on top.
    let all = dots(&show(block, view("Above Right")).unwrap().png);
    let has = |c: [u8; 4]| all.pixels().any(|p| p.0 == c);
    assert!(has(RED) && has(GREEN) && has(BLUE));
    let first = (0..all.height()).find_map(|y| {
        let row = (0..all.width()).map(|x| all.get_pixel(x, y).0);
        row.into_iter().find(|p| p[3] == 255)
    });
    assert_eq!(first, Some(BLUE));
}

#[test]
fn a_turn_and_its_angles_say_the_same() {
    for by in [
        [10.0, 20.0, 30.0],
        [-170.0, 85.0, 5.0],
        [40.0, 90.0, 0.0],
        [40.0, -90.0, 20.0],
        [90.0, 0.0, 0.0],
    ] {
        let (a, b) = (turned(by), turned(angles(&turned(by))));
        for (a, b) in a.iter().flatten().zip(b.iter().flatten()) {
            assert!((a - b).abs() < 1e-4, "{by:?}");
        }
    }
}

#[test]
fn turning_keeps_the_size_and_the_frame_fits() {
    // Three times as tall as wide.
    let tall = glb(&block([1.0, 3.0, 1.0]));
    let front = show(tall.clone(), [0.0; 3]).unwrap();
    assert!((front.high / front.wide - 3.0).abs() < 0.05);
    let lying = show(tall, [0.0, 0.0, 90.0]).unwrap();
    assert!((lying.wide - front.high).abs() < 0.01 && (lying.high - front.wide).abs() < 0.01);
    // It reaches the edges of its picture.
    let p = dots(&front.png);
    assert_eq!(p.width().max(p.height()), 1000);
    let edge = |x: u32| (0..p.height()).any(|y| p.get_pixel(x, y).0[3] > 0);
    assert!(edge(2) && edge(p.width() - 3));
}

#[test]
fn light_falls_from_above_and_what_is_clear_lets_through() {
    let mut scene = block([1.0; 3]);
    scene.materials = vec![Material::plain("", [0.8, 0.8, 0.8, 1.0]); 4];
    let white = glb(&scene);
    let bright = |name| middle(&show(white.clone(), view(name)).unwrap().png)[0];
    assert!(bright("Front") > 180, "{}", bright("Front"));
    // A pane in front that lets half of the light through.
    scene.materials[0] = Material {
        alpha_mode: craft_mesh::AlphaMode::Blend,
        unlit: true,
        double_sided: true,
        ..Material::plain("", [1.0, 0.0, 0.0, 0.5])
    };
    scene.materials[3].double_sided = true;
    let [r, g, _, a] = middle(&show(glb(&scene), [0.0; 3]).unwrap().png);
    assert!(a == 255 && r > g && g > 60, "{r} {g} {a}");
}

#[test]
fn a_picture_covers_a_surface() {
    // Left half red, right half blue, on a square standing up.
    let picture = image::RgbImage::from_fn(8, 8, |x, _| {
        image::Rgb(if x < 4 { [255, 0, 0] } else { [0, 0, 255] })
    });
    let mut png = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let at = folder("skin");
    std::fs::write(at.join("skin.png"), png.into_inner()).unwrap();
    std::fs::write(
        at.join("a.mtl"),
        "newmtl m\nKd 1 1 1\nmap_Kd C:\\pictures\\skin.png\nmap_Ke gone.png\n",
    )
    .unwrap();
    let obj = "mtllib a.mtl\nv 0 0 0\nv 1 0 0\nv 1 1 0\nv 0 1 0\n\
               vt 0 0\nvt 1 0\nvt 1 1\nvt 0 1\nusemtl m\nf 1/1 2/2 3/3 4/4\n";
    std::fs::write(at.join("a.obj"), obj).unwrap();
    let data = load(&at.join("a.obj")).unwrap();
    let scene = gltf::read(&data, &limits(), &mut craft_mesh::no_external).unwrap();
    assert_eq!(scene.images.len(), 1);
    assert!(matches!(
        scene.materials[0].base_color_texture,
        Some(TextureRef { image: 0, .. })
    ));
    let p = dots(&show(Arc::new(data), [0.0; 3]).unwrap().png);
    let (w, h) = p.dimensions();
    let (left, right) = (p.get_pixel(w / 4, h / 2).0, p.get_pixel(3 * w / 4, h / 2).0);
    assert!(left[0] > 150 && left[2] < 60, "{left:?}");
    assert!(right[2] > 150 && right[0] < 60, "{right:?}");
    // Only what is right beside it is read.
    std::fs::create_dir_all(at.join("in")).unwrap();
    std::fs::write(at.join("in/b.txt"), "x").unwrap();
    assert!(beside(&at, "in/b.txt").is_none() && beside(&at, "..").is_none());
    assert!(beside(&at, "..%2Fa.obj").is_some());
    std::fs::remove_dir_all(at).ok();
}

#[test]
fn every_kind_of_file_is_read_and_others_are_refused() {
    let at = folder("kinds");
    let scene = block([1.0, 1.0, 2.0]);
    // In a part made for a machine, z points up: its top is seen from above.
    std::fs::write(
        at.join("a.stl"),
        stl::write_binary(&scene, "a", &limits()).unwrap(),
    )
    .unwrap();
    std::fs::write(
        at.join("a.obj"),
        obj::write(&scene, None, &limits()).unwrap(),
    )
    .unwrap();
    std::fs::write(at.join("a.glb"), &*glb(&scene)).unwrap();
    let shape = |name: &str| {
        let made = show(Arc::new(load(&at.join(name)).unwrap()), [0.0; 3]).unwrap();
        made.high / made.wide
    };
    assert!((shape("a.stl") - 2.0).abs() < 0.05);
    assert!((shape("a.obj") - 1.0).abs() < 0.05);
    assert!((shape("a.glb") - 1.0).abs() < 0.05);
    std::fs::write(at.join("a.txt"), "solid").unwrap();
    std::fs::write(at.join("b.glb"), "glTF and nothing").unwrap();
    std::fs::write(at.join("c.obj"), "v 0 0 0\n").unwrap();
    for bad in ["a.txt", "b.glb", "gone.stl"] {
        assert!(load(&at.join(bad)).is_err(), "{bad}");
    }
    assert!(load(&at.join("c.obj")).and_then(|d| ready(&d)).is_err());
    std::fs::remove_dir_all(at).ok();
}

fn given(of: &[(&str, &str)]) -> Vec<(String, String)> {
    of.iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// The models of a file: how each is turned, and the size of its view.
fn inside(file: &[u8]) -> Vec<(String, String)> {
    let p = Package::read(file).unwrap();
    let glbs = p.names().filter(|n| n.ends_with(".glb")).count();
    let mut found = Vec::new();
    for name in p.names().filter(|n| n.ends_with(".xml")) {
        let xml = p.text(name).unwrap();
        let doc = roxmltree::Document::parse(&xml).unwrap();
        for m in doc
            .descendants()
            .filter(|n| n.tag_name().name() == "model3d")
        {
            let of = |name| {
                m.descendants()
                    .find(|n| n.tag_name().name() == name)
                    .unwrap()
            };
            let rot = of("rot");
            let turn = ["ax", "ay", "az"]
                .map(|a| rot.attribute(a).unwrap())
                .join(" ");
            found.push((
                turn,
                of("objViewport").attribute("viewportSz").unwrap().into(),
            ));
        }
    }
    assert_eq!(glbs > 0, !found.is_empty());
    found
}

/// Forgets what this program drew, as if it was started again.
fn forget() {
    known().clear();
}

/// One after another: they share what is remembered.
#[test]
fn a_model_goes_through_the_files_of_every_editor() {
    let at = folder("files");
    let file = at.join("block.glb");
    std::fs::write(&file, &*glb(&block([1.0, 2.0, 1.0]))).unwrap();
    let path = file.to_string_lossy().into_owned();
    let new = given(&[("path", &path), ("view", "Above Right")]);
    const TURN: &str = "model3d.left";
    let angles = given(&[("x", "0"), ("y", "0"), ("z", "90")]);
    let keep = |name: &str, data: &[u8]| {
        if let Some(to) = std::env::var_os("HC_SHOTS") {
            std::fs::write(Path::new(&to).join(name), data).unwrap();
        }
    };

    let mut d = Deck::blank(false).unwrap();
    assert!(d.tool_off(TURN).is_some() && d.use_tool(TURN, &[]).is_err());
    d.use_tool(INSERT, &new).unwrap();
    assert!(d.tool_off(TURN).is_none() && d.passing_tabs().contains(&TAB));
    let first = d.to_pptx().unwrap();
    keep("model.pptx", &first);
    let was = inside(&first);
    assert_eq!(was.len(), 1);
    forget();
    // Opened again: saved as it was, and it can be turned.
    let mut d = Deck::open("a.pptx", &first).unwrap();
    let again = inside(&d.to_pptx().unwrap());
    assert_eq!(again[0].0, was[0].0);
    let size = |s: &str| s.parse::<f64>().unwrap();
    assert!((size(&again[0].1) / size(&was[0].1) - 1.0).abs() < 0.01);
    assert_eq!(d.use_tool(ROTATE, &angles).unwrap(), "X 0°, Y 0°, Z 90°");
    let turned = d.to_pptx().unwrap();
    let now = inside(&turned);
    assert_eq!(now[0].0, "0 0 5400000");
    assert!((size(&now[0].1) / size(&was[0].1) - 1.0).abs() < 0.02);
    assert!(d.undo());
    assert_eq!(inside(&d.to_pptx().unwrap())[0].0, was[0].0);
    // With a password too.
    d.set_password(Some("pw"));
    let locked = d.to_pptx().unwrap();
    forget();
    let d = Deck::open_with("a.pptx", &locked, Some("pw")).unwrap();
    assert!(d.tool_off(TURN).is_none());

    let empty = crate::new::blank(crate::new::Kind::Word, false).unwrap();
    let mut w = Word::open("a.docx", &empty).unwrap();
    w.use_tool(INSERT, &new).unwrap();
    assert!(w.passing_tabs().contains(&TAB), "it is picked");
    let first = w.to_docx().unwrap();
    keep("model.docx", &first);
    let was = inside(&first);
    assert_eq!(was.len(), 1);
    forget();
    let w = Word::open("a.docx", &first).unwrap();
    assert_eq!(inside(&w.to_docx().unwrap())[0].0, was[0].0);
    // Turned there, and undone in one step.
    let mut w = Word::open("a.docx", &empty).unwrap();
    w.use_tool(INSERT, &new).unwrap();
    w.use_tool(ROTATE, &angles).unwrap();
    assert!(w.passing_tabs().contains(&TAB));
    assert_eq!(inside(&w.to_docx().unwrap())[0].0, "0 0 5400000");
    assert!(w.undo());
    assert_eq!(inside(&w.to_docx().unwrap())[0].0, was[0].0);

    let mut b = Book::blank(false);
    b.use_tool(INSERT, &new).unwrap();
    b.use_tool(TURN, &[]).unwrap();
    assert!(b.passing_tabs().contains(&TAB));
    let first = b.to_bytes("a.xlsx").unwrap();
    keep("model.xlsx", &first);
    let was = inside(&first);
    assert_eq!(was.len(), 1);
    forget();
    let mut b = Book::open("a.xlsx", &first, None).unwrap();
    assert_eq!(inside(&b.to_bytes("a.xlsx").unwrap())[0].0, was[0].0);
    b.use_tool(ROTATE, &angles).unwrap();
    assert_eq!(inside(&b.to_bytes("a.xlsx").unwrap())[0].0, "0 0 5400000");
    b.act("undo").unwrap();
    assert_eq!(inside(&b.to_bytes("a.xlsx").unwrap())[0].0, was[0].0);
    b.use_tool(VIEW, &given(&[("view", "Front")])).unwrap();
    for id in ["left", "right", "up", "down"] {
        b.use_tool(&format!("model3d.{id}"), &[]).unwrap();
    }
    assert_eq!(b.use_tool(ROTATE, &angles).unwrap(), "X 0°, Y 0°, Z 90°");
    std::fs::remove_dir_all(at).ok();
}
