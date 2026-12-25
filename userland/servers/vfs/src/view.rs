use alloc::sync::Arc;
use alloc::vec::Vec;
use core::ops::Deref;

use hxproto::cred::Credentials;
use hxproto::vfs::{Error, UNVEIL_EXECUTE, UNVEIL_READ, UNVEIL_WRITE};

use crate::fs::Name;
use crate::namespace::Vnode;

const MAX_OPENINGS: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::large_enum_variant)]
pub enum Place {
    Directory(Vnode),
    Entry(Vnode, Name),
}

impl Place {
    const fn directory(&self) -> Vnode {
        match self {
            Self::Directory(v) | Self::Entry(v, _) => *v,
        }
    }
}

#[derive(Clone, Copy)]
struct Opening {
    place: Place,
    permits: u8,
}

#[derive(Clone)]
struct Veil {
    openings: Vec<Opening>,
    sealed: bool,
}

#[derive(Clone, Default)]
pub struct View {
    root: Option<Vnode>,
    veil: Option<Veil>,
}

impl View {
    pub const fn root(&self) -> Option<Vnode> {
        self.root
    }

    pub fn directories(&self) -> impl Iterator<Item = Vnode> {
        let openings = self.veil.iter().flat_map(|veil| &veil.openings);
        self.root.into_iter().chain(openings.map(|o| o.place.directory()))
    }

    pub fn with_root(&self, root: Vnode) -> Self {
        Self {
            root: Some(root),
            veil: self.veil.clone(),
        }
    }

    pub fn for_program(&self) -> Option<Self> {
        self.root.map(|root| Self {
            root: Some(root),
            veil: None,
        })
    }

    pub fn with_opening(&self, place: Place, permits: u8) -> Result<Self, Error> {
        let mut veil = match &self.veil {
            Some(Veil { sealed: true, .. }) => return Err(Error::NotPermitted),
            Some(veil) => veil.clone(),
            None => Veil {
                openings: Vec::new(),
                sealed: false,
            },
        };
        match veil.openings.iter().position(|o| o.place == place) {
            Some(known) => veil.openings[known].permits = permits,
            None if veil.openings.len() < MAX_OPENINGS => veil.openings.push(Opening { place, permits }),
            None => return Err(Error::NoMemory),
        }
        Ok(Self {
            root: self.root,
            veil: Some(veil),
        })
    }

    pub fn sealed(&self) -> Self {
        let openings = self.veil.as_ref().map_or_else(Vec::new, |veil| veil.openings.clone());
        Self {
            root: self.root,
            veil: Some(Veil { openings, sealed: true }),
        }
    }
}

#[derive(Clone)]
pub struct Viewer {
    credentials: Credentials,
    view: Option<Arc<View>>,
    need: u8,
}

impl Deref for Viewer {
    type Target = Credentials;

    fn deref(&self) -> &Credentials {
        &self.credentials
    }
}

pub const fn opening_needs(read: bool, write: bool, execute: bool) -> u8 {
    (if read { UNVEIL_READ } else { 0 })
        | (if write { UNVEIL_WRITE } else { 0 })
        | (if execute { UNVEIL_EXECUTE } else { 0 })
}

impl Viewer {
    pub const SYSTEM: Self = Self::new(Credentials::ROOT, None);

    pub const fn new(credentials: Credentials, view: Option<Arc<View>>) -> Self {
        Self {
            credentials,
            view,
            need: 0,
        }
    }

    pub fn needing(self, need: u8) -> Self {
        Self { need, ..self }
    }

    pub fn into_real_user(self) -> Self {
        Self {
            credentials: self.credentials.as_real(),
            ..self
        }
    }

    pub const fn need(&self) -> u8 {
        self.need
    }

    pub fn root(&self) -> Option<Vnode> {
        self.view.as_ref()?.root
    }

    pub fn is_veiled(&self) -> bool {
        self.view.as_ref().is_some_and(|view| view.veil.is_some())
    }

    pub fn permits(&self, place: &Place) -> Option<u8> {
        let openings = &self.view.as_ref()?.veil.as_ref()?.openings;
        openings.iter().find(|o| o.place == *place).map(|o| o.permits)
    }
}
