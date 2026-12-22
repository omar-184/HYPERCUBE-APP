//! Stand-in for `craft-font-store`, the part of the Craft libraries that
//! downloads language packs. Hypercube works offline, so the code that
//! reaches the network is not built at all: this crate has the same names
//! (what `wordcraft-engine` uses of them), holds no packs and refuses every
//! download. The root `Cargo.toml` puts it in place of the original.

use std::path::PathBuf;

use craft_font_catalog::FontEnv;

const OFFLINE: &str = "Hypercube works offline: language packs are not downloaded.";

/// Why a request was refused: always because the app is offline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offline;

impl std::fmt::Display for Offline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(OFFLINE)
    }
}

impl std::error::Error for Offline {}

/// Whether downloads are allowed. They never are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network {
    /// Never the case here.
    On,
    /// Always.
    Off,
}

/// Who asks: a person or a program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Caller {
    /// A person.
    User,
    /// A program.
    Agent,
}

/// Stops a download; there is none to stop.
#[derive(Debug, Clone, Default)]
pub struct Cancel(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Cancel {
    /// Marks it as stopped.
    pub fn cancel(&self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }

    /// Whether it was stopped.
    pub fn is_cancelled(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// Where a list of packs would be read from. Never used.
#[derive(Debug, Clone, Copy)]
pub struct PackIndexPin {
    /// Its address.
    pub url: &'static str,
    /// Its checksum.
    pub sha256: &'static str,
}

/// One language pack.
#[derive(Debug, Clone)]
#[allow(missing_docs)]
pub struct PackEntry {
    pub locale: String,
    pub name: String,
    pub version: String,
    pub url: String,
    pub size: u64,
    pub licence: String,
    pub class: String,
    pub spelling: bool,
    pub hyphenation: bool,
}

/// A list of packs: always empty.
#[derive(Debug, Clone, Default)]
pub struct PackIndex {
    /// The packs.
    pub packs: Vec<PackEntry>,
}

impl PackIndex {
    /// The pack for a language.
    pub fn pack(&self, locale: &str) -> Option<&PackEntry> {
        self.packs.iter().find(|p| p.locale == locale)
    }
}

/// How far a download is.
#[derive(Debug, Clone, Copy)]
pub struct Progress {
    /// Bytes read.
    pub done: u64,
    /// Bytes in all.
    pub total: u64,
}

/// The store: a folder nothing is ever put in.
#[derive(Debug, Clone)]
pub struct FontStore {
    dir: PathBuf,
}

impl FontStore {
    /// No store for a person.
    pub fn for_user(_: &FontEnv) -> Option<Self> {
        None
    }

    /// No store for a program.
    pub fn for_agent(_: &FontEnv) -> Option<Self> {
        None
    }

    /// A store in a folder.
    pub fn new(dir: PathBuf, _: Caller) -> Self {
        Self { dir }
    }

    /// Always off.
    pub fn network(&self) -> Network {
        Network::Off
    }

    /// Refused.
    pub fn enable_network(&self) -> Result<(), Offline> {
        Err(Offline)
    }

    /// No list is kept.
    pub fn cached_language_pack_index(&self, _: &PackIndexPin) -> Option<PackIndex> {
        None
    }

    /// Refused.
    pub fn fetch_language_pack_index(
        &self,
        _: &PackIndexPin,
        _: &Cancel,
    ) -> Result<PackIndex, Offline> {
        Err(Offline)
    }

    /// Refused.
    pub fn install_language_pack(
        &self,
        _: &PackIndex,
        _: &PackEntry,
        _: &Cancel,
        _: &mut dyn FnMut(Progress),
    ) -> Result<PathBuf, Offline> {
        Err(Offline)
    }

    /// Nothing is installed.
    pub fn remove_language_pack(&self, _: &str) -> Result<(), Offline> {
        Err(Offline)
    }

    /// The packs' folder.
    pub fn language_packs_dir(&self) -> PathBuf {
        self.dir.join("language-packs")
    }
}

/// No list replaces the built-in one.
pub fn language_pack_index_overridden() -> Option<String> {
    None
}
