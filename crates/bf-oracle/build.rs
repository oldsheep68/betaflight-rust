// SPDX-License-Identifier: GPL-3.0-or-later
// Portiert aus Betaflight 2026.12.2, src/main/common/{crc,streambuf,filter,maths,typeconversion}.c

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo::rerun-if-env-changed=BF_REF");

    let manifest_dir = match env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => PathBuf::from(dir),
        Err(_) => {
            panic!("bf-oracle: CARGO_MANIFEST_DIR ist nicht gesetzt")
        }
    };

    let root = match env::var("BF_REF") {
        Ok(value) if !value.is_empty() => PathBuf::from(value),
        _ => manifest_dir.join("../../ref/betaflight"),
    };

    if !root.is_dir() {
        panic!(
            "bf-oracle: Betaflight-Original nicht gefunden: {} \
             (BF_REF setzen oder <workspace>/ref/betaflight anlegen)",
            root.display()
        );
    }

    let includes = [
        root.join("src/test/unit"),
        root.join("src/main"),
        root.join("src/main/target"),
    ];
    for include in &includes {
        if !include.is_dir() {
            panic!(
                "bf-oracle: Include-Verzeichnis fehlt: {}",
                include.display()
            );
        }
    }

    let sources = ["crc", "streambuf", "filter", "maths", "typeconversion"];
    let mut build = cc::Build::new();
    build
        .opt_level(2)
        .warnings(false)
        .define("UNIT_TEST", None)
        .flag("-std=gnu17")
        .flag("-funsigned-char") // `char` wie auf dem ARM
        .flag("-ffp-contract=off");
    for include in &includes {
        build.include(include);
    }
    for name in &sources {
        let file = root.join("src/main/common").join(format!("{name}.c"));
        if !file.is_file() {
            panic!("bf-oracle: C-Quelldatei fehlt: {}", file.display());
        }
        println!("cargo::rerun-if-changed={}", file.display());
        build.file(&file);
    }

    build.compile("bf-oracle");

    // Zweite Bibliothek: Gyro-Kette mit denselben Schaltern wie der F405-Build, virtuelles Gyro statt Sensor.
    let gyro = [
        "sensors/gyro_init.c",
        "common/sdft.c",
        "common/sensor_alignment.c",
        "common/vector.c",
        "drivers/accgyro/accgyro_virtual.c",
        "drivers/accgyro/gyro_sync.c",
        "flight/dyn_notch_filter.c",
        "flight/rpm_filter.c",
        "pg/dyn_notch.c",
        "pg/gyrodev.c",
        "pg/rpm_filter.c",
    ];
    let shim = manifest_dir.join("shim/gyro.c");
    println!("cargo::rerun-if-changed={}", shim.display());
    let mut build = cc::Build::new();
    build
        .opt_level(2)
        .warnings(false)
        .flag("-std=gnu17")
        .flag("-ffp-contract=off")
        .file(&shim)
        .file(manifest_dir.join("shim/acc.c"));
    println!("cargo::rerun-if-changed=shim/acc.c");
    for define in [
        "UNIT_TEST",
        "USE_ACC",
        "USE_VIRTUAL_ACC",
        "USE_DYN_LPF",
        "USE_DYN_NOTCH_FILTER",
        "USE_GYRO_OVERFLOW_CHECK",
        "USE_GYRO_SLEW_LIMITER",
        "USE_RPM_FILTER",
        "USE_YAW_SPIN_RECOVERY",
    ] {
        build.define(define, None);
    }
    for include in &includes {
        build.include(include);
    }
    for name in gyro {
        let file = root.join("src/main").join(name);
        println!("cargo::rerun-if-changed={}", file.display());
        build.file(&file);
    }
    for name in [
        "sensors/acceleration.c",
        "sensors/acceleration_init.c",
        "sensors/gyro.c",
        "sensors/gyro_filter_impl.c",
        "sensors/boardalignment.c",
    ] {
        println!(
            "cargo::rerun-if-changed={}",
            root.join("src/main").join(name).display()
        ); // bindet das Bindeglied ein
    }
    build.compile("bf-oracle-gyro");
    println!("cargo::rustc-link-lib=m");
}
