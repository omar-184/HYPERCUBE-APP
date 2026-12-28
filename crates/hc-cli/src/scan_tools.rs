//! `hc scan`: turn photos of pages into clean, flat pages and small PDFs.
//! Everything runs on the CPU with classic image methods; nothing is sent
//! anywhere.

use std::path::Path;

use hc_imaging::{Colours, Filter, Quad, Scanned, Settings, export, marks, warp};
use hc_pdf::scan::{ScanPage, ScanPicture, scan_pdf};

use hc_platform::{camera, scanner, screenshot};

use crate::edit_tools::{guard, write_bytes};

pub const HELP: &str = "\
Scanner (photos of pages; everything stays on this computer):
  hc scan edges PIC                          Print the page's corners (x,y;x,y;x,y;x,y)
  hc scan flatten IN OUT [--corners C] [--no-straighten] [--curved|--not-curved]
                                             Pull the page flat (and level its text;
                                             bent text lines of a curled page are
                                             straightened when they clearly bend, or
                                             always with --curved)
  hc scan turn IN OUT --deg 90|180|270 [--flip]
  hc scan filter IN OUT --filter F           F: original, auto, clean, brighter,
                                             no-shadow, gray, bw, ink-saver
  hc scan remove-ink IN OUT [--colors blue,red,green]
                                             Coloured pen, stamps and watermarks become paper
  hc scan remove-faint IN OUT                Faint gray marks become paper
  hc scan remove-handwriting IN OUT [--mask MASK.png]
                                             Handwriting in any pen colour (signatures,
                                             ticks, notes) becomes paper; printed text
                                             stays. Uses a small model of our own
  hc scan erase IN OUT X,Y,W,H               Paint an area with the paper around it
  hc scan pdf OUT.pdf PIC... [--filter F] [--colors C] [--faint] [--handwriting] [--whole]
                [--searchable] [--curved|--not-curved] [--paper a4|a5|letter|...]
                                             Photos to one PDF: found, flattened, cleaned.
                                             A PIC may be a PDF: its pages are levelled
                                             and cleaned, not flattened
  hc scan id-card OUT FRONT [BACK] [--filter F]
                                             An ID card's sides on one A4 page at real size
                                             (OUT .pdf, or a picture); F defaults to auto
  hc scan screenshot OUT [--window NAME] [--part X,Y,W,H]
                                             The screens, or the first window whose title or
                                             program contains NAME, whole or a part of it in
                                             dots (Windows for now)
  hc scan windows                            List the windows a screenshot can take
  hc scan devices                            List the scanners and cameras (Windows for now)
  hc scan from-scanner OUT.pdf [--scanner NAME] [--glass|--feeder] [--gray] [--dpi N]
                [--filter F] [--handwriting] [--searchable]
                                             Scan with a flatbed or sheet feeder (every
                                             sheet in it) into one PDF of clean pages;
                                             300 dpi colour unless asked
  hc scan from-camera OUT [--camera NAME]    Take one photo with the webcam
";

struct Opts<'a> {
    rest: Vec<&'a str>,
    corners: Option<Quad>,
    deg: Option<u32>,
    flip: bool,
    filter: Option<Filter>,
    colours: Option<Colours>,
    faint: bool,
    whole: bool,
    straighten: bool,
    curved: Option<bool>,
    searchable: bool,
    window: Option<&'a str>,
    part: Option<[u32; 4]>,
    device: Option<&'a str>,
    source: hc_platform::scanner::Source,
    grey: bool,
    dpi: Option<u32>,
    mask: Option<&'a str>,
    handwriting: bool,
    paper: Option<hc_pdf::PageSize>,
}

fn opts<'a>(args: &[&'a str]) -> Result<Opts<'a>, String> {
    let mut o = Opts {
        rest: Vec::new(),
        corners: None,
        deg: None,
        flip: false,
        filter: None,
        colours: None,
        faint: false,
        whole: false,
        straighten: true,
        curved: None,
        searchable: false,
        window: None,
        part: None,
        device: None,
        source: hc_platform::scanner::Source::Auto,
        grey: false,
        dpi: None,
        mask: None,
        handwriting: false,
        paper: None,
    };
    let mut it = args.iter();
    while let Some(&a) = it.next() {
        let mut value = || {
            it.next()
                .copied()
                .ok_or_else(|| format!("{a} needs a value\n"))
        };
        match a {
            "--corners" => {
                let v = value()?;
                o.corners =
                    Some(Quad::parse(v).ok_or_else(|| format!("`{v}` is not x,y;x,y;x,y;x,y\n"))?);
            }
            "--deg" => {
                let v = value()?;
                o.deg = match v {
                    "90" | "180" | "270" | "0" => v.parse().ok(),
                    _ => return Err(format!("--deg: `{v}` is not 90, 180 or 270\n")),
                };
            }
            "--filter" => {
                let v = value()?;
                o.filter = Some(
                    Filter::from_code(v)
                        .ok_or_else(|| format!("--filter: no filter `{v}`\n\n{HELP}"))?,
                );
            }
            "--colors" | "--colours" => {
                let v = value()?;
                o.colours = Some(Colours::parse(v).ok_or_else(|| {
                    format!("--colors: `{v}` is not a list of blue, red, green or all\n")
                })?);
            }
            "--flip" => o.flip = true,
            "--faint" => o.faint = true,
            "--whole" => o.whole = true,
            "--no-straighten" => o.straighten = false,
            "--curved" => o.curved = Some(true),
            "--not-curved" => o.curved = Some(false),
            "--searchable" => o.searchable = true,
            "--window" => o.window = Some(value()?),
            "--part" => o.part = Some(area_of(value()?)?),
            "--scanner" | "--camera" => o.device = Some(value()?),
            "--glass" => o.source = hc_platform::scanner::Source::Glass,
            "--feeder" => o.source = hc_platform::scanner::Source::Feeder,
            "--grey" | "--gray" => o.grey = true,
            "--mask" => o.mask = Some(value()?),
            "--paper" => {
                let v = value()?;
                let paper = hc_pdf::pages::Paper::from_name(v).ok_or_else(|| {
                    format!("--paper: `{v}` is not one of a3, a4, a5, letter, legal\n")
                })?;
                o.paper = Some(paper.size());
            }
            "--handwriting" => o.handwriting = true,
            "--dpi" => {
                let v = value()?;
                o.dpi = match v.parse::<u32>() {
                    Ok(n) if (75..=1200).contains(&n) => Some(n),
                    _ => return Err(format!("--dpi: `{v}` is not a number from 75 to 1200\n")),
                };
            }
            other if other.starts_with("--") => {
                return Err(format!("unknown option `{other}`\n\n{HELP}"));
            }
            other => o.rest.push(other),
        }
    }
    Ok(o)
}

fn open(path: &str) -> Result<image::RgbImage, String> {
    hc_imaging::open(Path::new(path)).map_err(|e| format!("{e}\n"))
}

fn save(page: &hc_imaging::Page, out: &str, input: &str) -> Result<String, String> {
    guard(out, &[input])?;
    page.save(Path::new(out)).map_err(|e| format!("{e}\n"))?;
    let (w, h) = page.size();
    Ok(format!("wrote {out} ({w} x {h})\n"))
}

fn two<'a>(o: &Opts<'a>, what: &str) -> Result<(&'a str, &'a str), String> {
    match o.rest.as_slice() {
        [a, b] => Ok((a, b)),
        _ => Err(format!("usage: hc scan {what} IN OUT ...\n\n{HELP}")),
    }
}

/// Just the steps asked for: nothing found, flattened or filtered unless
/// the command does that.
fn bare() -> Settings {
    Settings {
        flatten: false,
        straighten: false,
        curved: Some(false),
        filter: Filter::Original,
        ..Settings::default()
    }
}

pub fn run(args: &[String]) -> Result<String, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some((&cmd, rest)) = words.split_first() else {
        return Ok(HELP.into());
    };
    let o = opts(rest)?;
    if hc_ocr::Models::find().is_ok() {
        hc_imaging::marks::set_handwriting_finder(hc_ocr::handwriting::find_bundled);
    }
    match cmd {
        "edges" => {
            let [pic] = o.rest.as_slice() else {
                return Err(format!("usage: hc scan edges PIC\n\n{HELP}"));
            };
            let img = open(pic)?;
            Ok(match hc_imaging::find_page(&img) {
                Some(q) => format!("{q}\n"),
                None => {
                    let (w, h) = img.dimensions();
                    format!(
                        "{}\t(no page stands out: whole picture)\n",
                        Quad::whole(w, h)
                    )
                }
            })
        }
        "flatten" => {
            let (input, out) = two(&o, "flatten")?;
            let img = open(input)?;
            let s = Settings {
                corners: o.corners,
                flatten: true,
                straighten: o.straighten,
                curved: o.curved,
                ..bare()
            };
            let done = hc_imaging::scan(&img, &s);
            let mut msg = save(&done.page, out, input)?;
            if done.whole {
                msg.push_str("no page stood out; the whole picture was kept\n");
            }
            if let Some(p) = done.paper {
                msg.push_str(&format!("shape matches {}\n", p.name));
            }
            if done.tilt != 0.0 {
                msg.push_str(&format!("levelled by {:.1}°\n", done.tilt));
            }
            if done.curved {
                msg.push_str("bent text lines straightened\n");
            }
            Ok(msg)
        }
        "turn" => {
            let (input, out) = two(&o, "turn")?;
            let deg = o.deg.ok_or("hc scan turn needs --deg 90, 180 or 270\n")?;
            let img = open(input)?;
            let mut turned = warp::turn(&img, (deg / 90) as u8);
            if o.flip {
                image::imageops::flip_horizontal_in_place(&mut turned);
            }
            save(&hc_imaging::Page::Colour(turned), out, input)
        }
        "filter" => {
            let (input, out) = two(&o, "filter")?;
            let f = o.filter.ok_or("hc scan filter needs --filter NAME\n")?;
            save(&f.apply(&open(input)?), out, input)
        }
        "remove-ink" => {
            let (input, out) = two(&o, "remove-ink")?;
            let img = marks::remove_ink(&open(input)?, o.colours.unwrap_or(Colours::ALL));
            save(&hc_imaging::Page::Colour(img), out, input)
        }
        "remove-faint" => {
            let (input, out) = two(&o, "remove-faint")?;
            let img = marks::remove_faint(&open(input)?);
            save(&hc_imaging::Page::Colour(img), out, input)
        }
        "remove-handwriting" => {
            let (input, out) = two(&o, "remove-handwriting")?;
            let img = open(input)?;
            let models = hc_ocr::Models::find().map_err(|e| format!("{e}\n"))?;
            let hw =
                hc_ocr::handwriting::Handwriting::load(&models).map_err(|e| format!("{e}\n"))?;
            let mask = hw.find(&img).map_err(|e| format!("{e}\n"))?;
            if let Some(m) = o.mask {
                guard(m, &[input])?;
                mask.save(m).map_err(|e| format!("{m}: {e}\n"))?;
            }
            let found = mask.pixels().filter(|p| p[0] > 0).count();
            let cleaned = marks::paint_paper(&img, &mask);
            let msg = save(&hc_imaging::Page::Colour(cleaned), out, input)?;
            let share = found as f64 / (img.width() as f64 * img.height() as f64).max(1.0);
            Ok(format!(
                "{msg}handwriting found on {:.2}% of the page\n",
                share * 100.0
            ))
        }
        "erase" => {
            let [input, out, area] = o.rest.as_slice() else {
                return Err(format!("usage: hc scan erase IN OUT X,Y,W,H\n\n{HELP}"));
            };
            let r = area_of(area)?;
            let mut img = open(input)?;
            marks::erase(&mut img, r);
            save(&hc_imaging::Page::Colour(img), out, input)
        }
        "pdf" => pdf(&o),
        "id-card" => id_card(&o),
        "screenshot" => {
            let [out] = o.rest.as_slice() else {
                return Err(format!(
                    "usage: hc scan screenshot OUT [--window NAME] [--part X,Y,W,H]\n\n{HELP}"
                ));
            };
            let img = match o.window {
                Some(name) => screenshot::window(name),
                None => screenshot::screen(),
            }
            .map_err(|e| format!("{e}\n"))?;
            let img = match o.part {
                Some(part) => part_of(&img, part)?,
                None => img,
            };
            save(&hc_imaging::Page::Colour(img), out, "")
        }
        "windows" => {
            let list = screenshot::windows().map_err(|e| format!("{e}\n"))?;
            Ok(list
                .iter()
                .map(|w| format!("{}\t{}\n", w.app, w.title))
                .collect())
        }
        "devices" => devices(),
        "from-scanner" => from_scanner(&o),
        "from-camera" => from_camera(&o),
        other => Err(format!("unknown scan command `{other}`\n\n{HELP}")),
    }
}

/// The scanners and cameras Windows knows.
fn devices() -> Result<String, String> {
    if !scanner::available() {
        return Err(format!("{}\n", scanner::ScannerError::NotHere));
    }
    let mut out = String::new();
    match scanner::scanners() {
        Ok(list) if list.is_empty() => out.push_str("no scanner is connected\n"),
        Ok(list) => {
            for s in list {
                out.push_str(&format!("scanner\t{}\n", s.name));
            }
        }
        Err(e) => out.push_str(&format!("scanners: {e}\n")),
    }
    match camera::cameras() {
        Ok(list) if list.is_empty() => out.push_str("no camera is connected\n"),
        Ok(list) => {
            for c in list {
                out.push_str(&format!("camera\t{}\n", c.name));
            }
        }
        Err(e) => out.push_str(&format!("cameras: {e}\n")),
    }
    Ok(out)
}

/// Scans with a scanner into one PDF. Scanned pages are already flat, so
/// they are only levelled and cleaned.
fn from_scanner(o: &Opts) -> Result<String, String> {
    let [out] = o.rest.as_slice() else {
        return Err(format!("usage: hc scan from-scanner OUT.pdf\n\n{HELP}"));
    };
    let list = scanner::scanners().map_err(|e| format!("{e}\n"))?;
    let chosen = scanner::pick(&list, o.device.unwrap_or("")).map_err(|e| format!("{e}\n"))?;
    eprintln!("scanning with {}…", chosen.name);
    let settings = scanner::ScanSettings {
        source: o.source,
        grey: o.grey,
        dpi: o.dpi.unwrap_or(300),
    };
    let scan = scanner::scan(&chosen.id, &settings).map_err(|e| format!("{e}\n"))?;
    if scan.pages.is_empty() {
        return Err("the scanner gave no pages (is there paper in it?)\n".into());
    }
    let paths: Vec<String> = scan.pages.iter().map(|p| p.display().to_string()).collect();
    let mut rest = vec![*out];
    rest.extend(paths.iter().map(String::as_str));
    let again = Opts {
        rest,
        corners: None,
        deg: None,
        flip: false,
        filter: o.filter,
        colours: o.colours,
        faint: o.faint,
        whole: true,
        straighten: o.straighten,
        curved: Some(false),
        searchable: o.searchable,
        window: None,
        part: None,
        device: None,
        source: o.source,
        grey: o.grey,
        dpi: o.dpi,
        mask: None,
        handwriting: o.handwriting,
        paper: o.paper,
    };
    pdf(&again)
}

/// Takes one photo with the webcam.
fn from_camera(o: &Opts) -> Result<String, String> {
    let [out] = o.rest.as_slice() else {
        return Err(format!("usage: hc scan from-camera OUT\n\n{HELP}"));
    };
    let cam = camera::Camera::open(o.device.unwrap_or(""), |_| {}).map_err(|e| format!("{e}\n"))?;
    // Let the camera settle its light and focus first.
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let img = cam
        .wait_for_picture(5000)
        .ok_or("the camera gave no picture\n")?;
    save(&hc_imaging::Page::Colour((*img).clone()), out, "")
}

fn part_of(img: &image::RgbImage, [x, y, w, h]: [u32; 4]) -> Result<image::RgbImage, String> {
    let fits = |at: u32, size: u32, all: u32| {
        size > 0 && at.checked_add(size).is_some_and(|end| end <= all)
    };
    if !fits(x, w, img.width()) || !fits(y, h, img.height()) {
        let (all_w, all_h) = img.dimensions();
        return Err(format!(
            "that part is not inside the picture, which is {all_w} x {all_h} dots\n"
        ));
    }
    Ok(image::imageops::crop_imm(img, x, y, w, h).to_image())
}

fn area_of(text: &str) -> Result<[u32; 4], String> {
    let v: Vec<u32> = text
        .split(',')
        .map(|s| s.trim().parse::<u32>())
        .collect::<Result<_, _>>()
        .map_err(|_| format!("`{text}` is not X,Y,W,H in pixels\n"))?;
    match v.as_slice() {
        [x, y, w, h] if *w > 0 && *h > 0 => Ok([*x, *y, *w, *h]),
        _ => Err(format!("`{text}` is not X,Y,W,H with a width and height\n")),
    }
}

/// One scanned photo as a PDF page.
pub(crate) fn pdf_page(done: &Scanned) -> ScanPage {
    let points = export::page_points(done);
    let page = export::fit(&done.page, points);
    let picture = match export::encode(&page) {
        export::Encoded::Jpeg {
            data,
            width,
            height,
            grey,
        } => ScanPicture::Jpeg {
            data,
            width,
            height,
            grey,
        },
        export::Encoded::Bits {
            data,
            width,
            height,
        } => ScanPicture::Bits {
            data,
            width,
            height,
        },
    };
    ScanPage {
        picture,
        width: points.0,
        height: points.1,
        paper: None,
    }
}

fn id_card(o: &Opts) -> Result<String, String> {
    let (out, front, back) = match o.rest.as_slice() {
        [out, front] => (*out, *front, None),
        [out, front, back] => (*out, *front, Some(*back)),
        _ => return Err(format!("usage: hc scan id-card OUT FRONT [BACK]\n\n{HELP}")),
    };
    let inputs: Vec<&str> = std::iter::once(front).chain(back).collect();
    guard(out, &inputs)?;
    let settings = Settings {
        straighten: o.straighten,
        // cards are stiff: their lines never need unbending
        curved: Some(false),
        remove_ink: o.colours,
        filter: o.filter.unwrap_or(Filter::AutoColour),
        ..Settings::default()
    };
    let mut sides = Vec::new();
    let mut notes = String::new();
    for pic in &inputs {
        let done = hc_imaging::scan(&open(pic)?, &settings);
        if done.whole {
            notes.push_str(&format!(
                "{pic}: no card stood out; the whole picture was kept\n"
            ));
        }
        sides.push(done.page);
    }
    let sheet = hc_imaging::layout::id_card(&sides[0], sides.get(1));
    if out.to_ascii_lowercase().ends_with(".pdf") {
        let bytes = scan_pdf(&[pdf_page(&sheet)]).map_err(|e| format!("{out}: {e}\n"))?;
        write_bytes(&bytes, out, &inputs)?;
        Ok(format!(
            "wrote {out} (A4, {} sides at real size)\n{notes}",
            inputs.len()
        ))
    } else {
        let msg = save(&sheet.page, out, front)?;
        Ok(format!("{msg}{notes}"))
    }
}

/// Each page of a PDF drawn at 200 dots per inch.
fn pdf_pictures(path: &str) -> Result<Vec<image::RgbImage>, String> {
    let doc = hc_pdf::Document::open(Path::new(path)).map_err(|e| format!("{path}: {e}\n"))?;
    (1..=doc.page_count())
        .map(|page| {
            let size = doc.page_size(page).map_err(|e| format!("{path}: {e}\n"))?;
            let width = (size.width / 72.0 * 200.0).round().clamp(16.0, 4000.0) as u32;
            let bmp = doc
                .render(page, width)
                .map_err(|e| format!("{path}: {e}\n"))?;
            image::RgbaImage::from_raw(bmp.width, bmp.height, bmp.rgba)
                .map(|img| image::DynamicImage::ImageRgba8(img).to_rgb8())
                .ok_or_else(|| format!("{path}: page {page} could not be drawn\n"))
        })
        .collect()
}

fn pdf(o: &Opts) -> Result<String, String> {
    let [out, pics @ ..] = o.rest.as_slice() else {
        return Err(format!("usage: hc scan pdf OUT.pdf PIC...\n\n{HELP}"));
    };
    if pics.is_empty() {
        return Err(format!("usage: hc scan pdf OUT.pdf PIC...\n\n{HELP}"));
    }
    guard(out, pics)?;
    let settings = Settings {
        corners: None,
        flatten: !o.whole,
        straighten: o.straighten,
        curved: o.curved,
        remove_ink: o.colours,
        remove_faint: o.faint,
        remove_handwriting: o.handwriting,
        filter: o.filter.unwrap_or(Filter::Clean),
        ..Settings::default()
    };
    let mut pages = Vec::new();
    let mut notes = String::new();
    // PDF inputs become one picture per page, already flat.
    let mut photos: Vec<(String, Option<image::RgbImage>)> = Vec::new();
    for pic in pics.iter() {
        if pic.to_ascii_lowercase().ends_with(".pdf") {
            for img in pdf_pictures(pic)? {
                photos.push((pic.to_string(), Some(img)));
            }
        } else {
            photos.push((pic.to_string(), None));
        }
    }
    let total = photos.len();
    for (i, (pic, page)) in photos.into_iter().enumerate() {
        if total > 1 {
            eprint!("\rpage {} of {}   ", i + 1, total);
        }
        let (img, flat) = match page {
            Some(img) => (img, true),
            None => (open(&pic)?, false),
        };
        let mine = Settings {
            flatten: settings.flatten && !flat,
            ..settings.clone()
        };
        let done = hc_imaging::scan(&img, &mine);
        if done.whole && !o.whole && !flat {
            notes.push_str(&format!(
                "{pic}: no page stood out; the whole picture was kept\n"
            ));
        }
        pages.push(ScanPage {
            paper: o.paper,
            ..pdf_page(&done)
        });
    }
    if total > 1 {
        eprintln!();
    }
    let mut bytes = scan_pdf(&pages).map_err(|e| format!("{out}: {e}\n"))?;
    let mut msg = String::new();
    if o.searchable {
        let (b, read) = crate::ocr_tools::searchable_bytes(bytes)?;
        bytes = b;
        msg.push_str(&format!("{} read by OCR\n", crate::many(read, "page")));
    }
    let size = bytes.len();
    write_bytes(&bytes, out, pics)?;
    Ok(format!(
        "wrote {out} ({}, {})\n{msg}{notes}",
        crate::many(pages.len(), "page"),
        human(size)
    ))
}

fn human(bytes: usize) -> String {
    if bytes >= 1 << 20 {
        format!("{:.1} MB", bytes as f64 / (1 << 20) as f64)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> String {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../hc-imaging/tests/data/tilted-photo.jpg"
        )
        .into()
    }

    fn hc(args: &[&str]) -> Result<String, String> {
        run(&args.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn remove_handwriting_writes_the_page_and_its_mask() {
        if hc_ocr::Models::find().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("hc-hw-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let mut page = image::RgbImage::from_pixel(600, 800, image::Rgb([246, 244, 238]));
        for i in 0..400u32 {
            let y = 400 + ((i as f32 / 12.0).sin() * 20.0) as u32;
            for d in 0..4 {
                page.put_pixel(100 + i, y + d, image::Rgb([20, 20, 30]));
            }
        }
        page.save(p("in.png")).unwrap();
        let msg = hc(&[
            "remove-handwriting",
            &p("in.png"),
            &p("out.png"),
            "--mask",
            &p("m.png"),
        ])
        .unwrap();
        assert!(msg.contains("handwriting found on"), "{msg}");
        let out = image::open(p("out.png")).unwrap().to_rgb8();
        let mask = image::open(p("m.png")).unwrap().to_luma8();
        assert_eq!(out.dimensions(), (600, 800));
        assert_eq!(mask.dimensions(), (600, 800));
        assert!(hc(&["remove-handwriting", &p("in.png")]).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn edges_flatten_filter_and_marks() {
        let dir = std::env::temp_dir().join(format!("hc-scan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let pic = photo();
        let corners = hc(&["edges", &pic]).unwrap();
        assert!(Quad::parse(corners.trim()).is_some(), "{corners}");
        let msg = hc(&["flatten", &pic, &p("flat.png")]).unwrap();
        assert!(msg.contains("wrote"), "{msg}");
        let flat = image::open(p("flat.png")).unwrap();
        assert!(flat.width() > 1000 && flat.height() > flat.width());
        hc(&["filter", &p("flat.png"), &p("bw.png"), "--filter", "bw"]).unwrap();
        let bw = image::open(p("bw.png")).unwrap().to_luma8();
        assert!(bw.pixels().all(|q| q[0] == 0 || q[0] == 255));
        hc(&[
            "remove-ink",
            &p("flat.png"),
            &p("clean.jpg"),
            "--colors",
            "blue,red",
        ])
        .unwrap();
        hc(&["turn", &p("flat.png"), &p("turned.png"), "--deg", "90"]).unwrap();
        let t = image::open(p("turned.png")).unwrap();
        assert_eq!((t.width(), t.height()), (flat.height(), flat.width()));
        hc(&["erase", &p("flat.png"), &p("erased.png"), "10,10,50,50"]).unwrap();
        assert!(hc(&["filter", &pic, &p("x.png"), "--filter", "sepia"]).is_err());
        assert!(
            hc(&["flatten", &pic, &pic]).is_err(),
            "never overwrite the input"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ten_black_and_white_pages_stay_under_a_megabyte() {
        let dir = std::env::temp_dir().join(format!("hc-scan-pdf-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let out = dir.join("scan.pdf").to_string_lossy().into_owned();
        let pic = photo();
        let mut args = vec!["pdf", out.as_str()];
        args.extend(std::iter::repeat_n(pic.as_str(), 10));
        args.extend(["--filter", "bw", "--colors", "all"]);
        let msg = hc(&args).unwrap();
        assert!(msg.contains("10 pages"), "{msg}");
        let size = std::fs::metadata(&out).unwrap().len();
        assert!(size < 1 << 20, "{size} bytes");
        let doc = hc_pdf::Document::open(Path::new(&out)).unwrap();
        assert_eq!(doc.page_count(), 10);
        // Upright, with the long side as long as A4's.
        let size = doc.page_size(1).unwrap();
        assert!(
            (size.height - 841.9).abs() < 1.0 && size.width < size.height,
            "{size:?}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_part_of_a_screenshot_is_cut_out() {
        let img = image::RgbImage::from_fn(6, 4, |x, y| image::Rgb([x as u8, y as u8, 0]));
        let part = part_of(&img, [2, 1, 3, 2]).unwrap();
        assert_eq!(part.dimensions(), (3, 2));
        assert_eq!(part.get_pixel(0, 0).0, [2, 1, 0]);
        assert_eq!(part_of(&img, [0, 0, 6, 4]).unwrap(), img);
        for outside in [[4, 0, 3, 1], [0, 0, 0, 2], [u32::MAX, 0, 2, 2]] {
            assert!(part_of(&img, outside).unwrap_err().contains("6 x 4"));
        }
    }

    #[test]
    fn screenshots_say_where_they_work() {
        let out = std::env::temp_dir()
            .join(format!("hc-shot-{}.png", std::process::id()))
            .display()
            .to_string();
        let r = hc(&["screenshot", out.as_str()]);
        if screenshot::available() {
            assert!(r.unwrap().contains("wrote"));
            let _ = std::fs::remove_file(&out);
        } else {
            assert_eq!(r.unwrap_err(), "screenshots work on Windows for now\n");
            assert!(hc(&["windows"]).is_err());
        }
    }

    #[test]
    fn scanners_and_cameras_say_where_they_work() {
        if scanner::available() {
            // CI machines have neither; the listing still works.
            assert!(hc(&["devices"]).is_ok());
        } else {
            assert_eq!(
                hc(&["devices"]).unwrap_err(),
                "scanners work on Windows for now\n"
            );
            let out = std::env::temp_dir()
                .join(format!("hc-from-{}.pdf", std::process::id()))
                .display()
                .to_string();
            assert_eq!(
                hc(&["from-scanner", out.as_str(), "--feeder", "--grey"]).unwrap_err(),
                "scanners work on Windows for now\n"
            );
            assert_eq!(
                hc(&["from-camera", out.as_str()]).unwrap_err(),
                "the webcam works on Windows for now\n"
            );
        }
        assert!(hc(&["from-scanner", "x.pdf", "--dpi", "9000"]).is_err());
    }

    #[test]
    fn pdf_pages_can_be_scanned_too() {
        let dir = std::env::temp_dir().join(format!("hc-scan-pdfin-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pic = photo();
        let first = dir.join("first.pdf").display().to_string();
        hc(&["pdf", first.as_str(), pic.as_str(), "--filter", "bw"]).unwrap();
        // The scanned PDF and a photo again, into a second PDF.
        let second = dir.join("second.pdf").display().to_string();
        let msg = hc(&["pdf", second.as_str(), first.as_str(), pic.as_str()]).unwrap();
        assert!(msg.contains("2 pages"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn id_card_is_one_a4_page() {
        let dir = std::env::temp_dir().join(format!("hc-scan-id-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pic = photo();
        let out = dir.join("card.pdf").display().to_string();
        let msg = hc(&["id-card", out.as_str(), pic.as_str(), pic.as_str()]).unwrap();
        assert!(msg.contains("2 sides"), "{msg}");
        let doc = hc_pdf::Document::open(Path::new(&out)).unwrap();
        assert_eq!(doc.page_count(), 1);
        let size = doc.page_size(1).unwrap();
        assert!((size.width - 595.3).abs() < 1.0 && (size.height - 841.9).abs() < 1.0);
        let png = dir.join("card.png").display().to_string();
        hc(&["id-card", png.as_str(), pic.as_str()]).unwrap();
        assert_eq!(image::image_dimensions(&png).unwrap(), (1654, 2339));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
