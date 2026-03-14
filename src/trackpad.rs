use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    SynchronizationCode, UinputAbsSetup,
};
use evdev::uinput::VirtualDevice;
use std::collections::HashMap;

#[derive(Clone, Debug)]
pub struct TouchPoint {
    pub id: u32,
    pub x: i32,
    pub y: i32,
}

#[derive(Default)]
pub struct SlotState {
    id_to_slot: HashMap<u32, usize>,
    slot_to_id: Vec<Option<u32>>,
}

impl SlotState {
    pub fn new(max_slots: usize) -> Self {
        Self {
            id_to_slot: HashMap::new(),
            slot_to_id: vec![None; max_slots],
        }
    }

    fn get_or_alloc(&mut self, finger_id: u32) -> Option<usize> {
        if let Some(&slot) = self.id_to_slot.get(&finger_id) {
            return Some(slot);
        }
        let slot = self.slot_to_id.iter().position(|s| s.is_none())?;
        self.id_to_slot.insert(finger_id, slot);
        self.slot_to_id[slot] = Some(finger_id);
        Some(slot)
    }

    fn free(&mut self, finger_id: u32) {
        if let Some(slot) = self.id_to_slot.remove(&finger_id) {
            self.slot_to_id[slot] = None;
        }
    }

    fn slot_of(&self, finger_id: u32) -> Option<usize> {
        self.id_to_slot.get(&finger_id).copied()
    }
}




pub fn click(device: &mut VirtualDevice, button: &str, press: bool) -> std::io::Result<()> {
    let code = match button {
        "left"   => KeyCode::BTN_LEFT,
        "right"  => KeyCode::BTN_RIGHT,
        "middle" => KeyCode::BTN_MIDDLE,
        _        => return Ok(()),
    };
    let value = if press { 1 } else { 0 };
    device.emit(&[
        InputEvent::new(EventType::KEY.0, code.code(), value),
        InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0),
    ][..])?;
    Ok(())
}


pub fn inject_touches(
    device: &mut VirtualDevice,
    slot_state: &mut SlotState,
    prev_touches: &mut Vec<TouchPoint>,
    current_touches: &[TouchPoint],
) -> std::io::Result<()> {
    let mut events: Vec<InputEvent> = Vec::new();

    let prev_ids: HashMap<u32, &TouchPoint> =
        prev_touches.iter().map(|t| (t.id, t)).collect();
    let curr_ids: HashMap<u32, &TouchPoint> =
        current_touches.iter().map(|t| (t.id, t)).collect();

    for (&id, _) in &prev_ids {
        if !curr_ids.contains_key(&id) {
            if let Some(slot) = slot_state.slot_of(id) {
                events.push(InputEvent::new(
                    EventType::ABSOLUTE.0,
                    AbsoluteAxisCode::ABS_MT_SLOT.0,
                    slot as i32,
                ));
                // tracking ID = -1 → finger lifted
                events.push(InputEvent::new(
                    EventType::ABSOLUTE.0,
                    AbsoluteAxisCode::ABS_MT_TRACKING_ID.0,
                    -1,
                ));
            }
            slot_state.free(id);
        }
    }

    let any_finger_was_down = !prev_ids.is_empty();
    let any_finger_is_down  = !curr_ids.is_empty();

    for (&id, touch) in &curr_ids {
        let slot: i32 = if let Some(s) = slot_state.get_or_alloc(id) {
            s as i32
        } else {
            eprintln!("Warning: no free slot for finger {id}, skipping");
            continue;
        };

    
        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_SLOT.0,
            slot,
        ));

        if !prev_ids.contains_key(&id) {
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_MT_TRACKING_ID.0,
                id as i32 + 1,
            ));
            let pressure = match curr_ids.len() {
                1 => 50,
                2 => 40,
                _ => 35,
            };
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_MT_PRESSURE.0,
                pressure,
            ));
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_MT_TOUCH_MAJOR.0,
                5,
            ));
        }

        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_POSITION_X.0,
            touch.x,
        ));
        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_POSITION_Y.0,
            touch.y,
        ));

        if slot == 0 {
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_X.0,
                touch.x,
            ));
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_Y.0,
                touch.y,
            ));
        }
    }

    if !any_finger_was_down && any_finger_is_down {
        events.push(InputEvent::new(
            EventType::KEY.0,
            KeyCode::BTN_TOUCH.code(),
            1,
        ));
    } else if any_finger_was_down && !any_finger_is_down {
        events.push(InputEvent::new(
            EventType::KEY.0,
            KeyCode::BTN_TOUCH.code(),
            0,
        ));
    }
    let prev_count = prev_ids.len();
    let curr_count = curr_ids.len();

    fn tool_key_for_count(n: usize) -> Option<KeyCode> {
        match n {
            1 => Some(KeyCode::BTN_TOOL_FINGER),
            2 => Some(KeyCode::BTN_TOOL_DOUBLETAP),
            3 => Some(KeyCode::BTN_TOOL_TRIPLETAP),
            4 => Some(KeyCode::BTN_TOOL_QUADTAP),
            _ => None,
        }
    }

    if prev_count != curr_count {
        if let Some(old_key) = tool_key_for_count(prev_count) {
            events.push(InputEvent::new(EventType::KEY.0, old_key.code(), 0));
        }
        if let Some(new_key) = tool_key_for_count(curr_count) {
            events.push(InputEvent::new(EventType::KEY.0, new_key.code(), 1));
        }
    }
    events.push(InputEvent::new(
        EventType::SYNCHRONIZATION.0,
        SynchronizationCode::SYN_REPORT.0,
        0,
    ));

    device.emit(&events)?;
    *prev_touches = current_touches.to_vec();

    Ok(())
}

pub fn build_device() -> Result<VirtualDevice, Box<dyn std::error::Error>> {
    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::BTN_LEFT);
    keys.insert(KeyCode::BTN_RIGHT);
    keys.insert(KeyCode::BTN_MIDDLE);
    keys.insert(KeyCode::BTN_TOUCH);
    keys.insert(KeyCode::BTN_TOOL_FINGER);
    keys.insert(KeyCode::BTN_TOOL_DOUBLETAP);
    keys.insert(KeyCode::BTN_TOOL_TRIPLETAP);
    keys.insert(KeyCode::BTN_TOOL_QUADTAP);
    keys.insert(KeyCode::BTN_TOOL_QUINTTAP); // 5-finger support

    let axis_setup    = AbsInfo::new(0, 0, 1000, 0, 0, 45);
    let mt_track_info = AbsInfo::new(0, 0, 65535, 0, 0, 0);
    let mt_slot_info  = AbsInfo::new(0, 0, 9, 0, 0, 0);
    let pressure_info = AbsInfo::new(0, 0, 255, 0, 0, 0);

    let mut props = AttributeSet::<PropType>::new();
    props.insert(PropType::POINTER);

    let device = VirtualDevice::builder()?
        .name("Rein PoC Trackpad")
        .with_properties(&props)?
        .with_keys(&keys)?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_X, axis_setup))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_Y, axis_setup))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_SLOT, mt_slot_info))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_TRACKING_ID, mt_track_info))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_X, axis_setup))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_POSITION_Y, axis_setup))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_PRESSURE, pressure_info))?
        .with_absolute_axis(&UinputAbsSetup::new(AbsoluteAxisCode::ABS_MT_TOUCH_MAJOR, pressure_info))?
        .build()?;

    Ok(device)
}
