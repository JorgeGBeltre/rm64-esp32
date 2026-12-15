# RM64 — 3D Engine in `no_std` Rust for ESP32-S3

[![Toolchain](https://img.shields.io/badge/Rust-Xtensa%20(esp)-orange?logo=rust)](https://github.com/esp-rs/rust)
[![Target Platform](https://img.shields.io/badge/Platform-ESP32--S3--WROOM--1U--N16R8-blue?logo=espressif)](https://www.espressif.com/en/products/socs/esp32-s3)
[![esp-hal](https://img.shields.io/badge/esp--hal-1.1.1-blue?logo=espressif)](https://github.com/esp-rs/esp-hal)
[![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-teal)](LICENSE)
[![Status](https://img.shields.io/badge/Status-M0%20Complete%20%7C%20M6%20Core%20Engine-brightgreen)](#2-project-status--milestone-breakdown)
[![CI / Tests](https://img.shields.io/badge/CI-Passing%20(x86--64%20%26%20aarch64)-brightgreen)](#43-compilation--execution)

---

**RM64** is a 3D video game and platforming engine reimplemented from scratch in **`no_std` Rust**, designed with the primary reference goal of reproducing with **bit-exact numerical fidelity** the mechanics, physics, and rendering of *Super Mario 64*, executing on an **ESP32-S3** microcontroller (Xtensa LX7 dual-core @ 240 MHz) **without a dedicated GPU**.

The project does not use third-party rendering libraries (no OpenGL/Vulkan on embedded), does not run FreeRTOS or general-purpose schedulers, and directly manages the LCD display bus (i8080 8-bit with DMA), internal SRAM tile buffers, and dual-core execution via lock-free SPSC queues.

---

## Table of Contents

- [1. Target Hardware & Specifications](#1-target-hardware--specifications)
- [2. Project Status — Milestone Breakdown](#2-project-status--milestone-breakdown)
  - [2.1 Milestone Summary (M0–M14)](#21-milestone-summary-m0m14)
  - [2.2 Deliverable Status of M0 (Definition of Done)](#22-deliverable-status-of-m0-definition-of-done)
  - [2.3 Verified Capabilities vs. Pending Scope](#23-verified-capabilities-vs-pending-scope)
- [3. Architecture by Subsystem](#3-architecture-by-subsystem)
  - [3.1 Workspace Topology & Crate Graph](#31-workspace-topology--crate-graph)
  - [3.2 Memory Architecture & Tile Budget](#32-memory-architecture--tile-budget)
  - [3.3 Dual-Core Execution Model & SPSC Pipeline](#33-dual-core-execution-model--spsc-pipeline)
  - [3.4 Software Tile Rasterizer Engine](#34-software-tile-rasterizer-engine)
  - [3.5 Asset Pipeline & Zero-Copy XIP Storage](#35-asset-pipeline--zero-copy-xip-storage)
  - [3.6 Math Engine, Trigonometry & IEEE 754 Conformance](#36-math-engine-trigonometry--ieee-754-conformance)
  - [3.7 Hardware Input & N64 Controller State](#37-hardware-input--n64-controller-state)
  - [3.8 Replay Engine & Decompilation Trace Tools](#38-replay-engine--decompilation-trace-tools)
- [4. Build, Setup & Verification Guide](#4-build-setup--verification-guide)
  - [4.1 Prerequisites](#41-prerequisites)
  - [4.2 Reference Decompilation Setup](#42-reference-decompilation-setup)
  - [4.3 Compilation & Execution](#43-compilation--execution)
  - [4.4 Cargo Profiles & Build Flags](#44-cargo-profiles--build-flags)
  - [4.5 `esp-hal` 1.1.1 & Hardware Configuration](#45-esp-hal-111--hardware-configuration)
- [5. Architecture Decision Records (ADRs)](#5-architecture-decision-records-adrs)
- [6. Complete Command & Tools Reference](#6-complete-command--tools-reference)
- [7. Repository Directory Structure](#7-repository-directory-structure)
- [8. Memory Map & Hardware Pinout](#8-memory-map--hardware-pinout)
  - [8.1 SRAM, PSRAM & Flash Layout](#81-sram-psram--flash-layout)
  - [8.2 ESP32-S3 Hardware Pinout Mapping](#82-esp32-s3-hardware-pinout-mapping)
- [9. Known Technical Debt & Project Status](#9-known-technical-debt--project-status)
- [10. Intellectual Property & Legal Notice](#10-intellectual-property--legal-notice)
- [License](#license)
- [Contact](#contact)
- [Support](#support)

---

## What RM64 is NOT

To set clear expectations, the architecture explicitly defines the following boundaries:

- **Not a direct C-to-Rust port**: There is no line-by-line code translation or indiscriminate use of `unsafe`. The original C decompilation (`n64decomp/sm64`) is used as an **executable specification** to verify physics via *golden traces*.
- **Not an N64 emulator**: There is no MIPS R4300i CPU, RSP (Reality Signal Processor), or RDP (Reality Display Processor) emulation.
- **Not a fork of `sm64-port`**: It is a ground-up architecture designed for microcontrollers operating under extreme SRAM constraints.
- **Does not depend on GPUs or third-party embedded renderers**: Requires no OpenGL ES or Vulkan on the ESP32-S3 target.

---

## 1. Target Hardware & Specifications

| Component | Specification / Model | Integration Notes |
| :--- | :--- | :--- |
| **Target Module** | ESP32-S3-WROOM-1U-N16R8 | Development board with 16 MB Quad Flash + 8 MB Octal PSRAM |
| **SoC / CPU** | Xtensa LX7 dual-core @ 240 MHz | ProCpu (Core 0) + AppCpu (Core 1). `f32` FPU per core, 128-bit PIE SIMD |
| **Internal SRAM** | 512 KB total (~400 KB usable after cache) | No random PSRAM access; rasterizer working set resides here (~281 KB) |
| **External PSRAM** | 8 MB Octal SPI (`soc_has_psram`) | Texture atlas, uncompressed animations, and active level geometry |
| **NOR Flash** | 16 MB Quad SPI (XIP via cache) | Non-IRAM code + zero-copy binary asset blob |
| **Display Panel** | TFT 3.5" (480×320), ST7796S | Parallel 8-bit i8080 bus with DMA. Refresh synced via TE pin |
| **Input / Controls**| Analog Joystick + 10 N64 Buttons | 2× ADC1 (Joystick ±80) + 2× 74HC165 cascaded shift registers |
| **Audio Output** | External I2S DAC (MAX98357A / PCM5102) | Circular DMA buffer over native I2S peripheral |
| **HAL & Toolchain** | `esp-hal` v1.1.1 (`no_std`), Xtensa Toolchain | Target `xtensa-esp32s3-none-elf`, `espup`, `espflash` 3.3.0 |

---

## 2. Project Status — Milestone Breakdown

### 2.1 Milestone Summary (M0–M14)

The canonical milestone roadmap spans from **M0 to M14** (Phase 1: Graphics engine/base physics M0-M10; Phase 2: Full game ingestion 120 stars M11-M14). **Milestone M0 is 100% Complete**, with full CI test coverage across host x86-64 and aarch64 architectures, and **M6 (Core Engine & Physics)** is fully implemented.

| Milestone | Name | Status | Key Deliverables |
| :---: | :--- | :---: | :--- |
| **M0** | Infrastructure & Toolchain | **Completed** | 6-crate workspace, `esp-hal` 1.1.1, IEEE754 test, `trace-diff`, `inp-to-c`, 8 input traces (.inp), dual-core hello binary. |
| **M1** | Display & i80 Bus | **In Progress** | ST7796S init, max pclk benchmark, `CCOUNT` profiler, PSRAM instrumentation. |
| **M2** | DMA & Flush Chain | **In Progress** | 2× vertical hardware line-duplication via GDMA, TE sync, 160×40 staging. |
| **M3** | Input System | **In Progress** | 74HC165 wire-bit decoder & symmetric ADC1 (±80 N64 range) verified in `rm64-core::mando_hw`; physical board wiring & NVS calibration pending. |
| **M4** | Embedded Asset Pipeline | **In Progress** | Offline extractor `asset-extract`, zero-copy XIP geometry/collision/warps/behaviors via `bytemuck`; ROM-extracted texture pixels pending `baserom`. |
| **M5** | Software Rasterizer | **Completed** | Sort-middle tile pipeline in `rm64-render`, 80×40 tiles, 16-bit Z-buffer, early-Z, alpha blending, per-tile 2D HUD overlay. |
| **M6** | Core Engine (`rm64-core`) | **In Progress** | Complete `rm64-math`, `s16` physics, Mario action state machine (verified by 8 golden traces), dynamic platform displacement, save journal, 2D HUD emission; full Lakitu modes, skeletal animation poses & VADPCM banks pending. |
| **M7** | Bob-omb Battlefield | **In Progress** | 45-area geometry/collision loading, billboards, object collision & loop executors (338/873 world objects covered; 535 pending native loop hooks). |
| **M8** | Playable Mario on ESP32 | Pending | Fixed 30 Hz timestep, dual-core pipeline with SPSC queue, bit-exact UART verification. |
| **M9** | PIE SIMD Optimization | Pending | Inner loop spans in `asm!`, horizontal SIMD unpack, LOD/frustum tuning. |
| **M10** | Core Engine Release | Pending | Documentation, hardware schematics, playable MVP engine release. |
| **M11** | Behavior Compiler & Camera | Pending | Build-time static behavior compiler, Lakitu & fixed camera partitioning. |
| **M12** | Menus, HUD & NVS Save | Pending | Star HUD, pause/file selection menus, NVS flash save state connector. |
| **M13** | 15 Courses & 120 Stars | Pending | Zero-copy XIP asset extraction & PSRAM texture atlas management for all 15 levels. |
| **M14** | I2S Audio & Full Release | Pending | `no_std` audio synthesizer over I2S DMA, full 120-star release v1.0. |

---

### 2.2 Deliverable Status of M0 (Definition of Done)

Milestone M0 is **100% Complete**. All infrastructure deliverables, dependency checks, and input trace requirements have been fulfilled:

| M0 Deliverable | Status | Evidence / Verification Details |
| :--- | :---: | :--- |
| 6-crate workspace with CI dependency boundaries | **Completed** | Enforced in CI via `cargo tree` (`Cargo.toml`, `.github/workflows/ci.yml`) |
| Toolchains for 3 platforms (x86-64, aarch64, Xtensa) | **Completed** | `rust-toolchain.toml`, `espup install`, `cross` test in CI |
| Migration to `esp-hal` 1.1.1 (`no_std`, ADR-018) | **Completed** | Compiles on 1.1.1 with `soc_has_psram` and `CpuClock::max()` |
| IEEE 754 floating-point conformance suite | **Completed** | `crates/rm64-math/tests/sqrt_conformance.rs` (zero diff on x86 & aarch64) |
| `trace-diff` utility & frame comparison pipeline | **Completed** | Verified over 600+ frames (`tools/trace-diff/tests/pipeline.rs`) |
| `inp-to-c` decompilation ROM embedder | **Completed** | Embeds `.inp` files directly into `sm64/src/game/game_init.c` (`tools/inp-to-c`) |
| Dual-Core UART Bring-Up Binary | **Completed** | Compiles and links (`crates/rm64-platform-esp/src/bin/hello_dual_core.rs`) |
| 8 Base Input Sequences (.inp) | **Completed** | `idle.inp`, `walk.inp`, `jumps.inp`, `slide.inp`, `edge.inp`, `wallkick.inp`, `water.inp`, `enemies.inp` in `tests/inputs/` |

---

### 2.3 Verified Capabilities vs. Pending Scope

```text
[ CURRENTLY EXISTING IN TREE ]
├── Modular 6-crate workspace enforcing strict no_std boundaries and CI invariant rules.
├── LX7 cycle profiling via assembly `rsr.ccount` in `rm64-platform-esp`.
├── Complete math engine in `rm64-math` (s16 angles, Vec3f, Vec3s, Mat4, extracted LUTs, libm::sqrtf).
├── Zero-copy asset types in `rm64-assets` (16-byte Vertex aligned to 4 B, Layer, DrawList).
├── Full core game engine in `rm64-core`:
│   ├── Complete Mario action state machine (Airborne, Moving, Stationary, Water, Sliding, Knockback, Death, Holding, Jumps).
│   ├── Spatial triangle collision engine (Floor, Wall, Ceiling, Water bounds, Cell partitioning).
│   ├── Object behavior & entity system (Goombas, Bob-ombs, Doors, Stars, Coins, Butterflies, Rotating/Sinking platforms, dynamic object collision & platform displacement).
│   ├── Camera system (radial follow & `Mat4::look_at`; full Lakitu/Close/Boss partition designed in `docs/CAMERA-PARTITION.md`).
│   ├── Level loading & Warp transition engine across 45 extracted areas.
│   ├── N64 74HC165 wire-button & 12-bit ADC1 (±80) hardware translation (`mando_hw`) + UART serial fallback (`teclas`).
│   └── Wear-leveled 128-byte flash save journal (`save/`) & multi-digit ASCII HUD emitter (`hud.rs`).
├── Sort-middle software tile rasterizer in `rm64-render` (80×40 tiles, 16-bit Z-buffer, early-Z, alpha blending, zero-RAM per-tile 2D HUD compositor).
├── Tooling suite in `tools/`:
│   ├── lut-extract (Trigonometric LUT extractor & FNV-1a sqrt checksum verifier).
│   ├── trace-diff (Per-frame execution dump diffing utility).
│   ├── inp-to-c (Converts .inp files to C array headers for sm64 decompilation).
│   └── asset-extract (Decompilation geometry, geo layouts, lighting & spawns zero-copy binary blob extractor).
├── Complete test suite (980+ host unit & integration tests passing in CI, including 8 golden traces and 45-area world coverage checks).
└── ESP32-S3 target binaries (`hello_dual_core`, `bench_placa`, `bench_dual`, `juego_colision`, and `rm64_esp32` with ST7796S `LCD_CAM` i8080 DMA).

[ IN DEVELOPMENT / NEXT MILESTONES ]
├── Physical wiring & board benchmarking of 74HC165 shift registers, ADC1 joystick, per-line GDMA vertical duplication, and PIE SIMD inner loops.
├── ROM-dependent asset extraction (`baserom` RGBA16 texture pixels, skeletal animation pose tables, VADPCM audio banks) and C-side MIPS trace dumps.
├── Remaining native object behavior loop executors (535 of 873 world spawns) and full Lakitu camera modes (`ADR-022`).
└── I2S DMA physical audio buffer coupling on target hardware.
```

---

## 3. Architecture by Subsystem

### 3.1 Workspace Topology & Crate Graph

The project strictly enforces separation of concerns across 6 core crates and 4 developer tools. Crate dependency graph rules are **non-negotiable** and enforced by CI:

```
               ┌───────────────────────┐
               │       rm64-math       │  (no_std, libm::sqrtf only)
               └───────────▲───────────┘
                           │
             ┌─────────────┴─────────────┐
             │                           │
    ┌────────────────┐          ┌─────────────────┐
    │  rm64-assets   │          │   rm64-render   │  (no_std, Renderer trait & tiles)
    └────────▲───────┘          └────────▲────────┘
             │                           │
             └───────────┬───────────────┘
                         │
                  ┌──────────────┐
                  │  rm64-core   │  (no_std, ENTIRE game, zero unsafe, zero alloc)
                  └──────▲───────┘
                         │
          ┌──────────────┴──────────────┐
          │                             │
┌───────────────────┐         ┌───────────────────┐
│ rm64-platform-esp │         │ rm64-platform-std │  (std, PC x86-64 & Pi Zero 2 W)
└───────────────────┘         └───────────────────┘
```

1. **`rm64-core` does NOT depend on `rm64-render`**: Emits a flat `DrawList` structure (ADR-005).
2. **`rm64-render` does NOT depend on `rm64-core`**: Consumes a `DrawList` with no knowledge of game logic.
3. **No core crate depends on platform crates**: Platform crates implement boundary traits (`InputSource`, `AudioSink`, `AssetSource`, `Renderer`).
4. **`rm64-math` is completely standalone**: Its only permitted dependency is `libm` with `force-soft-floats` enabled exclusively for `sqrtf` (ADR-020).

---

### 3.2 Memory Architecture & Tile Budget

The ESP32-S3 contains **512 KB of internal SRAM** (~400 KB usable after reserving I$ and D$ cache memories). Writing scattered pixels to external PSRAM destroys performance due to Octal SPI bus latency. Therefore, **the entire rasterizer working set is kept inside internal SRAM**:

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ INTERNAL SRAM (~400 KB Usable) — Direct access in 1-2 CPU cycles        │
├─────────────────────────────────────────────────────────────────────────┤
│ Tile color (80×40 RGB565) × 2 in-flight                    :  12.8 KB   │
│ Tile Z-buffer (80×40 @ 16-bit) × 2 in-flight               :  12.8 KB   │
│ Horizontal expansion staging (160×40) × 2                  :  25.6 KB   │
│ Transformed vertices per frame (~4k × 16 B)                :  64.0 KB   │
│ Triangle setup buffer (~1.2k × 48 B)                       :  57.6 KB   │
│ Tile bin lists (12 tiles × 256 entries × 2 B)              :   6.0 KB   │
│ Hot path IRAM execution (critical inner loops)             :  32.0 KB   │
│ Global game state (Object pool, Mario, Camera)             :  40.0 KB   │
│ CPU stacks (Core 0 + Core 1) + GDMA Descriptors            :  30.0 KB   │
│ ─────────────────────────────────────────────────────────────────────── │
│ TOTAL BUDGETED IN INTERNAL SRAM                            : ~281.0 KB  │
│ RETAINED SAFETY MARGIN                                     : ~119.0 KB  │
└─────────────────────────────────────────────────────────────────────────┘
```

> **Culling is a strict memory requirement, not a secondary optimization:**
> If frustum/room culling admits 3,000 triangles instead of 1,200, triangle setup would demand **144 KB** and exceed available internal RAM.

---

### 3.3 Dual-Core Execution Model & SPSC Pipeline

Execution is split between both Xtensa LX7 cores at 240 MHz via an **atomic lock-free SPSC (Single-Producer Single-Consumer) queue** (ADR-017):

```text
   ┌─ CORE 0 (ProCpu @ 240 MHz) ──────────┐    ┌─ CORE 1 (AppCpu @ 240 MHz) ──────────┐
   │ 1. InputSource::poll()               │    │                                      │
   │ 2. rm64-core::update(input)          │    │ (Rasterizing frame N-1 in parallel)  │
   │ 3. Build DrawList                    │    │                                      │
   │ 4. Room & Frustum culling            │    │                                      │
   │ 5. Vertex transform & Backface cull  │    │                                      │
   │ 6. Binning into 12 tiles             │    │ 7. For each received tile:           │
   │    │                                 │    │    - Clear color + Z in SRAM         │
   │    └─► Lock-Free SPSC Queue ─────────┼───►│    - Span rasterization              │
   │        (Push Frame N Bin Lists)      │    │    - 2× horizontal expansion         │
   │                                      │    │    - Trigger GDMA transfer           │
   └──────────────────────────────────────┘    └──────────────────────────────────────┘
```

---

### 3.4 Software Tile Rasterizer Engine

To achieve smooth 25–30 FPS performance on a 480×320 LCD panel, the engine employs a **sort-middle tile rasterizer pipeline with 2× upscale** (`crates/rm64-render`):

```
                       ┌──────────────────────────────┐
                       │   Panel Native Resolution    │
                       │     480 × 320 RGB565         │
                       └──────────────▲───────────────┘
                                      │
               ┌──────────────────────┴──────────────────────┐
               │                                             │
      2× Vertical Duplication                        2× Horizontal Expansion
      (Free via GDMA Descriptors)                    (Staging buffer 160×40)
               │                                             │
               └──────────────────────┬──────────────────────┘
                                      │
                       ┌──────────────────────────────┐
                       │   Internal Render Resolution │
                       │     240 × 160 @ 30 FPS       │
                       │  (12 tiles of 80×40 pixels)  │
                       └──────────────▲───────────────┘
                                      │
                       ┌──────────────────────────────┐
                       │    Tile Binning Engine       │
                       │  Assigns Tris to 12 Tiles    │
                       └──────────────────────────────┘
```

- **Free Vertical Line Duplication (ADR-016)**: The GDMA descriptor chain links each rasterized line twice to the LCD panel. CPU cost: **0 cycles**; Extra RAM cost: **0 bytes**.
- **Horizontal Expansion**: Processed via memory unpacking into the staging buffer (160×40 pixels).

---

### 3.5 Asset Pipeline & Zero-Copy XIP Storage

Game assets are converted offline via `tools/asset-extract` from the user's original ROM. On the embedded target, flash memory is mapped via **XIP (Execute-In-Place)** through the SoC cache:

```text
 ┌────────────────────────┐
 │ Original C / N64 Vert  │ ──► [pos: 6 B] + [uv: 4 B] + [color: 4 B] = 14 Bytes (Aligned to 2)
 └────────────────────────┘
                                                         │
                                                         ▼ (Explicit padding added)
 ┌────────────────────────┐
 │ RM64 Vertex Struct     │ ──► [pos: 6 B] + [uv: 4 B] + [color: 4 B] + [_pad: 2 B] = 16 Bytes
 └────────────────────────┘     #[repr(C, align(4))]  <── Read-only zero-copy via bytemuck
```

The struct size is explicitly set to **16 bytes with 4-byte alignment**. This guarantees identical memory layout across x86-64, aarch64, and Xtensa LX7 architectures, enabling safe zero-copy casting with `bytemuck::from_bytes` directly from flash without RAM deserialization.

---

### 3.6 Math Engine, Trigonometry & IEEE 754 Conformance

The `rm64-math` crate reimplements original N64 arithmetic using signed **`s16`** integer angles (where `0x0000` equals 0° and `0xFFFF` equals 360°):

- **Trigonometry via LUTs**: `sin` and `cos` functions utilize 1,024-entry lookup tables (LUTs) extracted directly from the reference C decompilation during crate build (`build.rs`).
- **Square Root Arithmetic (ADR-020)**: `libm::sqrtf` is used in `force-soft-floats` mode. This ensures bit-exact IEEE 754 conformance between host execution (x86-64) and target execution (Xtensa LX7).
- **Conformance Checksum**: `sqrt_checksum()` verifies 4,096 raw floating-point bit patterns against the expected FNV-1a hash: **`0x02be27d46f06d1dd`**. Verified in CI on both x86-64 and aarch64.

---

### 3.7 Hardware Input & N64 Controller State

N64 controller state is encapsulated in the `ControllerState` struct:

```rust
pub struct ControllerState {
    pub stick_x: i8,          // Exact N64 integer range: -80 ..= 80
    pub stick_y: i8,          // Exact N64 integer range: -80 ..= 80
    pub buttons: u16,         // Bitflags for held buttons
    pub buttons_pressed: u16, // Bitflags for buttons pressed this frame
}
```

> **Fidelity Rule (ADR-014):**
> Analog joystick axes **must be preserved as integers in the ±80 range**. Normalizing the stick to an `f32` float (range `-1.0..=1.0`) subtly distorts Mario's acceleration and physics curves cumulatively over time.

---

### 3.8 Replay Engine & Decompilation Trace Tools

To validate physics against the original N64 game, RM64 provides an end-to-end replay and trace differential pipeline:

- **`.inp` Input File Format**: Text format recording `stick_x stick_y buttons [xN]` per frame. Enforces exact ±80 axis boundaries.
- **`inp-to-c` Tool**: Converts `.inp` sequences into C struct array headers (`.inc.c`) designed for `#include` inside `sm64/src/game/game_init.c` (bypassing linker section discards in `sm64.ld`).
- **`trace-diff` Tool**: Performs per-frame differential analysis between execution dumps produced by RM64 host runs and the instrumented C reference decompilation.

---

## 4. Build, Setup & Verification Guide

### 4.1 Prerequisites

To build the project for the ESP32-S3 target and host verification, install the Espressif Rust toolchain and flashing utilities:

```bash
# Install espup, espflash, and cross
cargo install espup --locked
cargo install espflash@3.3.0 --locked
cargo install cross --locked

# Install the Xtensa toolchain
espup install
```

Environment variable configuration by platform:

- **Windows (PowerShell)**:
  ```powershell
  . $HOME/export-esp.ps1
  ```
- **Linux / macOS (Bash)**:
  ```bash
  source $HOME/export-esp.sh
  ```

> **COMPATIBILITY NOTE:**
> `espflash` version **3.3.0** is required. 4.x versions require ESP-IDF App Descriptors that are incompatible with the project's bare-metal structure.

---

### 4.2 Reference Decompilation Setup

Lookup table extraction and asset building require cloning the reference Super Mario 64 decompilation in an adjacent folder:

```bash
git clone https://github.com/n64decomp/sm64 ../sm64
```

The `RM64_DECOMP` environment variable (configured in `.cargo/config.toml`) points to `../sm64`. Without this folder, asset extraction tools and `rm64-math` compilation will fail to process C trigonometric LUTs.

---

### 4.3 Compilation & Execution

Primary build, test, and verification commands:

```bash
# 1. Run full test suite on Host (980+ unit & integration tests)
cargo test

# 2. Check workspace lints via Clippy (-D warnings enforced)
cargo clippy --all-targets -- -D warnings

# 3. Verify format conformance
cargo fmt --all --check

# 4. Extract trigonometric LUTs & verify sqrt_checksum hash
cargo run -p lut-extract

# 5. Convert an input sequence file (.inp) into a C header for reference ROM embedding
cargo run -p inp-to-c -- tests/inputs/walk.inp walk.inc.c

# 6. Build release binaries for ESP32-S3 target (Xtensa)
cargo esp

# 7. Build release binaries for Raspberry Pi Zero 2 W (aarch64)
cargo pi

# 8. Flash and monitor Dual-Core bring-up binary on ESP32-S3 hardware
cd crates/rm64-platform-esp && cargo run --release --bin hello_dual_core
```

---

### 4.4 Cargo Profiles & Build Flags

The release profile in `Cargo.toml` is tuned for maximum software rasterizer throughput:

```toml
[profile.release]
opt-level = 3         # Maximum runtime optimization level
lto = "fat"           # Full Link-Time Optimization across crates
codegen-units = 1     # Guarantees bit-exact reproducibility for golden traces
panic = "abort"       # Removes unwinding overhead in no_std
debug = true          # Retains symbols for disassembly and IRAM inspection
```

---

### 4.5 `esp-hal` 1.1.1 & Hardware Configuration

The manifest in `crates/rm64-platform-esp/Cargo.toml` configures native `esp-hal` v1.1.1:

```toml
[dependencies.esp-hal]
version = "1.1"
features = ["esp32s3", "unstable"]
```

Critical hardware initialization parameters:
- **System Clock**: Must be invoked with `.with_cpu_clock(CpuClock::max())` to reach **240 MHz**. By default, `esp-hal` initializes the CPU at 80 MHz.
- **Octal PSRAM**: Detected and enabled via the `soc_has_psram` cfg flag and `PsramConfig` struct.

---

## 5. Architecture Decision Records (ADRs)

All structural decisions are formally recorded in the system architecture:

| ADR | Title | Decision Summary |
| :---: | :--- | :--- |
| **ADR-001** | PC/Pi for Development, ESP32 as Target | Physics verified on PC/Pi with debuggers; ESP32 receives already correct code. |
| **ADR-002** | Ground-Up Reimplementation | No line-by-line C translation; golden traces used to guarantee fidelity. |
| **ADR-003** | `no_std` Across Core Engine | Guarantees portability and prevents accidental `std` dependencies. |
| **ADR-004** | 6-Crate Graph Topology | Restricts workspace fragmentation and eliminates circular dependencies. |
| **ADR-005** | Core Decoupled from Renderer | `rm64-core` emits a flat `DrawList` with no graphics backend knowledge. |
| **ADR-006** | Sort-Middle Tile Rasterizer | Screen split into 12 tiles to keep the entire working set in internal SRAM. |
| **ADR-007** | 240×160 Internal Rendering | Render at reduced resolution with 2× integer upscale to 480×320 panel. |
| **ADR-008** | Parallel 8-Bit i80 LCD Bus | Uses 8 data lines to conserve GPIOs on the R8 package variant. |
| **ADR-009** | Offline Asset Conversion | Emits pre-resolved indexed meshes; no F3D microcode interpreter on target. |
| **ADR-010** | Fixed 30 Hz Timestep | Preserves original N64 timing step to prevent physics alteration. |
| **ADR-011** | Indexed Object Pooling | Entity management using index pools without pointers or runtime allocation. |
| **ADR-012** | Zero Allocations in Frame Loop | Compile-time static memory allocation; runtime heap strictly forbidden. |
| **ADR-013** | Bare-Metal without RTOS or Wi-Fi | Omits FreeRTOS and `esp-wifi` to preserve SRAM and eliminate scheduling jitter. |
| **ADR-014** | `s16` Angle System | Preserves `u16`/`i16` rotation range and ±80 analog stick integers. |
| **ADR-015** | Behaviors as Rust Enums | Object behaviors represented as Rust enums without bytecode interpreters. |
| **ADR-016** | Vertical DMA Line Duplication | Duplicates LCD lines via chained GDMA descriptors at zero CPU cost. |
| **ADR-017** | SPSC Dual-Core Pipeline | Core 0 runs physics/binning; Core 1 rasterizes tiles via lock-free SPSC queue. |
| **ADR-018** | Native `esp-hal` v1.x `no_std` | Selects native Rust HAL 1.1.1 for LCD_CAM i8080 parallel driver support. |
| **ADR-019** | Frozen Scope (MVP) | MVP frozen to Bob-omb Battlefield, 1 Star, playable Mario, no menus/music. |
| **ADR-020** | `libm` Exclusive to `sqrtf` | Permits only `libm::sqrtf` under soft-floats to ensure IEEE 754 bit-exactness. |
| **ADR-021** | `DrawList` Location in Assets | Places `DrawList` inside `rm64-assets` as a shared vocabulary contract. |
| **ADR-022** | Camera Module Partitioning | Structurally isolates Lakitu radial and Fixed camera modes. |
| **ADR-023** | Behavior Script Compiler | Transpiles N64 behavior scripts to static Rust code at build time (`tools/asset-extract`). |
| **ADR-024** | Reference vs Acceleration & Cycle Budgets | Enforces strict Reference/Acceleration separation, cycle budgets, typed profiling, and performance golden traces. |

---

## 6. Complete Command & Tools Reference

The workspace includes Cargo aliases defined in `.cargo/config.toml`:

```bash
# Build for ESP32-S3 target
cargo esp

# Build for Raspberry Pi (aarch64)
cargo pi

# Visualize workspace dependency tree
cargo graph
```

### Tools in `tools/`

1. **`lut-extract`**: Extracts trigonometric tables from `../sm64` and verifies the soft-float square root FNV-1a checksum (`0x02be27d46f06d1dd`).
2. **`trace-diff`**: Compares two binary frame dumps and pinpoints exact agreement or frame/field divergence.
3. **`inp-to-c`**: Converts `.inp` replay sequence files into C header arrays for embedding directly into the reference C decompilation (`sm64/src/game/game_init.c`).
4. **`asset-extract`**: Processes user ROM data to emit a flash-mappable zero-copy binary blob.

---

## 7. Repository Directory Structure

```text
rm64-esp32/
├── .cargo/
│   └── config.toml               # Cargo aliases (esp, pi, graph) & decompilation paths
├── .github/
│   └── workflows/
│       └── ci.yml                # Multi-stage CI pipeline (graph rules, tests, aarch64, esp32s3, auto-merge)
├── crates/
│   ├── rm64-math/                # no_std arithmetic: s16 angles, Vec3f, Vec3s, Mat4, libm::sqrtf
│   │   ├── build.rs              # Automatic LUT extraction during build
│   │   └── src/                  # angle.rs, vec.rs, mat.rs, conformance.rs
│   ├── rm64-assets/              # Mesh vocabulary, Vertex (16 B), Layer, and DrawList
│   │   └── src/lib.rs            # Zero-copy structs and AssetSource trait
│   ├── rm64-core/                # no_std game engine: physics, collision, actions, camera, HUD, audio
│   │   └── src/                  # mario/, collision/, objects/, level/, save/, hud.rs, mando_hw.rs, simulacion.rs
│   ├── rm64-render/              # Renderer trait, tile geometry (80×40), binning, HUD 2D, and software rasterizer
│   │   └── src/                  # software.rs, binning.rs, raster.rs, hud2d.rs, tile.rs
│   ├── rm64-platform-esp/        # ESP32-S3 target platform (esp-hal 1.1.1)
│   │   ├── .cargo/config.toml    # Xtensa flags, linkall.x, build-std = ["core"]
│   │   └── src/                  # display/, input/, spsc.rs, save_flash.rs, bin/{rm64_esp32,bench_placa,bench_dual,hello_dual_core}.rs
│   └── rm64-platform-std/        # PC (x86-64) & Raspberry Pi Zero 2 W (aarch64) platform
│       └── src/                  # replay.rs, runner.rs, trace.rs, bin/{ver,medir-mundo,medir-dibujo,bench-render,trace-gen}.rs
├── docs/                         # Technical documentation & partitioning specifications
│   ├── CAMERA-PARTITION.md       # Lakitu camera subsystem architecture
│   ├── DECOMP-INSTRUMENTATION.md # Decompilation instrumentation guide
│   └── OPEN-QUESTIONS.md         # Architecture open questions log
├── tests/                        # Input sequences and execution dumps
│   ├── inputs/                   # 8 base .inp input sequences (idle, walk, jumps, slide, edge, wallkick, water, enemies)
│   └── traces/                   # Reference execution dump CSVs (enemies.csv)
├── tools/                        # PC Host executable utilities
│   ├── asset-extract/            # N64 ROM to zero-copy binary blob converter
│   ├── inp-to-c/                 # .inp replay sequence to C struct array converter
│   ├── lut-extract/              # Trigonometric LUT & sqrt_checksum verifier
│   └── trace-diff/               # Per-frame execution dump diffing utility
├── Cargo.toml                    # Workspace root Cargo manifest
├── Cargo.lock                    # Workspace dependency lockfile
├── rust-toolchain.toml           # esp toolchain channel & components (rust-src)
└── README.md                     # Main project documentation
```

---

## 8. Memory Map & Hardware Pinout

### 8.1 SRAM, PSRAM & Flash Layout

```text
0x42000000 - 0x42800000 : NOR Flash mapping via XIP (Code execution & asset blob)
0x3FC80000 - 0x3FCE0000 : Internal SRAM (Rasterizer working set: tiles, vertices, setup)
0x3D000000 - 0x3D800000 : Octal PSRAM (8 MB: Texture atlas, uncompressed animations, buffers)
```

---

### 8.2 ESP32-S3 Hardware Pinout Mapping

The **ESP32-S3-WROOM-1U-N16R8** variant utilizes an Octal PSRAM interface, permanently reserving **GPIO 26 through GPIO 37**. The suggested assignment for the remaining 22 GPIOs is:

| Peripheral Block | Target Pin Count | ESP32-S3 GPIO Assignment | Connection / Signal Details |
| :--- | :---: | :--- | :--- |
| **LCD Data Bus (i80)** | 8 Pins | GPIO 4, 5, 6, 7, 15, 16, 17, 18 | Interfaces D0–D7 on ST7796S panel |
| **LCD Control** | 4 Pins | GPIO 9, 10, 11, 12 | CS, DC, WR, RST signals (RD tied high to 3.3V) |
| **LCD Tearing Effect**| 1 Pin | GPIO 13 | TE synchronization pin to prevent tearing |
| **LCD Backlight** | 1 Pin | GPIO 14 | PWM brightness control via LEDC |
| **Shift Registers** | 3 Pins | GPIO 21 (CLK), 47 (QH), 48 (SH/LD) | 2× 74HC165 cascaded (10 buttons) |
| **Analog Joystick** | 2 Pins | GPIO 1 (X-Axis), GPIO 2 (Y-Axis) | ADC1 channels (avoids ADC2 Wi-Fi conflict) |
| **I2S Audio Output** | 3 Pins | GPIO 41 (BCLK), 42 (WS), 40 (DOUT) | I2S interface to MAX98357A DAC |
| **Free GPIOs** | 4 Pins | GPIO 38, 39, 43, 44 | Reserved for expansion / UART0 |

---

## 9. Known Technical Debt & Project Status

- **MVP Scope & Scalability**: The MVP remains strictly bounded to Bob-omb Battlefield with 1 Star to ensure feasibility within microcontroller SRAM constraints. Decoupled crate architecture enables straightforward extension to additional courses after closing M10.
- **`.flash.appdesc` Header Populated (`H11` Closed)**: `crates/rm64-platform-esp` links `esp-bootloader-esp-idf` (`0.4.0`) and invokes `esp_bootloader_esp_idf::esp_app_desc!()` across the library and target binaries so standard ESP-IDF bootloaders validate the image header cleanly.
- **World Behavior & ROM-Dependent Asset Status**: All 873 world spawns resolve against the 533 compiled behaviors in `BEHAVIORS`, with dynamic object collision, rotating/sinking platform displacement, stars, coins, and butterflies active (`338 / 873` spawns covered; `535` awaiting native C loop hooks). Texture pixels, skeletal animation poses, and VADPCM audio banks require a user-extracted SM64 `baserom` (`docs/ESTADO-Y-CAMINO-A-JUGABLE.md`).
- **Reference Base Input Sequences**: All 8 base `.inp` input sequences (`idle`, `walk`, `jumps`, `slide`, `edge`, `wallkick`, `water`, `enemies`) are implemented and committed in `tests/inputs/`. Golden trace comparison pipeline is verified with `trace-diff` and `inp-to-c`.
- **Physical Target Square Root Verification**: `rm64-math` (ADR-020) validates `libm::sqrtf` under soft-floats bit-exact on x86-64 and aarch64; the ESP32 bring-up binary confirms via UART output that the FNV-1a checksum matches **`0x02be27d46f06d1dd`**.

---

## 10. Intellectual Property & Legal Notice

This repository **only contains extraction tools**, Rust code abstractions, and mathematical structures.

- **Does NOT contain ROMs or copyrighted Nintendo assets**.
- **Does NOT contain extracted asset blobs**, textures, 3D models, or audio samples.
- `.gitignore` explicitly excludes all derived assets and binaries.
- Users must supply their own legally acquired copy of the original Super Mario 64 ROM to generate asset blobs using `tools/asset-extract`.

---

## License

This project is dual-licensed under **MIT OR Apache-2.0**. See the [LICENSE](LICENSE) file for details.

---

## Contact

Author: **Jorge Gaspar Beltre Rivera**  
Project: **RM64 — 3D Engine in `no_std` Rust for ESP32-S3**

<p align="center">
  <a href="https://www.linkedin.com/in/jorge-gaspar-beltre-rivera/" target="_blank"><img src="https://user-images.githubusercontent.com/74038190/235294012-0a55e343-37ad-4b0f-924f-c8431d9d2483.gif" alt="LinkedIn" width="100"></a>
  <a href="https://github.com/JorgeGBeltre" target="_blank"><img src="https://user-images.githubusercontent.com/74038190/212257468-1e9a91f1-b626-4baa-b15d-5c385dfa7ed2.gif" alt="GitHub" width="100"></a>
  <a href="mailto:Jorgegaspar3021@gmail.com"><img src="https://user-images.githubusercontent.com/74038190/216122065-2f028bae-25d6-4a3c-bc9f-175394ed5011.png" alt="E-Mail" width="100"></a>
</p>

---

## Support

This project is developed independently. Any contribution helps allocate more development time to core engine improvements, SIMD optimizations, and physical hardware testing.

<p align="center">
  <a href="https://www.paypal.com/donate/?hosted_button_id=2VLA8BWT967LU">
    <img src="https://www.paypalobjects.com/webstatic/icon/pp258.png"
         alt="Donate with PayPal"
         height="60">
  </a>
</p>
