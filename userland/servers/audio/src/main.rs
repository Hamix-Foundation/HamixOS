#![no_std]
#![no_main]

extern crate alloc;

mod audio;
mod intel_hda;
mod resample;
mod service;
mod sound;
mod stream;
mod virtio_sound;

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;

use hxdriver::DeviceError;
use hxdriver::pci::{self, Function};
use hxdriver::wake::{Interrupt, Timer, ticks_after_ns};
use hxproto::device;
use hxproto::transport::Listener;
use hxrt::ipc::{Endpoint, Notification};
use hxrt::sync::Mutex;
use hxrt::{println, thread};

use audio::Audio;
use intel_hda::IntelHda;
use service::Service;
use sound::{FRAME_BYTES, PERIODS, PERIODS_PER_SECOND, Sound};
use virtio_sound::{NO_VECTOR, SOUND, VENDOR, VirtioSound};

hxrt::main!(main);

const DEVICES: &str = device::AUDIO;
const MSIX_VECTOR: u16 = 0;
const POLLS_PER_SECOND: u64 = 400;
const NULL_RATE: u32 = 48_000;
const NANOS_PER_SECOND: u64 = 1_000_000_000;

struct Device {
    sound: Box<dyn Sound>,
    interrupt: Option<Interrupt>,
}

fn open_virtio(
    devices: &device::Client,
    function: &Function,
    interrupt: Option<&Interrupt>,
) -> Result<Box<dyn Sound>, DeviceError> {
    let vector = if interrupt.is_some() { MSIX_VECTOR } else { NO_VECTOR };
    let sound = VirtioSound::open(devices, function, vector)?;
    if !sound.vectors_match(vector) {
        return Err(DeviceError::Malformed);
    }
    println!("hxaudio: stream {}, {} Hz", sound.pcm.stream, sound.pcm.rate);
    Ok(Box::new(sound))
}

fn open_intel(devices: &device::Client, function: &Function) -> Result<Box<dyn Sound>, DeviceError> {
    let sound = IntelHda::open(devices, function)?;
    println!("hxaudio: codec {:08x}, {} outputs", sound.codec(), sound.outputs());
    Ok(Box::new(sound))
}

fn open(devices: &device::Client, function: &Function, signal: Notification) -> Option<Device> {
    let a = function.address;
    let opened = Interrupt::of(devices, function, signal).and_then(|interrupt| {
        let sound = match function.ids() {
            (VENDOR, SOUND) => open_virtio(devices, function, interrupt.as_ref()),
            _ => open_intel(devices, function),
        }?;
        Ok(Device { sound, interrupt })
    });
    match opened {
        Ok(device) => {
            println!(
                "hxaudio: {} at {:02x}:{:02x}.{}, {}",
                device.sound.name(),
                a.bus,
                a.device,
                a.function,
                if device.interrupt.is_some() { "msi" } else { "polled" }
            );
            Some(device)
        }
        Err(e) => {
            println!("hxaudio: {:02x}:{:02x}.{}: {e:?}", a.bus, a.device, a.function);
            None
        }
    }
}

fn find(devices: &device::Client, signal: Notification) -> Option<Device> {
    let is_known = |f: &Function| f.ids() == (VENDOR, SOUND) || f.class() >> 8 == intel_hda::CLASS;
    let functions = pci::find_all(devices, is_known).ok()?;
    functions.iter().find_map(|f| open(devices, f, signal))
}

fn serve(audio: &Arc<Mutex<Audio>>, service: Endpoint) -> bool {
    let shared = audio.clone();
    thread::spawn(move || match Listener::new(service) {
        Ok(mut listener) => listener.serve(&mut hxproto::audio::Service(Service { audio: shared }), |_| false),
        Err(e) => println!("hxaudio: listener: {e:?}"),
    })
    .is_ok()
}

fn play(mut device: Device, audio: &Mutex<Audio>, signal: Notification) -> i32 {
    if device.interrupt.is_none() && Timer::periodic(signal, POLLS_PER_SECOND).is_err() {
        println!("hxaudio: cannot poll the device");
        return 1;
    }
    for period in 0..PERIODS {
        audio.lock().render(device.sound.samples(period));
        device.sound.submit(period);
    }
    if let Err(e) = device.sound.start() {
        println!("hxaudio: cannot start the stream: {e:?}");
        return 1;
    }
    loop {
        signal.wait();
        if let Some(interrupt) = &device.interrupt {
            interrupt.ack();
        }
        while let Some(period) = device.sound.played() {
            audio.lock().render(device.sound.samples(period));
            device.sound.submit(period);
        }
        device.sound.look_around();
    }
}

fn discard(audio: &Mutex<Audio>, signal: Notification) -> i32 {
    let Ok(timer) = Timer::new(signal) else {
        println!("hxaudio: cannot create a timer");
        return 1;
    };
    let mut period = vec![0u8; (NULL_RATE / PERIODS_PER_SECOND) as usize * FRAME_BYTES];
    let step = NANOS_PER_SECOND / u64::from(PERIODS_PER_SECOND);
    let mut deadline = ticks_after_ns(0);
    loop {
        audio.lock().render(&mut period);
        deadline = deadline.saturating_add(hxrt::time::ns_to_ticks(step));
        timer.at(deadline);
        signal.wait();
    }
}

fn main() -> i32 {
    hxproto::root::grow_from_parent();
    let (Some(devices), Some(service)) = (hxrt::lookup(DEVICES), hxrt::lookup(hxproto::audio::SERVICE)) else {
        println!("hxaudio: needs {DEVICES} and {}", hxproto::audio::SERVICE);
        return 1;
    };
    let Ok(devices) = device::Client::connect(Endpoint(devices)) else {
        println!("hxaudio: cannot reach {DEVICES}");
        return 1;
    };
    let Ok(signal) = Notification::new() else {
        println!("hxaudio: cannot create a notification");
        return 1;
    };
    let device = find(&devices, signal);
    let (name, rate): (&[u8], u32) = match &device {
        Some(d) => (d.sound.name().as_bytes(), d.sound.rate()),
        None => {
            println!("hxaudio: no sound device, mixing into a null sink");
            (b"null", NULL_RATE)
        }
    };
    let in_flight = (rate / PERIODS_PER_SECOND) as usize * PERIODS;
    let Ok(audio) = Mutex::new(Audio::new(Endpoint(service), name, device.is_some(), rate, in_flight)) else {
        println!("hxaudio: cannot create a lock");
        return 1;
    };
    let audio = Arc::new(audio);
    if !serve(&audio, Endpoint(service)) {
        println!("hxaudio: cannot serve {}", hxproto::audio::SERVICE);
        return 1;
    }
    match device {
        Some(device) => play(device, &audio, signal),
        None => discard(&audio, signal),
    }
}
