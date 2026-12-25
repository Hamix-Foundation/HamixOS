#![no_std]
#![no_main]

use hxgpu::{Canvas, CanvasError};
use hxproto::{console, gpu};
use hxrt::ipc::Endpoint;
use hxrt::sys::abi::CPtr;
use hxrt::{println, time};

hxrt::main!(main);

const GPU: &str = "/svc/gpu";
const CONSOLE: &str = "/svc/console";
const MARK: u32 = 0x00ff_00ff;
const MARK_ROWS: usize = 16;
const SECOND: u8 = 1;
const HOLD_NS: u64 = 3_600_000_000_000;
const CAPTURE_WAIT_NS: u64 = 30_000_000_000;
const RETRY_NS: u64 = 100_000_000;

fn painted(canvas: &Canvas) -> bool {
    canvas.iter().any(|&p| p != canvas[0])
}

fn capture(gpu: CPtr) -> Result<Canvas, CanvasError> {
    let deadline = time::ticks().saturating_add(time::ns_to_ticks(CAPTURE_WAIT_NS));
    loop {
        let client = gpu::Client::connect(Endpoint(gpu)).map_err(|_| CanvasError::NoOutput)?;
        let canvas = Canvas::open(client)?;
        if painted(&canvas) || time::ticks() >= deadline {
            return Ok(canvas);
        }
        drop(canvas);
        time::sleep_ns(RETRY_NS).map_err(|_| CanvasError::NoMemory)?;
    }
}

fn main() -> i32 {
    let (Some(gpu), Some(console)) = (hxrt::lookup(GPU), hxrt::lookup(CONSOLE)) else {
        println!("hxgpu-probe: needs {GPU} and {CONSOLE}");
        return 1;
    };
    if console::Client::connect(Endpoint(console)).is_err() {
        println!("hxgpu-probe: cannot reach {CONSOLE}");
        return 1;
    }
    let mut canvas = match capture(gpu) {
        Ok(c) => c,
        Err(e) => {
            println!("hxgpu-probe: {e:?}");
            return 1;
        }
    };
    let captured = painted(&canvas);
    println!("hxgpu-probe: captured the screen: {captured}");
    if let Err(e) = canvas.present() {
        println!("hxgpu-probe: present: {e:?}");
        return 1;
    }
    let width = canvas.mode.width as usize;
    canvas[..width * MARK_ROWS].fill(MARK);
    match canvas.flush_checked(0, MARK_ROWS) {
        Ok(()) => println!("hxgpu-probe: took the screen"),
        Err(e) => println!("hxgpu-probe: flush: {e:?}"),
    }
    drop(canvas);
    println!("hxgpu-probe: gave the screen back");
    second_output(gpu)
}

fn second_output(gpu: CPtr) -> i32 {
    let opened = gpu::Client::connect(Endpoint(gpu))
        .map_err(|_| CanvasError::NoOutput)
        .and_then(|client| Canvas::open_output(client, SECOND));
    let mut canvas = match opened {
        Ok(c) => c,
        Err(CanvasError::NoOutput) => return 0,
        Err(e) => {
            println!("hxgpu-probe: second output: {e:?}");
            return 1;
        }
    };
    canvas.fill(MARK);
    let height = canvas.mode.height as usize;
    let shown = canvas.present().and_then(|()| canvas.flush_checked(0, height));
    match shown {
        Ok(()) => println!("hxgpu-probe: second output shows the pattern"),
        Err(e) => {
            println!("hxgpu-probe: second output: {e:?}");
            return 1;
        }
    }
    loop {
        let _ = time::sleep_ns(HOLD_NS);
    }
}
