//! Zooms (Insert ▸ Zoom): pictures of slides that a show moves into, [MS-PPTX] 2.8 to 2.11.
//!
//! DeckCraft's model has a linked picture for them, which PowerPoint also writes for programs that
//! know no zooms. What else a zoom has stands in the name of its picture among the media.
//! In a file a zoom is the real thing with that linked picture beside it.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use craft_xml::{El, Local, Pat};
use deckcraft_model::text::{Action, Hyperlink};
use deckcraft_model::{MediaId, MediaItem, Presentation, Shape, ShapeId, ShapeKind, SlideId, find_shape_mut, walk};

const NS_MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const NS_P166: &str = "http://schemas.microsoft.com/office/powerpoint/2016/6/main";
const NS_ZOOM: &str = "http://schemas.microsoft.com/office/powerpoint/2016/";
/// The longest movement that is kept, in thousandths of a second.
const LONGEST: u32 = 60_000;

/// What a zoom has beside its picture and its link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Zoom {
    /// The picture is one of the user's, and does not follow the slide.
    pub cover: bool,
    /// The slide's background is in the picture.
    pub background: bool,
    /// How long the show moves into it, in thousandths of a second. Without it the slide comes
    /// with its own transition.
    pub ms: Option<u32>,
}

impl Default for Zoom {
    /// As PowerPoint makes one.
    fn default() -> Self {
        Self { cover: false, background: true, ms: Some(1000) }
    }
}

impl Zoom {
    fn name(self) -> String {
        let picture = match (self.cover, self.background) {
            (true, true) => "cover",
            (true, false) => "cover+bare",
            (false, true) => "preview",
            (false, false) => "preview+bare",
        };
        format!("zoom:{picture}:{}", self.ms.map_or("own".into(), |ms| ms.to_string()))
    }

    fn named(name: &str) -> Option<Self> {
        let (picture, ms) = name.strip_prefix("zoom:")?.split_once(':')?;
        Some(Self {
            cover: picture.starts_with("cover"),
            background: !picture.ends_with("+bare"),
            ms: ms.parse().ok().map(|ms: u32| ms.min(LONGEST)),
        })
    }
}

/// Whether there is any zoom at all: quicker than to look at every shape.
pub fn any(p: &Presentation) -> bool {
    p.media.iter().any(|m| Zoom::named(&m.name).is_some())
}

/// The slide a shape leads to, as a zoom does, and the one after which the show comes back.
pub fn leads_to(shape: &Shape) -> Option<(SlideId, Option<SlideId>)> {
    match (&shape.kind, shape.click.as_ref()?) {
        (ShapeKind::Picture { .. }, Hyperlink { action: Action::Slide { slide }, zoom_return, .. }) => Some((*slide, *zoom_return)),
        _ => None,
    }
}

/// What a shape is as a zoom, if it is one.
pub fn of(p: &Presentation, shape: &Shape) -> Option<Zoom> {
    let ShapeKind::Picture { fill } = &shape.kind else { return None };
    leads_to(shape)?;
    Zoom::named(&p.media(fill.media)?.name)
}

/// Makes a linked picture a zoom, or changes one, with another picture if one is given. The
/// picture gets a place of its own among the media: other shapes may show it too.
pub fn set(p: &mut Presentation, slide: usize, shape: ShapeId, zoom: Zoom, picture: Option<Vec<u8>>) -> Option<MediaId> {
    let mut old = None;
    walk(&p.slides.get(slide)?.shapes, &mut |s, _| {
        if s.id == shape
            && let ShapeKind::Picture { fill } = &s.kind
        {
            old = Some(fill.media);
        }
    });
    let old = p.media(old?)?.clone();
    let id = MediaId(p.alloc_id()?);
    let (content_type, data) = match picture {
        Some(png) => ("image/png".into(), Arc::new(png)),
        None => (old.content_type, old.data),
    };
    p.media.push(MediaItem { id, name: zoom.name(), content_type, data, link: old.link });
    if let ShapeKind::Picture { fill } = &mut find_shape_mut(&mut Arc::make_mut(p.slides.get_mut(slide)?).shapes, shape)?.kind {
        fill.media = id;
    }
    Some(id)
}

/// The elements that say where a zoom leads to.
#[derive(Clone, Copy)]
struct Leading;

impl Pat for Leading {
    fn matches(self, name: &str) -> bool {
        ["sldZmObj", "sectionZmObj", "summaryZmObj"].iter().any(|n| Local(n).matches(name))
    }
}

fn is_zoom(bytes: &[u8]) -> bool {
    bytes.windows(5).any(|w| w == b":zmPr")
}

/// Shapes with their numbers in a file.
fn number(e: &El) -> Option<ShapeId> {
    e.find(Local("cNvPr"))?.attr_local("id").and_then(craft_xml::value::to_u32_lossy).map(ShapeId)
}

fn yes(e: &El, name: &str) -> bool {
    !matches!(e.attr_local(name), Some("0" | "false"))
}

/// The sections of a file, by their ids, as the first and last places of their slides.
fn sections(pres: &El) -> Vec<(String, usize, usize)> {
    let place: HashMap<&str, usize> = pres
        .child(Local("sldIdLst"))
        .into_iter()
        .flat_map(|l| l.children(Local("sldId")))
        .enumerate()
        .filter_map(|(i, s)| Some((s.attr_local("id")?, i)))
        .collect();
    let Some(list) = pres.find(Local("sectionLst")) else { return vec![] };
    list.children(Local("section"))
        .filter_map(|s| {
            let slides: Vec<usize> = s.find_all(Local("sldId")).filter_map(|i| place.get(i.attr_local("id")?).copied()).collect();
            Some((s.attr_local("id")?.to_ascii_uppercase(), *slides.first()?, *slides.last()?))
        })
        .collect()
}

/// After a presentation is read: its linked pictures that are zooms in the file become zooms.
pub(crate) fn settle(bytes: &[u8], p: &mut Presentation) {
    let linked = p.slides.iter().any(|s| {
        let mut some = false;
        walk(&s.shapes, &mut |s, _| some |= matches!(s.kind, ShapeKind::Picture { .. }));
        some
    });
    if !linked {
        return;
    }
    let Ok(mut pkg) = craft_opc::LazyPackage::open(bytes, &craft_pptx::LIMITS) else { return };
    let most = craft_pptx::MAX_XML_PART as u64;
    let root = pkg.rels("").unwrap_or_default();
    let main = root.first("officeDocument").map_or("ppt/presentation.xml".into(), |r| r.target.clone());
    let Ok(Some(pres)) = pkg.read_limited(&main, most) else { return };
    let Ok(pres) = craft_drawingml::xmlx::parse(&pres) else { return };
    let rels = pkg.rels(&main).unwrap_or_default();
    let parts = sections(&pres);
    let Some(list) = pres.child(Local("sldIdLst")) else { return };
    let ids: Vec<&El> = list.children(Local("sldId")).take(p.slides.len()).collect();
    let at = |id: Option<&str>| ids.iter().position(|s| id.is_some() && s.attr_local("id") == id);
    for (slide, s) in ids.iter().enumerate() {
        let Some(part) = s.attr_local("r:id").and_then(|rid| rels.target(rid)) else { continue };
        let Ok(Some(xml)) = pkg.read_limited(part, most) else { continue };
        if !is_zoom(&xml) {
            continue;
        }
        let Ok(xml) = craft_drawingml::xmlx::parse(&xml) else { continue };
        for both in xml.find_all(Local("AlternateContent")) {
            let Some(frame) = both.children(Local("Choice")).find_map(|c| c.find(Local("graphicFrame"))) else { continue };
            let Some(plain) = both.child(Local("Fallback")) else { continue };
            // A summary has many, and as many pictures in the same order.
            let zooms = frame.find_all(Leading);
            for (zoom, picture) in zooms.zip(plain.find_all(Local("pic"))) {
                let (Some(shape), Some(how)) = (number(picture), zoom.child(Local("zmPr"))) else { continue };
                let section = zoom.attr_local("sectionId").map(str::to_ascii_uppercase);
                let target = match section {
                    Some(id) => parts.iter().find(|(i, ..)| *i == id).map(|(_, first, last)| (*first, *last)),
                    None => at(zoom.attr_local("sldId")).map(|i| (i, i)),
                };
                let Some((first, last)) = target.and_then(|(a, b)| Some((p.slides.get(a)?.id, p.slides.get(b)?.id))) else { continue };
                let kept = Zoom {
                    cover: how.attr_local("imageType") == Some("cover"),
                    background: yes(how, "showBg"),
                    ms: how.attr_local("transitionDur").and_then(craft_xml::value::to_u32_lossy).map(|ms| ms.min(LONGEST)),
                };
                if set(p, slide, shape, kept, None).is_none() {
                    continue;
                }
                let Some(shape) = p.slides.get_mut(slide).and_then(|s| find_shape_mut(&mut Arc::make_mut(s).shapes, shape)) else { continue };
                let (action, zoom_return) = (Action::Slide { slide: first }, yes(how, "returnToParent").then_some(last));
                let tooltip = shape.click.take().map_or_else(|| shape.descr.clone(), |old| old.tooltip);
                shape.click = Some(Hyperlink { action, tooltip, highlight_click: false, zoom_return, sound: None, stop_sound: false });
            }
        }
    }
}

/// A zoom that is written.
pub(crate) struct Written {
    spid: u32,
    zoom: Zoom,
    /// The places of the slide it leads to and of the last one before the show comes back.
    first: usize,
    last: Option<usize>,
}

pub(crate) fn written<'a>(p: &'a Presentation, shapes: &'a [Shape], assign: impl Fn(&'a [Shape], &mut dyn FnMut(u32, &'a Shape))) -> Vec<Written> {
    let mut all = vec![];
    assign(shapes, &mut |spid, shape| {
        if let Some(zoom) = of(p, shape)
            && let Some((first, last)) = leads_to(shape)
            && let Some(first) = p.slide_index(first)
        {
            all.push(Written { spid, zoom, first, last: last.and_then(|l| p.slide_index(l)) });
        }
    });
    all
}

/// What a zoom can lead to in the file that is written.
pub(crate) struct Targets {
    slides: Vec<(String, Option<String>)>,
    sections: Vec<(String, usize, usize)>,
}

impl Targets {
    /// `creation` finds the creation id in the part of a slide.
    pub(crate) fn of(pres: &El, creation: impl Fn(&El) -> Option<String>) -> Self {
        let list = pres.child(Local("sldIdLst"));
        let slides = list.into_iter().flat_map(|l| l.children(Local("sldId"))).map(|s| (s.attr_local("id").unwrap_or("0").into(), creation(s)));
        Self { slides: slides.collect(), sections: sections(pres) }
    }

    /// None when PowerPoint has no such zoom: one that comes back in the middle of a section.
    fn lead(&self, w: &Written) -> Option<Lead> {
        if w.last.is_none_or(|l| l == w.first) {
            let (id, creation) = self.slides.get(w.first)?;
            let creation = creation.as_ref().map_or(String::new(), |c| format!(r#" cId="{c}""#));
            return Some(Lead { kind: "slidezoom", prefix: "pslz", tag: "sldZm", what: format!(r#"sldId="{id}"{creation}"#) });
        }
        let (id, ..) = self.sections.iter().find(|(_, first, last)| *first == w.first && Some(*last) == w.last)?;
        Some(Lead { kind: "sectionzoom", prefix: "psez", tag: "sectionZm", what: format!(r#"sectionId="{id}""#) })
    }
}

/// How a file says where a zoom leads to: the end of the namespace, its prefix, the element in
/// it, and the attributes of that.
struct Lead {
    kind: &'static str,
    prefix: &'static str,
    tag: &'static str,
    what: String,
}

/// The creation id of a slide.
pub(crate) fn creation_id(slide: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(slide).ok()?;
    let tag = text.split("creationId").nth(1)?.split('>').next()?;
    let id = tag.split(r#"val=""#).nth(1)?.split('"').next()?;
    id.parse::<u32>().ok().map(|id| id.to_string())
}

/// An element in a text, from its start to its end.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}>")).or_else(|| xml.find(&format!("<{name} ")))?;
    let end = format!("</{name}>");
    let long = xml[start..].find(&end)? + end.len();
    Some(&xml[start..start + long])
}

/// The start of an element, as far as its last attribute.
fn opening<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name} "))?;
    let mut quoted = false;
    let end = xml[start..].bytes().position(|b| {
        quoted ^= b == b'"';
        b == b'>' && !quoted
    })?;
    Some(xml[start..start + end].trim_end_matches('/'))
}

/// The zoom a picture of the file is, for PowerPoint; `picture` is its `p:pic`.
fn frame(picture: &str, w: &Written, lead: &Lead, guid: &str) -> Option<String> {
    let Lead { kind, prefix, tag, what } = lead;
    // Its name and number; the link is the fallback's only.
    let named = opening(picture, "p:cNvPr")?;
    let place = element(picture, "a:xfrm")?;
    let size = opening(place, "a:ext")?;
    // The same picture, under other names, without a place of its own.
    let own = |name: &str| {
        let (_, inside) = element(picture, &format!("p:{name}"))?.split_once(&format!("p:{name}"))?;
        let inside = inside.strip_suffix(&format!("</p:{name}>"))?;
        Some(format!(r#"<p166:{name} xmlns:p166="{NS_P166}"{inside}</p166:{name}>"#))
    };
    let fill = own("blipFill")?;
    let looks = own("spPr")?.replace(place, &format!(r#"<a:xfrm><a:off x="0" y="0"/>{size}/></a:xfrm>"#));
    let place = place.replace("a:xfrm", "p:xfrm");
    let mut how = String::new();
    if w.last.is_none() {
        how.push_str(r#" returnToParent="0""#);
    }
    if w.zoom.cover {
        how.push_str(r#" imageType="cover""#);
    }
    if let Some(ms) = w.zoom.ms {
        let _ = write!(how, r#" transitionDur="{ms}""#);
    }
    if !w.zoom.background {
        how.push_str(r#" showBg="0""#);
    }
    Some(format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr>{named}/><p:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr>{place}<a:graphic><a:graphicData uri="{NS_ZOOM}{kind}"><{prefix}:{tag}><{prefix}:{tag}Obj {what}><{prefix}:zmPr id="{guid}"{how}>{fill}{looks}</{prefix}:zmPr></{prefix}:{tag}Obj></{prefix}:{tag}></a:graphicData></a:graphic></p:graphicFrame>"#
    ))
}

/// Puts the zooms of a slide beside the pictures that stand for them.
pub(crate) fn patch(xml: &[u8], zooms: &[Written], targets: &Targets, slide: usize) -> Vec<u8> {
    let Ok(mut xml) = String::from_utf8(xml.to_vec()) else { return xml.to_vec() };
    for w in zooms {
        let Some(at) = xml.find(&format!(r#"<p:nvPicPr><p:cNvPr id="{}" "#, w.spid)) else { continue };
        let (Some(start), Some(long)) = (xml[..at].rfind("<p:pic>"), xml[at..].find("</p:pic>")) else { continue };
        let end = at + long + "</p:pic>".len();
        let picture = &xml[start..end];
        let Some(lead) = targets.lead(w) else { continue };
        let guid = craft_drawingml::table::styles::guid(&format!("zoom:{slide}:{}", w.spid));
        let Some(frame) = frame(picture, w, &lead, &guid) else { continue };
        let (prefix, kind) = (lead.prefix, lead.kind);
        let both = format!(
            r#"<mc:AlternateContent xmlns:mc="{NS_MC}"><mc:Choice xmlns:{prefix}="{NS_ZOOM}{kind}" Requires="{prefix}">{frame}</mc:Choice><mc:Fallback>{picture}</mc:Fallback></mc:AlternateContent>"#
        );
        xml.replace_range(start..end, &both);
    }
    xml.into_bytes()
}
