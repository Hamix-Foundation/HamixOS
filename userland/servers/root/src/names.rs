use alloc::string::String;
use alloc::vec::Vec;

use hxrt::space;
use hxrt::sys::abi::bootinfo::SLOT_ASID_POOL;
use hxrt::sys::abi::{CPtr, Error, ObjectType, Rights};
use hxspawn::NameGrant;

use crate::Child;
use crate::config::{ASID_POOL_NAME, DEBUG_CONTROL_NAME, ProgramSpec, Role};
use crate::pool::{BlockId, MIN_BITS, Pool};

pub const CLIENT_RIGHTS: Rights = Rights::WRITE.union(Rights::GRANT).union(Rights::GRANT_REPLY);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameError {
    Taken,
    Kernel(Error),
}

impl From<Error> for NameError {
    fn from(e: Error) -> Self {
        Self::Kernel(e)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Provider {
    Root,
    Child(usize),
    Nobody,
}

struct Service {
    name: String,
    block: Option<BlockId>,
    endpoint: CPtr,
    provider: Provider,
}

pub struct Registry {
    services: Vec<Service>,
    debug_control: CPtr,
}

impl Registry {
    pub const fn new(debug_control: CPtr) -> Self {
        Self {
            services: Vec::new(),
            debug_control,
        }
    }

    fn held(&self, name: &str) -> Option<CPtr> {
        match name {
            ASID_POOL_NAME => Some(SLOT_ASID_POOL),
            DEBUG_CONTROL_NAME => Some(self.debug_control),
            _ => None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.services.iter().all(|s| s.provider == Provider::Root)
    }

    pub fn reserve(&mut self, name: &str, endpoint: CPtr) {
        self.services.push(Service {
            name: String::from(name),
            block: None,
            endpoint,
            provider: Provider::Root,
        });
    }

    pub fn resolve<'a>(
        &mut self,
        pool: &mut Pool,
        spec: &'a ProgramSpec,
        id: usize,
    ) -> Result<Vec<NameGrant<'a>>, NameError> {
        let launches = spec
            .names
            .iter()
            .any(|n| n.role == Role::Holds && n.name == ASID_POOL_NAME);
        spec.names
            .iter()
            .map(|n| {
                if n.role == Role::Holds
                    && let Some(cap) = self.held(&n.name)
                {
                    return Ok(NameGrant {
                        name: &n.name,
                        cap,
                        rights: Rights::ALL,
                        badge: None,
                    });
                }
                let service = self.service(pool, &n.name)?;
                if n.role == Role::Provides && service.provider != Provider::Nobody {
                    return Err(NameError::Taken);
                }
                let names_its_clients = launches && service.provider != Provider::Root;
                Ok(match n.role {
                    Role::Provides => NameGrant {
                        name: &n.name,
                        cap: service.endpoint,
                        rights: Rights::ALL,
                        badge: None,
                    },
                    _ => NameGrant {
                        name: &n.name,
                        cap: service.endpoint,
                        rights: CLIENT_RIGHTS,
                        badge: (!names_its_clients).then_some(id),
                    },
                })
            })
            .collect()
    }

    pub fn bind(&mut self, id: usize, spec: &ProgramSpec) {
        for n in spec.names.iter().filter(|n| n.role == Role::Provides) {
            if let Some(s) = self.services.iter_mut().find(|s| s.name == n.name) {
                s.provider = Provider::Child(id);
            }
        }
    }

    pub fn provides_any(&self, id: usize, wanted: &[String]) -> bool {
        let provided = |s: &&Service| s.provider == Provider::Child(id);
        self.services.iter().filter(provided).any(|s| wanted.contains(&s.name))
    }

    pub fn collect(&mut self, pool: &mut Pool, departed: Option<usize>, children: &[Child]) -> Result<(), Error> {
        let mut result = Ok(());
        let mut index = 0;
        while let Some(s) = self.services.get(index) {
            let referenced = children.iter().any(|c| c.names.contains(&s.name));
            let provider_left = departed.is_some_and(|d| s.provider == Provider::Child(d));
            let Some(block) = s.block.filter(|_| !referenced || provider_left) else {
                index += 1;
                continue;
            };
            let s = self.services.swap_remove(index);
            match pool.release(block) {
                Ok(()) => space::free_slot(s.endpoint),
                Err(e) => result = Err(e),
            }
        }
        result
    }

    fn service(&mut self, pool: &mut Pool, name: &str) -> Result<&Service, NameError> {
        let index = match self.services.iter().position(|s| s.name == name) {
            Some(i) => i,
            None => {
                let (block, endpoint) = create_endpoint(pool)?;
                self.services.push(Service {
                    name: String::from(name),
                    block: Some(block),
                    endpoint,
                    provider: Provider::Nobody,
                });
                self.services.len() - 1
            }
        };
        Ok(&self.services[index])
    }
}

fn create_endpoint(pool: &mut Pool) -> Result<(BlockId, CPtr), Error> {
    let block = pool.alloc(MIN_BITS)?;
    let created = space::alloc_slot().and_then(|slot| {
        space::retype(pool.cap(block), ObjectType::Endpoint, 0, slot)
            .map(|()| slot)
            .inspect_err(|_| space::free_slot(slot))
    });
    match created {
        Ok(slot) => Ok((block, slot)),
        Err(e) => {
            let _ = pool.release(block);
            Err(e)
        }
    }
}
