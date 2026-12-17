//! The computer's webcam, through Windows' own camera service (Media
//! Foundation, reached through `Windows.Media.Capture`). A [`Camera`]
//! keeps the newest picture from the camera; the Scan screen shows it
//! with the page outline and keeps one as a page when the shutter is
//! pressed. Pictures stay on this computer.
//!
//! The Windows calls here are all safe ones: no `unsafe` is needed.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use image::RgbImage;

/// Why the camera could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraError {
    /// This system has no webcam support in Hypercube.
    NotHere,
    /// No camera is connected (or none matches the name asked for).
    NoCamera,
    /// The system's privacy settings do not let programs use the camera.
    Denied,
    /// Another program is using the camera.
    Busy,
    /// The camera or the system refused or failed.
    Failed(String),
}

impl std::fmt::Display for CameraError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CameraError::NotHere => write!(f, "the webcam works on Windows for now"),
            CameraError::NoCamera => write!(f, "no camera is connected"),
            CameraError::Denied => write!(
                f,
                "Windows does not let programs use the camera; allow it in Settings, Privacy, Camera"
            ),
            CameraError::Busy => write!(f, "another program is using the camera"),
            CameraError::Failed(e) => write!(f, "the camera failed: {e}"),
        }
    }
}

impl std::error::Error for CameraError {}

/// A camera Windows knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    /// The system's id for it.
    pub id: String,
    /// Its name as Windows shows it.
    pub name: String,
}

/// True where the webcam can be used.
pub fn available() -> bool {
    cfg!(windows)
}

/// The cameras Windows knows.
pub fn cameras() -> Result<Vec<CameraInfo>, CameraError> {
    system::cameras()
}

/// Turns a row-by-row BGRA picture (as Windows gives it) into RGB.
pub fn bgra_to_rgb(bgra: &[u8], width: u32, height: u32) -> Option<RgbImage> {
    if bgra.len() < (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut out = Vec::with_capacity(width as usize * height as usize * 3);
    for px in bgra.chunks_exact(4).take(width as usize * height as usize) {
        out.extend_from_slice(&[px[2], px[1], px[0]]);
    }
    RgbImage::from_raw(width, height, out)
}

/// Of the picture sizes a camera offers, the largest up to 4K wide.
pub fn best_size(sizes: &[(u32, u32)]) -> Option<usize> {
    sizes
        .iter()
        .enumerate()
        .filter(|(_, (w, h))| *w <= 3840 && *h <= 3840 && *w > 0 && *h > 0)
        .max_by_key(|(_, (w, h))| u64::from(*w) * u64::from(*h))
        .map(|(i, _)| i)
}

/// A running camera. It stops when dropped.
pub struct Camera {
    stop: Arc<AtomicBool>,
    latest: Arc<Mutex<Option<Arc<RgbImage>>>>,
    thread: Option<JoinHandle<()>>,
}

impl Camera {
    /// Starts the camera whose name contains `want` (any case), or the
    /// first one when `want` is empty. `on_frame` gets each new picture,
    /// about 15 a second, on the camera's own thread.
    pub fn open(
        want: &str,
        on_frame: impl Fn(Arc<RgbImage>) + Send + 'static,
    ) -> Result<Camera, CameraError> {
        let list = cameras()?;
        let w = want.to_lowercase();
        let id = list
            .iter()
            .find(|c| w.is_empty() || c.name.to_lowercase().contains(&w))
            .ok_or(CameraError::NoCamera)?
            .id
            .clone();
        let stop = Arc::new(AtomicBool::new(false));
        let latest: Arc<Mutex<Option<Arc<RgbImage>>>> = Arc::new(Mutex::new(None));
        let (ready, started) = std::sync::mpsc::channel();
        let thread = {
            let stop = stop.clone();
            let latest = latest.clone();
            std::thread::spawn(move || {
                system::run(&id, &stop, ready, |img| {
                    let img = Arc::new(img);
                    if let Ok(mut l) = latest.lock() {
                        *l = Some(img.clone());
                    }
                    on_frame(img);
                })
            })
        };
        match started.recv() {
            Ok(Ok(())) => Ok(Camera {
                stop,
                latest,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(CameraError::Failed("the camera stopped".into()))
            }
        }
    }

    /// The newest picture, if one has come yet.
    pub fn latest(&self) -> Option<Arc<RgbImage>> {
        self.latest.lock().ok().and_then(|l| l.clone())
    }

    /// Waits up to `ms` milliseconds for a first picture.
    pub fn wait_for_picture(&self, ms: u64) -> Option<Arc<RgbImage>> {
        let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
        loop {
            if let Some(p) = self.latest() {
                return Some(p);
            }
            if std::time::Instant::now() > end {
                return None;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(not(windows))]
mod system {
    use super::{CameraError, CameraInfo};
    use image::RgbImage;
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc::Sender;

    pub fn cameras() -> Result<Vec<CameraInfo>, CameraError> {
        Err(CameraError::NotHere)
    }

    pub fn run(
        _id: &str,
        _stop: &AtomicBool,
        ready: Sender<Result<(), CameraError>>,
        _frame: impl Fn(RgbImage),
    ) {
        let _ = ready.send(Err(CameraError::NotHere));
    }
}

#[cfg(windows)]
mod system {
    use super::{CameraError, CameraInfo};
    use image::RgbImage;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Sender;
    use std::time::Duration;
    use windows::Devices::Enumeration::{DeviceClass, DeviceInformation};
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Capture::Frames::{
        MediaFrameReader, MediaFrameReaderStartStatus, MediaFrameSource, MediaFrameSourceKind,
    };
    use windows::Media::Capture::{
        MediaCapture, MediaCaptureInitializationSettings, MediaCaptureMemoryPreference,
        MediaCaptureSharingMode, MediaStreamType, StreamingCaptureMode,
    };
    use windows::Media::MediaProperties::MediaEncodingSubtypes;
    use windows::Storage::Streams::{Buffer, DataReader};
    use windows::core::HSTRING;

    fn failed(e: windows::core::Error) -> CameraError {
        // E_ACCESSDENIED: the privacy switch is off.
        if e.code().0 as u32 == 0x8007_0005 {
            CameraError::Denied
        } else {
            CameraError::Failed(e.message().to_string())
        }
    }

    pub fn cameras() -> Result<Vec<CameraInfo>, CameraError> {
        let found = DeviceInformation::FindAllAsyncDeviceClass(DeviceClass::VideoCapture)
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let mut out = Vec::new();
        for d in found {
            if !d.IsEnabled().unwrap_or(true) {
                continue;
            }
            out.push(CameraInfo {
                id: d.Id().map_err(failed)?.to_string(),
                name: d.Name().map_err(failed)?.to_string(),
            });
        }
        Ok(out)
    }

    /// The camera's colour picture stream, recording stream first.
    fn colour_source(capture: &MediaCapture) -> windows::core::Result<Option<MediaFrameSource>> {
        let mut best: Option<(u8, MediaFrameSource)> = None;
        for kv in capture.FrameSources()?.First()? {
            let src = kv.Value()?;
            let info = src.Info()?;
            if info.SourceKind()? != MediaFrameSourceKind::Color {
                continue;
            }
            let rank = match info.MediaStreamType()? {
                MediaStreamType::VideoRecord => 2,
                MediaStreamType::VideoPreview => 1,
                _ => 0,
            };
            if best.as_ref().is_none_or(|(r, _)| rank > *r) {
                best = Some((rank, src));
            }
        }
        Ok(best.map(|(_, s)| s))
    }

    /// Asks for the largest picture size the camera offers (up to 4K).
    fn largest_size(src: &MediaFrameSource) {
        let Ok(formats) = src.SupportedFormats() else {
            return;
        };
        let list: Vec<_> = formats.into_iter().collect();
        let sizes: Vec<(u32, u32)> = list
            .iter()
            .map(|f| {
                f.VideoFormat()
                    .and_then(|v| Ok((v.Width()?, v.Height()?)))
                    .unwrap_or((0, 0))
            })
            .collect();
        if let Some(i) = super::best_size(&sizes)
            && let Ok(op) = src.SetFormatAsync(&list[i])
        {
            let _ = op.join();
        }
    }

    fn picture(bmp: SoftwareBitmap) -> windows::core::Result<Option<RgbImage>> {
        let bmp = if bmp.BitmapPixelFormat()? == BitmapPixelFormat::Bgra8 {
            bmp
        } else {
            SoftwareBitmap::Convert(&bmp, BitmapPixelFormat::Bgra8)?
        };
        let (w, h) = (
            bmp.PixelWidth()?.max(0) as u32,
            bmp.PixelHeight()?.max(0) as u32,
        );
        let buf = Buffer::Create(w * h * 4)?;
        bmp.CopyToBuffer(&buf)?;
        let mut bytes = vec![0u8; buf.Length()? as usize];
        DataReader::FromBuffer(&buf)?.ReadBytes(&mut bytes)?;
        Ok(super::bgra_to_rgb(&bytes, w, h))
    }

    fn start(id: &str) -> Result<(MediaCapture, MediaFrameReader), CameraError> {
        let settings = MediaCaptureInitializationSettings::new().map_err(failed)?;
        settings
            .SetVideoDeviceId(&HSTRING::from(id))
            .map_err(failed)?;
        settings
            .SetStreamingCaptureMode(StreamingCaptureMode::Video)
            .map_err(failed)?;
        settings
            .SetMemoryPreference(MediaCaptureMemoryPreference::Cpu)
            .map_err(failed)?;
        settings
            .SetSharingMode(MediaCaptureSharingMode::ExclusiveControl)
            .map_err(failed)?;
        let capture = MediaCapture::new().map_err(failed)?;
        capture
            .InitializeWithSettingsAsync(&settings)
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let src = colour_source(&capture)
            .map_err(failed)?
            .ok_or(CameraError::NoCamera)?;
        largest_size(&src);
        let bgra = MediaEncodingSubtypes::Bgra8().map_err(failed)?;
        let reader = capture
            .CreateFrameReaderWithSubtypeAsync(&src, &bgra)
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        let status = reader
            .StartAsync()
            .map_err(failed)?
            .join()
            .map_err(failed)?;
        if status == MediaFrameReaderStartStatus::Success {
            Ok((capture, reader))
        } else if status == MediaFrameReaderStartStatus::ExclusiveControlNotAvailable {
            Err(CameraError::Busy)
        } else {
            Err(CameraError::Failed(format!(
                "the camera did not start ({})",
                status.0
            )))
        }
    }

    pub fn run(
        id: &str,
        stop: &AtomicBool,
        ready: Sender<Result<(), CameraError>>,
        frame: impl Fn(RgbImage),
    ) {
        let (capture, reader) = match start(id) {
            Ok(v) => v,
            Err(e) => {
                let _ = ready.send(Err(e));
                return;
            }
        };
        let _ = ready.send(Ok(()));
        let mut last = None;
        while !stop.load(Ordering::SeqCst) {
            if let Ok(f) = reader.TryAcquireLatestFrame() {
                // The same frame comes back until a new one arrives.
                let time = f.SystemRelativeTime().ok().and_then(|t| t.Value().ok());
                if time.is_none() || time != last {
                    last = time;
                    if let Ok(Some(img)) = f
                        .VideoMediaFrame()
                        .and_then(|v| v.SoftwareBitmap())
                        .and_then(picture)
                    {
                        frame(img);
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(66));
        }
        if let Ok(op) = reader.StopAsync() {
            let _ = op.join();
        }
        let _ = capture.Close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_pictures_become_rgb() {
        let bgra = [10u8, 20, 30, 255, 1, 2, 3, 255];
        let img = bgra_to_rgb(&bgra, 2, 1).unwrap();
        assert_eq!(img.get_pixel(0, 0).0, [30, 20, 10]);
        assert_eq!(img.get_pixel(1, 0).0, [3, 2, 1]);
        assert!(bgra_to_rgb(&bgra, 2, 2).is_none());
    }

    #[test]
    fn the_largest_size_up_to_4k_is_chosen() {
        let sizes = [(640, 480), (1920, 1080), (7680, 4320), (1280, 720)];
        assert_eq!(best_size(&sizes), Some(1));
        assert_eq!(best_size(&[]), None);
    }

    #[test]
    fn other_systems_say_so() {
        if !available() {
            assert_eq!(cameras(), Err(CameraError::NotHere));
            assert!(matches!(
                Camera::open("", |_| {}),
                Err(CameraError::NotHere)
            ));
        }
    }
}
