//! Blank files to start from: a Word document, an Excel workbook, a
//! PowerPoint presentation and a Markdown note. Each is the smallest file
//! the owning program opens without a repair prompt, A4 where paper size
//! matters, and right to left when asked.

use crate::Result;
use crate::docx::Docx;
use crate::package::Package;
use crate::sheet::Workbook;

/// The kinds of blank file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A Word document (.docx).
    Word,
    /// An Excel workbook (.xlsx).
    Excel,
    /// A PowerPoint presentation (.pptx).
    PowerPoint,
    /// A Markdown note (.md).
    Markdown,
}

impl Kind {
    /// The file extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            Kind::Word => "docx",
            Kind::Excel => "xlsx",
            Kind::PowerPoint => "pptx",
            Kind::Markdown => "md",
        }
    }

    /// Reads a kind from a word like `word`, `excel`, `docx` or `md`.
    pub fn parse(word: &str) -> Option<Kind> {
        match word.to_lowercase().as_str() {
            "word" | "docx" | "document" => Some(Kind::Word),
            "excel" | "xlsx" | "sheet" | "workbook" => Some(Kind::Excel),
            "powerpoint" | "pptx" | "slides" | "presentation" => Some(Kind::PowerPoint),
            "markdown" | "md" | "note" => Some(Kind::Markdown),
            _ => None,
        }
    }
}

/// The bytes of a blank file of `kind`. `rtl` makes the document read
/// right to left (Word paragraphs, the Excel sheet, slide text).
pub fn blank(kind: Kind, rtl: bool) -> Result<Vec<u8>> {
    match kind {
        Kind::Word => word(rtl),
        Kind::Excel => excel(rtl),
        Kind::PowerPoint => powerpoint(rtl),
        // An empty note: the editor opens on it at once.
        Kind::Markdown => Ok(Vec::new()),
    }
}

fn word(rtl: bool) -> Result<Vec<u8>> {
    let bytes = Docx::blank().with_markdown("", None)?;
    if !rtl {
        return Ok(bytes);
    }
    // Right to left by default: every paragraph and run of the Normal
    // style reads right to left.
    let mut pkg = Package::read(&bytes)?;
    let styles = pkg.text("word/styles.xml").unwrap_or_default().replace(
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/></w:style>",
        "<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:qFormat/><w:pPr><w:bidi/></w:pPr><w:rPr><w:rtl/></w:rPr></w:style>",
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    pkg.write()
}

fn excel(rtl: bool) -> Result<Vec<u8>> {
    let mut wb = Workbook::new(if rtl { "ورقة1" } else { "Sheet1" });
    wb.sheets[0].rtl = rtl;
    crate::sheet::xlsx::write(&wb)
}

const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const RELS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";

/// A widescreen (16:9) presentation with one title slide, a title layout
/// and a title-and-text layout for the slides added after it.
fn powerpoint(rtl: bool) -> Result<Vec<u8>> {
    let mut pkg = Package::default();
    let ct = "application/vnd.openxmlformats-officedocument.presentationml";
    pkg.set(
        "[Content_Types].xml",
        format!(
            "{HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/ppt/presentation.xml\" ContentType=\"{ct}.presentation.main+xml\"/><Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"{ct}.slideMaster+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"{ct}.slideLayout+xml\"/><Override PartName=\"/ppt/slideLayouts/slideLayout2.xml\" ContentType=\"{ct}.slideLayout+xml\"/><Override PartName=\"/ppt/slides/slide1.xml\" ContentType=\"{ct}.slide+xml\"/><Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/></Types>"
        )
        .into_bytes(),
    );
    pkg.set(
        "_rels/.rels",
        format!("{HEAD}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"ppt/presentation.xml\"/></Relationships>").into_bytes(),
    );
    pkg.set(
        "ppt/presentation.xml",
        format!(
            "{HEAD}<p:presentation xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\" saveSubsetFonts=\"1\"{rtl_attr}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst><p:sldIdLst><p:sldId id=\"256\" r:id=\"rId2\"/></p:sldIdLst><p:sldSz cx=\"12192000\" cy=\"6858000\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/><p:defaultTextStyle><a:defPPr><a:defRPr lang=\"{lang}\"/></a:defPPr></p:defaultTextStyle></p:presentation>",
            rtl_attr = if rtl { " rtl=\"1\"" } else { "" },
            lang = if rtl { "ar-SA" } else { "en-US" },
        )
        .into_bytes(),
    );
    pkg.set(
        "ppt/_rels/presentation.xml.rels",
        format!("{HEAD}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"rId1\" Type=\"{REL}/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/slide\" Target=\"slides/slide1.xml\"/><Relationship Id=\"rId3\" Type=\"{REL}/theme\" Target=\"theme/theme1.xml\"/></Relationships>").into_bytes(),
    );
    pkg.set("ppt/theme/theme1.xml", theme().into_bytes());

    // Placeholders: where the title and the text go on a 16:9 slide.
    let algn = if rtl { "r" } else { "l" };
    let title_sp = |id: u32, ty: &str, off: (u64, u64), ext: (u64, u64), extra: &str| {
        format!(
            "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"{name}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"{ty}\"{extra}/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x=\"{}\" y=\"{}\"/><a:ext cx=\"{}\" cy=\"{}\"/></a:xfrm></p:spPr><p:txBody>{body}<a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>",
            off.0,
            off.1,
            ext.0,
            ext.1,
            name = match ty {
                "ctrTitle" | "title" => "Title",
                "subTitle" => "Subtitle",
                _ => "Text",
            },
            // A title slide's title and subtitle sit in the middle.
            body = match ty {
                "ctrTitle" => {
                    "<a:bodyPr anchor=\"b\"/><a:lstStyle><a:lvl1pPr algn=\"ctr\"><a:defRPr sz=\"6000\"/></a:lvl1pPr></a:lstStyle>"
                }
                "subTitle" => {
                    "<a:bodyPr/><a:lstStyle><a:lvl1pPr marL=\"0\" indent=\"0\" algn=\"ctr\"><a:buNone/><a:defRPr sz=\"2400\"/></a:lvl1pPr></a:lstStyle>"
                }
                _ => "<a:bodyPr/><a:lstStyle/>",
            },
        )
    };
    let tree = |shapes: &str| {
        format!(
            "<p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld>"
        )
    };
    let master_shapes = title_sp(2, "title", (838200, 365125), (10515600, 1325563), "")
        + &title_sp(
            3,
            "body",
            (838200, 1825625),
            (10515600, 4351338),
            " idx=\"1\"",
        );
    let level = |size: u32, bold: bool, bullet: bool| {
        format!(
            "<a:lvl1pPr algn=\"{algn}\"{rtl}>{bu}<a:defRPr sz=\"{size}\"{b}><a:solidFill><a:schemeClr val=\"tx1\"/></a:solidFill><a:latin typeface=\"+mj-lt\"/><a:cs typeface=\"+mj-cs\"/></a:defRPr></a:lvl1pPr>",
            rtl = if rtl { " rtl=\"1\"" } else { "" },
            bu = if bullet {
                "<a:buFont typeface=\"Arial\"/><a:buChar char=\"•\"/>"
            } else {
                "<a:buNone/>"
            },
            b = if bold { " b=\"1\"" } else { "" },
        )
    };
    pkg.set(
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            "{HEAD}<p:sldMaster xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\">{}<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/><p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/><p:sldLayoutId id=\"2147483650\" r:id=\"rId2\"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle>{}</p:titleStyle><p:bodyStyle>{}</p:bodyStyle><p:otherStyle><a:defPPr><a:defRPr lang=\"en-US\"/></a:defPPr></p:otherStyle></p:txStyles></p:sldMaster>",
            tree(&master_shapes).replace(
                "<p:cSld>",
                "<p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg>"
            ),
            level(4400, false, false),
            level(2800, false, true),
        )
        .into_bytes(),
    );
    pkg.set(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        format!("{HEAD}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"rId1\" Type=\"{REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/slideLayout\" Target=\"../slideLayouts/slideLayout2.xml\"/><Relationship Id=\"rId3\" Type=\"{REL}/theme\" Target=\"../theme/theme1.xml\"/></Relationships>").into_bytes(),
    );
    let title_shapes = title_sp(2, "ctrTitle", (1524000, 1122363), (9144000, 2387600), "")
        + &title_sp(
            3,
            "subTitle",
            (1524000, 3602038),
            (9144000, 1655762),
            " idx=\"1\"",
        );
    let layouts = [
        ("title", "Title Slide", title_shapes.clone()),
        ("obj", "Title and Content", master_shapes.clone()),
    ];
    for (i, (ty, name, shapes)) in layouts.iter().enumerate() {
        let n = i + 1;
        pkg.set(
            &format!("ppt/slideLayouts/slideLayout{n}.xml"),
            format!(
                "{HEAD}<p:sldLayout xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\" type=\"{ty}\" preserve=\"1\">{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>",
                tree(shapes).replace("<p:cSld>", &format!("<p:cSld name=\"{name}\">")),
            )
            .into_bytes(),
        );
        pkg.set(
            &format!("ppt/slideLayouts/_rels/slideLayout{n}.xml.rels"),
            format!("{HEAD}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"rId1\" Type=\"{REL}/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>").into_bytes(),
        );
    }
    // The first slide: an empty title and subtitle, placed by the layout.
    let slide_shapes = ["ctrTitle", "subTitle"]
        .iter()
        .enumerate()
        .map(|(i, ty)| {
            format!(
                "<p:sp><p:nvSpPr><p:cNvPr id=\"{}\" name=\"{}\"/><p:cNvSpPr><a:spLocks noGrp=\"1\"/></p:cNvSpPr><p:nvPr><p:ph type=\"{ty}\"{}/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang=\"en-US\"/></a:p></p:txBody></p:sp>",
                i + 2,
                if i == 0 { "Title" } else { "Subtitle" },
                if i == 0 { "" } else { " idx=\"1\"" },
            )
        })
        .collect::<String>();
    pkg.set(
        "ppt/slides/slide1.xml",
        format!(
            "{HEAD}<p:sld xmlns:a=\"{A}\" xmlns:r=\"{R}\" xmlns:p=\"{P}\">{}<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            tree(&slide_shapes)
        )
        .into_bytes(),
    );
    pkg.set(
        "ppt/slides/_rels/slide1.xml.rels",
        format!("{HEAD}<Relationships xmlns=\"{RELS}\"><Relationship Id=\"rId1\" Type=\"{REL}/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/></Relationships>").into_bytes(),
    );
    pkg.write()
}

/// A plain theme: black on white, a blue accent (the app's own), and
/// fonts that cover Latin and Arabic.
fn theme() -> String {
    let colours = [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "1D1D1F"),
        ("lt2", "F2F2F7"),
        ("accent1", "0071E3"),
        ("accent2", "34C759"),
        ("accent3", "FF9500"),
        ("accent4", "AF52DE"),
        ("accent5", "FF3B30"),
        ("accent6", "5AC8FA"),
        ("hlink", "0071E3"),
        ("folHlink", "AF52DE"),
    ]
    .iter()
    .map(|(k, v)| format!("<a:{k}><a:srgbClr val=\"{v}\"/></a:{k}>"))
    .collect::<String>();
    let fonts = |latin: &str| {
        format!("<a:latin typeface=\"{latin}\"/><a:ea typeface=\"\"/><a:cs typeface=\"Arial\"/>")
    };
    let fill = "<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>";
    let line = |w: u32| {
        format!("<a:ln w=\"{w}\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>")
    };
    format!(
        "{HEAD}<a:theme xmlns:a=\"{A}\" name=\"Hypercube\"><a:themeElements><a:clrScheme name=\"Hypercube\">{colours}</a:clrScheme><a:fontScheme name=\"Hypercube\"><a:majorFont>{}</a:majorFont><a:minorFont>{}</a:minorFont></a:fontScheme><a:fmtScheme name=\"Hypercube\"><a:fillStyleLst>{fill}{fill}{fill}</a:fillStyleLst><a:lnStyleLst>{}{}{}</a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst>{fill}{fill}{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>",
        fonts("Calibri Light"),
        fonts("Calibri"),
        line(6350),
        line(12700),
        line(19050),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::slides::Presentation;

    #[test]
    fn blank_files_open_again() {
        for rtl in [false, true] {
            let d = Docx::open(&blank(Kind::Word, rtl).unwrap()).unwrap();
            assert_eq!(d.markdown().trim(), "");
            let wb = Workbook::open(&blank(Kind::Excel, rtl).unwrap(), "x.xlsx").unwrap();
            assert_eq!(wb.sheets.len(), 1);
            assert_eq!(wb.sheets[0].rtl, rtl);
            let p = Presentation::open(&blank(Kind::PowerPoint, rtl).unwrap()).unwrap();
            assert_eq!(p.count(), 1);
            assert_eq!(p.size(), (960.0, 540.0));
            assert!(blank(Kind::Markdown, rtl).unwrap().is_empty());
        }
    }

    #[test]
    fn a_new_presentation_takes_text_and_more_slides() {
        let mut p = Presentation::open(&blank(Kind::PowerPoint, false).unwrap()).unwrap();
        let title = p.texts(0)[0].id;
        p.set_text(0, title, "Ward round").unwrap();
        // A slide added after the title slide gets a title and text.
        let at = p.add_slide(0).unwrap();
        assert_eq!(p.count(), 2);
        assert_eq!(p.texts(at).len(), 2);
        let again = Presentation::open(&p.to_pptx().unwrap()).unwrap();
        assert_eq!(again.title(0), "Ward round");
        assert_eq!(again.count(), 2);
    }

    #[test]
    fn kinds_read_from_words() {
        assert_eq!(Kind::parse("Word"), Some(Kind::Word));
        assert_eq!(Kind::parse("xlsx"), Some(Kind::Excel));
        assert_eq!(Kind::parse("slides"), Some(Kind::PowerPoint));
        assert_eq!(Kind::parse("md"), Some(Kind::Markdown));
        assert_eq!(Kind::parse("pdf"), None);
        assert_eq!(Kind::PowerPoint.extension(), "pptx");
    }
}
