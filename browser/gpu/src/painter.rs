use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::{Context, Poll, Waker};

use wgpu::{
    Adapter, Backends, DeviceDescriptor, DeviceType, Instance, InstanceDescriptor, Limits, MemoryHints,
    PowerPreference, RequestAdapterOptions,
};

const MAX_VERTEX_BUFFERS: u32 = 16;
const EVERY_KIND: [Backends; 2] = [Backends::VULKAN, Backends::GL];

pub struct Painter {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    is_lost: Arc<AtomicBool>,
}

fn finish<T>(future: impl Future<Output = T>) -> T {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return value;
        }
        std::thread::yield_now();
    }
}

fn adapter(backends: Backends) -> Option<Adapter> {
    let instance = Instance::new(InstanceDescriptor {
        backends,
        ..InstanceDescriptor::new_without_display_handle()
    });
    let options = RequestAdapterOptions {
        power_preference: PowerPreference::LowPower,
        ..RequestAdapterOptions::default()
    };
    let adapter = finish(instance.request_adapter(&options)).ok()?;
    (adapter.get_info().device_type != DeviceType::Cpu).then_some(adapter)
}

impl Painter {
    pub fn new() -> Option<Self> {
        EVERY_KIND.into_iter().find_map(|kind| Self::on(&adapter(kind)?))
    }

    fn on(adapter: &Adapter) -> Option<Self> {
        let most = adapter.limits();
        let limits = Limits {
            max_vertex_buffers: most.max_vertex_buffers.min(MAX_VERTEX_BUFFERS),
            max_inter_stage_shader_variables: most.max_inter_stage_shader_variables,
            ..Limits::downlevel_defaults().using_resolution(most.clone())
        };
        let wanted = DeviceDescriptor {
            required_limits: limits,
            memory_hints: MemoryHints::MemoryUsage,
            ..DeviceDescriptor::default()
        };
        let (device, queue) = finish(adapter.request_device(&wanted)).ok()?;
        let is_lost = Arc::new(AtomicBool::new(false));
        let lost = is_lost.clone();
        device.set_device_lost_callback(move |_, _| lost.store(true, Ordering::Relaxed));
        device.on_uncaptured_error(Arc::new(|error| eprintln!("hxweb-gpu: {error}")));
        Some(Self { device, queue, is_lost })
    }

    pub fn is_lost(&self) -> bool {
        self.is_lost.load(Ordering::Relaxed)
    }
}
