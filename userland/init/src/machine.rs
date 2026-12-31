use hxproto::init::{AT_ONCE, HALT, POWER_OFF, REBOOT};
use hxproto::{power, vfs};
use hxrt::ipc::Endpoint;
use hxrt::println;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    PowerOff,
    Reboot,
    Halt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    pub goal: Goal,
    pub at_once: bool,
}

impl Request {
    pub fn parse(words: &[&str]) -> Option<Self> {
        let (goal, rest) = words.split_first()?;
        let goal = match *goal {
            POWER_OFF => Goal::PowerOff,
            REBOOT => Goal::Reboot,
            HALT => Goal::Halt,
            _ => return None,
        };
        match rest {
            [] => Some(Self { goal, at_once: false }),
            [word] if *word == AT_ONCE => Some(Self { goal, at_once: true }),
            _ => None,
        }
    }
}

pub fn sync(root: Option<&vfs::Client>) {
    if let Some(Err(e)) = root.map(vfs::Client::sync_all) {
        println!("hxinit: cannot write everything to disk: {e:?}");
    }
}

pub fn finish(goal: Goal) -> Option<power::Error> {
    let services = [power::SOFT_OFF, power::SERVICE].into_iter();
    let mut services = services.filter_map(|name| power::Client::connect(Endpoint(hxrt::lookup(name)?)).ok());
    let is_refused = |service: power::Client| match goal {
        Goal::PowerOff => service.power_off().is_err(),
        Goal::Reboot => service.reset().is_err(),
        Goal::Halt => false,
    };
    services.all(is_refused).then_some(power::Error::Unsupported)
}
