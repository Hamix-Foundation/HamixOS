use hxproto::Caller;
use hxproto::power::{Error, Server, Service};
use hxproto::transport::Listener;
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::{CPtr, Error as KernelError};
use hxrt::sys::invoke::{platform_control_power_off, platform_control_reset};
use hxrt::{println, thread};

struct Power(CPtr);

impl Server for Power {
    fn power_off(&mut self, caller: &Caller) -> Result<(), Error> {
        println!("hxroot: power off requested by [{}]", caller.badge);
        let e = platform_control_power_off(self.0);
        println!("hxroot: power off: {e:?}");
        Err(Error::Unsupported)
    }

    fn reset(&mut self, caller: &Caller) -> Result<(), Error> {
        println!("hxroot: reset requested by [{}]", caller.badge);
        let e = platform_control_reset(self.0);
        println!("hxroot: reset: {e:?}");
        Err(Error::Unsupported)
    }
}

pub fn serve(endpoint: Endpoint, control: CPtr) -> Result<(), KernelError> {
    let handle = thread::spawn(move || match Listener::new(endpoint) {
        Ok(mut listener) => listener.serve(&mut Service(Power(control)), |_| false),
        Err(e) => println!("hxroot: power listener: {e:?}"),
    })?;
    drop(handle);
    Ok(())
}
