//! Flatbed and sheet-feeder scanners, through Windows' own scanner
//! service (WIA, reached through `Windows.Devices.Scanners`). The pages
//! come back as picture files in a folder of their own, which is removed
//! when the [`Scan`] is dropped. Nothing is sent anywhere.
//!
//! The Windows calls here are all safe ones: no `unsafe` is needed.

use std::path::PathBuf;

/// Why the scanner could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannerError {
    /// This system has no scanner support in Hypercube.
    NotHere,
    /// No scanner with this name or id is connected.
    NoScanner(String),
    /// The scanner has no sheet feeder (or no glass) for this scan.
    NoSource,
    /// No sheet lies in the feeder.
    NoPaper,
    /// The scanner or the system refused or failed.
    Failed(String),
}

impl std::fmt::Display for ScannerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ScannerError::NotHere => write!(f, "scanners work on Windows for now"),
            ScannerError::NoScanner(s) if s.is_empty() => write!(f, "no scanner is connected"),
            ScannerError::NoScanner(s) => write!(f, "no connected scanner matches `{s}`"),
            ScannerError::NoSource => write!(f, "this scanner cannot scan that way"),
            ScannerError::NoPaper => write!(f, "there is no paper in the scanner's feeder"),
            ScannerError::Failed(e) => write!(f, "the scan failed: {e}"),
        }
    }
}

impl std::error::Error for ScannerError {}

/// A scanner Windows knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScannerInfo {
    /// The system's id for it (long and not for people).
    pub id: String,
    /// Its name as Windows shows it.
    pub name: String,
}

/// Where the paper is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// Whatever the scanner does by default.
    #[default]
    Auto,
    /// One page on the glass.
    Glass,
    /// Every page in the sheet feeder.
    Feeder,
}

/// How a scan is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScanSettings {
    /// Glass, feeder or the scanner's choice.
    pub source: Source,
    /// Grey instead of colour.
    pub grey: bool,
    /// Dots per inch.
    pub dpi: u32,
}

impl Default for ScanSettings {
    fn default() -> Self {
        ScanSettings {
            source: Source::Auto,
            grey: false,
            dpi: 300,
        }
    }
}

/// The pages of one scan, as picture files in their own folder. The
/// folder and its files are removed when this is dropped, so read or copy
/// them first.
#[derive(Debug)]
pub struct Scan {
    /// The folder holding the pages.
    pub dir: PathBuf,
    /// The pages, in order.
    pub pages: Vec<PathBuf>,
}

impl Drop for Scan {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// True where scanners can be used.
pub fn available() -> bool {
    cfg!(windows)
}

/// The scanner whose name contains `want` (any case), or the first one
/// when `want` is empty.
pub fn pick<'a>(list: &'a [ScannerInfo], want: &str) -> Result<&'a ScannerInfo, ScannerError> {
    let w = want.to_lowercase();
    list.iter()
        .find(|s| w.is_empty() || s.name.to_lowercase().contains(&w) || s.id == want)
        .ok_or_else(|| ScannerError::NoScanner(want.to_string()))
}

/// A new, empty folder for one scan's pages.
#[cfg_attr(not(windows), allow(dead_code))]
fn fresh_dir() -> Result<PathBuf, ScannerError> {
    let base = std::env::temp_dir().join("Hypercube scanner");
    for n in 0..10_000u32 {
        let dir = base.join(format!("{}-{n}", std::process::id()));
        if !dir.exists() {
            std::fs::create_dir_all(&dir).map_err(|e| ScannerError::Failed(e.to_string()))?;
            return Ok(dir);
        }
    }
    Err(ScannerError::Failed("no free folder for the pages".into()))
}

/// Picture files in `dir`, by name (the scanner numbers them).
#[cfg_attr(not(windows), allow(dead_code))]
fn pictures_in(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|r| {
            r.filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_file())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

#[cfg(not(windows))]
mod system {
    use super::{Scan, ScanSettings, ScannerError, ScannerInfo};

    pub fn scanners() -> Result<Vec<ScannerInfo>, ScannerError> {
        Err(ScannerError::NotHere)
    }

    pub fn scan(_id: &str, _s: &ScanSettings) -> Result<Scan, ScannerError> {
        Err(ScannerError::NotHere)
    }
}

#[cfg(windows)]
mod system {
    use super::{Scan, ScanSettings, ScannerError, ScannerInfo, Source};
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Devices::Scanners::{
        ImageScanner, ImageScannerColorMode, ImageScannerFormat, ImageScannerResolution,
        ImageScannerScanSource,
    };
    use windows::Storage::StorageFolder;
    use windows::core::HSTRING;

    /// `WIA_ERROR_PAPER_EMPTY`: no sheet lies in the feeder.
    const PAPER_EMPTY: i32 = 0x8021_0003_u32 as i32;

    fn failed(e: windows::core::Error) -> ScannerError {
        if e.code().0 == PAPER_EMPTY {
            return ScannerError::NoPaper;
        }
        ScannerError::Failed(e.message().to_string())
    }

    pub fn scanners() -> Result<Vec<ScannerInfo>, ScannerError> {
        let selector = ImageScanner::GetDeviceSelector().map_err(failed)?;
        let found = DeviceInformation::FindAllAsyncAqsFilter(&selector)
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let mut out = Vec::new();
        for d in found {
            out.push(ScannerInfo {
                id: d.Id().map_err(failed)?.to_string(),
                name: d.Name().map_err(failed)?.to_string(),
            });
        }
        Ok(out)
    }

    /// The best file type this source can write: PNG keeps every dot,
    /// then JPEG, then a plain bitmap.
    fn format(ok: impl Fn(ImageScannerFormat) -> bool) -> ImageScannerFormat {
        [
            ImageScannerFormat::Png,
            ImageScannerFormat::Jpeg,
            ImageScannerFormat::DeviceIndependentBitmap,
        ]
        .into_iter()
        .find(|f| ok(*f))
        .unwrap_or(ImageScannerFormat::Jpeg)
    }

    pub fn scan(id: &str, s: &ScanSettings) -> Result<Scan, ScannerError> {
        let scanner = ImageScanner::FromIdAsync(&HSTRING::from(id))
            .map_err(failed)?
            .join()
            .map_err(|_| ScannerError::NoScanner(id.to_string()))?;
        if s.source != Source::Auto {
            return scan_from(&scanner, s, s.source);
        }
        // The scanner's own "auto" takes no dots per inch and no grey, so
        // the choice is made here: the feeder when it holds paper, else the
        // glass.
        let has = |source| scanner.IsScanSourceSupported(source).unwrap_or(false);
        let glass = has(ImageScannerScanSource::Flatbed);
        if has(ImageScannerScanSource::Feeder) {
            match scan_from(&scanner, s, Source::Feeder) {
                Err(ScannerError::NoPaper) if glass => {}
                Ok(scan) if scan.pages.is_empty() && glass => {}
                done => return done,
            }
        }
        let source = if glass { Source::Glass } else { Source::Auto };
        scan_from(&scanner, s, source)
    }

    fn scan_from(
        scanner: &ImageScanner,
        s: &ScanSettings,
        source: Source,
    ) -> Result<Scan, ScannerError> {
        let dpi = ImageScannerResolution {
            DpiX: s.dpi as f32,
            DpiY: s.dpi as f32,
        };
        let mode = if s.grey {
            ImageScannerColorMode::Grayscale
        } else {
            ImageScannerColorMode::Color
        };
        let source = match source {
            Source::Auto => ImageScannerScanSource::Default,
            Source::Glass => ImageScannerScanSource::Flatbed,
            Source::Feeder => ImageScannerScanSource::Feeder,
        };
        if source != ImageScannerScanSource::Default
            && !scanner.IsScanSourceSupported(source).map_err(failed)?
        {
            return Err(ScannerError::NoSource);
        }
        // The settings live on the source's own configuration; a setting
        // the scanner does not offer is left as it is.
        match source {
            ImageScannerScanSource::Flatbed => {
                let c = scanner.FlatbedConfiguration().map_err(failed)?;
                let _ = c.SetDesiredResolution(dpi);
                if c.IsColorModeSupported(mode).unwrap_or(false) {
                    let _ = c.SetColorMode(mode);
                }
                let _ = c.SetFormat(format(|f| c.IsFormatSupported(f).unwrap_or(false)));
            }
            ImageScannerScanSource::Feeder => {
                let c = scanner.FeederConfiguration().map_err(failed)?;
                let _ = c.SetDesiredResolution(dpi);
                if c.IsColorModeSupported(mode).unwrap_or(false) {
                    let _ = c.SetColorMode(mode);
                }
                let _ = c.SetFormat(format(|f| c.IsFormatSupported(f).unwrap_or(false)));
                // Every sheet in the feeder.
                let _ = c.SetMaxNumberOfPages(0);
            }
            _ => {
                if let Ok(c) = scanner.AutoConfiguration() {
                    let _ = c.SetFormat(format(|f| c.IsFormatSupported(f).unwrap_or(false)));
                }
            }
        }
        let dir = super::fresh_dir()?;
        let mut scan = Scan {
            dir: dir.clone(),
            pages: Vec::new(),
        };
        let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(dir.as_os_str()))
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let result = scanner
            .ScanFilesToFolderAsync(source, &folder)
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let mut pages = Vec::new();
        for f in result.ScannedFiles().map_err(failed)? {
            pages.push(std::path::PathBuf::from(
                f.Path().map_err(failed)?.to_string(),
            ));
        }
        if pages.is_empty() {
            pages = super::pictures_in(&dir);
        }
        scan.pages = pages;
        Ok(scan)
    }
}

/// The scanners Windows knows, in its order.
pub fn scanners() -> Result<Vec<ScannerInfo>, ScannerError> {
    system::scanners()
}

/// Scans with the scanner whose id is `id` (from [`scanners`]).
pub fn scan(id: &str, settings: &ScanSettings) -> Result<Scan, ScannerError> {
    system::scan(id, settings)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<ScannerInfo> {
        vec![
            ScannerInfo {
                id: "a".into(),
                name: "Canon LiDE 300".into(),
            },
            ScannerInfo {
                id: "b".into(),
                name: "HP OfficeJet 8020".into(),
            },
        ]
    }

    #[test]
    fn scanners_are_picked_by_part_of_their_name() {
        let l = list();
        assert_eq!(pick(&l, "").unwrap().id, "a");
        assert_eq!(pick(&l, "officejet").unwrap().id, "b");
        assert_eq!(pick(&l, "b").unwrap().id, "b");
        assert_eq!(
            pick(&l, "Epson"),
            Err(ScannerError::NoScanner("Epson".into()))
        );
        assert_eq!(pick(&[], ""), Err(ScannerError::NoScanner(String::new())));
    }

    #[test]
    fn a_scan_folder_goes_away_with_the_scan() {
        let dir = fresh_dir().unwrap();
        std::fs::write(dir.join("Scan 2.png"), b"x").unwrap();
        std::fs::write(dir.join("Scan 1.png"), b"x").unwrap();
        let pages = pictures_in(&dir);
        assert!(pages[0].ends_with("Scan 1.png") && pages.len() == 2);
        drop(Scan {
            dir: dir.clone(),
            pages,
        });
        assert!(!dir.exists());
    }

    #[test]
    fn other_systems_say_so() {
        if !available() {
            assert_eq!(scanners(), Err(ScannerError::NotHere));
            assert!(matches!(
                scan("x", &ScanSettings::default()),
                Err(ScannerError::NotHere)
            ));
        }
    }
}
