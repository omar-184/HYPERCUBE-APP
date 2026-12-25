//! The computer's speakers, for the sounds and films in presentations. The
//! device asks for sound when it wants more, which makes it the clock that
//! a film's picture follows. Without a device films play in silence.
//!
//! The microphone is listened to only while a show is recorded, and what it
//! hears stays in the presentation.

use std::sync::{Arc, Mutex};

use hc_office::deck::{SoundOut, Voice};

/// Fills a stretch of sound: the samples, how many stand side by side, and
/// how many of those there are in a second.
type Fill = Box<dyn FnMut(&mut [f32], usize, u32) + Send>;

/// The way to the speakers. Nothing is opened before something plays.
pub fn speakers() -> Box<dyn SoundOut> {
    Box::new(out::Speakers::default())
}

/// The microphone, open for as long as this is kept.
pub struct Microphone {
    rate: u32,
    heard: Arc<Mutex<Vec<i16>>>,
    _open: ear::Open,
}

impl Microphone {
    /// Begins to listen.
    pub fn open() -> Result<Self, String> {
        let heard = Arc::<Mutex<Vec<i16>>>::default();
        let (open, rate) = ear::open(heard.clone())?;
        Ok(Self {
            rate,
            heard,
            _open: open,
        })
    }

    /// What was heard since this was asked last.
    pub fn take(&self) -> Voice {
        let samples = match self.heard.lock() {
            Ok(mut heard) => std::mem::take(&mut *heard),
            Err(_) => Vec::new(),
        };
        let rate = self.rate;
        Voice { rate, samples }.lean()
    }
}

#[cfg(not(target_os = "linux"))]
mod ear {
    use std::sync::{Arc, Mutex};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};

    pub type Open = Stream;

    pub fn open(heard: Arc<Mutex<Vec<i16>>>) -> Result<(Stream, u32), String> {
        let device = cpal::default_host()
            .default_input_device()
            .ok_or("no microphone")?;
        let usual = device.default_input_config().map_err(|e| e.to_string())?;
        let (channels, rate) = (usize::from(usual.channels()), usual.sample_rate());
        let format = usual.sample_format();
        let config: StreamConfig = usual.into();
        let stream = match format {
            SampleFormat::F32 => listen::<f32>(&device, config, channels, heard),
            SampleFormat::I16 => listen::<i16>(&device, config, channels, heard),
            SampleFormat::I32 => listen::<i32>(&device, config, channels, heard),
            SampleFormat::U8 => listen::<u8>(&device, config, channels, heard),
            _ => Err("the microphone gives a sound this cannot take".into()),
        }?;
        stream.play().map_err(|e| e.to_string())?;
        Ok((stream, rate))
    }

    fn listen<T: SizedSample + Send + 'static>(
        device: &cpal::Device,
        config: StreamConfig,
        channels: usize,
        heard: Arc<Mutex<Vec<i16>>>,
    ) -> Result<Stream, String>
    where
        i16: FromSample<T>,
    {
        device
            .build_input_stream(
                config,
                move |from: &[T], _: &_| {
                    if let Ok(mut heard) = heard.lock() {
                        // All ears together.
                        heard.extend(from.chunks(channels.max(1)).map(|c| {
                            let all: i32 = c.iter().map(|s| i32::from(i16::from_sample(*s))).sum();
                            (all / c.len() as i32) as i16
                        }));
                    }
                },
                // What was heard until then is kept.
                |_| {},
                None,
            )
            .map_err(|e| e.to_string())
    }
}

/// On Linux through a small program too, as with the speakers.
#[cfg(target_os = "linux")]
mod ear {
    use std::io::Read;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};

    const RATE: u32 = 48_000;

    const LISTENERS: [(&str, &[&str]); 2] = [
        (
            "parec",
            &[
                "--raw",
                "--format=s16le",
                "--rate=48000",
                "--channels=1",
                "--latency-msec=40",
                "--client-name=Hypercube",
            ],
        ),
        (
            "arecord",
            &["-q", "-t", "raw", "-f", "S16_LE", "-r", "48000", "-c", "1"],
        ),
    ];

    /// Stops listening when it goes.
    pub struct Open(Child);

    impl Drop for Open {
        fn drop(&mut self) {
            self.0.kill().ok();
            self.0.wait().ok();
        }
    }

    pub fn open(heard: Arc<Mutex<Vec<i16>>>) -> Result<(Open, u32), String> {
        let mut program = LISTENERS
            .iter()
            .find_map(|(name, given)| {
                Command::new(name)
                    .args(*given)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok()
            })
            .ok_or("no program to record sound with (parec or arecord)")?;
        let from = program.stdout.take();
        let open = Open(program);
        let mut from = from.ok_or("the microphone gives no sound")?;
        std::thread::Builder::new()
            .name("microphone".into())
            .spawn(move || {
                let mut bytes = [0u8; 4096];
                // A sample may be cut in two between one read and the next.
                let mut half = None;
                while let Ok(n @ 1..) = from.read(&mut bytes) {
                    let all = half.take().into_iter().chain(bytes[..n].iter().copied());
                    let all: Vec<u8> = all.collect();
                    let whole = all.chunks_exact(2);
                    half = whole.remainder().first().copied();
                    if let Ok(mut heard) = heard.lock() {
                        heard.extend(whole.map(|b| i16::from_le_bytes([b[0], b[1]])));
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok((open, RATE))
    }
}

#[cfg(not(target_os = "linux"))]
mod out {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{ErrorKind, SampleFormat, Stream, StreamConfig};

    use super::{Fill, SoundOut};

    #[derive(Default)]
    pub struct Speakers {
        stream: Option<Stream>,
        /// Set when the device went away, with what it said. The device
        /// calls from its own thread, which must never wait.
        gone: Arc<AtomicBool>,
        said: Arc<Mutex<Option<String>>>,
    }

    impl SoundOut for Speakers {
        fn start(&mut self, mut fill: Fill) -> Result<(), String> {
            self.stop();
            let device = cpal::default_host()
                .default_output_device()
                .ok_or("no speakers")?;
            let usual = device.default_output_config().map_err(|e| e.to_string())?;
            let known = |f| matches!(f, SampleFormat::F32 | SampleFormat::I16);
            let chosen = if known(usual.sample_format()) {
                usual
            } else {
                device
                    .supported_output_configs()
                    .map_err(|e| e.to_string())?
                    .filter(|c| c.channels() == usual.channels() && known(c.sample_format()))
                    .find_map(|c| c.try_with_sample_rate(usual.sample_rate()))
                    .ok_or("the speakers take no sound this can make")?
            };
            let (channels, rate) = (usize::from(chosen.channels()), chosen.sample_rate());
            let format = chosen.sample_format();
            let config: StreamConfig = chosen.into();
            self.gone = Arc::default();
            self.said = Arc::default();
            let (gone, said) = (self.gone.clone(), self.said.clone());
            let failed = move |e: cpal::Error| {
                if let Ok(mut s) = said.try_lock() {
                    s.get_or_insert_with(|| e.to_string());
                }
                if matches!(
                    e.kind(),
                    ErrorKind::DeviceNotAvailable | ErrorKind::StreamInvalidated
                ) {
                    gone.store(true, Ordering::Relaxed);
                }
            };
            let stream = if format == SampleFormat::F32 {
                device.build_output_stream(
                    config,
                    move |to: &mut [f32], _: &_| fill(to, channels, rate),
                    failed,
                    None,
                )
            } else {
                let mut made = Vec::new();
                device.build_output_stream(
                    config,
                    move |to: &mut [i16], _: &_| {
                        made.resize(to.len(), 0.0);
                        fill(&mut made, channels, rate);
                        for (o, s) in to.iter_mut().zip(&made) {
                            *o = (s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
                        }
                    },
                    failed,
                    None,
                )
            }
            .map_err(|e| e.to_string())?;
            stream.play().map_err(|e| e.to_string())?;
            self.stream = Some(stream);
            Ok(())
        }

        fn stop(&mut self) {
            self.stream = None;
        }

        fn failure(&mut self) -> Option<String> {
            self.gone.swap(false, Ordering::Relaxed).then(|| {
                let said = self.said.lock().ok().and_then(|mut s| s.take());
                said.unwrap_or_else(|| "the speakers are gone".into())
            })
        }
    }
}

/// On Linux the sound goes through a small program that comes with the
/// system's sound, so that the app neither needs its library to be built
/// nor to start.
#[cfg(target_os = "linux")]
mod out {
    use std::io::Write;
    use std::process::{Child, ChildStdin, Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use super::{Fill, SoundOut};

    const RATE: u32 = 48_000;
    /// Samples made at once, for each ear.
    const BLOCK: usize = 960;
    /// How far the sound is made ahead of its time.
    const AHEAD: Duration = Duration::from_millis(80);

    const PLAYERS: [(&str, &[&str]); 2] = [
        (
            "pacat",
            &[
                "--playback",
                "--raw",
                "--format=float32le",
                "--rate=48000",
                "--channels=2",
                "--latency-msec=60",
                "--client-name=Hypercube",
            ],
        ),
        (
            "aplay",
            &[
                "-q", "-t", "raw", "-f", "FLOAT_LE", "-r", "48000", "-c", "2",
            ],
        ),
    ];

    #[derive(Default)]
    pub struct Speakers {
        player: Option<Child>,
        over: Arc<AtomicBool>,
        gone: Arc<AtomicBool>,
    }

    impl SoundOut for Speakers {
        fn start(&mut self, fill: Fill) -> Result<(), String> {
            self.stop();
            let mut player = PLAYERS
                .iter()
                .find_map(|(name, given)| {
                    Command::new(name)
                        .args(*given)
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .ok()
                })
                .ok_or("no program to play sound with (pacat or aplay)")?;
            let into = player.stdin.take().ok_or("the player takes no sound")?;
            self.over = Arc::default();
            self.gone = Arc::default();
            let (over, gone) = (self.over.clone(), self.gone.clone());
            self.player = Some(player);
            std::thread::Builder::new()
                .name("sound".into())
                .spawn(move || feed(into, fill, &over, &gone))
                .map_err(|e| e.to_string())?;
            Ok(())
        }

        fn stop(&mut self) {
            self.over.store(true, Ordering::Relaxed);
            if let Some(mut p) = self.player.take() {
                p.kill().ok();
                p.wait().ok();
            }
        }

        fn failure(&mut self) -> Option<String> {
            self.gone
                .swap(false, Ordering::Relaxed)
                .then(|| "the program that plays the sound ended".into())
        }
    }

    impl Drop for Speakers {
        fn drop(&mut self) {
            self.stop();
        }
    }

    /// Makes the sound at the pace it is heard: the pipe would take a good
    /// part of a second more, and the picture would run ahead of it.
    fn feed(mut into: ChildStdin, mut fill: Fill, over: &AtomicBool, gone: &AtomicBool) {
        let start = Instant::now();
        let mut made = vec![0.0f32; BLOCK * 2];
        let mut bytes = Vec::with_capacity(made.len() * 4);
        let mut blocks = 0u32;
        while !over.load(Ordering::Relaxed) {
            made.fill(0.0);
            fill(&mut made, 2, RATE);
            bytes.clear();
            bytes.extend(made.iter().flat_map(|s| s.to_le_bytes()));
            if into.write_all(&bytes).is_err() {
                if !over.load(Ordering::Relaxed) {
                    gone.store(true, Ordering::Relaxed);
                }
                return;
            }
            blocks += 1;
            let due = start + Duration::from_secs_f64(f64::from(blocks) * BLOCK as f64 / 48_000.0);
            if let Some(wait) = due.checked_sub(AHEAD).map(|d| d - Instant::now()) {
                std::thread::sleep(wait);
            }
        }
    }
}
