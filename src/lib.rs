use napi_derive::napi;
use std::sync::{Arc, Mutex};
use evdev::uinput::VirtualDevice;
mod trackpad;
use trackpad::{build_device, inject_touches,click, SlotState, TouchPoint};

#[napi(object)]
pub struct TouchInput {
    pub id: u32,
    pub x: i32,
    pub y: i32,
}

#[napi]
pub struct Trackpad {
    inner: Arc<Mutex<TrackpadInner>>,
}

struct TrackpadInner {
    device: VirtualDevice,
    slot_state: SlotState,
    prev_touches: Vec<TouchPoint>,
}

#[napi]
impl Trackpad {
    #[napi(constructor)]
    pub fn new() -> napi::Result<Self> {
        let device = build_device()
            .map_err(|e| napi::Error::from_reason(e.to_string()))?;
        Ok(Self {
            inner: Arc::new(Mutex::new(TrackpadInner {
                device,
                slot_state: SlotState::new(10),
                prev_touches: Vec::new(),
            })),
        })
    }

    #[napi]
    pub fn inject(&self, touches: Vec<TouchInput>) -> napi::Result<()> {
        let current: Vec<TouchPoint> = touches
            .into_iter()
            .map(|t| TouchPoint { id: t.id, x: t.x, y: t.y })
            .collect();
        let mut inner = self.inner.lock().unwrap();
        let TrackpadInner { device, slot_state, prev_touches } = &mut *inner;
        inject_touches(device, slot_state, prev_touches, &current)
            .map_err(|e| napi::Error::from_reason(e.to_string()))
    }

    #[napi]
    pub fn mouse_click(&self, button: String, press: bool) -> napi::Result<()> {
        let mut inner = self.inner.lock().unwrap();
        click(&mut inner.device, &button, press)
            .map_err(|e| napi::Error::from_reason(e.to_string()))
    }

    #[napi]
    pub fn close(&self) -> napi::Result<()> {
        let mut inner = self.inner.lock().unwrap();
        let TrackpadInner { device, slot_state, prev_touches } = &mut *inner;
        inject_touches(device, slot_state, prev_touches, &[][..])
            .map_err(|e| napi::Error::from_reason(e.to_string()))
    }

    // Workaround for napi-rs array-size mismatch bug with exactly 3 methods.
    #[napi]
    pub fn noop(&self) {}
}