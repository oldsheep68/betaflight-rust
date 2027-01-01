// SPDX-License-Identifier: GPL-3.0-or-later
//! Übersetzt die STM32F4-Treiber des C-Originals samt ST-Bibliothek für den PC, je einmal für F405 und F411.

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const FLAGS: &[&str] = &[
    "-std=gnu17",
    "-O1",
    "-fPIC",
    "-w",
    "-ffp-contract=off",
    "-fno-strict-aliasing",
    "-funsigned-char",
    "-fshort-enums",
    "-fno-common",
    "-ffunction-sections",
    "-fdata-sections",
    "-DSTM32F4",
    "-DUSE_STDPERIPH_DRIVER",
    "-DUSE_CONFIG",
    "-DHSE_VALUE=8000000",
    "-DTARGET_FLASH_SIZE=512",
];

const MAIN: &[&str] = &[
    "drivers/dshot_bitbang_decode.c",
    "drivers/dshot.c",
    "drivers/dshot_command.c",
    "drivers/dma.c",
    "drivers/timer_common.c",
    "drivers/io.c",
    "drivers/motor.c",
    "drivers/pwm_output.c",
    "drivers/resource.c",
    "drivers/light_ws2811strip.c",
    "common/colorconversion.c",
    "pg/motor.c",
    "pg/pg.c",
    "pg/rpm_filter.c",
    "pg/timerio.c",
    "pg/timerup.c",
    "common/maths.c",
];

const PLATFORM: &[&str] = &[
    "STM32/pwm_output_dshot.c",
    "STM32/dshot_bitbang.c",
    "STM32/dshot_bitbang_stdperiph.c",
    "STM32/dma_stm32f4xx.c",
    "STM32/dma_reqmap_mcu.c",
    "STM32/timer_stdperiph.c",
    "STM32/timer_stm32f4xx.c",
    "STM32/io_stm32.c",
    "STM32/rcc_stm32.c",
    "STM32/light_ws2811strip_stdperiph.c",
    "STM32/pwm_output_hw.c",
    "common/stm32/pwm_output_dshot_shared.c",
    "common/stm32/dshot_dpwm.c",
    "common/stm32/dshot_bitbang_shared.c",
    "common/stm32/io_impl.c",
    "common/stm32/ledstrip_ws2811_stm32.c",
];

/// Anpassungen an den PC: (Datei, alt, neu)
const FIXES: &[(&str, &str, &str)] = &[
    // Der Interrupt bekommt den Zeiger auf bbPort in 32 Bit; auf dem PC fehlt dann die obere Hälfte
    (
        "STM32/dshot_bitbang.c",
        "(bbPort_t *)descriptor->userParam",
        "(bbPort_t *)(((uintptr_t)bbPorts & ~0xFFFFFFFFul) | descriptor->userParam)",
    ),
    // Modulinterne Funktion für den Test
    (
        "common/stm32/pwm_output_dshot_shared.c",
        "static uint32_t decodeTelemetryPacket(",
        "uint32_t decodeTelemetryPacket(",
    ),
];

const PERIPH: &str = "lib/main/STM32F4/Drivers/STM32F4xx_StdPeriph_Driver";

fn run(cmd: &mut Command) {
    match cmd.output() {
        Ok(out) if out.status.success() => {}
        Ok(out) => panic!("{cmd:?}\n{}", String::from_utf8_lossy(&out.stderr)),
        Err(e) => panic!("{cmd:?}: {e}"),
    }
}

fn main() {
    println!("cargo::rerun-if-env-changed=BF_REF");
    println!("cargo::rerun-if-changed=shim");
    println!("cargo::rerun-if-changed=build.rs");
    let here = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let root = match env::var("BF_REF") {
        Ok(v) if !v.is_empty() => PathBuf::from(v),
        _ => here.join("../../ref/betaflight"),
    };
    let platform = root.join("src/platform");
    let mut files: Vec<PathBuf> = MAIN
        .iter()
        .map(|f| root.join("src/main").join(f))
        .chain(PLATFORM.iter().map(|f| platform.join(f)))
        .chain(
            [
                "misc",
                "stm32f4xx_dma",
                "stm32f4xx_tim",
                "stm32f4xx_gpio",
                "stm32f4xx_rcc",
            ]
            .map(|f| root.join(PERIPH).join("src").join(format!("{f}.c"))),
        )
        .collect();
    for (name, old, new) in FIXES {
        let text = std::fs::read_to_string(platform.join(name)).expect(name);
        assert!(text.contains(old), "{name}: {old} fehlt");
        let fixed = out.join(Path::new(name).file_name().expect(name));
        std::fs::write(&fixed, text.replace(old, new)).expect(name);
        for file in &mut files {
            if file.ends_with(name) {
                file.clone_from(&fixed);
            }
        }
    }
    files.push(here.join("shim/model.c"));
    files.push(here.join("shim/bench.c"));
    let includes: Vec<String> = [here.join("shim"), root.join("src/main")]
        .into_iter()
        .chain(
            [
                "STM32",
                "STM32/include",
                "STM32/startup",
                "STM32/vcpf4",
                "common/stm32",
                "common/stm32/include",
            ]
            .map(|d| platform.join(d)),
        )
        .chain(
            [
                "STM32F4/Drivers/STM32F4xx_StdPeriph_Driver/inc",
                "STM32F4/Drivers/CMSIS/Device/ST/STM32F4xx",
                "STM32_USB_OTG_Driver/inc",
                "STM32_USB_Device_Library/Core/inc",
            ]
            .map(|d| root.join("lib/main").join(d)),
        )
        .map(|d| format!("-I{}", d.display()))
        .collect();
    let ld = root.join("src/platform/SIMULATOR/link/sitl.ld");
    build(
        &out,
        "bf_f405",
        &files,
        &includes,
        &["-DSTM32F40_41xxx", "-DSTM32F405xx"],
        &ld,
    );
    build(&out, "bf_f411", &files, &includes, &["-DSTM32F411xE"], &ld);
}

fn build(out: &Path, name: &str, files: &[PathBuf], includes: &[String], chip: &[&str], ld: &Path) {
    let next = AtomicUsize::new(0);
    let jobs = env::var("NUM_JOBS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(4);
    let object = |i: usize| out.join(format!("{name}_{i}.o"));
    std::thread::scope(|s| {
        for _ in 0..jobs {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(file) = files.get(i) else { return };
                run(Command::new("gcc")
                    .args(FLAGS)
                    .args(chip)
                    .args(includes)
                    .arg("-c")
                    .arg(file)
                    .arg("-o")
                    .arg(object(i)));
            });
        }
    });
    run(Command::new("gcc")
        .arg("-shared")
        .arg("-o")
        .arg(out.join(format!("{name}.so")))
        .args((0..files.len()).map(object))
        .args(["-Wl,-Bsymbolic,--gc-sections,-z,defs", "-T"])
        .arg(ld)
        .arg("-lm"));
}
