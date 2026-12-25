use alloc::vec::Vec;

use hxproto::platform::{CLIENT_INTERRUPTS, CLIENT_IO_DEVICES, CLIENT_PAGES, CLIENT_PORT_RANGES, Error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Resource {
    Page,
    Interrupt,
    PortRange,
    IoDevice,
}

impl Resource {
    const fn limit(self) -> usize {
        match self {
            Self::Page => CLIENT_PAGES,
            Self::Interrupt => CLIENT_INTERRUPTS,
            Self::PortRange => CLIENT_PORT_RANGES,
            Self::IoDevice => CLIENT_IO_DEVICES,
        }
    }
}

struct Spending {
    client: usize,
    resource: Resource,
    count: usize,
}

pub struct Rations(Vec<Spending>);

impl Rations {
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    pub fn spend<T>(
        &mut self,
        client: usize,
        resource: Resource,
        issue: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        let spending = self.of(client, resource)?;
        if spending.count >= resource.limit() {
            return Err(Error::Quota);
        }
        let issued = issue()?;
        spending.count += 1;
        Ok(issued)
    }

    fn of(&mut self, client: usize, resource: Resource) -> Result<&mut Spending, Error> {
        let known = self.0.iter().position(|s| s.client == client && s.resource == resource);
        let index = match known {
            Some(index) => index,
            None => {
                self.0.try_reserve(1).map_err(|_| Error::NoMemory)?;
                self.0.push(Spending {
                    client,
                    resource,
                    count: 0,
                });
                self.0.len() - 1
            }
        };
        Ok(&mut self.0[index])
    }
}
