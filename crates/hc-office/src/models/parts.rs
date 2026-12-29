//! 3D models in the files of Office.
//!
//! A model stands in the file twice: as itself, for a program that knows
//! models, and as a picture of it for every other. The editors know pictures,
//! so when a file is opened only the picture is left, and the model is kept
//! with it ([`super::remember`]); when it is saved, each picture that is one
//! of a model gets its model back.

use std::collections::HashMap;
use std::sync::Arc;

use roxmltree::{Document, Node};

use super::{Kept, Model, draw, of_picture, remember};
use crate::Result;
use crate::package::{Package, resolve};

const MODEL: &str = "http://schemas.microsoft.com/office/drawing/2017/model3d";
const MODEL_REL: &str = "http://schemas.microsoft.com/office/2017/06/relationships/model3d";
const DRAWING: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CHOICES: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const PICTURE: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
/// A length of one in the space of a model, as the files count.
const ONE: f64 = 36_000_000.0;
/// The parts of a turn as the files count: 60000 to a degree.
const DEGREE: f64 = 60_000.0;

/// The lights PowerPoint gives a new model.
const LIGHTS: &str = r#"<am3d:ambientLight><am3d:clr><a:scrgbClr r="50000" g="50000" b="50000"/></am3d:clr><am3d:illuminance n="500000" d="1000000"/></am3d:ambientLight><am3d:ptLight rad="0"><am3d:clr><a:scrgbClr r="100000" g="75000" b="50000"/></am3d:clr><am3d:intensity n="9765625" d="1000000"/><am3d:pos x="21959998" y="70920001" z="16344003"/></am3d:ptLight><am3d:ptLight rad="0"><am3d:clr><a:scrgbClr r="40000" g="60000" b="95000"/></am3d:clr><am3d:intensity n="12250000" d="1000000"/><am3d:pos x="-37964106" y="51130435" z="57631972"/></am3d:ptLight><am3d:ptLight rad="0"><am3d:clr><a:scrgbClr r="86837" g="72700" b="100000"/></am3d:clr><am3d:intensity n="3125000" d="1000000"/><am3d:pos x="-37739122" y="58056624" z="-34769649"/></am3d:ptLight>"#;

fn find<'a, 'i>(of: Node<'a, 'i>, ns: &'a str, name: &'a str) -> Option<Node<'a, 'i>> {
    of.descendants().find(|n| n.has_tag_name((ns, name)))
}

fn child<'a, 'i>(of: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    of.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn number(of: Node, name: &str) -> Option<f64> {
    of.attribute(name)?
        .parse()
        .ok()
        .filter(|v: &f64| v.is_finite())
}

/// The part a relationship named by a node's `r:embed` leads to.
fn embedded(package: &Package, part: &str, of: Node) -> Option<(String, String)> {
    let id = of.attribute((RELS, "embed"))?;
    let rels = package.rels(part);
    let rel = rels.into_iter().find(|r| r.id == id && !r.external)?;
    Some((rel.id, resolve(part, &rel.target)))
}

fn has(data: &[u8], word: &str) -> bool {
    data.windows(word.len()).any(|w| w == word.as_bytes())
}

/// The names the parts of a model use, so that they can stand elsewhere.
fn names_in(node: Node) -> String {
    let mut told = String::new();
    for ns in node.namespaces() {
        let uri = crate::package::escape(ns.uri());
        match ns.name() {
            Some("xml") => {}
            Some(name) => told += &format!(" xmlns:{name}=\"{uri}\""),
            None => told += &format!(" xmlns=\"{uri}\""),
        }
    }
    told
}

/// What a file says of a model beside its turn: kept as it is until the
/// model is turned here.
fn kept(xml: &str, model: Node) -> Option<(Kept, [f64; 2])> {
    let raw = |name| child(model, name).map(|n| xml[n.range()].to_string());
    let size = find(child(model, "spPr")?, DRAWING, "ext")?;
    let size = [number(size, "cx")?, number(size, "cy")?];
    let view = child(model, "objViewport").and_then(|n| number(n, "viewportSz"));
    let view = view.filter(|v| *v > 0.0);
    let lights = model.children().filter(|n| {
        n.is_element()
            && (n.tag_name().name() == "winViewport" || n.tag_name().name().ends_with("Light"))
    });
    let seen = view.map_or([1.0; 2], |v| size.map(|s| (s / v).clamp(0.01, 1.0)));
    let kept = Kept {
        names: names_in(model),
        camera: raw("camera")?,
        turn: raw("trans")?,
        window: view.is_none(),
        rest: lights.map(|n| &xml[n.range()]).collect(),
    };
    Some((kept, seen))
}

/// The file with only the pictures of its models, which are remembered;
/// `None` when it has no models.
pub(crate) fn open(bytes: &[u8]) -> Option<Vec<u8>> {
    if !bytes.starts_with(b"PK") {
        return None;
    }
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let models = (0..zip.len()).any(|i| {
        zip.by_index(i)
            .is_ok_and(|f| f.name().is_ok_and(|n| n.to_lowercase().ends_with(".glb")))
    });
    if !models {
        return None;
    }
    let mut package = Package::read(bytes).ok()?;
    let parts: Vec<String> = package.names().map(str::to_string).collect();
    let mut changed = false;
    for part in parts.iter().filter(|p| p.ends_with(".xml")) {
        if !package.get(part).is_some_and(|d| has(d, MODEL)) {
            continue;
        }
        let xml = package.text(part)?;
        let Ok(doc) = Document::parse(&xml) else {
            continue;
        };
        let mut cuts = Vec::new();
        let mut gone = Vec::new();
        for both in doc
            .descendants()
            .filter(|n| n.has_tag_name((CHOICES, "AlternateContent")))
        {
            let (Some(model), Some(other)) =
                (find(both, MODEL, "model3d"), child(both, "Fallback"))
            else {
                continue;
            };
            let known = (|| {
                let (id, file) = embedded(&package, part, model)?;
                let (_, picture) = embedded(&package, part, find(other, DRAWING, "blip")?)?;
                let (kept, seen) = kept(&xml, model)?;
                let turn = child(child(model, "trans")?, "rot");
                let turn = ["ax", "ay", "az"]
                    .map(|a| turn.and_then(|t| number(t, a)).unwrap_or(0.0) / DEGREE);
                let made = Model {
                    glb: Arc::new(package.get(&file)?.to_vec()),
                    turn,
                    seen,
                    kept: Some(Arc::new(kept)),
                };
                remember(package.get(&picture)?, made);
                Some((id, file))
            })();
            if let Some(known) = known {
                gone.push(known);
                cuts.extend(
                    both.children()
                        .filter(|n| n.has_tag_name((CHOICES, "Choice")))
                        .map(|n| n.range()),
                );
            }
        }
        if cuts.is_empty() {
            continue;
        }
        let mut left = xml.clone();
        cuts.sort_by_key(|r| std::cmp::Reverse(r.start));
        for cut in cuts {
            left.replace_range(cut, "");
        }
        package.set(part, left.into_bytes());
        for (id, file) in gone {
            package.remove_rel(part, &id);
            package.remove_override(&file);
            package.remove(&file);
        }
        changed = true;
    }
    changed.then(|| package.write().ok()).flatten()
}

/// What stands in the file for a picture `w` by `h`.
fn model_xml(id: &str, picture: &str, model: &Model, w: f64, h: f64) -> Result<String> {
    // The square the camera sees is as large as the picture is of it.
    let square = if model.seen[0] > model.seen[1] {
        w / model.seen[0]
    } else {
        h / model.seen[1]
    };
    let whole = |v: f64| v.round() as i64;
    let square = whole(square).max(1);
    let (names, camera, turn, rest) = match &model.kept {
        Some(k) => {
            let view = format!("<am3d:objViewport viewportSz=\"{square}\"/>");
            let view = if k.window { "" } else { &view };
            (
                k.names.clone(),
                k.camera.clone(),
                k.turn.clone(),
                format!("{view}{}", k.rest),
            )
        }
        None => {
            let ready = super::ready(&model.glb)?;
            let place = |i: usize| whole(-ready.middle[i] / ready.longest * ONE);
            let angle = |i: usize| whole(model.turn[i] * DEGREE);
            // How large one of the model's units is, so that all of it is one.
            let mut parts = 1e6;
            while parts / ready.longest < 1e5 && parts < 1e15 {
                parts *= 10.0;
            }
            while parts / ready.longest > 1e9 && parts > 1.0 {
                parts /= 10.0;
            }
            let camera = format!(
                "<am3d:camera><am3d:pos x=\"0\" y=\"0\" z=\"{}\"/>\
                 <am3d:up dx=\"0\" dy=\"{}\" dz=\"0\"/><am3d:lookAt x=\"0\" y=\"0\" z=\"0\"/>\
                 <am3d:perspective fov=\"{}\"/></am3d:camera>",
                whole(ready.far() * ONE),
                whole(ONE),
                whole(draw::FIELD * DEGREE),
            );
            let turn = format!(
                "<am3d:trans><am3d:meterPerModelUnit n=\"{}\" d=\"{}\"/>\
                 <am3d:preTrans dx=\"{}\" dy=\"{}\" dz=\"{}\"/>\
                 <am3d:scale><am3d:sx n=\"1000000\" d=\"1000000\"/>\
                 <am3d:sy n=\"1000000\" d=\"1000000\"/>\
                 <am3d:sz n=\"1000000\" d=\"1000000\"/></am3d:scale>\
                 <am3d:rot ax=\"{}\" ay=\"{}\" az=\"{}\"/>\
                 <am3d:postTrans dx=\"0\" dy=\"0\" dz=\"0\"/></am3d:trans>",
                whole(parts / ready.longest).max(1),
                whole(parts),
                place(0),
                place(1),
                place(2),
                angle(0),
                angle(1),
                angle(2),
            );
            let rest = format!("<am3d:objViewport viewportSz=\"{square}\"/>{LIGHTS}");
            (String::new(), camera, turn, rest)
        }
    };
    let mut names = names;
    for (name, uri) in [("am3d", MODEL), ("a", DRAWING), ("r", RELS)] {
        if !names.contains(&format!(" xmlns:{name}=")) {
            names += &format!(" xmlns:{name}=\"{uri}\"");
        }
    }
    Ok(format!(
        "<a:graphicData xmlns:a=\"{DRAWING}\" uri=\"{MODEL}\"><am3d:model3d{names} r:embed=\"{id}\">\
         <am3d:spPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm>\
         <a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></am3d:spPr>{camera}{turn}\
         <am3d:raster rName=\"Office3DRenderer\" rVer=\"16.0.8326\">\
         <am3d:blip r:embed=\"{picture}\"/></am3d:raster>{rest}</am3d:model3d></a:graphicData>",
        whole(w),
        whole(h),
    ))
}

/// The element of the file that holds a picture, with the model's beside it.
/// `None` where a model cannot stand: in a group of a Word file.
fn beside(xml: &str, picture: Node, rel: &str, model: &Model) -> Result<Option<String>> {
    let raw = |n: Node| &xml[n.range()];
    let name = picture.tag_name();
    let blip = find(picture, DRAWING, "blip").and_then(|b| b.attribute((RELS, "embed")));
    let Some(blip) = blip else { return Ok(None) };
    // The picture may be cut: the model is as large as all of it.
    let cut = find(picture, DRAWING, "srcRect").or_else(|| {
        find(
            picture,
            picture.tag_name().namespace().unwrap_or_default(),
            "srcRect",
        )
    });
    let left = |a: &str, b: &str| {
        let cut = |k: &str| cut.and_then(|c| number(c, k)).unwrap_or(0.0) / 100_000.0;
        (1.0 - cut(a) - cut(b)).clamp(0.01, 100.0)
    };
    let of = |ext: Node| Some((number(ext, "cx")?, number(ext, "cy")?));
    let whole = |(w, h): (f64, f64)| (w / left("l", "r"), h / left("t", "b"));
    let data = |(w, h): (f64, f64)| model_xml(rel, blip, model, w, h);
    let chosen = if name.name() == "drawing" {
        let (Some(size), Some(place)) = (
            picture
                .descendants()
                .find(|n| n.tag_name().name() == "extent"),
            find(picture, DRAWING, "graphicData"),
        ) else {
            return Ok(None);
        };
        let Some(size) = of(size).filter(|s| s.0 > 0.0 && s.1 > 0.0) else {
            return Ok(None);
        };
        let start = picture.range().start;
        let mut made = raw(picture).to_string();
        let at = place.range();
        made.replace_range(at.start - start..at.end - start, &data(whole(size))?);
        made
    } else {
        let part = |name| picture.descendants().find(|n| n.tag_name().name() == name);
        let xfrm = find(picture, DRAWING, "xfrm");
        let (Some(told), Some(xfrm)) = (part("cNvPr"), xfrm) else {
            return Ok(None);
        };
        let size = child(xfrm, "ext").and_then(of);
        let Some(size) = size.filter(|s| s.0 > 0.0 && s.1 > 0.0) else {
            return Ok(None);
        };
        // The same names as the picture's: `p:` on a slide, `xdr:` on a sheet.
        let p = xml[picture.range()][1..]
            .split_once(':')
            .map_or(String::new(), |(p, _)| format!("{p}:"));
        let own = picture.tag_name().namespace().unwrap_or_default();
        let sheet = own.contains("spreadsheet");
        let turned: String = ["rot", "flipH", "flipV"]
            .into_iter()
            .filter_map(|a| Some(format!(" {a}=\"{}\"", xfrm.attribute(a)?)))
            .collect();
        let inside: String = (xfrm.children().filter(Node::is_element))
            .map(raw)
            .collect();
        format!(
            "<{p}graphicFrame{}><{p}nvGraphicFramePr>{}<{p}cNvGraphicFramePr>\
             <a:graphicFrameLocks xmlns:a=\"{DRAWING}\" noChangeAspect=\"1\"/></{p}cNvGraphicFramePr>{}\
             </{p}nvGraphicFramePr><{p}xfrm{turned}>{inside}</{p}xfrm>\
             <a:graphic xmlns:a=\"{DRAWING}\">{}</a:graphic></{p}graphicFrame>",
            if sheet { " macro=\"\"" } else { "" },
            raw(told),
            part("nvPr").map_or("", raw),
            data(whole(size))?,
        )
    };
    Ok(Some(format!(
        "<mc:AlternateContent xmlns:mc=\"{CHOICES}\"><mc:Choice xmlns:am3d=\"{MODEL}\" \
         Requires=\"am3d\">{chosen}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>",
        raw(picture),
    )))
}

/// Whether a node is a picture that a model can stand beside.
fn is_picture(n: &Node) -> bool {
    let inside = |name: &str| n.ancestors().skip(1).any(|a| a.tag_name().name() == name);
    match n.tag_name().name() {
        "pic" => {
            let ns = n.tag_name().namespace().unwrap_or_default();
            ns != PICTURE && !inside("AlternateContent")
        }
        "drawing" => {
            let data = find(*n, DRAWING, "graphicData");
            data.is_some_and(|d| d.attribute("uri") == Some(PICTURE)) && !inside("AlternateContent")
        }
        _ => false,
    }
}

/// The file with a model beside each picture that is one of a model.
pub(crate) fn save(bytes: Vec<u8>) -> Result<Vec<u8>> {
    if super::none_known() || !bytes.starts_with(b"PK") {
        return Ok(bytes);
    }
    let mut package = Package::read(&bytes)?;
    let pictures: HashMap<String, Model> = package
        .names()
        .filter(|n| n.to_lowercase().ends_with(".png"))
        .filter_map(|n| Some((n.to_string(), of_picture(package.get(n)?)?)))
        .collect();
    if pictures.is_empty() {
        return Ok(bytes);
    }
    let folder = package.names().find_map(|n| {
        let folder = n.split('/').next()?;
        ["ppt", "word", "xl"].into_iter().find(|f| *f == folder)
    });
    // Other kinds of files hold no models.
    let Some(folder) = folder else {
        return Ok(bytes);
    };
    // A model that is there twice, or turned, is in the file once.
    let mut written: Vec<(Arc<Vec<u8>>, String)> = Vec::new();
    let parts: Vec<String> = package.names().map(str::to_string).collect();
    for part in parts.iter().filter(|p| p.ends_with(".xml")) {
        let shown: HashMap<String, &Model> = (package.rels(part).into_iter())
            .filter(|r| !r.external)
            .filter_map(|r| Some((r.id, pictures.get(&resolve(part, &r.target))?)))
            .collect();
        if shown.is_empty() {
            continue;
        }
        let Some(xml) = package.text(part) else {
            continue;
        };
        let Ok(doc) = Document::parse(&xml) else {
            continue;
        };
        let mut swaps = Vec::new();
        let mut rels: HashMap<String, String> = HashMap::new();
        for picture in doc.descendants().filter(is_picture) {
            let blip = find(picture, DRAWING, "blip").and_then(|b| b.attribute((RELS, "embed")));
            let Some(model) = blip.and_then(|b| shown.get(b)) else {
                continue;
            };
            let known = written.iter().find(|(g, _)| *g == model.glb);
            let file = match known {
                Some((_, file)) => file.clone(),
                None => {
                    let name = |n: &usize| format!("{folder}/media/model3d{n}.glb");
                    let free = (1..).find(|n| package.get(&name(n)).is_none());
                    let file = name(&free.unwrap_or_default());
                    package.set(&file, model.glb.to_vec());
                    package.ensure_default_type("glb", "model/gltf-binary");
                    written.push((model.glb.clone(), file.clone()));
                    file
                }
            };
            let rel = rels.entry(file).or_insert_with_key(|file| {
                package.add_rel(part, MODEL_REL, &format!("/{file}"), false)
            });
            if let Some(both) = beside(&xml, picture, rel, model)? {
                swaps.push((picture.range(), both));
            }
        }
        let mut made = xml.clone();
        swaps.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
        for (at, both) in swaps {
            made.replace_range(at, &both);
        }
        package.set(part, made.into_bytes());
    }
    package.write()
}
