# rein-trackpad

> Native Rust addon that creates a virtual multitouch trackpad on Linux via the `uinput` subsystem. Built with [napi-rs](https://napi.rs).

## Installation with Rein
**A detailed guide and an example setup with Rein can be found here [Link](https://github.com/PinJinx/Rein/tree/trackpadpoc)**

## Requirements

- Linux (x86_64, glibc)
- Node.js ≥ 18
- Rust + Cargo

## Build
```bash
npm install
npm run build
```

This produces `rein-trackpad.linux-x64-gnu.node` in the project root.

## Install into another project

From the project that depends on this addon:
```bash
npm install /path/to/rein-trackpad --ignore-scripts
```

## Usage
```ts
import { Trackpad } from 'rein-trackpad'

const trackpad = new Trackpad()

// Call every ~8–16ms with the current finger snapshot
trackpad.inject([
  { id: 0, x: 500, y: 500 },
  { id: 1, x: 600, y: 400 },
])

// Lift all fingers and release the device
trackpad.close()
```

### `TouchInput`

| Field | Type   | Description                        |
|-------|--------|------------------------------------|
| `id`  | number | Stable finger identity across frames |
| `x`   | number | X coordinate (0–1000)              |
| `y`   | number | Y coordinate (0–1000)              |

### How it works

Each call to `inject` is diffed against the previous frame. New finger IDs get a uinput slot allocated and a tracking ID assigned. Moved fingers get updated coordinates in their slot. Fingers missing from the current frame get their tracking ID set to `-1`, signalling lift-off to the kernel. The entire frame is committed atomically via a `SYN_REPORT` event.

libinput reads the virtual device and classifies raw touch data into gestures — scroll, pinch, swipe — which the compositor acts on as if a real trackpad was present.

## Development
```bash
# debug build
npm run build:debug

# release build
npm run build

# run tests
npm test
```

## Platform support

This addon is Linux-only. It will not build or run on Windows or macOS.
