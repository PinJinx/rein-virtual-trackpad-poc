use evdev::uinput::VirtualDevice;
// With this:
use evdev::{
    AbsInfo, AbsoluteAxisCode, AttributeSet, EventType, InputEvent, KeyCode, PropType,
    SynchronizationCode, UinputAbsSetup
};
use std::collections::HashMap;

// ---------------------------------------------------------------------------
// TouchPoint — the caller's view of a single finger on the glass.
// The caller just says "finger with this ID is at (x, y)".
// They never manage slots or tracking IDs themselves.
// ---------------------------------------------------------------------------
#[derive(Clone, Debug)]
pub struct TouchPoint {
    /// Stable caller-assigned finger identity (e.g. 0, 1, 2 …).
    /// Must stay the same across frames for the same physical finger.
    pub id: u32,
    /// X coordinate in the device's absolute axis range (0 – 1000 here).
    pub x: i32,
    /// Y coordinate in the device's absolute axis range (0 – 1000 here).
    pub y: i32,
}

// ---------------------------------------------------------------------------
// SlotState — internal bookkeeping so we know which uinput slot each
// caller finger-ID currently occupies and whether it is active.
// ---------------------------------------------------------------------------
#[derive(Default)]
pub struct SlotState {
    /// Maps caller finger-ID → uinput slot index (0-based).
    id_to_slot: HashMap<u32, usize>,
    /// Reverse map: slot → caller finger-ID (None = slot is free).
    slot_to_id: Vec<Option<u32>>,
}

impl SlotState {
    pub fn new(max_slots: usize) -> Self {
        Self {
            id_to_slot: HashMap::new(),
            slot_to_id: vec![None; max_slots],
        }
    }

    /// Return the slot already assigned to this finger-ID, or allocate a
    /// free one.  Returns None if all slots are exhausted.
    fn get_or_alloc(&mut self, finger_id: u32) -> Option<usize> {
        if let Some(&slot) = self.id_to_slot.get(&finger_id) {
            return Some(slot);
        }
        // Find the first free slot.
        let slot = self.slot_to_id.iter().position(|s| s.is_none())?;
        self.id_to_slot.insert(finger_id, slot);
        self.slot_to_id[slot] = Some(finger_id);
        Some(slot)
    }

    /// Release the slot held by this finger-ID (called on lift-off).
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
        "left" => KeyCode::BTN_LEFT,
        "right" => KeyCode::BTN_RIGHT,
        "middle" => KeyCode::BTN_MIDDLE,
        _ => return Ok(()),
    };
    if press {
        // Finger down frame
        device.emit(&[
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.code(), 1),
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_FINGER.code(), 1),
            InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0),
        ][..])?;
        // Button press frame
        device.emit(&[
            InputEvent::new(EventType::KEY.0, code.code(), 1),
            InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0),
        ][..])?;
    } else {
        // Button release frame
        device.emit(&[
            InputEvent::new(EventType::KEY.0, code.code(), 0),
            InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0),
        ][..])?;
        // Finger up frame
        device.emit(&[
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.code(), 0),
            InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOOL_FINGER.code(), 0),
            InputEvent::new(EventType::SYNCHRONIZATION.0, SynchronizationCode::SYN_REPORT.0, 0),
        ][..])?;
    }
    Ok(())
}
// ---------------------------------------------------------------------------
// inject_touches — THE single entry point for the caller.
//
// How to use it:
//   • Every ~8-16 ms, snapshot all fingers currently on the glass and pass
//     them in as `current_touches`.
//   • Fingers that appeared since the last call  → libinput sees TOUCH_DOWN.
//   • Fingers that moved since the last call     → libinput sees TOUCH_MOVE.
//   • Fingers missing from the last call         → libinput sees TOUCH_UP.
//
// libinput + the compositor then decide what *gesture* the raw coordinates
// represent (scroll, pinch, swipe …).  We never compute gestures ourselves.
//
// Parameters:
//   device          — the uinput virtual device to write into.
//   slot_state      — mutable slot bookkeeper (keep one alive per session).
//   prev_touches    — finger states from the previous call (updated in-place).
//   current_touches — finger states right now (what the caller observed).
// ---------------------------------------------------------------------------
pub fn inject_touches(
    device: &mut VirtualDevice,
    slot_state: &mut SlotState,
    prev_touches: &mut Vec<TouchPoint>,
    current_touches: &[TouchPoint],
) -> std::io::Result<()> {
    let mut events: Vec<InputEvent> = Vec::new();

    // ---- 1. Determine which finger-IDs are new, moved, or lifted ----------

    let prev_ids: HashMap<u32, &TouchPoint> =
        prev_touches.iter().map(|t| (t.id, t)).collect();
    let curr_ids: HashMap<u32, &TouchPoint> =
        current_touches.iter().map(|t| (t.id, t)).collect();

    // ---- 2. Handle LIFT-OFF for fingers that disappeared ------------------
    //
    // Setting ABS_MT_TRACKING_ID to -1 in the correct slot tells libinput
    // "this finger left the surface".  The slot is then free for reuse.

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

    // ---- 3. Handle TOUCH-DOWN for new fingers & MOVE for existing ones ----
    //
    // New finger:   allocate a slot, assign a fresh tracking ID (> 0), emit
    //               BTN_TOUCH and BTN_TOOL_FINGER if this is the first finger.
    // Moved finger: just update the MT position axes in its slot.

    let any_finger_was_down = !prev_ids.is_empty();
    let any_finger_is_down  = !curr_ids.is_empty();

    for (&id, touch) in &curr_ids {
        let slot:i32 = if let Some(s) = slot_state.get_or_alloc(id) {
            s as i32
        } else {
            eprintln!("Warning: no free slot for finger {id}, skipping");
            continue;
        };

        // Always select the slot first — the kernel tracks "current slot"
        // across events, but being explicit is safer and required on first use.
        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_SLOT.0,
            slot,
        ));

        if !prev_ids.contains_key(&id) {
            // Brand-new finger: assign a tracking ID.
            // Any value > 0 works; using the caller's ID is convenient.
            // The kernel only cares that it is positive and unique per slot.
            events.push(InputEvent::new(
                EventType::ABSOLUTE.0,
                AbsoluteAxisCode::ABS_MT_TRACKING_ID.0,
                id as i32 + 1, // +1 so it is never 0 (0 is ambiguous on some kernels)
            ));
            let pressure = match curr_ids.len() {
                1 => 50,
                2 => 40,
                _ => 35,
            };
            // Pressure & contact area are required by some compositors /
            // libinput versions to accept the touch as "real".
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

        // Position — always emitted whether new or moved.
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

        // Single-touch compatibility axes (required for pointer-mode devices).
        // Use the first active finger's coordinates.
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

    // ---- 4. BTN_TOUCH & BTN_TOOL_* edge transitions -----------------------
    //
    // BTN_TOUCH must go HIGH on the first finger down and LOW when the last
    // finger lifts.  BTN_TOOL_FINGER / BTN_TOOL_DOUBLETAP etc. reflect how
    // many fingers are currently on the surface.

    if !any_finger_was_down && any_finger_is_down {
        // Transition: no fingers → at least one finger
        events.push(InputEvent::new(
            EventType::KEY.0,
            KeyCode::BTN_TOUCH.code(),
            1,
        ));
    } else if any_finger_was_down && !any_finger_is_down {
        // Transition: at least one finger → no fingers
        events.push(InputEvent::new(
            EventType::KEY.0,
            KeyCode::BTN_TOUCH.code(),
            0,
        ));
    }

    // BTN_TOOL_* tells libinput the finger count so it can classify gestures.
    // We emit FINGER for 1, DOUBLETAP for 2, TRIPLETAP for 3, QUADTAP for 4.
    // On a count change we must turn off the old tool bit and turn on the new one.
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

    // ---- 5. SYN_REPORT — flush the whole frame atomically to the kernel ----
    //
    // Everything above is buffered; SYN_REPORT is the commit.  libinput will
    // not process any of it until it sees this event.

    events.push(InputEvent::new(
        EventType::SYNCHRONIZATION.0,
        SynchronizationCode::SYN_REPORT.0,
        0,
    ));

    device.emit(&events)?;

    // ---- 6. Advance state for the next call --------------------------------
    *prev_touches = current_touches.to_vec();

    Ok(())
}

// ---------------------------------------------------------------------------
// build_device — creates the uinput virtual trackpad with all axes that
// libinput requires to recognise the device and its gestures.
// ---------------------------------------------------------------------------
pub fn build_device() -> Result<VirtualDevice, Box<dyn std::error::Error>> {
    let mut keys = AttributeSet::<KeyCode>::new();
    keys.insert(KeyCode::BTN_LEFT);
    keys.insert(KeyCode::BTN_RIGHT);
    keys.insert(KeyCode::BTN_TOUCH);
    keys.insert(KeyCode::BTN_TOOL_FINGER);
    keys.insert(KeyCode::BTN_TOOL_DOUBLETAP);
    keys.insert(KeyCode::BTN_TOOL_TRIPLETAP);
    keys.insert(KeyCode::BTN_TOOL_QUADTAP);
    keys.insert(KeyCode::BTN_TOOL_QUINTTAP); // 5 finger support

    let axis_setup    = AbsInfo::new(0, 0, 1000, 0, 0, 45);
    let mt_track_info = AbsInfo::new(0, 0, 65535, 0, 0, 0);
    let mt_slot_info  = AbsInfo::new(0, 0, 9, 0, 0, 0);
    let pressure_info = AbsInfo::new(0, 0, 255, 0, 0, 0);

    let mut props = AttributeSet::<PropType>::new();
    props.insert(PropType::POINTER);
    props.insert(PropType::BUTTONPAD); // tells libinput this is a clickpad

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

