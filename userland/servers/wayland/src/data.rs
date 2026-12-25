use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use hxdisplay::Connection;
use hxproto::Bytes;
use hxproto::vfs::{self, IO_BYTES, READY_READ, READY_WRITE};
use hxrt::println;
use wayland_wire::Args;

use crate::client::{Client, Context, Fault, invalid};
use crate::protocol::*;

const MAX_CLIPBOARD_BYTES: usize = 1 << 20;
const MAX_TRANSFERS: usize = 16;

struct Incoming {
    file: vfs::Client,
    text: Vec<u8>,
}

struct Outgoing {
    file: vfs::Client,
    text: Rc<Vec<u8>>,
    sent: usize,
}

#[derive(Default)]
pub struct Transfers {
    armed: bool,
    sources: BTreeMap<u32, Vec<String>>,
    devices: Vec<u32>,
    offers: BTreeMap<u32, Rc<Vec<u8>>>,
    selection: Option<u32>,
    incoming: Vec<Incoming>,
    outgoing: Vec<Outgoing>,
}

enum Progress {
    Waiting,
    Done,
    Failed,
}

impl Incoming {
    fn pump(&mut self) -> Progress {
        loop {
            match self.file.read_now(IO_BYTES as u32) {
                Ok(data) if data.as_slice().is_empty() => return Progress::Done,
                Ok(data) if self.text.len() + data.as_slice().len() <= MAX_CLIPBOARD_BYTES => {
                    self.text.extend_from_slice(data.as_slice())
                }
                Err(vfs::Error::WouldBlock) => return Progress::Waiting,
                _ => return Progress::Failed,
            }
        }
    }
}

impl Outgoing {
    fn pump(&mut self) -> Progress {
        while self.sent < self.text.len() {
            let end = self.text.len().min(self.sent + IO_BYTES);
            let Some(chunk) = Bytes::from_slice(&self.text[self.sent..end]) else {
                return Progress::Failed;
            };
            match self.file.write_now(chunk) {
                Ok(0) | Err(vfs::Error::WouldBlock) => return Progress::Waiting,
                Ok(n) => self.sent += n as usize,
                Err(_) => return Progress::Failed,
            }
        }
        Progress::Done
    }
}

impl Transfers {
    fn receive(&mut self, file: vfs::Client) {
        self.armed = false;
        for replaced in self.incoming.drain(..) {
            let _ = replaced.file.release();
        }
        self.incoming.push(Incoming { file, text: Vec::new() });
    }

    fn send(&mut self, file: vfs::Client, text: Rc<Vec<u8>>) {
        if self.outgoing.len() >= MAX_TRANSFERS {
            let _ = file.release();
            return;
        }
        self.armed = false;
        self.outgoing.push(Outgoing { file, text, sent: 0 });
    }

    pub fn pump(&mut self, connection: &Connection) {
        let mut index = 0;
        while index < self.incoming.len() {
            match self.incoming[index].pump() {
                Progress::Waiting => index += 1,
                done => {
                    self.armed = false;
                    let finished = self.incoming.swap_remove(index);
                    if matches!(done, Progress::Done) && connection.set_clipboard(&finished.text).is_err() {
                        println!("hxwayland: cannot set the clipboard");
                    }
                    let _ = finished.file.release();
                }
            }
        }
        let mut index = 0;
        while index < self.outgoing.len() {
            match self.outgoing[index].pump() {
                Progress::Waiting => index += 1,
                _ => {
                    self.armed = false;
                    let _ = self.outgoing.swap_remove(index).file.release();
                }
            }
        }
    }

    pub fn arm(&mut self, waker: hxrt::ipc::Notification) -> bool {
        if self.armed {
            return false;
        }
        let reads = self.incoming.iter().map(|i| (&i.file, READY_READ));
        let watched = reads.chain(self.outgoing.iter().map(|o| (&o.file, READY_WRITE)));
        let mut ready = false;
        for (file, events) in watched {
            ready |= file.poll(events, Some(hxproto::Cap::Slot(waker.0))).unwrap_or(events) != 0;
        }
        self.armed = !ready;
        ready
    }

    pub const fn fired(&mut self) {
        self.armed = false;
    }

    pub fn release(self) {
        for i in self.incoming {
            let _ = i.file.release();
        }
        for o in self.outgoing {
            let _ = o.file.release();
        }
    }
}

fn text_type(types: &[String]) -> Option<&str> {
    TEXT_TYPES
        .iter()
        .find(|wanted| types.iter().any(|t| t == *wanted))
        .copied()
}

impl<'c> Client<'c> {
    pub fn data_device_manager(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        let id = args.new_id()?;
        match opcode {
            0 => {
                self.create(id, Interface::DataSource)?;
                self.transfers.sources.insert(id, Vec::new());
            }
            1 => {
                let _seat = args.object()?;
                self.create(id, Interface::DataDevice)?;
                self.transfers.devices.push(id);
                if self.keyboard_on.is_some() {
                    self.offer_selection(ctx);
                }
            }
            _ => return Err(invalid(object, "unknown data device manager request")),
        }
        Ok(())
    }

    pub fn data_source(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let mime = args.string()?.unwrap_or("");
                let types = self
                    .transfers
                    .sources
                    .get_mut(&object)
                    .ok_or(invalid(object, "no data source"))?;
                if TEXT_TYPES.contains(&mime) && !types.iter().any(|known| known == mime) {
                    types.push(mime.into());
                }
            }
            1 => {
                self.transfers.sources.remove(&object);
                if self.transfers.selection == Some(object) {
                    self.transfers.selection = None;
                }
                self.forget(object);
            }
            2 => {
                let _actions = args.uint()?;
            }
            _ => return Err(invalid(object, "unknown data source request")),
        }
        Ok(())
    }

    pub fn data_device(
        &mut self,
        ctx: &mut Context<'c>,
        object: u32,
        opcode: u16,
        args: &mut Args,
    ) -> Result<(), Fault> {
        match opcode {
            0 => {
                let source = args.object()?;
                let (_origin, _icon, _serial) = (args.object()?, args.object()?, args.uint()?);
                if let Some(s) = source {
                    drop(self.output.message(s, DATA_SOURCE_CANCELLED));
                }
            }
            1 => {
                let source = args.object()?;
                let _serial = args.uint()?;
                self.take_selection(ctx, object, source)?;
            }
            2 => {
                self.transfers.devices.retain(|&d| d != object);
                self.forget(object);
            }
            _ => return Err(invalid(object, "unknown data device request")),
        }
        Ok(())
    }

    fn take_selection(&mut self, ctx: &mut Context<'c>, object: u32, source: Option<u32>) -> Result<(), Fault> {
        if let Some(old) = self.transfers.selection.take()
            && Some(old) != source
        {
            drop(self.output.message(old, DATA_SOURCE_CANCELLED));
        }
        let Some(source) = source else {
            return Ok(());
        };
        let types = self
            .transfers
            .sources
            .get(&source)
            .ok_or(invalid(object, "set_selection needs a wl_data_source"))?;
        self.transfers.selection = Some(source);
        let Some(mime) = text_type(types).map(String::from) else {
            return Ok(());
        };
        let Ok((read, write)) = ctx.root.open_pipe() else {
            println!("hxwayland: no pipe for the clipboard");
            return Ok(());
        };
        if self.send_descriptor(&write) {
            drop(self.output.message(source, DATA_SOURCE_SEND).string(&mime));
            self.transfers.receive(read);
        } else {
            let _ = read.release();
        }
        let _ = write.release();
        Ok(())
    }

    pub fn data_offer(&mut self, object: u32, opcode: u16, args: &mut Args) -> Result<(), Fault> {
        match opcode {
            0 => {
                let (_serial, _mime) = (args.uint()?, args.string()?);
            }
            1 => {
                let mime = args.string()?.unwrap_or("");
                let file = self.take_descriptor(object, "receive needs a descriptor")?;
                let text = match TEXT_TYPES.contains(&mime) {
                    true => self.transfers.offers.get(&object).cloned().unwrap_or_default(),
                    false => Rc::default(),
                };
                self.transfers.send(file, text);
            }
            2 => {
                self.transfers.offers.remove(&object);
                self.forget(object);
            }
            3 => {}
            4 => {
                let _actions = (args.uint()?, args.uint()?);
            }
            _ => return Err(invalid(object, "unknown data offer request")),
        }
        Ok(())
    }

    pub fn offer_selection(&mut self, ctx: &mut Context<'c>) {
        if self.transfers.devices.is_empty() || self.transfers.selection.is_some() {
            return;
        }
        let text = ctx.connection.clipboard().ok().filter(|t| !t.is_empty()).map(Rc::new);
        self.transfers.offers.clear();
        for device in self.transfers.devices.clone() {
            let offer = match &text {
                Some(t) => match self.create_server_object(Interface::DataOffer) {
                    Some(id) => {
                        self.transfers.offers.insert(id, t.clone());
                        drop(self.output.message(device, DATA_DEVICE_DATA_OFFER).uint(id));
                        for mime in TEXT_TYPES {
                            drop(self.output.message(id, DATA_OFFER_OFFER).string(mime));
                        }
                        id
                    }
                    None => 0,
                },
                None => 0,
            };
            drop(self.output.message(device, DATA_DEVICE_SELECTION).uint(offer));
        }
    }
}
