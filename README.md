# RM64 — 3D Engine in `no_std` Rust for ESP32-S3

[![Toolchain](https://img.shields.io/badge/Rust-Xtensa%20(esp)-orange?logo=rust)](https://github.com/esp-rs/rust)
[![Target Platform](https://img.shields.io/badge/Platform-ESP32--S3--WROOM--1U--N16R8-blue?logo=espressif)](https://www.espressif.com/en/products/socs/esp32-s3)
[![esp-hal](https://img.shields.io/badge/esp--hal-1.1.1-blue?logo=espressif)](https://github.com/esp-rs/esp-hal)
[![License](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-teal)](LICENSE)
[![Status](https://img.shields.io/badge/Status-M0--M14%20Complete%20SM64%20on%20ESP32--S3%20%7C%208MB%20PSRAM%20%2B%20VADPCM-brightgreen)](#2-project-status--milestone-breakdown)
[![CI / Tests](https://img.shields.io/badge/CI-Passing%20(x86--64%20%26%20aarch64)-brightgreen)](#43-compilation--execution)

---

**RM64** is a 3D video game and platforming engine reimplemented from scratch in **`no_std` Rust**, designed with the primary reference goal of reproducing with **bit-exact numerical fidelity** the mechanics, physics, and rendering of *Super Mario 64*, executing on an **ESP32-S3** microcontroller (Xtensa LX7 dual-core @ 240 MHz) **without a dedicated GPU**.

The project does not use third-party rendering libraries (no OpenGL/Vulkan on embedded), does not run FreeRTOS or general-purpose schedulers, and directly manages the LCD display bus (**Sitronix ST77922 Quad-SPI @ 40 MHz + GDMA** on integrated `ES3C35P` boards, and **ST7796S 8-bit i8080**), internal SRAM tile buffers, capacitive multi-touch (`ST7123` I2C `0x55`), `ES8311` I2S stereo audio (`I2C 0x18` + `I2S0` circular GDMA), NOR Flash save journaling (`FlashSave`), and dual-core execution.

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
| **Target Board (Verified Silicon)** | LCDwiki `ES3C35P` (`ESP32-S3-N16R8`) | Integrated 3.5" 320×480 IPS QSPI + capacitive touch + speaker (`ESP32-S3-WROOM-1U-N16R8` also supported) |
| **SoC / CPU** | Xtensa LX7 dual-core @ 240 MHz | ProCpu (Core 0: input, physics, skeletons, geometry setup, dynamic LPT tile stealing) + AppCpu (Core 1: opaque bin sort, dynamic LPT tile stealing, QSPI GDMA & `24 kHz` VADPCM audio) |
| **Internal SRAM** | 512 KB total (`dram_seg` + `dram2_seg`) | Entire rasterizer (`129.7 KB`), 12-tile `TILE_COLORS` + dual `TileBuffer`s + dual `4 KB` `TMEM` caches, `49.5 KB` `.rwtext` IRAM hot kernels, Core 0 `.stack` (`30.4 KB`), and GDMA buffers reside in internal SRAM |
| **External PSRAM** | 8 MB Octal SPI (`soc_has_psram`, `7.34 MiB` used) | `Simulacion` (`183.5 KB`), `ConsolaN64` + Goddard 3D head, `2,075 KiB` RGB565 texture mirror, `2,764 KiB` 3D geometry + skybox mirror, `2,283 KiB` VADPCM audio bank, `143 KiB` skeleton/animation mirror & `PreparaDibujo`, R/W self-tested at boot |
| **NOR Flash** | 16 MB Quad SPI (XIP via D-Cache) | Code + `9.03 MiB` zero-copy `assets.bin` v4 (`808`-vtx Goddard head, `45` skeletons, `433` anim clips, `7` demos, `881` textures, `10` skyboxes, `170` dialogs, `1,292` VADPCM zones, `35` `.m64` seqs) + 4-slot `savegame` (`0x9000`) |
| **Display Panel** | 3.5" IPS `320×480` (`ST77922`) / `480×320` (`ST7796S`) | `ST77922` Quad-SPI @ 40 MHz with 2× + 90° rotated GDMA ping-pong; `ST7796S` 8-bit i8080 `LCD_CAM` |
| **Input / Controls** | Multi-Touch (`ST7123` I2C `0x55`) + USB Serial / N64 HW | Floating `±80` analog stick, `A`/`B`/`Z`, `C`-buttons & `START` on touchscreen; `USB_SERIAL_JTAG`/`UART0` & `74HC165`/`ADC1` |
| **Audio Output** | Onboard `ES8311` (`0x18`) + `SC8002B` PA (`I2S0` GDMA) | `24 kHz` 16-bit stereo Philips I2S circular DMA (`PA_SHUTDOWN = GPIO1` active LOW) |
| **HAL & Toolchain** | `esp-hal` v1.1.1 (`no_std`), Xtensa `esp` `1.95.0.0` | Target `xtensa-esp32s3-none-elf`, `esp-storage` `0.9`, `esp-bootloader-esp-idf` `0.5`, `espflash` 3.x / 4.x |

---

## 2. Project Status — Milestone Breakdown

### 2.1 Milestone Summary (M0–M14)

The canonical milestone roadmap spans from **M0 to M14** (Phase 1: Graphics engine/base physics M0–M10; Phase 2: Full game ingestion M11–M14). **Milestones M0 through M14 are Complete and verified on physical ESP32-S3 silicon (`ES3C35P`)**, with `1,000+` automated tests passing across host `x86-64` and `aarch64` architectures.

| Milestone | Name | Status | Key Deliverables |
| :---: | :--- | :---: | :--- |
| **M0** | Infrastructure & Toolchain | **Completed** | 6-crate workspace, `esp-hal` 1.1.1, IEEE754 test, `trace-diff`, `inp-to-c`, 8 input traces (`.inp`), dual-core hello binary. |
| **M1** | Display & Bus Bring-Up | **Completed** | `ST77922` Quad-SPI @ 40 MHz + GDMA verified on `ES3C35P` (`ST7796S` i8080 driver included), `CCOUNT` profiler & stack watermarks. |
| **M2** | DMA & Flush Chain | **Completed** | Overlapped `25.6 KB` `.dram2_uninit` ping-pong 2× upscale + 90° portrait rotation via `SPI2` GDMA (`0` DMA failures on silicon). |
| **M3** | Input System | **Completed** | Multi-touch `ST77922`/`ST7123` (`I2C0 0x55`) -> `TouchGamepad` (`±80` floating stick, `A`/`B`/`Z`, `C`, `START`), USB/UART `Teclado` & `74HC165`/`ADC1`. |
| **M4** | Embedded Asset Pipeline | **Completed** | Pure-Rust MIO0 US `.z64` ROM extractor (`BlobHeader v4`, `9.03 MiB` XIP Flash: 3D SM64 Logo & 3D Menu Buttons/Gloves, `808`-vtx/`19`-joint Goddard Mario Head, `7` US demos, `45` skeletons, `433` anim clips, `881` RGB565 textures, `10` skyboxes, `2,617` spawns, `170` US dialogs, `1,292` VADPCM zones, `35` `.m64` seqs, `cake.png`) + zero-ROM CI fallback. |
| **M5** | Software Rasterizer | **Completed** | Sort-middle 12-tile (`80×40`) pipeline, `.rwtext` IRAM Q16.16/Q17.15 POT fast path, dynamic Goddard mesh pass, chrome `Metal Mario` & translucent `Vanish Cap`, per-tile stencil transitions (`StarIris`/`CircleIris`/`MarioIris`/`BowserIris`), `TitleTiles` & `EndingCake` backdrops, panoramic skyboxes, 2D HUD. |
| **M6** | Core Engine (`rm64-core`) | **Completed** | Complete `rm64-math`, `s16` physics & full Mario `ACT_*` catalog (8/8 golden traces bit-exact + sleep/shell/hold/Bowser-tail/poles/wire-nets/quicksand/flight/special triple jump), real-time hierarchical skeletal evaluator + `mario_misc.c`, 7-mode Lakitu camera, save journal. |
| **M7** | World & Level Population | **Completed** | 45-area collision & visual loading with `room.inc.c` portal culling (`0/45` areas drop triangles, worst area `Bob 1` = `1,194 / 1,650` tris), `2,617` extracted spawns (`100%` compiled behaviors, `97%` active native loop executors). |
| **M8** | Playable Mario on ESP32 | **Completed** | Complete N64 console flow (`ConsolaN64`) on `ES3C35P`: 3D Splash Logo (`30.7 FPS` paced / `45.9 FPS` ceiling) -> Touch-elastic 3D Goddard Mario Head (`30.7 FPS` / `42.8 FPS` ceiling) <-> 7 Demos -> 3D `File Select` (`30.7 FPS` / `42.7 FPS` ceiling) -> Peach Letter + Lakitu B-spline + Green Pipe intro -> 15 Courses & Secret Stages (`30.7–30.8 FPS` sustained real / `26.4–30.3 ms` active, `0` dropped tris). |
| **M9** | Overlapped Dual-Core LPT, PSRAM & IRAM | **Completed** | Overlapped Dual-Core `BINS_LISTOS` + `PreparaDibujo` + 12-tile LPT work-stealing pipeline + `49.5 KB` `.rwtext` IRAM zero-`callx8` branchless `loopnez` scanline & geometry kernels + `4 KB` per-core SRAM `TMEM` caches + `7,521 KiB` Octal PSRAM mirror (`121 ms -> 26.4–30.3 ms` active = **`30.7 FPS` real sustained**). |
| **M10** | Core Engine Release | **Completed** | Verified on `ES3C35P` silicon sustaining 30 Hz N64 real-time gameplay (`30.7 FPS` real) with `6.1 KB` free Core 0 stack, `4.3 KB` free Core 1 stack (`47%` used), and `0` GDMA errors. |
| **M11** | Real-Time Skeleton & Camera | **Completed** | Static behavior table (`533` behaviors), real-time evaluation of `433` deduplicated N64 animation clips (`209` Mario `0x00..=0xD0` slots + `224` actor/boss clips) with full `anim_and_audio_for_walk` (`START_TIPTOE` -> `TIPTOE` -> `WALKING` -> `RUNNING` with Q16.16 `anim_accel`, `IDLE_HEAD_*` cycling, footstep SFX) and exact `mario_misc.c` bone-axis permutation (`geo_mario_tilt_torso`, `oMarioWalkingPitch`), plus 7 Lakitu camera modes. |
| **M12** | 3D Menus, Cutscenes & 4-Slot Save | **Completed** | Goddard 3D elastic Mario head (`REGULAR_FACE` & *Game Over* `DIZZY_FACE` spiral flip), 3D `File Select` room (`MARIO A..D`, `SCORE`, `COPY`, `ERASE`, `SOUND: Stereo/Mono/Headset`), 3D white `Star Select` room, Opening Cutscene (Peach letter + Lakitu flyby + pipe), and Ending (`PeachRescue` + 20-stop `sCreditsSequence` + `cake.png` `"THE END"`). |
| **M13** | 15 Courses & All 120 Stars | **Completed** | Full 120-Star `QuestTracker` (timed *Koopa*/*Penguin* races, `PSS < 21.0 s`, *Tuxie*, snowman body-to-head, Chain Chomp gate, WF wall & Hoot, 4 ordered chests, Manta rings, BBH Boo hunt + 3 books + Mr. I, Dorrie, WDW live water diamonds, TTC 4 clock speeds, Castle moat drain, 70-Star Endless Stairs, 120-Star Yoshi `100` lives), rippling paintings & weather. |
| **M14** | N64 VADPCM + `.m64` I2S Audio | **Completed** | Real-time N64 order-2 `VADPCM` decoder (`1,292` instrument/SFX/Charles Martinet Mario voice zones) + 16-channel `.m64` sequencer (`35` US sequences) streaming at `24 kHz` stereo over `I2S0` GDMA + `ES8311` (`0x18`), with zero-ROM procedural fallback. |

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
[ CURRENTLY VERIFIED IN TREE & ON ESP32-S3 SILICON ]
├── Modular 6-crate workspace enforcing strict no_std boundaries and CI invariant rules.
├── LX7 cycle profiling (`rsr.ccount`) & dual-core stack watermarks in `rm64-platform-esp`.
├── Complete math engine in `rm64-math` (s16 angles, Vec3f, Vec3s, Mat4, extracted LUTs, libm::sqrtf).
├── Zero-copy XIP `BlobHeader v4` in `rm64-assets` (`9.03 MiB` / `9,469,936 B` with US `.z64` ROM; zero-ROM CI fallback):
│   ├── 109,899 16-byte vertices, 1,592 meshes, 609 models (`GEO_RENDER_RANGE` LOD + `room.inc.c` portals), 3D SM64 Splash Logo & Copyright, 10 3D `File Select` bevel buttons + 3D Glove Cursors.
│   ├── 808-vertex / 1,213-triangle / 19-joint / 592-weight Goddard 3D elastic Mario head, 7 US attract-mode demos (`1,678` input records), `"SUPER MARIO 64"` / `"GAME OVER"` backdrop tiles, and `ending/cake.png` (`240×160` RGB565).
│   ├── 45 hierarchical `SkeletonModel` trees (`1,515` `SkeletonNode`s) and 433 deduplicated N64 `AnimClipDef` animation clips (`209` Mario `0x00..=0xD0` slots + `224` actor/boss clips).
│   ├── 881 N64 `TextureDef` descriptors (`2,075 KiB` RGB565 mirrored to Octal PSRAM at boot), `16` 3D Course Paintings, `39` UV-scrolling water/waterfall/lava meshes, and `10` panoramic `128×128` RGB565 skyboxes.
│   └── 2,617 extracted world spawns (`100%` compiled behaviors, `97%` active simulation coverage), 170 US dialogs + 114 course/act titles, 1,292 N64 `VADPCM` zones (`2,162 KiB`), and 35 US `.m64` sequences (`97 KiB`).
├── Full core game engine in `rm64-core`:
│   ├── Unified console lifecycle (`ConsolaN64`): 3D SM64 Logo (`93` frames, *"It's-a me, Mario!"*) -> Goddard 3D elastic Mario head (multi-touch facial pinching/stretching + *boing* SFX + `R`-freeze + *Game Over* `DIZZY_FACE` spiral flip) <-> 7 US Demos -> 3D `File Select` (`MARIO A..D`, `SCORE`, `COPY`, `ERASE`, `SOUND`) -> Opening Cutscene (voiced Peach letter + Lakitu cubic B-spline flyby + birds + green pipe exit) -> Gameplay -> Ending (voiced Peach rescue + 20-stop `sCreditsSequence` credits tour + `cake.png` `"THE END"`).
│   ├── Complete Mario `ACT_*` action catalog verified bit-exact against 8 golden traces + dedicated real-time skeletal clock (`visual_anim` with Q16.16 `anim_accel`: `START_TIPTOE` -> `TIPTOE` -> `WALKING` -> `RUNNING`, `IDLE_HEAD_*` cycling, synchronized `MarioStep` SFX) & exact `mario_misc.c` bone-axis permutation (`geo_mario_tilt_torso`, `oMarioWalkingPitch`, head tracking, eye blink, hand states, Wing/Metal/Vanish caps, Koopa Shell surfing, Bowser tail spin/throw, poles, wire nets, quicksand, sleeping, Yoshi sparkly triple jump).
│   ├── Complete 120-Star `QuestTracker` & world behaviors: timed *Koopa*/*Penguin* races, `PSS < 21.0 s` timer, *Tuxie* delivery, rolling snowman head, Chain Chomp post+gate, WF breakable wall & Hoot, 4 ordered chests, Manta rings, BBH Boo hunt + 3 books + Mr. I, Dorrie, WDW live water-level crystals, TTC 4 clock-hand speeds, Castle moat drain, 70-Star Endless Stairs, and 120-Star Yoshi on Castle Roof (`100` lives).
│   ├── 7-mode Lakitu collision-aware `Mat4::look_at` camera, 3D rippling Castle paintings (`PaintingRippleState`), weather/particles (`emit_weather_and_particles`), and animated `POWER` / stopwatch HUD.
│   ├── Real-time N64 order-2 `VADPCM` + 16-channel `.m64` audio synthesizer (`audio.rs`: `Stereo`/`Mono`/`Headset`, 3D positional SFX, channel muting, `SEQ_MENU_GAME_OVER` variation, Peach & Mario voices).
│   └── Wear-leveled 64-byte NOR Flash save journal (`save/`) across 4 independent slots storing all 120 stars, per-course coin high scores, cannon bits, cap theft flags, moat drain, and `SoundMode`.
├── Sort-middle software tile rasterizer in `rm64-render`:
│   ├── Overlapped Dual-Core 12-tile (`80×40`) LPT work-stealing pipeline (`BINS_LISTOS` + `PreparaDibujo`), `49.5 KB` `.rwtext` IRAM zero-`callx8` branchless `loopnez` texture & integer scanline kernels, `4 KB` per-core SRAM `TMEM` caches, `256`-slot screen-homogeneous vertex cache, near-plane 3D clipping, and 8-corner 4D clip-space frustum culling (`0/45` areas drop triangles at `MAX_VISIBLE_TRIS = 1,650`; worst area `Wf 1` = `1,609` tris).
│   └── Dynamic Goddard skinned mesh support, `CHROME_METAL` specular shading, `TRANSLUCENT_ALPHA`, `ORTHO_320X240`, zero-RAM per-tile iris transitions (`FadeColor`, `CircleIris`, `StarIris`, `MarioIris`, `BowserIris`), `TitleTiles` & `EndingCake` backdrops.
└── Physical `LCDwiki ES3C35P` (`ESP32-S3-N16R8`) standalone firmware (`rm64_esp32`):
    ├── `8 MB` Octal PSRAM (`0x3CA30000`, boot R/W self-test, `7,521 KiB` active) + `49.5 KB` `.rwtext` IRAM hot path + IRAM `Cache_WriteBack_All()` MSPI coherency on `FlashSave` (`0x9000..0xCFFF`).
    ├── `ST77922` Quad-SPI @ 40 MHz + `RAMWR`/`RAMWRC` ping-pong GDMA (**`30.7–30.8 FPS` real N64-paced** across 3D Splash `21.7–27.0 ms` active, 3D Goddard Mario Head `23.3–25.4 ms`, 3D `File Select` `23.4–23.9 ms`, `CastleGrounds` `26.4–30.3 ms`, `CastleInside` `22.0–31.6 ms`, and `Bob-omb Battlefield` `27.4–29.0 ms` running / `30.0–30.5 FPS` NW diagonal spawn corner).
    ├── `ST7123` capacitive multi-touch (`I2C0 0x55`, single-burst 14-byte poll, live 3D Goddard face pinching/pulling, 3D `File Select` & `Star Select` taps, and virtual N64 controller).
    └── `ES8311` (`I2C0 0x18`) + `SC8002B` (`GPIO1` active LOW) + `I2S0` circular GDMA on Core 1 streaming real N64 `.m64` music, terrain footsteps, and Charles Martinet / Leslie Swan voices.

[ OPTIONAL FUTURE OPTIMIZATIONS ]
├── Xtensa PIE 128-bit SIMD inner scanline modulation for dense sub-25 ms worst-corner margin.
└── Discrete `74HC165`/`ADC1` + `ST7796S` i8080 parallel harness profiling alongside the verified `ES3C35P` target.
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
│ INTERNAL SRAM (`dram_seg` + `dram2_seg`) — Direct access in 1-2 cycles  │
├─────────────────────────────────────────────────────────────────────────┤
│ `SoftwareRenderer` (`TileBuffer` 80×40 RGB565+Z, 4k verts,              │
│   1,650 `ScreenTriangle`s × 40 B + `TriUv` × 12 B, 12×1152 bins):129.7 KB│
│ Dual-Core Tile Buffers (`TILE_PRO` 12.8 KB + `TILE_APP` 12.8 KB         │
│   + `ODD_TILE_COLORS` 6 × 6.4 KB)                              :  64.0 KB│
│ Core 0 `.stack` (`6,384 B` peak measured; `111,432 B` free)    : 117.8 KB│
│ Core 1 `APP_CORE_STACK` (`1,036 B` peak measured; `7,156 B` free): 8.2 KB│
│ `.dram2_uninit` (`DrawList` 37.6 KB + QSPI Ping-Pong DMA 25.6 KB        │
│   + `I2S0` Audio DMA 8.2 KB + `FlashSave` Aligned Sector 4.1 KB): 73.7 KB│
├─────────────────────────────────────────────────────────────────────────┤
│ 8 MB OCTAL PSRAM (`0x3C900000..0x3D100000`) — Sequential / Bulk State   │
├─────────────────────────────────────────────────────────────────────────┤
│ RGB565 Texture Atlas Mirror (`881` `TextureDef`s)              :2075.0 KB│
│ `Simulacion` (`LevelSurfaces`, `DynamicSurfaces`, `ObjectPool`, Mario)  │
│   + `AudioEngine` (12 `VADPCM` voices + 16-ch `.m64` sequencer): 195.0 KB│
└─────────────────────────────────────────────────────────────────────────┘
```

> **Culling is a strict memory requirement, not a secondary optimization:**
> 2D screen-space frustum pre-culling, backface culling, `GEO_RENDER_RANGE` far-LOD filtering, `room.inc.c` portal culling (`CastleInside`, `Bbh`, `Hmc`), and authentic N64 `oDrawingDistance` rules (`spawn_object.c:273-277`) filter off-screen geometry **before** `MAX_VISIBLE_TRIS` (`1,650`), achieving **`0` dropped triangles across all `45 / 45` areas** while leaving **`111.4 KB` of free Core 0 stack**.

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

- **Zero-Extra-RAM 2× Upscale + 90° Portrait Streaming (`ST77922` QSPI)**: On `320×480` native-portrait QSPI panels (`ES3C35P`), `rm64-render::tile` fuses the 2× upscale (`240×160 -> 480×320`) with a 90° rotation (`xp = 319 - yl`, `yp = xl`) into two `12,800 B` (`80×80`) ping-pong GDMA half-tile windows aligned to 4-pixel dual-gate boundaries, overlapping CPU tile expansion with `SPI2` Quad-SPI DMA (`St7796sDma` i8080 horizontal expansion + GDMA line duplication is also preserved).
- **Perspective-Correct Textured Scanlines & Skybox**: Subdivides spans into ≤16-pixel affine Q16.16 segments using exact homogeneous depth weights, Q17.15 fixed-point Z stepping with SRAM early-Z rejection prior to XIP Flash texel fetches, `TRANSPARENT_TEXEL` (`0x0020`) alpha cutouts, `DECAL` / `BLEND_SHADE` combiners, and `128×128` panoramic skyboxes.

---

### 3.5 Asset Pipeline & Zero-Copy XIP Storage

Game assets are compiled offline via `tools/asset-extract` from the reference `../sm64` tree and (when present) the user's legal US `.z64`/`.v64`/`.n64` ROM (`../Super Mario 64 (USA).z64` or `--rom <path>` / `RM64_ROM_PATH`). On the embedded target, `target/assets.bin` (`BlobHeader v2`, `5.08 MiB` with ROM) is mapped directly in `.rodata` via **XIP (Execute-In-Place)** through the ESP32-S3 cache (`0 B` SRAM):

```text
 ┌────────────────────────┐
 │ Original C / N64 Vert  │ ──► [pos: 6 B] + [uv: 4 B] + [color: 4 B] = 14 Bytes (Aligned to 2)
 └────────────────────────┘
                                                         │
                                                         ▼ (Light/material index in trailing u16)
 ┌────────────────────────┐
 │ RM64 Vertex Struct     │ ──► [pos: 6 B] + [uv: 4 B] + [color: 4 B] + [light: 2 B] = 16 Bytes
 └────────────────────────┘     #[repr(C, align(4))]  <── Read-only zero-copy via bytemuck
```

The struct size is explicitly fixed at **16 bytes with 4-byte alignment**, guaranteeing identical layout across `x86-64`, `aarch64`, and `Xtensa LX7` for zero-copy `bytemuck` reads directly from flash. `BlobHeader v2` appends MIO0-decoded RGB565 `TextureDef` descriptors (`877` textures across `rgba16`, `ia16`, `ia8`, `ia4`, `ia1`), per-vertex texture IDs (`vertex_tex`), `10` panoramic `128×128` RGB565 skyboxes, `1,797` level spawns, and skeletal pose tables while falling back cleanly to baked per-vertex albedos in zero-ROM CI builds.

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

Three hardware input sources map into `ControllerState` using pure, host-tested logic in `rm64-core`:
- **Capacitive Multi-Touch (`rm64-core::touch::TouchGamepad` + `TouchSt77922` @ `I2C0 0x55`)**: Maps native `320×480` portrait touches to `480×320` landscape (`xl = yp`, `yl = 319 - xp`) with a floating left-thumb analog stick (`±80`), right-thumb `A` / `B` / `Z`, `C_LEFT` / `C_UP` / `C_RIGHT` camera/course controls, and top-bar `START`.
- **USB-Serial / UART0 Keyboard (`rm64-core::teclas::Teclado`)**: Non-blocking `WASD` stick, `Space`/`J` (`A`), `K` (`B`), `L` (`Z`), `P` (`START`), and `TFGH` (`C` buttons), merged live with touch via `merge_controllers`.
- **Discrete N64 Shift-Register & ADC1 (`rm64-core::mando_hw::HardwareMando`)**: `2× 74HC165` wire-bitmask translation and symmetric 12-bit `ADC1` quantization to `-80..=80`.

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
cargo install espflash --locked
cargo install cross --locked

# Install the Xtensa toolchain (CI pins 1.95.0.0 for esp-hal 1.1.1 l32r section layout)
espup install --toolchain-version 1.95.0.0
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

> **BOOTLOADER & FLASHING NOTE:**
> `crates/rm64-platform-esp` embeds `esp_bootloader_esp_idf::esp_app_desc!()` and declares `partitions.csv` + `espflash.toml` (`16MB` flash with a dedicated `savegame` partition at `0x9000`), supporting both `espflash` 3.x and 4.x.

---

### 4.2 Reference Decompilation Setup

Lookup table extraction and asset building require cloning the reference Super Mario 64 decompilation in an adjacent folder:

```bash
git clone https://github.com/n64decomp/sm64 ../sm64
```

The `RM64_DECOMP` environment variable (configured in `.cargo/config.toml`) points to `../sm64` (kept strictly read-only). To include authentic N64 MIO0 textures and panoramic skyboxes in `target/assets.bin`, place a legally obtained US ROM at `../Super Mario 64 (USA).z64` (or pass `--rom <path>` / `RM64_ROM_PATH`); when omitted, `asset-extract` automatically produces a valid zero-ROM asset blob for CI and development.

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

# 5. Build zero-copy XIP asset archive (auto-discovers ../Super Mario 64 (USA).z64 when present)
cargo run -p asset-extract --release

# 6. Launch interactive desktop window (480×320, WASD + J/K/L + P pause/course select + TFGH camera)
cargo run -p rm64-platform-std --release --bin ver

# 7. Convert an input sequence file (.inp) into a C header for reference ROM embedding
cargo run -p inp-to-c -- tests/inputs/walk.inp walk.inc.c

# 8. Build & flash full playable firmware onto ESP32-S3 (16 MB flash + savegame partition)
cd crates/rm64-platform-esp
cargo build --release --bin rm64_esp32
espflash flash --partition-table partitions.csv --flash-size 16mb ../../target/xtensa-esp32s3-none-elf/release/rm64_esp32

# 9. Build release binaries for Raspberry Pi Zero 2 W (aarch64)
cargo pi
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
│   ├── rm64-assets/              # Zero-copy BlobHeader v2, Vertex (16 B), TextureDef, Skybox, DrawList
│   │   └── src/lib.rs            # AssetArchive, TextureAtlas, extracted collision/warps/behaviors
│   ├── rm64-core/                # no_std game engine: physics, collision, actions, camera, menus, touch, audio
│   │   └── src/                  # mario/, collision/, objects/, level/, camera/, save/, menu.rs, touch.rs, audio.rs, hud.rs, simulacion.rs
│   ├── rm64-render/              # Sort-middle 12-tile (80×40) perspective-textured software rasterizer & 2D HUD
│   │   └── src/                  # software.rs, binning.rs, raster.rs, hud2d.rs, tile.rs
│   ├── rm64-platform-esp/        # ESP32-S3 bare-metal target platform (esp-hal 1.1.1)
│   │   ├── .cargo/config.toml    # Xtensa flags, linkall.x, build-std = ["core"]
│   │   ├── partitions.csv        # 16 MB partition table (`savegame` @ 0x9000, `factory` @ 0x10000)
│   │   └── src/                  # display/{st77922_qspi,st7796s*}.rs, input/{touch_st77922,*}.rs, audio_es8311.rs, save_flash.rs, bin/{rm64_esp32,save_smoke,bench_*}.rs
│   └── rm64-platform-std/        # PC (x86-64) & Raspberry Pi Zero 2 W (aarch64) platform
│       └── src/                  # replay.rs, runner.rs, trace.rs, bin/{ver,medir-mundo,medir-dibujo,bench-render,trace-gen}.rs
├── docs/                         # Technical documentation & partitioning specifications
│   ├── ADR-024-REFERENCE-ACCELERATION-CYCLE-BUDGETS.md
│   ├── CAMERA-PARTITION.md       # Lakitu camera subsystem architecture
│   ├── DECOMP-INSTRUMENTATION.md # Decompilation instrumentation guide
│   ├── ESTADO-Y-CAMINO-A-JUGABLE.md
│   └── OPEN-QUESTIONS.md         # Architecture open questions log
├── tests/                        # Input sequences and execution dumps
│   ├── inputs/                   # 8 base .inp input sequences (idle, walk, jumps, slide, edge, wallkick, water, enemies)
│   └── traces/                   # Reference execution dump CSVs (8 golden traces)
├── tools/                        # PC Host executable utilities
│   ├── asset-extract/            # Decomp + US .z64 MIO0 textures/skyboxes/spawns -> zero-copy BlobHeader v2
│   ├── inp-to-c/                 # .inp replay sequence to C struct array converter
│   ├── lut-extract/              # Trigonometric LUT & sqrt_checksum verifier
│   └── trace-diff/               # Per-frame execution dump diffing utility
├── Cargo.toml                    # Workspace root Cargo manifest
├── Cargo.lock                    # Workspace dependency lockfile
├── espflash.toml                 # Root espflash config (16 MB flash + partitions.csv)
├── rust-toolchain.toml           # Host toolchain channel & components
└── README.md                     # Main project documentation
```

---

## 8. Memory Map & Hardware Pinout

### 8.1 SRAM, PSRAM & Flash Layout

```text
0x3C000000 - 0x3C8C0000 : NOR Flash DROM XIP (`assets.bin` v3: 8.14 MiB meshes, 881 textures, 10 skyboxes, 170 dialogs, 1,292 VADPCM zones, 35 `.m64` seqs)
0x428B0000 - 0x42900000 : NOR Flash IROM XIP (Executable `.text` code)
0x00009000 - 0x00010000 : NOR Flash `savegame` partition (28 KB wear-leveled `FlashSave` journal across 4 slots `MARIO A..D`)
0x3FC88000 - 0x3FCDB700 : Internal SRAM `dram_seg` (`SoftwareRenderer`, `TILE_PRO`/`TILE_APP`/`ODD_TILE_COLORS`, Core 0 `.stack` 117.8 KB, Core 1 stack 8 KB)
0x3FCDB700 - 0x3FCED710 : Internal SRAM `dram2_seg` (`DrawList`, 25.6 KB QSPI Ping-Pong DMA, 8.2 KB `I2S0` DMA, 4 KB `FlashSave` buffer)
0x3C900000 - 0x3D100000 : Octal PSRAM (8 MB dynamically mapped after Flash MMU pages: 2,075 KiB RGB565 atlas mirror + `Simulacion` + `AudioEngine`)
```

---

### 8.2 ESP32-S3 Hardware Pinout Mapping

#### A. Integrated Target Board: LCDwiki `ES3C35P` (Verified on Silicon)

| Peripheral Block | Interface / Bus | ESP32-S3 GPIO Assignment | Hardware Notes |
| :--- | :--- | :--- | :--- |
| **ST77922 IPS Panel (`320×480`)** | `SPI2` Quad-SPI + `DMA_CH0` | `CS=10`, `CLK=12`, `D0..D3=11/13/14/9` | 40 MHz QSPI (`0x02` cmd / `0x32` 4-line GRAM), `INVON 0x21`, `RST` tied to `EN` |
| **LCD Backlight & TE** | GPIO Output / Input | `BL=GPIO41` (active HIGH), `TE=GPIO42` | Backlight enabled only after initial GRAM black clear |
| **Capacitive Touch (`ST7123`)** | `I2C0` (`0x55`, 400 kHz) | `SDA=GPIO38`, `SCL=GPIO39`, `TP_RST=GPIO48` | `GPIO48` pulsed LOW -> HIGH before `I2C0` init to release `SDA` on cold boot |
| **Audio Codec (`ES8311`)** | `I2C0` (`0x18`) + `I2S0` (`DMA_CH1`) | `MCLK=17`, `BCLK=18`, `WS=21`, `DOUT=15` | `24 kHz` 16-bit stereo Philips I2S; clocks started prior to `0x18` register latch |
| **Speaker Amp (`SC8002B`)** | GPIO Output | `PA_SHUTDOWN=GPIO1` (**active LOW**) | Held HIGH during DAC power-up, driven LOW once `ES8311` locks to prevent pop |
| **Dual Serial Console** | `USB_SERIAL_JTAG` + `UART0` | Native USB-C (`USB_DEVICE`), `TX=43`, `RX=44` | Non-blocking CDC mirror + live keyboard input fallback |

#### B. Discrete Reference Wiring (`ESP32-S3-WROOM-1U-N16R8` + `ST7796S` i8080)

The **ESP32-S3-WROOM-1U-N16R8** variant utilizes an Octal PSRAM interface, permanently reserving **GPIO 26 through GPIO 37**. The discrete `ST7796S` parallel profile assigns the remaining GPIOs as follows:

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

- **Verified Silicon Telemetry (`LCDwiki ES3C35P` @ 240 MHz, Overlapped Dual-Core 12-Tile LPT + `8 MB` Octal PSRAM + `49.5 KB` `.rwtext` IRAM)**: `rm64_esp32` (`10,835,680 / 16,711,680 B`, `64.84%` of `factory`) boots with `8,192 KiB` Octal PSRAM (`0x3CA30000`, `autotest R/W OK`, `7,521 KiB` active across textures, 3D geometry, skyboxes, VADPCM audio, skeletons/animations, `Simulacion`, and `PreparaDibujo`) and `50,504 B` `.rwtext` IRAM (`0x40378000`) sustaining **`30.7–30.8 FPS` real N64-paced gameplay (`32.4–32.5 ms`)** across the complete console lifecycle: 3D SM64 Splash Logo (`21.7–27.0 ms` active / `37.0–45.9 FPS` ceiling) -> 808-vertex elastic 3D Goddard Mario Head (`23.3–25.4 ms` active / `39.3–42.8 FPS` ceiling) -> 3D `File Select` room (`23.4–23.9 ms` active / `41.7–42.7 FPS` ceiling) -> Full skeletal 3D `CastleGrounds` (`26.4–30.3 ms` active / `32.9–37.8 FPS` ceiling, `30.7–30.8 FPS` real), `CastleInside` (`22.0–31.6 ms` active, `30.7–31.3 FPS` real), and `Bob-omb Battlefield` (`27.4–29.0 ms` active / `34.3–36.3 FPS` ceiling running across the field, `30.0–30.5 FPS` in the extreme 61-command NW diagonal spawn corner), with `0` dropped triangles, `0` bin overflows, `0` GDMA errors, Core 0 stack watermark at **`24,280 / 30,400 B` (`79%`, `6.1 KB` free)**, Core 1 stack watermark at **`3,920 / 8,192 B` (`47%`, `4.3 KB` free)**, live N64 skeletal locomotion (`IDLE_HEAD_*` -> `START_TIPTOE`/`TIPTOE` -> `WALKING` -> `RUNNING` with Q16.16 `anim_accel` and `geo_mario_tilt_torso`), continuous `24 kHz` N64 `VADPCM` + `.m64` stereo I2S audio on Core 1, and verified `FlashSave` persistence (`0x9000..0xCFFF`).
- **World Spawns & Behavior Coverage**: `asset-extract` (`BlobHeader v4`, `9,469,936 B`) compiles **`2,617` world spawns** (`100%` linked to compiled behaviors across `274` scripts) across all 45 areas, with **`97%` (`2,518 / 2,617`, leaving only `99` passive decorative spawns)** driven by active native behavior loops, `QuestTracker` 120-Star quests, interactive bosses, caps, cannons, Toads, MIPS, Yoshi, and warps.
- **Deterministic Golden Traces & IEEE 754 Conformance**: All 8 base `.inp` sequences (`idle`, `walk`, `jumps`, `slide`, `edge`, `wallkick`, `water`, `enemies`) verify bit-exact against `tests/traces/*.csv`, and `rm64-math` (`ADR-020`) confirms `libm::sqrtf` FNV-1a checksum **`0x02be27d46f06d1dd`** across `x86-64`, `aarch64`, and `ESP32-S3`.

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
